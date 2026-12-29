use crate::{normalize_path, AnalysisHost};
use ide_core::{fuzzy_match, QuickOpenItem, QuickOpenKind};
use ide_index::{RawSymbol, SymbolKind};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub(crate) const MAX_QUICK_OPEN_RESULTS: usize = 50;

pub(crate) fn search_files(
    host: &AnalysisHost,
    query: &str,
    recent_paths: &[PathBuf],
) -> Vec<QuickOpenItem> {
    let query = query.trim();
    let mut recent_rank: HashMap<PathBuf, usize> = HashMap::new();
    for (idx, path) in recent_paths.iter().enumerate() {
        let norm = normalize_path(path);
        recent_rank.entry(norm).or_insert(idx);
    }

    let mut seen: HashSet<PathBuf> = HashSet::new();
    // `(abs_path, rel_display, doc_id, is_open, recent_idx)`
    let mut candidates: Vec<(PathBuf, String, Option<u64>, bool, Option<usize>)> = Vec::new();

    if let Some(idx) = &host.index {
        let root = idx.root();
        for rel in idx.project_files() {
            let abs = normalize_path(&root.join(rel));
            if seen.insert(abs.clone()) {
                let doc_id = host.path_to_open_doc.get(&abs).copied();
                let recent_idx = recent_rank.get(&abs).copied();
                candidates.push((abs, rel.clone(), doc_id, doc_id.is_some(), recent_idx));
            }
        }
    }

    // Include open documents even if saved outside the workspace root or not yet indexed.
    for (&doc_id, state) in &host.open_docs {
        let Some(ref path) = state.path else {
            continue;
        };
        let norm = normalize_path(path);
        if seen.insert(norm.clone()) {
            let rel = display_rel_path(host.workspace_root.as_deref(), &norm);
            let recent_idx = recent_rank.get(&norm).copied();
            candidates.push((norm, rel, Some(doc_id), true, recent_idx));
        }
    }

    if query.is_empty() {
        candidates.sort_by(|a, b| {
            let a_group = match (a.4, a.3) {
                (Some(_), _) => 0u8,
                (None, true) => 1u8,
                (None, false) => 2u8,
            };
            let b_group = match (b.4, b.3) {
                (Some(_), _) => 0u8,
                (None, true) => 1u8,
                (None, false) => 2u8,
            };
            a_group
                .cmp(&b_group)
                .then_with(|| a.4.cmp(&b.4))
                .then_with(|| a.1.cmp(&b.1))
        });
        return candidates
            .into_iter()
            .take(MAX_QUICK_OPEN_RESULTS)
            .map(|(abs, rel, doc_id, _, _)| {
                let (title, subtitle) = split_filename_and_dir(&rel);
                QuickOpenItem {
                    title,
                    subtitle,
                    kind: QuickOpenKind::File,
                    path: Some(abs),
                    doc_id,
                    line: None,
                    col: None,
                    match_indices: Vec::new(),
                }
            })
            .collect();
    }

    let mut scored: Vec<(i32, usize, String, QuickOpenItem)> = Vec::new();
    for (abs, rel, doc_id, is_open, recent_idx) in candidates {
        let Some(m) = fuzzy_match(query, &rel) else {
            continue;
        };
        let filename_start = rel
            .char_indices()
            .rfind(|&(_, ch)| ch == '/' || ch == '\\')
            .map_or(0, |(byte_idx, _)| rel[..byte_idx].chars().count() + 1);
        let title_indices: Vec<usize> = m
            .match_indices
            .into_iter()
            .filter_map(|idx| idx.checked_sub(filename_start))
            .collect();
        let (title, subtitle) = split_filename_and_dir(&rel);
        let title_len = title.len();
        let recency_bonus = recent_idx
            .map(|r| 24i32.saturating_sub((r as i32) * 2))
            .unwrap_or(0);
        let open_bonus = if is_open { 4 } else { 0 };
        let total_score = m.score + recency_bonus + open_bonus;

        scored.push((
            total_score,
            title_len,
            rel,
            QuickOpenItem {
                title,
                subtitle,
                kind: QuickOpenKind::File,
                path: Some(abs),
                doc_id,
                line: None,
                col: None,
                match_indices: title_indices,
            },
        ));
    }

    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    scored
        .into_iter()
        .take(MAX_QUICK_OPEN_RESULTS)
        .map(|(_, _, _, item)| item)
        .collect()
}

pub(crate) fn search_workspace_symbols(host: &AnalysisHost, query: &str) -> Vec<QuickOpenItem> {
    let query = query.trim();
    let mut overlay_rel_keys: HashSet<String> = HashSet::new();
    let mut scored: Vec<(i32, usize, String, QuickOpenItem)> = Vec::new();

    // 1. Open documents (including unsaved scratch buffers).
    for (&doc_id, state) in &host.open_docs {
        let display_path = match state.path.as_deref() {
            Some(path) => {
                let rel = display_rel_path(host.workspace_root.as_deref(), path);
                overlay_rel_keys.insert(rel_key(&rel));
                rel
            }
            None => "unsaved".to_owned(),
        };
        for sym in &state.extraction.symbols {
            if !is_workspace_searchable_symbol(sym) {
                continue;
            }
            let parent_name = sym
                .parent_local_idx
                .and_then(|p| state.extraction.symbols.get(p))
                .map(|p| p.name.as_str());
            if let Some(entry) = score_symbol_entry(
                query,
                &sym.name,
                sym.kind,
                parent_name,
                sym.sig_preview.as_deref(),
                &display_path,
                state.path.clone(),
                Some(doc_id),
                sym.line,
                sym.col,
                4,
            ) {
                scored.push(entry);
            }
        }
    }

    // 2. Saved file overlays not currently open.
    for (path, ext) in &host.saved_overrides {
        if host.path_to_open_doc.contains_key(path) {
            continue;
        }
        let rel = display_rel_path(host.workspace_root.as_deref(), path);
        overlay_rel_keys.insert(rel_key(&rel));
        for sym in &ext.symbols {
            if !is_workspace_searchable_symbol(sym) {
                continue;
            }
            let parent_name = sym
                .parent_local_idx
                .and_then(|p| ext.symbols.get(p))
                .map(|p| p.name.as_str());
            if let Some(entry) = score_symbol_entry(
                query,
                &sym.name,
                sym.kind,
                parent_name,
                sym.sig_preview.as_deref(),
                &rel,
                Some(path.clone()),
                None,
                sym.line,
                sym.col,
                0,
            ) {
                scored.push(entry);
            }
        }
    }

    // 3. Disk-backed shard symbols visited zero-copy straight from the mmap.
    if let Some(idx) = &host.index {
        let root = idx.root();
        idx.visit_symbol_candidates(|name, kind, file_rel, parent_name, sig_preview, line, col| {
            if overlay_rel_keys.contains(&rel_key(file_rel)) {
                return;
            }
            let (score, match_indices) = if query.is_empty() {
                (kind_priority_bonus(kind), Vec::new())
            } else {
                let Some(m) = fuzzy_match(query, name) else {
                    return;
                };
                (m.score + kind_priority_bonus(kind), m.match_indices)
            };
            let subtitle = format_workspace_symbol_subtitle(parent_name, sig_preview, file_rel, line);
            let title = name.to_owned();
            let title_len = title.len();
            let sort_sub = subtitle.clone();
            scored.push((
                score,
                title_len,
                sort_sub,
                QuickOpenItem {
                    title,
                    subtitle,
                    kind: map_symbol_kind(kind),
                    path: Some(root.join(file_rel)),
                    doc_id: None,
                    line: Some(line as usize),
                    col: Some(col as usize),
                    match_indices,
                },
            ));
        });
    }

    // 4. Only spill into Cold World external symbols when query is specific and workspace hits are sparse.
    if query.len() >= 3 && scored.len() < 20 {
        if let Some(store) = &host.cold_store {
            store.visit_symbol_candidates(|pkg_key, name, kind, file_path, parent_name, sig_preview, line, col| {
                let Some(m) = fuzzy_match(query, name) else {
                    return;
                };
                let label = pkg_key.display_name();
                let subtitle = format_workspace_symbol_subtitle(parent_name, sig_preview, label, line);
                let title = name.to_owned();
                let title_len = title.len();
                let sort_sub = subtitle.clone();
                // Keep external symbols strictly ranked below workspace matches.
                let score = m.score + kind_priority_bonus(kind) - 120;
                scored.push((
                    score,
                    title_len,
                    sort_sub,
                    QuickOpenItem {
                        title,
                        subtitle,
                        kind: map_symbol_kind(kind),
                        path: Some(file_path.to_path_buf()),
                        doc_id: None,
                        line: Some(line as usize),
                        col: Some(col as usize),
                        match_indices: m.match_indices,
                    },
                ));
            });
        }
    }

    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    scored
        .into_iter()
        .take(MAX_QUICK_OPEN_RESULTS)
        .map(|(_, _, _, item)| item)
        .collect()
}

pub(crate) fn document_symbols(
    host: &AnalysisHost,
    doc_id: u64,
    query: &str,
) -> Vec<QuickOpenItem> {
    let Some(state) = host.open_docs.get(&doc_id) else {
        return Vec::new();
    };
    let query = query.trim();

    let mut entries: Vec<(i32, usize, usize, QuickOpenItem)> = Vec::new();
    for sym in &state.extraction.symbols {
        if !matches!(
            sym.kind,
            SymbolKind::Class | SymbolKind::Method | SymbolKind::Function
        ) {
            continue;
        }
        let parent_name = sym
            .parent_local_idx
            .and_then(|p| state.extraction.symbols.get(p))
            .map(|p| p.name.as_str());
        let (score, match_indices) = if query.is_empty() {
            (0, Vec::new())
        } else {
            let Some(m) = fuzzy_match(query, &sym.name) else {
                continue;
            };
            (m.score, m.match_indices)
        };
        let subtitle = format_doc_symbol_subtitle(parent_name, sym.sig_preview.as_deref(), sym.line);
        entries.push((
            score,
            sym.line as usize,
            sym.col as usize,
            QuickOpenItem {
                title: sym.name.clone(),
                subtitle,
                kind: map_symbol_kind(sym.kind),
                path: state.path.clone(),
                doc_id: Some(doc_id),
                line: Some(sym.line as usize),
                col: Some(sym.col as usize),
                match_indices,
            },
        ));
    }

    if query.is_empty() {
        entries.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.2.cmp(&b.2)));
    } else {
        entries.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        });
    }

    entries
        .into_iter()
        .take(MAX_QUICK_OPEN_RESULTS)
        .map(|(_, _, _, item)| item)
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn score_symbol_entry(
    query: &str,
    name: &str,
    kind: SymbolKind,
    parent_name: Option<&str>,
    sig_preview: Option<&str>,
    display_path: &str,
    path: Option<PathBuf>,
    doc_id: Option<u64>,
    line: u32,
    col: u32,
    open_bonus: i32,
) -> Option<(i32, usize, String, QuickOpenItem)> {
    let (score, match_indices) = if query.is_empty() {
        (kind_priority_bonus(kind) + open_bonus, Vec::new())
    } else {
        let m = fuzzy_match(query, name)?;
        (m.score + kind_priority_bonus(kind) + open_bonus, m.match_indices)
    };
    let subtitle = format_workspace_symbol_subtitle(parent_name, sig_preview, display_path, line);
    let title = name.to_owned();
    let title_len = title.len();
    let sort_sub = subtitle.clone();
    Some((
        score,
        title_len,
        sort_sub,
        QuickOpenItem {
            title,
            subtitle,
            kind: map_symbol_kind(kind),
            path,
            doc_id,
            line: Some(line as usize),
            col: Some(col as usize),
            match_indices,
        },
    ))
}

fn is_workspace_searchable_symbol(sym: &RawSymbol) -> bool {
    match sym.kind {
        SymbolKind::Class | SymbolKind::Function | SymbolKind::Method => true,
        SymbolKind::Variable => sym.parent_local_idx.is_none(),
        SymbolKind::Module | SymbolKind::Parameter | SymbolKind::ImportAlias => false,
    }
}

fn kind_priority_bonus(kind: SymbolKind) -> i32 {
    match kind {
        SymbolKind::Class => 8,
        SymbolKind::Function => 6,
        SymbolKind::Method => 4,
        SymbolKind::Variable => 0,
        SymbolKind::Module | SymbolKind::Parameter | SymbolKind::ImportAlias => -4,
    }
}

fn map_symbol_kind(kind: SymbolKind) -> QuickOpenKind {
    match kind {
        SymbolKind::Module => QuickOpenKind::Module,
        SymbolKind::Class => QuickOpenKind::Class,
        SymbolKind::Function => QuickOpenKind::Function,
        SymbolKind::Method => QuickOpenKind::Method,
        SymbolKind::Variable => QuickOpenKind::Variable,
        SymbolKind::Parameter => QuickOpenKind::Parameter,
        SymbolKind::ImportAlias => QuickOpenKind::ImportAlias,
    }
}

fn format_workspace_symbol_subtitle(
    parent_name: Option<&str>,
    sig_preview: Option<&str>,
    display_path: &str,
    line: u32,
) -> String {
    let loc = format!("{display_path}:{}", line + 1);
    if let Some(parent) = parent_name {
        format!("{parent} · {loc}")
    } else if let Some(sig) = sig_preview.filter(|s| !s.is_empty()) {
        format!("{} · {loc}", truncate_chars(sig, 26))
    } else {
        loc
    }
}

fn format_doc_symbol_subtitle(
    parent_name: Option<&str>,
    sig_preview: Option<&str>,
    line: u32,
) -> String {
    let loc = format!("Ln {}", line + 1);
    match (parent_name, sig_preview.filter(|s| !s.is_empty())) {
        (Some(parent), Some(sig)) => format!("{parent}{} · {loc}", truncate_chars(sig, 26)),
        (Some(parent), None) => format!("{parent} · {loc}"),
        (None, Some(sig)) => format!("{} · {loc}", truncate_chars(sig, 30)),
        (None, None) => loc,
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        text.to_owned()
    } else {
        let mut out: String = text.chars().take(max_chars).collect();
        out.push_str("...");
        out
    }
}

fn split_filename_and_dir(rel: &str) -> (String, String) {
    match rel.rfind(&['/', '\\'][..]) {
        Some(pos) => (rel[pos + 1..].to_owned(), rel[..pos].to_owned()),
        None => (rel.to_owned(), String::new()),
    }
}

fn display_rel_path(workspace_root: Option<&Path>, path: &Path) -> String {
    let norm = normalize_path(path);
    if let Some(root) = workspace_root {
        let norm_root = normalize_path(root);
        if let Ok(rel) = norm.strip_prefix(&norm_root) {
            return rel.to_string_lossy().replace('\\', "/");
        }
    }
    norm.to_string_lossy().replace('\\', "/")
}

fn rel_key(rel: &str) -> String {
    #[cfg(windows)]
    {
        rel.replace('\\', "/").to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        rel.to_owned()
    }
}
