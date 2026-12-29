use crate::extract::{enclosing_class, enclosing_scopes, FileExtraction};
use crate::{AnalysisHost, ColdTarget, MAX_REEXPORT_DEPTH};
use ide_core::DefinitionLocation;
use ide_index::SymbolKind;
use std::collections::HashSet;
use std::path::Path;

pub(crate) fn resolve_goto_definition(
    host: &AnalysisHost,
    doc_id: u64,
    cursor_byte: usize,
) -> Option<DefinitionLocation> {
    let doc_state = host.open_docs.get(&doc_id)?;
    let source = doc_state.parsed.source();
    let (ident_start, ident_end, ident) = ident_at_offset(source, cursor_byte)?;
    let current_path = doc_state.path.as_deref();
    let extraction = &doc_state.extraction;

    // 1. If cursor sits on an import statement's module name or imported symbol, jump directly to it.
    for binding in &extraction.imports {
        if let Some((ms, me)) = binding.module_span {
            if ident_start >= ms && ident_end <= me {
                if let Some(target_path) = host.resolve_module_file_path(
                    current_path,
                    &binding.module_path,
                    binding.relative_level,
                ) {
                    return Some(host.location_for_path(target_path, 0, 0));
                }
                if binding.relative_level == 0 {
                    if let Some(store) = host.cold_store.as_ref() {
                        if let Some((_, _, target_path)) = store.resolve_module(&binding.module_path)
                        {
                            return Some(external_location(host, target_path, 0, 0));
                        }
                    }
                }
            }
        }
        if binding.is_from && ident_start >= binding.name_span.0 && ident_end <= binding.name_span.1
        {
            if let Some(imported) = &binding.imported_name {
                if let Some(loc) = resolve_import_target(
                    host,
                    current_path,
                    &binding.module_path,
                    imported,
                    binding.relative_level,
                ) {
                    return Some(loc);
                }
            }
        }
    }

    let receiver = dot_receiver_before(source, ident_start);
    let scope_stack = enclosing_scopes(extraction, ident_start);

    // 2. Attribute access: `self.attr`, `mod.sym`, `obj.method`.
    if let Some(recv) = receiver {
        if recv == "self" || recv == "cls" {
            if let Some(class_idx) = enclosing_class(extraction, ident_start) {
                let mut visited = HashSet::new();
                if let Some(loc) = find_member_in_doc_class(
                    host,
                    doc_id,
                    extraction,
                    current_path,
                    class_idx,
                    &ident,
                    &mut visited,
                ) {
                    return Some(loc);
                }
            }
        }

        // Module alias `mod.attr`.
        let head_ident = recv.split('.').next().unwrap_or(&recv);
        if let Some(binding) = extraction
            .imports
            .iter()
            .find(|imp| imp.local_name == head_ident)
        {
            let target_module = if binding.is_from {
                binding.imported_name.as_deref().map(|imp_name| {
                    if binding.module_path.is_empty() {
                        imp_name.to_owned()
                    } else {
                        format!("{}.{}", binding.module_path, imp_name)
                    }
                })
            } else {
                Some(binding.module_path.clone())
            };
            if let Some(mut mod_name) = target_module {
                if let Some(rest) = recv
                    .strip_prefix(head_ident)
                    .and_then(|s| s.strip_prefix('.'))
                {
                    mod_name.push('.');
                    mod_name.push_str(rest);
                }
                if let Some(target_path) =
                    host.resolve_module_file_path(current_path, &mod_name, binding.relative_level)
                {
                    if let Some(loc) = host.find_symbol_in_file(&target_path, &ident) {
                        return Some(loc);
                    }
                    return Some(host.location_for_path(target_path, 0, 0));
                }
                if binding.relative_level == 0 {
                    if let Some(target) =
                        host.resolve_cold_symbol(&mod_name, &ident, MAX_REEXPORT_DEPTH)
                    {
                        return Some(cold_target_location(host, target));
                    }
                    if let Some(store) = host.cold_store.as_ref() {
                        if let Some((_, _, target_path)) = store.resolve_module(&mod_name) {
                            return Some(external_location(host, target_path, 0, 0));
                        }
                    }
                }
            }
        }

        // Typed/constructor receiver backed by a Cold World class (e.g. `df = pd.DataFrame(); df.dropna`).
        if let Some((pkg_key, cls_sym)) = host.resolve_cold_class(extraction, &scope_stack, &recv) {
            if let Some(store) = host.cold_store.as_ref() {
                if let Some(member) = store
                    .class_members(&pkg_key, &cls_sym.name)
                    .into_iter()
                    .find(|m| m.name == ident)
                {
                    return Some(external_location(
                        host,
                        member.file_path,
                        member.line,
                        member.col,
                    ));
                }
            }
        }

        // Typed receiver or class name `obj.method` / `MyClass.method`.
        let class_name =
            resolve_receiver_class(extraction, &scope_stack, &recv).or_else(|| Some(recv.clone()));
        if let Some(cls_name) = class_name {
            if let Some(cls_idx) = extraction
                .symbols
                .iter()
                .position(|s| s.kind == SymbolKind::Class && s.name == cls_name)
            {
                let mut visited = HashSet::new();
                if let Some(loc) = find_member_in_doc_class(
                    host,
                    doc_id,
                    extraction,
                    current_path,
                    cls_idx,
                    &ident,
                    &mut visited,
                ) {
                    return Some(loc);
                }
            }
            if let Some((file_path, cls_id)) =
                host.find_class_in_workspace(extraction, current_path, &cls_name)
            {
                if let Some(member) = host
                    .class_members_in_file(&file_path, cls_id)
                    .into_iter()
                    .find(|m| m.name == ident)
                {
                    return Some(host.location_for_path(file_path, member.line, member.col));
                }
            }
        }
    }

    // 3. Enclosing scopes (innermost -> outermost), skipping class bodies unless directly inside class body.
    for (depth, &scope_idx) in scope_stack.iter().enumerate() {
        let scope_kind = extraction.symbols.get(scope_idx).map(|s| s.kind);
        if depth > 0 && scope_kind == Some(SymbolKind::Class) {
            continue;
        }
        if let Some(sym) = extraction
            .symbols
            .iter()
            .find(|s| s.parent_local_idx == Some(scope_idx) && s.name == ident)
        {
            return Some(DefinitionLocation {
                doc_id: Some(doc_id),
                path: doc_state.path.clone(),
                line: sym.line,
                col: sym.col,
                is_external_library: doc_state
                    .path
                    .as_deref()
                    .is_some_and(|p| host.is_external_library_path(p)),
            });
        }
    }

    // 4. Current module top-level definitions (prefer actual definitions over ImportAlias first).
    if let Some(sym) = extraction.symbols.iter().find(|s| {
        s.parent_local_idx.is_none()
            && s.kind != SymbolKind::Module
            && s.kind != SymbolKind::ImportAlias
            && s.name == ident
    }) {
        return Some(DefinitionLocation {
            doc_id: Some(doc_id),
            path: doc_state.path.clone(),
            line: sym.line,
            col: sym.col,
            is_external_library: doc_state
                .path
                .as_deref()
                .is_some_and(|p| host.is_external_library_path(p)),
        });
    }

    // 5. Current module imports -> jump directly into imported module / symbol definition.
    if let Some(binding) = extraction
        .imports
        .iter()
        .find(|imp| imp.local_name == ident)
    {
        if let Some(imported) = &binding.imported_name {
            if let Some(loc) = resolve_import_target(
                host,
                current_path,
                &binding.module_path,
                imported,
                binding.relative_level,
            ) {
                return Some(loc);
            }
        } else if let Some(target_path) = host.resolve_module_file_path(
            current_path,
            &binding.module_path,
            binding.relative_level,
        ) {
            return Some(host.location_for_path(target_path, 0, 0));
        } else if binding.relative_level == 0 {
            if let Some(store) = host.cold_store.as_ref() {
                if let Some((_, _, target_path)) = store.resolve_module(&binding.module_path) {
                    return Some(external_location(host, target_path, 0, 0));
                }
            }
        }

        // Fall back to the import statement itself if target module isn't found anywhere.
        return Some(DefinitionLocation {
            doc_id: Some(doc_id),
            path: doc_state.path.clone(),
            line: binding.line,
            col: binding.col,
            is_external_library: doc_state
                .path
                .as_deref()
                .is_some_and(|p| host.is_external_library_path(p)),
        });
    }

    // 6. Other open docs & saved overrides (fresh edits before shard rebuild).
    if let Some(loc) = host.find_symbol_in_overlays(Some(doc_id), &ident) {
        return Some(loc);
    }

    // 7. Workspace disk-backed index exact lookup.
    if let Some(idx) = &host.index {
        let matches = idx.lookup_exact(&ident);
        if let Some(best) = matches
            .into_iter()
            .find(|s| !matches!(s.kind, SymbolKind::Parameter | SymbolKind::ImportAlias))
        {
            return Some(host.location_for_path(best.file_path, best.line, best.col));
        }
    }

    None
}

fn resolve_import_target(
    host: &AnalysisHost,
    current_path: Option<&Path>,
    module_path: &str,
    imported_name: &str,
    relative_level: usize,
) -> Option<DefinitionLocation> {
    // First try treating `module_path.imported_name` as a submodule (e.g. `from pkg import utils`).
    let sub_mod = if module_path.is_empty() {
        imported_name.to_owned()
    } else {
        format!("{module_path}.{imported_name}")
    };
    if let Some(sub_path) = host.resolve_module_file_path(current_path, &sub_mod, relative_level) {
        return Some(host.location_for_path(sub_path, 0, 0));
    }

    // Otherwise resolve `module_path` and find `imported_name` inside it.
    if let Some(target_path) =
        host.resolve_module_file_path(current_path, module_path, relative_level)
    {
        if let Some(loc) = host.find_symbol_in_file(&target_path, imported_name) {
            return Some(loc);
        }
        return Some(host.location_for_path(target_path, 0, 0));
    }

    // Finally resolve in Cold World (`stdlib` + installed packages), following re-export chains.
    if relative_level == 0 {
        if let Some(target) = host.resolve_cold_symbol(module_path, imported_name, MAX_REEXPORT_DEPTH)
        {
            return Some(cold_target_location(host, target));
        }
        if let Some(store) = host.cold_store.as_ref() {
            if let Some((_, _, target_path)) = store.resolve_module(module_path) {
                return Some(external_location(host, target_path, 0, 0));
            }
        }
    }
    None
}

fn cold_target_location(host: &AnalysisHost, target: ColdTarget) -> DefinitionLocation {
    match target {
        ColdTarget::Module { file_path } => external_location(host, file_path, 0, 0),
        ColdTarget::Symbol { sym, .. } => {
            external_location(host, sym.file_path, sym.line, sym.col)
        }
    }
}

fn external_location(
    host: &AnalysisHost,
    path: std::path::PathBuf,
    line: u32,
    col: u32,
) -> DefinitionLocation {
    let mut loc = host.location_for_path(path, line, col);
    loc.is_external_library = true;
    loc
}

#[allow(clippy::too_many_arguments)]
fn find_member_in_doc_class(
    host: &AnalysisHost,
    doc_id: u64,
    extraction: &FileExtraction,
    current_path: Option<&Path>,
    class_idx: usize,
    member_name: &str,
    visited: &mut HashSet<String>,
) -> Option<DefinitionLocation> {
    let cls_sym = extraction.symbols.get(class_idx)?;
    if !visited.insert(cls_sym.name.clone()) || visited.len() > 6 {
        return None;
    }

    if let Some(sym) = extraction
        .symbols
        .iter()
        .find(|s| s.parent_local_idx == Some(class_idx) && s.name == member_name)
    {
        return Some(DefinitionLocation {
            doc_id: Some(doc_id),
            path: current_path.map(Path::to_path_buf),
            line: sym.line,
            col: sym.col,
            is_external_library: current_path.is_some_and(|p| host.is_external_library_path(p)),
        });
    }

    if let Some(bases) = extraction.class_bases.get(&class_idx) {
        for base in bases {
            if let Some(base_idx) = extraction
                .symbols
                .iter()
                .position(|s| s.kind == SymbolKind::Class && s.name == *base)
            {
                if let Some(loc) = find_member_in_doc_class(
                    host,
                    doc_id,
                    extraction,
                    current_path,
                    base_idx,
                    member_name,
                    visited,
                ) {
                    return Some(loc);
                }
            } else if let Some((file_path, cls_id)) =
                host.find_class_in_workspace(extraction, current_path, base)
            {
                if let Some(member) = host
                    .class_members_in_file(&file_path, cls_id)
                    .into_iter()
                    .find(|m| m.name == member_name)
                {
                    return Some(host.location_for_path(file_path, member.line, member.col));
                }
            }
        }
    }
    None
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

fn ident_at_offset(source: &str, byte_idx: usize) -> Option<(usize, usize, String)> {
    if source.is_empty() {
        return None;
    }
    let mut pos = byte_idx.min(source.len());
    while pos > 0 && !source.is_char_boundary(pos) {
        pos -= 1;
    }

    // Prefer the character under the cursor, otherwise immediately before it.
    let on_ident = source[pos..].chars().next().is_some_and(is_ident_char);
    if !on_ident {
        if let Some((prev_idx, prev_ch)) = source[..pos].char_indices().next_back() {
            if is_ident_char(prev_ch) {
                pos = prev_idx;
            } else {
                return None;
            }
        } else {
            return None;
        }
    }

    let start = source[..pos]
        .char_indices()
        .rev()
        .take_while(|&(_, ch)| is_ident_char(ch))
        .last()
        .map(|(i, _)| i)
        .unwrap_or(pos);
    let end = pos
        + source[pos..]
            .char_indices()
            .take_while(|&(_, ch)| is_ident_char(ch))
            .last()
            .map(|(i, ch)| i + ch.len_utf8())
            .unwrap_or(0);

    if start >= end {
        return None;
    }
    Some((start, end, source[start..end].to_owned()))
}

fn dot_receiver_before(source: &str, ident_start: usize) -> Option<String> {
    let pre = source[..ident_start].strip_suffix('.')?;
    let recv_start = pre
        .char_indices()
        .rev()
        .take_while(|&(_, ch)| is_ident_char(ch) || ch == '.')
        .last()
        .map(|(i, _)| i)
        .unwrap_or(pre.len());
    let recv = pre[recv_start..].trim_matches('.');
    (!recv.is_empty()).then(|| recv.to_owned())
}

fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}
