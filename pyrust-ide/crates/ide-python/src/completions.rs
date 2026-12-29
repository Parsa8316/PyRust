use crate::extract::{enclosing_class, enclosing_scopes, FileExtraction};
use crate::AnalysisHost;
use ide_core::{CompletionItem, CompletionKind, CompletionList};
use ide_index::SymbolKind;
use std::collections::{HashMap, HashSet};
use std::path::Path;

const MAX_COMPLETIONS: usize = 50;

const PYTHON_KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "case", "class",
    "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if",
    "import", "in", "is", "lambda", "match", "nonlocal", "not", "or", "pass", "raise", "return",
    "try", "while", "with", "yield",
];

const PYTHON_BUILTINS: &[&str] = &[
    "AttributeError",
    "Exception",
    "FileNotFoundError",
    "IndexError",
    "KeyError",
    "NotImplementedError",
    "OSError",
    "RuntimeError",
    "StopIteration",
    "TypeError",
    "ValueError",
    "abs",
    "all",
    "any",
    "bool",
    "bytes",
    "classmethod",
    "delattr",
    "dict",
    "dir",
    "enumerate",
    "filter",
    "float",
    "getattr",
    "hasattr",
    "hash",
    "id",
    "input",
    "int",
    "isinstance",
    "issubclass",
    "iter",
    "len",
    "list",
    "map",
    "max",
    "min",
    "next",
    "object",
    "open",
    "print",
    "property",
    "range",
    "repr",
    "reversed",
    "round",
    "set",
    "setattr",
    "sorted",
    "staticmethod",
    "str",
    "sum",
    "super",
    "tuple",
    "type",
    "vars",
    "zip",
];

struct RankedItem {
    score: i32,
    item: CompletionItem,
}

pub(crate) fn compute_completions(
    host: &AnalysisHost,
    doc_id: u64,
    version: u64,
    request_id: u64,
    cursor_byte: usize,
    manual: bool,
) -> CompletionList {
    let empty = CompletionList {
        doc_id,
        version,
        request_id,
        replace_start_byte: cursor_byte,
        replace_end_byte: cursor_byte,
        items: Vec::new(),
    };

    let Some(doc_state) = host.open_docs.get(&doc_id) else {
        return empty;
    };
    if doc_state.version != version {
        return empty;
    }

    let source = doc_state.parsed.source();
    let clamped_cursor = snap_to_char_boundary(source, cursor_byte.min(source.len()));

    // Handle `import ...` and `from ... import ...` completions first (including inside incomplete lines).
    if let Some((replace_start, import_ctx)) = parse_import_context(source, clamped_cursor) {
        let mut best: HashMap<String, RankedItem> = HashMap::new();
        collect_import_completions(
            host,
            doc_state.path.as_deref(),
            &import_ctx,
            &mut best,
        );
        let mut ranked: Vec<RankedItem> = best.into_values().collect();
        ranked.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| a.item.label.len().cmp(&b.item.label.len()))
                .then_with(|| a.item.label.cmp(&b.item.label))
        });
        ranked.truncate(MAX_COMPLETIONS);
        return CompletionList {
            doc_id,
            version,
            request_id,
            replace_start_byte: replace_start,
            replace_end_byte: clamped_cursor,
            items: ranked.into_iter().map(|r| r.item).collect(),
        };
    }

    if !manual && doc_state.parsed.is_in_comment_or_string(clamped_cursor) {
        return CompletionList {
            replace_start_byte: clamped_cursor,
            replace_end_byte: clamped_cursor,
            ..empty
        };
    }

    let (prefix_start, prefix, receiver) = parse_completion_context(source, clamped_cursor);
    let scope_stack = enclosing_scopes(&doc_state.extraction, clamped_cursor);
    let prefix_lower = prefix.to_ascii_lowercase();

    let mut best: HashMap<String, RankedItem> = HashMap::new();

    if let Some(recv) = receiver {
        collect_attribute_completions(
            host,
            &doc_state.extraction,
            doc_state.path.as_deref(),
            &scope_stack,
            clamped_cursor,
            &recv,
            &prefix,
            &prefix_lower,
            &mut best,
        );
    } else {
        collect_identifier_completions(
            host,
            doc_id,
            &doc_state.extraction,
            &scope_stack,
            &prefix,
            &prefix_lower,
            &mut best,
        );
    }

    let mut ranked: Vec<RankedItem> = best.into_values().collect();
    ranked.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.item.label.len().cmp(&b.item.label.len()))
            .then_with(|| a.item.label.cmp(&b.item.label))
    });
    ranked.truncate(MAX_COMPLETIONS);

    CompletionList {
        doc_id,
        version,
        request_id,
        replace_start_byte: prefix_start,
        replace_end_byte: clamped_cursor,
        items: ranked.into_iter().map(|r| r.item).collect(),
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_attribute_completions(
    host: &AnalysisHost,
    extraction: &FileExtraction,
    current_path: Option<&Path>,
    scope_stack: &[usize],
    cursor_byte: usize,
    receiver: &str,
    prefix: &str,
    prefix_lower: &str,
    best: &mut HashMap<String, RankedItem>,
) {
    // 1. `self.` / `cls.` -> members of enclosing class (plus base classes).
    if receiver == "self" || receiver == "cls" {
        if let Some(class_idx) = enclosing_class(extraction, cursor_byte) {
            let mut visited = HashSet::new();
            collect_class_members_in_doc(
                host,
                extraction,
                current_path,
                class_idx,
                prefix,
                prefix_lower,
                1000,
                &mut visited,
                best,
            );
            return;
        }
    }

    // 2. Imported module alias `mod.` -> top-level symbols of the target module.
    let head_ident = receiver.split('.').next().unwrap_or(receiver);
    if let Some(binding) = extraction
        .imports
        .iter()
        .find(|imp| imp.local_name == head_ident)
    {
        let target_module = if binding.is_from {
            if let Some(imported) = &binding.imported_name {
                let mut m = if binding.module_path.is_empty() {
                    imported.clone()
                } else {
                    format!("{}.{}", binding.module_path, imported)
                };
                if let Some(rest) = receiver
                    .strip_prefix(head_ident)
                    .and_then(|s| s.strip_prefix('.'))
                {
                    m.push('.');
                    m.push_str(rest);
                }
                m
            } else {
                receiver.to_owned()
            }
        } else {
            let mut m = binding.module_path.clone();
            if let Some(rest) = receiver
                .strip_prefix(head_ident)
                .and_then(|s| s.strip_prefix('.'))
            {
                m.push('.');
                m.push_str(rest);
            }
            m
        };

        if let Some(mod_path) =
            host.resolve_module_file_path(current_path, &target_module, binding.relative_level)
        {
            for sym in host.top_level_symbols_in_file(&mod_path) {
                if sym.kind == SymbolKind::Module {
                    continue;
                }
                if let Some(score) = match_score(&sym.name, prefix, prefix_lower, 950) {
                    insert_best(
                        best,
                        RankedItem {
                            score,
                            item: CompletionItem {
                                label: sym.name,
                                kind: symbol_kind_to_completion(sym.kind),
                                detail: sym.sig_preview,
                            },
                        },
                    );
                }
            }
            if !best.is_empty() {
                return;
            }
        }

        // Cold World module alias / submodule exports (`pd.`, `model_selection.`, `sys.`).
        if binding.relative_level == 0 {
            let exports = host.collect_cold_exports(&target_module, 200);
            if !exports.is_empty() {
                for entry in exports {
                    if let Some(score) = match_score(&entry.name, prefix, prefix_lower, 920) {
                        insert_best(
                            best,
                            RankedItem {
                                score,
                                item: CompletionItem {
                                    label: entry.name,
                                    kind: symbol_kind_to_completion(entry.kind),
                                    detail: entry.detail,
                                },
                            },
                        );
                    }
                }
                if !best.is_empty() {
                    return;
                }
            }
        }
    }

    // 3. Receiver has a type annotation / constructor assignment / is directly a class name.
    if let Some((pkg_key, cls_sym)) = host.resolve_cold_class(extraction, scope_stack, receiver) {
        if let Some(store) = host.cold_store.as_ref() {
            for member in store.class_members(&pkg_key, &cls_sym.name) {
                if member.name.starts_with('_') && !prefix.starts_with('_') {
                    continue;
                }
                if let Some(score) = match_score(&member.name, prefix, prefix_lower, 910) {
                    insert_best(
                        best,
                        RankedItem {
                            score,
                            item: CompletionItem {
                                label: member.name,
                                kind: symbol_kind_to_completion(member.kind),
                                detail: member.sig_preview,
                            },
                        },
                    );
                }
            }
            if !best.is_empty() {
                return;
            }
        }
    }

    let class_name = resolve_receiver_class(extraction, scope_stack, receiver)
        .or_else(|| Some(receiver.to_owned()));
    if let Some(cls_name) = class_name {
        if let Some(cls_idx) = extraction
            .symbols
            .iter()
            .position(|s| s.kind == SymbolKind::Class && s.name == cls_name)
        {
            let mut visited = HashSet::new();
            collect_class_members_in_doc(
                host,
                extraction,
                current_path,
                cls_idx,
                prefix,
                prefix_lower,
                950,
                &mut visited,
                best,
            );
            if !best.is_empty() {
                return;
            }
        }

        // Check imported/workspace class by name.
        if let Some((file_path, cls_sym_id)) =
            host.find_class_in_workspace(extraction, current_path, &cls_name)
        {
            for member in host.class_members_in_file(&file_path, cls_sym_id) {
                if let Some(score) = match_score(&member.name, prefix, prefix_lower, 900) {
                    insert_best(
                        best,
                        RankedItem {
                            score,
                            item: CompletionItem {
                                label: member.name,
                                kind: symbol_kind_to_completion(member.kind),
                                detail: member.sig_preview,
                            },
                        },
                    );
                }
            }
            if !best.is_empty() {
                return;
            }
        }
    }

    // 4. Fallback: if user typed a prefix after `.`, surface matching workspace methods/attrs.
    if !prefix.is_empty() {
        if let Some(idx) = &host.index {
            for sym in idx.lookup_prefix(prefix, MAX_COMPLETIONS) {
                if matches!(
                    sym.kind,
                    SymbolKind::Method | SymbolKind::Function | SymbolKind::Variable
                ) {
                    let score = match_score(&sym.name, prefix, prefix_lower, 500).unwrap_or(500);
                    insert_best(
                        best,
                        RankedItem {
                            score,
                            item: CompletionItem {
                                label: sym.name,
                                kind: symbol_kind_to_completion(sym.kind),
                                detail: sym.sig_preview.or(sym.parent_name),
                            },
                        },
                    );
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_class_members_in_doc(
    host: &AnalysisHost,
    extraction: &FileExtraction,
    current_path: Option<&Path>,
    class_idx: usize,
    prefix: &str,
    prefix_lower: &str,
    base_score: i32,
    visited: &mut HashSet<String>,
    best: &mut HashMap<String, RankedItem>,
) {
    let Some(cls_sym) = extraction.symbols.get(class_idx) else {
        return;
    };
    if !visited.insert(cls_sym.name.clone()) || visited.len() > 6 {
        return;
    }

    for sym in &extraction.symbols {
        if sym.parent_local_idx != Some(class_idx) {
            continue;
        }
        if matches!(sym.kind, SymbolKind::Parameter | SymbolKind::Module) {
            continue;
        }
        if let Some(score) = match_score(&sym.name, prefix, prefix_lower, base_score) {
            insert_best(
                best,
                RankedItem {
                    score,
                    item: CompletionItem {
                        label: sym.name.clone(),
                        kind: symbol_kind_to_completion(sym.kind),
                        detail: sym.sig_preview.clone(),
                    },
                },
            );
        }
    }

    if let Some(bases) = extraction.class_bases.get(&class_idx) {
        for base_name in bases {
            if let Some(base_idx) = extraction
                .symbols
                .iter()
                .position(|s| s.kind == SymbolKind::Class && s.name == *base_name)
            {
                collect_class_members_in_doc(
                    host,
                    extraction,
                    current_path,
                    base_idx,
                    prefix,
                    prefix_lower,
                    base_score - 30,
                    visited,
                    best,
                );
            } else if let Some((file_path, cls_id)) =
                host.find_class_in_workspace(extraction, current_path, base_name)
            {
                for member in host.class_members_in_file(&file_path, cls_id) {
                    if let Some(score) =
                        match_score(&member.name, prefix, prefix_lower, base_score - 40)
                    {
                        insert_best(
                            best,
                            RankedItem {
                                score,
                                item: CompletionItem {
                                    label: member.name,
                                    kind: symbol_kind_to_completion(member.kind),
                                    detail: member.sig_preview,
                                },
                            },
                        );
                    }
                }
            }
        }
    }
}

fn collect_identifier_completions(
    host: &AnalysisHost,
    doc_id: u64,
    extraction: &FileExtraction,
    scope_stack: &[usize],
    prefix: &str,
    prefix_lower: &str,
    best: &mut HashMap<String, RankedItem>,
) {
    // 1. Enclosing function/nested scopes (innermost gets highest score).
    for (depth, &scope_idx) in scope_stack.iter().enumerate() {
        let scope_kind = extraction.symbols.get(scope_idx).map(|s| s.kind);
        // Python doesn't implicitly bind class attributes inside methods; only include them
        // when the cursor is directly inside the class body itself.
        if depth > 0 && scope_kind == Some(SymbolKind::Class) {
            continue;
        }
        let base_score = 1000 - (depth as i32 * 40);
        for sym in &extraction.symbols {
            if sym.parent_local_idx != Some(scope_idx) {
                continue;
            }
            if let Some(score) = match_score(&sym.name, prefix, prefix_lower, base_score) {
                insert_best(
                    best,
                    RankedItem {
                        score,
                        item: CompletionItem {
                            label: sym.name.clone(),
                            kind: symbol_kind_to_completion(sym.kind),
                            detail: sym.sig_preview.clone(),
                        },
                    },
                );
            }
        }
    }

    // 2. Module-level symbols in current file.
    for sym in &extraction.symbols {
        if sym.parent_local_idx.is_some() || sym.kind == SymbolKind::Module {
            continue;
        }
        if let Some(score) = match_score(&sym.name, prefix, prefix_lower, 750) {
            insert_best(
                best,
                RankedItem {
                    score,
                    item: CompletionItem {
                        label: sym.name.clone(),
                        kind: symbol_kind_to_completion(sym.kind),
                        detail: sym.sig_preview.clone(),
                    },
                },
            );
        }
    }

    // 3. Other open documents & saved overrides (fresh cross-file edits).
    for (&other_id, other) in &host.open_docs {
        if other_id == doc_id {
            continue;
        }
        for sym in &other.extraction.symbols {
            if sym.parent_local_idx.is_some() || sym.kind == SymbolKind::Module {
                continue;
            }
            if let Some(score) = match_score(&sym.name, prefix, prefix_lower, 640) {
                insert_best(
                    best,
                    RankedItem {
                        score,
                        item: CompletionItem {
                            label: sym.name.clone(),
                            kind: symbol_kind_to_completion(sym.kind),
                            detail: sym.sig_preview.clone().or_else(|| {
                                other.path.as_ref().and_then(|p| {
                                    p.file_name().map(|n| n.to_string_lossy().into_owned())
                                })
                            }),
                        },
                    },
                );
            }
        }
    }

    for (path, saved) in &host.saved_overrides {
        if host.path_to_open_doc.contains_key(path) {
            continue;
        }
        let fname = path.file_name().map(|n| n.to_string_lossy().into_owned());
        for sym in &saved.symbols {
            if sym.parent_local_idx.is_some() || sym.kind == SymbolKind::Module {
                continue;
            }
            if let Some(score) = match_score(&sym.name, prefix, prefix_lower, 620) {
                insert_best(
                    best,
                    RankedItem {
                        score,
                        item: CompletionItem {
                            label: sym.name.clone(),
                            kind: symbol_kind_to_completion(sym.kind),
                            detail: sym.sig_preview.clone().or_else(|| fname.clone()),
                        },
                    },
                );
            }
        }
    }

    // 4. Workspace disk-backed index prefix lookup.
    if let Some(idx) = &host.index {
        for sym in idx.lookup_prefix(prefix, MAX_COMPLETIONS) {
            if let Some(score) = match_score(&sym.name, prefix, prefix_lower, 600) {
                let detail = sym.sig_preview.or_else(|| {
                    sym.file_path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                });
                insert_best(
                    best,
                    RankedItem {
                        score,
                        item: CompletionItem {
                            label: sym.name,
                            kind: symbol_kind_to_completion(sym.kind),
                            detail,
                        },
                    },
                );
            }
        }

        // Substring fallback when few prefix matches exist and user typed >= 2 chars.
        if best.len() < MAX_COMPLETIONS && prefix.len() >= 2 {
            for sym in idx.lookup_substring(prefix, MAX_COMPLETIONS / 2) {
                if best.contains_key(&sym.name) {
                    continue;
                }
                let detail = sym.sig_preview.or_else(|| {
                    sym.file_path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                });
                insert_best(
                    best,
                    RankedItem {
                        score: 360,
                        item: CompletionItem {
                            label: sym.name,
                            kind: symbol_kind_to_completion(sym.kind),
                            detail,
                        },
                    },
                );
            }
        }
    }

    // 5. Python keywords & builtins.
    for &kw in PYTHON_KEYWORDS {
        if let Some(score) = match_score(kw, prefix, prefix_lower, 460) {
            insert_best(
                best,
                RankedItem {
                    score,
                    item: CompletionItem {
                        label: kw.to_owned(),
                        kind: CompletionKind::Keyword,
                        detail: Some("keyword".to_owned()),
                    },
                },
            );
        }
    }
    for &bi in PYTHON_BUILTINS {
        if let Some(score) = match_score(bi, prefix, prefix_lower, 420) {
            insert_best(
                best,
                RankedItem {
                    score,
                    item: CompletionItem {
                        label: bi.to_owned(),
                        kind: CompletionKind::Builtin,
                        detail: Some("builtin".to_owned()),
                    },
                },
            );
        }
    }

    // 6. Bounded Cold World fallback (strictly lower ranked than local & workspace symbols).
    if prefix.len() >= 2 && best.len() < MAX_COMPLETIONS {
        if let Some(store) = host.cold_store.as_ref() {
            for sym in store.lookup_symbol_prefix(prefix, 20) {
                if best.contains_key(&sym.name) {
                    continue;
                }
                if let Some(score) = match_score(&sym.name, prefix, prefix_lower, 320) {
                    let detail = sym
                        .sig_preview
                        .or_else(|| Some(sym.package_key.display_name().to_owned()));
                    insert_best(
                        best,
                        RankedItem {
                            score,
                            item: CompletionItem {
                                label: sym.name,
                                kind: symbol_kind_to_completion(sym.kind),
                                detail,
                            },
                        },
                    );
                }
            }
        }
    }
}

enum ImportContext {
    ImportModule {
        parent: Option<String>,
        prefix: String,
    },
    FromModule {
        parent: Option<String>,
        prefix: String,
    },
    FromImportSymbol {
        module_path: String,
        relative_level: usize,
        prefix: String,
    },
}

fn parse_import_context(source: &str, cursor_byte: usize) -> Option<(usize, ImportContext)> {
    let line_start = source[..cursor_byte].rfind('\n').map_or(0, |i| i + 1);
    let line_before = &source[line_start..cursor_byte];
    let trimmed = line_before.trim_start();

    if let Some(rest) = trimmed.strip_prefix("import ") {
        let last_item = rest.rsplit(',').next().unwrap_or(rest);
        if last_item.contains(" as ") {
            return None;
        }
        let token = last_item.trim_start();
        let (parent, prefix, prefix_len) = split_module_prefix(token);
        return Some((
            cursor_byte - prefix_len,
            ImportContext::ImportModule { parent, prefix },
        ));
    }

    if let Some(rest) = trimmed.strip_prefix("from ") {
        if let Some((mod_part, sym_part)) = rest.split_once(" import ") {
            let last_sym = sym_part.rsplit(',').next().unwrap_or(sym_part);
            if last_sym.contains(" as ") {
                return None;
            }
            let prefix = last_sym.trim_start().trim_start_matches('(').to_owned();
            let raw_mod = mod_part.trim();
            let relative_level = raw_mod.chars().take_while(|&c| c == '.').count();
            let module_path = raw_mod[relative_level..].to_owned();
            return Some((
                cursor_byte - prefix.len(),
                ImportContext::FromImportSymbol {
                    module_path,
                    relative_level,
                    prefix,
                },
            ));
        }
        let token = rest.trim_start();
        if token.contains(' ') {
            return None;
        }
        let (parent, prefix, prefix_len) = split_module_prefix(token);
        return Some((
            cursor_byte - prefix_len,
            ImportContext::FromModule { parent, prefix },
        ));
    }

    None
}

fn split_module_prefix(token: &str) -> (Option<String>, String, usize) {
    match token.rsplit_once('.') {
        Some((parent, sub)) => {
            let p = parent.trim_start_matches('.');
            let parent_opt = (!p.is_empty()).then(|| p.to_owned());
            (parent_opt, sub.to_owned(), sub.len())
        }
        None => (None, token.to_owned(), token.len()),
    }
}

fn collect_import_completions(
    host: &AnalysisHost,
    current_path: Option<&Path>,
    ctx: &ImportContext,
    best: &mut HashMap<String, RankedItem>,
) {
    match ctx {
        ImportContext::ImportModule { parent, prefix }
        | ImportContext::FromModule { parent, prefix } => {
            let lower = prefix.to_ascii_lowercase();
            if let Some(parent_mod) = parent {
                for sub in host.list_workspace_submodules(parent_mod, prefix) {
                    if let Some(score) = match_score(&sub, prefix, &lower, 950) {
                        insert_best(
                            best,
                            RankedItem {
                                score,
                                item: CompletionItem {
                                    label: sub,
                                    kind: CompletionKind::Module,
                                    detail: Some("workspace".to_owned()),
                                },
                            },
                        );
                    }
                }
                if let Some(store) = host.cold_store.as_ref() {
                    for sub in store.list_submodules(parent_mod, prefix) {
                        if let Some(score) = match_score(&sub, prefix, &lower, 820) {
                            insert_best(
                                best,
                                RankedItem {
                                    score,
                                    item: CompletionItem {
                                        label: sub,
                                        kind: CompletionKind::Module,
                                        detail: Some("module".to_owned()),
                                    },
                                },
                            );
                        }
                    }
                }
            } else {
                for top in host.list_workspace_top_modules(prefix) {
                    if let Some(score) = match_score(&top, prefix, &lower, 950) {
                        insert_best(
                            best,
                            RankedItem {
                                score,
                                item: CompletionItem {
                                    label: top,
                                    kind: CompletionKind::Module,
                                    detail: Some("workspace".to_owned()),
                                },
                            },
                        );
                    }
                }
                if let Some(store) = host.cold_store.as_ref() {
                    for top in store.list_top_level_modules(prefix) {
                        if let Some(score) = match_score(&top, prefix, &lower, 820) {
                            insert_best(
                                best,
                                RankedItem {
                                    score,
                                    item: CompletionItem {
                                        label: top,
                                        kind: CompletionKind::Module,
                                        detail: Some("package".to_owned()),
                                    },
                                },
                            );
                        }
                    }
                }
            }
        }
        ImportContext::FromImportSymbol {
            module_path,
            relative_level,
            prefix,
        } => {
            let lower = prefix.to_ascii_lowercase();
            // 1. Workspace module symbols & submodules.
            if let Some(mod_path) =
                host.resolve_module_file_path(current_path, module_path, *relative_level)
            {
                for sym in host.top_level_symbols_in_file(&mod_path) {
                    if sym.kind == SymbolKind::Module {
                        continue;
                    }
                    if let Some(score) = match_score(&sym.name, prefix, &lower, 960) {
                        insert_best(
                            best,
                            RankedItem {
                                score,
                                item: CompletionItem {
                                    label: sym.name,
                                    kind: symbol_kind_to_completion(sym.kind),
                                    detail: sym.sig_preview,
                                },
                            },
                        );
                    }
                }
            }
            if *relative_level == 0 && !module_path.is_empty() {
                for sub in host.list_workspace_submodules(module_path, prefix) {
                    if let Some(score) = match_score(&sub, prefix, &lower, 930) {
                        insert_best(
                            best,
                            RankedItem {
                                score,
                                item: CompletionItem {
                                    label: sub,
                                    kind: CompletionKind::Module,
                                    detail: Some("submodule".to_owned()),
                                },
                            },
                        );
                    }
                }
                // 2. Cold World module exports & re-exports (depth 4).
                for entry in host.collect_cold_exports(module_path, 250) {
                    if let Some(score) = match_score(&entry.name, prefix, &lower, 900) {
                        insert_best(
                            best,
                            RankedItem {
                                score,
                                item: CompletionItem {
                                    label: entry.name,
                                    kind: symbol_kind_to_completion(entry.kind),
                                    detail: entry.detail,
                                },
                            },
                        );
                    }
                }
            }
        }
    }
}

fn resolve_receiver_class(
    extraction: &FileExtraction,
    scope_stack: &[usize],
    receiver: &str,
) -> Option<String> {
    for &scope_idx in scope_stack {
        if let Some(cls) = extraction
            .type_hints
            .get(&(Some(scope_idx), receiver.to_owned()))
        {
            return Some(cls.clone());
        }
    }
    extraction
        .type_hints
        .get(&(None, receiver.to_owned()))
        .cloned()
}

fn match_score(candidate: &str, prefix: &str, prefix_lower: &str, base: i32) -> Option<i32> {
    if prefix.is_empty() {
        return Some(base);
    }
    if candidate.starts_with(prefix) {
        let exact_bonus = if candidate == prefix { 30 } else { 20 };
        return Some(base + exact_bonus);
    }
    let lower = candidate.to_ascii_lowercase();
    if lower.starts_with(prefix_lower) {
        return Some(base);
    }
    if prefix.len() >= 2 && lower.contains(prefix_lower) {
        return Some(base - 200);
    }
    None
}

fn insert_best(map: &mut HashMap<String, RankedItem>, candidate: RankedItem) {
    match map.get_mut(&candidate.item.label) {
        Some(existing) if candidate.score > existing.score => *existing = candidate,
        None => {
            map.insert(candidate.item.label.clone(), candidate);
        }
        _ => {}
    }
}

fn symbol_kind_to_completion(kind: SymbolKind) -> CompletionKind {
    match kind {
        SymbolKind::Module => CompletionKind::Module,
        SymbolKind::Class => CompletionKind::Class,
        SymbolKind::Function => CompletionKind::Function,
        SymbolKind::Method => CompletionKind::Method,
        SymbolKind::Variable => CompletionKind::Variable,
        SymbolKind::Parameter => CompletionKind::Parameter,
        SymbolKind::ImportAlias => CompletionKind::ImportAlias,
    }
}

/// Parses `(prefix_start_byte, prefix, optional_dot_receiver)` immediately before `cursor_byte`.
fn parse_completion_context(source: &str, cursor_byte: usize) -> (usize, String, Option<String>) {
    let before = &source[..cursor_byte];
    let prefix_start = before
        .char_indices()
        .rev()
        .take_while(|&(_, ch)| is_ident_char(ch))
        .last()
        .map(|(idx, _)| idx)
        .unwrap_or(cursor_byte);
    let prefix = before[prefix_start..].to_owned();

    let pre_prefix = &before[..prefix_start];
    if let Some(before_dot) = pre_prefix.strip_suffix('.') {
        let recv_start = before_dot
            .char_indices()
            .rev()
            .take_while(|&(_, ch)| is_ident_char(ch) || ch == '.')
            .last()
            .map(|(idx, _)| idx)
            .unwrap_or(before_dot.len());
        let recv = before_dot[recv_start..].trim_matches('.');
        if !recv.is_empty() {
            return (prefix_start, prefix, Some(recv.to_owned()));
        }
    }

    (prefix_start, prefix, None)
}

fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn snap_to_char_boundary(s: &str, mut byte_idx: usize) -> usize {
    while byte_idx > 0 && !s.is_char_boundary(byte_idx) {
        byte_idx -= 1;
    }
    byte_idx
}
