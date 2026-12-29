mod cold;
mod schema;
mod shard;
mod walk;

pub use cold::{
    discover_installed_packages, load_or_build_package_shard, load_or_build_stdlib_shard,
    ColdIndexStore, ColdSymbolView, InstalledPackageSpec, ModuleExports, PackageKey, ReexportView,
};
pub use schema::{
    ClassBaseRecord, FileEntry, FileId, IndexShard, NameId, RawFileExtraction, RawReexport,
    RawSymbol, ReexportRecord, StringTable, StringTableBuilder, SymbolId, SymbolKind,
    SymbolRecord, SymbolView,
};
pub use shard::{
    default_cache_dir, default_cold_cache_dir, normalize_root_string, workspace_cache_hash,
    MappedShard, ShardError, HEADER_SIZE, SHARD_MAGIC, SHARD_SCHEMA_VERSION,
};
pub use walk::{
    collect_project_files, collect_python_files, is_project_file_path, is_python_path,
    module_name_from_rel_path, read_text_if_non_binary, scan_workspace, should_ignore_dir,
    should_ignore_rel_path, FileFingerprint, WorkspaceScan, IGNORED_DIRS,
};

use rayon::prelude::*;
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Disk-backed workspace symbol index backed by an immutable memory-mapped `rkyv` shard.
pub struct WorkspaceIndex {
    root: PathBuf,
    normalized_root: String,
    cache_dir: PathBuf,
    ws_hash: u64,
    active_shard: Option<MappedShard>,
    project_files: Vec<String>,
    loaded_from_cache: bool,
}

impl WorkspaceIndex {
    pub fn open_or_build<F, P>(root: PathBuf, extract: F, progress: P) -> io::Result<Self>
    where
        F: Fn(&Path, &str, &str) -> Vec<RawSymbol> + Sync,
        P: Fn(usize, usize) + Sync,
    {
        Self::open_or_build_in_dir(root, default_cache_dir(), extract, progress)
    }

    pub fn open_or_build_in_dir<F, P>(
        root: PathBuf,
        cache_dir: PathBuf,
        extract: F,
        progress: P,
    ) -> io::Result<Self>
    where
        F: Fn(&Path, &str, &str) -> Vec<RawSymbol> + Sync,
        P: Fn(usize, usize) + Sync,
    {
        let normalized_root = normalize_root_string(&root);
        let ws_hash = workspace_cache_hash(&normalized_root);
        let scan = scan_workspace(&root);

        let mut this = Self {
            root,
            normalized_root,
            cache_dir,
            ws_hash,
            active_shard: None,
            project_files: scan.project_files,
            loaded_from_cache: false,
        };

        // Try loading the newest valid cached shard whose file fingerprints still match.
        if let Some(cached) = this.try_load_matching_cached(&scan.python_files) {
            let keep = cached.path().to_path_buf();
            this.active_shard = Some(cached);
            this.loaded_from_cache = true;
            shard::cleanup_old_shards(&this.cache_dir, this.ws_hash, Some(&keep));
            let total = scan.python_files.len();
            progress(total, total);
            return Ok(this);
        }

        // Otherwise build a fresh shard in parallel via rayon and swap atomically.
        let shard_data = build_index_shard(
            &this.normalized_root,
            &scan.python_files,
            extract,
            progress,
        );
        this.install_new_shard(&shard_data)?;
        this.loaded_from_cache = false;
        Ok(this)
    }

    /// Rebuilds the shard for the current workspace and swaps it safely (unmap before delete).
    pub fn rebuild<F, P>(&mut self, extract: F, progress: P) -> io::Result<()>
    where
        F: Fn(&Path, &str, &str) -> Vec<RawSymbol> + Sync,
        P: Fn(usize, usize) + Sync,
    {
        let scan = scan_workspace(&self.root);
        self.project_files = scan.project_files;
        let shard_data = build_index_shard(
            &self.normalized_root,
            &scan.python_files,
            extract,
            progress,
        );
        self.install_new_shard(&shard_data)?;
        self.loaded_from_cache = false;
        Ok(())
    }

    fn try_load_matching_cached(&self, current_files: &[FileFingerprint]) -> Option<MappedShard> {
        let candidates = shard::list_workspace_shards(&self.cache_dir, self.ws_hash);
        for candidate in candidates {
            let Ok(mapped) =
                MappedShard::open_and_validate(&candidate, Some(&self.normalized_root))
            else {
                let _ = std::fs::remove_file(&candidate);
                continue;
            };
            if shard_matches_fingerprints(mapped.archived(), current_files) {
                return Some(mapped);
            }
            // Outdated shard; keep looking only if a newer valid candidate exists (we sorted newest-first).
            break;
        }
        None
    }

    fn install_new_shard(&mut self, shard_data: &IndexShard) -> io::Result<()> {
        let new_path = shard::write_shard(&self.cache_dir, self.ws_hash, shard_data)?;
        let new_mapped = MappedShard::open_and_validate(&new_path, Some(&self.normalized_root))
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        let keep = new_mapped.path().to_path_buf();

        // Replace active shard first so Windows unmaps the old file handle before cleanup.
        let old = self.active_shard.replace(new_mapped);
        drop(old);
        shard::cleanup_old_shards(&self.cache_dir, self.ws_hash, Some(&keep));
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn shard_path(&self) -> Option<&Path> {
        self.active_shard.as_ref().map(|s| s.path())
    }

    pub fn loaded_from_cache(&self) -> bool {
        self.loaded_from_cache
    }

    pub fn file_count(&self) -> usize {
        self.active_shard
            .as_ref()
            .map(|s| s.archived().files.len())
            .unwrap_or(0)
    }

    pub fn symbol_count(&self) -> usize {
        self.active_shard
            .as_ref()
            .map(|s| s.archived().symbols.len())
            .unwrap_or(0)
    }

    /// Returns the sorted list of workspace project files (relative forward-slash paths).
    pub fn project_files(&self) -> &[String] {
        &self.project_files
    }

    /// Incrementally registers a newly saved file inside the workspace file catalog.
    pub fn add_project_file(&mut self, path: &Path) {
        if !is_project_file_path(path) {
            return;
        }
        let Some(rel) = normalize_rel_path(&self.root, path) else {
            return;
        };
        if should_ignore_rel_path(&rel) {
            return;
        }
        if let Err(idx) = self.project_files.binary_search(&rel) {
            self.project_files.insert(idx, rel);
        }
    }

    /// Visits searchable symbol entries directly from the mmap shard with zero per-symbol allocation.
    ///
    /// Callback arguments: `(name, kind, file_rel_path, parent_name, sig_preview, line, col)`.
    pub fn visit_symbol_candidates<F>(&self, mut f: F)
    where
        F: FnMut(&str, SymbolKind, &str, Option<&str>, Option<&str>, u32, u32),
    {
        let Some(shard) = self.active_shard.as_ref() else {
            return;
        };
        let archived = shard.archived();
        for sym_id in archived.name_sorted_symbols.iter() {
            let Some(rec) = archived.symbols.get(sym_id.0.to_native() as usize) else {
                continue;
            };
            let kind = SymbolKind::from_archived(&rec.kind);
            if matches!(
                kind,
                SymbolKind::Module | SymbolKind::Parameter | SymbolKind::ImportAlias
            ) {
                continue;
            }
            if kind == SymbolKind::Variable && rec.parent.is_some() {
                continue;
            }
            let file_id = rec.file.0.to_native() as usize;
            let Some(file_entry) = archived.files.get(file_id) else {
                continue;
            };
            let file_rel = archived.strings.get_str(NameId(file_entry.path.0.to_native()));
            let name = archived.strings.get_str(NameId(rec.name.0.to_native()));
            let parent_name = rec.parent.as_ref().and_then(|pid| {
                archived
                    .symbols
                    .get(pid.0.to_native() as usize)
                    .map(|p| archived.strings.get_str(NameId(p.name.0.to_native())))
            });
            let sig_preview = rec
                .sig_preview
                .as_ref()
                .map(|sid| archived.strings.get_str(NameId(sid.0.to_native())));
            f(
                name,
                kind,
                file_rel,
                parent_name,
                sig_preview,
                rec.line.to_native(),
                rec.col.to_native(),
            );
        }
    }

    pub fn file_path(&self, file_id: FileId) -> Option<PathBuf> {
        let archived = self.active_shard.as_ref()?.archived();
        let entry = archived.files.get(file_id.0 as usize)?;
        let rel = archived.strings.get_str(NameId(entry.path.0.to_native()));
        Some(self.root.join(rel))
    }

    pub fn module_name_for_file(&self, file_id: FileId) -> Option<String> {
        let archived = self.active_shard.as_ref()?.archived();
        let entry = archived.files.get(file_id.0 as usize)?;
        Some(
            archived
                .strings
                .get_str(NameId(entry.module_name.0.to_native()))
                .to_owned(),
        )
    }

    pub fn find_file_by_path(&self, path: &Path) -> Option<FileId> {
        let archived = self.active_shard.as_ref()?.archived();
        let target_rel = normalize_rel_path(&self.root, path)?;
        let idx = archived
            .files
            .binary_search_by(|entry| {
                let rel = archived.strings.get_str(NameId(entry.path.0.to_native()));
                rel.cmp(&target_rel)
            })
            .ok()?;
        Some(FileId(idx as u32))
    }

    /// Resolves a dotted module name (e.g. `pkg.utils`) to a workspace `FileId`.
    pub fn resolve_module_file(&self, module_name: &str) -> Option<FileId> {
        let archived = self.active_shard.as_ref()?.archived();
        if module_name.is_empty() {
            return None;
        }
        if let Ok(idx) = archived.module_files.binary_search_by(|entry| {
            let name = archived.strings.get_str(NameId(entry.0 .0.to_native()));
            name.cmp(module_name)
        }) {
            return Some(FileId(archived.module_files[idx].1 .0.to_native()));
        }

        // Fallback: match suffix `.module_name` (helpful for `src/` layouts without `src.` prefix).
        let suffix = format!(".{module_name}");
        for entry in archived.module_files.iter() {
            let name = archived.strings.get_str(NameId(entry.0 .0.to_native()));
            if name.ends_with(&suffix) {
                return Some(FileId(entry.1 .0.to_native()));
            }
        }
        None
    }

    pub fn file_symbols(&self, file_id: FileId) -> Vec<SymbolView> {
        let Some(shard) = self.active_shard.as_ref() else {
            return Vec::new();
        };
        let archived = shard.archived();
        let Some(range) = archived.file_symbol_ranges.get(file_id.0 as usize) else {
            return Vec::new();
        };
        let s = range.0.to_native() as usize;
        let e = range.1.to_native() as usize;
        let Some(slice) = archived.symbols.get(s..e) else {
            return Vec::new();
        };
        slice
            .iter()
            .map(|rec| materialize_symbol(&self.root, archived, rec))
            .collect()
    }

    pub fn symbols_for_path(&self, path: &Path) -> Vec<SymbolView> {
        self.find_file_by_path(path)
            .map(|id| self.file_symbols(id))
            .unwrap_or_default()
    }

    /// Fast case-insensitive prefix lookup using binary search on `name_sorted_symbols`.
    pub fn lookup_prefix(&self, prefix: &str, limit: usize) -> Vec<SymbolView> {
        if limit == 0 {
            return Vec::new();
        }
        let Some(shard) = self.active_shard.as_ref() else {
            return Vec::new();
        };
        let archived = shard.archived();
        let prefix_lower = prefix.to_ascii_lowercase();
        let sorted = &archived.name_sorted_symbols;

        let start = sorted.partition_point(|sym_id| {
            let Some(rec) = archived.symbols.get(sym_id.0.to_native() as usize) else {
                return false;
            };
            let name = archived.strings.get_str(NameId(rec.name.0.to_native()));
            name.to_ascii_lowercase() < prefix_lower
        });

        let mut results = Vec::new();
        let mut seen = HashSet::new();
        for sym_id in &sorted[start..] {
            let Some(rec) = archived.symbols.get(sym_id.0.to_native() as usize) else {
                continue;
            };
            let name = archived.strings.get_str(NameId(rec.name.0.to_native()));
            let lower = name.to_ascii_lowercase();
            if !lower.starts_with(&prefix_lower) {
                break;
            }
            let kind = SymbolKind::from_archived(&rec.kind);
            if matches!(kind, SymbolKind::Parameter) {
                continue;
            }
            // Prefer exact-case duplicates or unique `(name, kind, file)` entries.
            let key = (name.to_owned(), kind, rec.file.0.to_native());
            if !seen.insert(key) {
                continue;
            }
            results.push(materialize_symbol(&self.root, archived, rec));
            if results.len() >= limit {
                break;
            }
        }

        // Rank exact-case prefix matches first, then higher-value symbol kinds.
        results.sort_by(|a, b| {
            let a_exact = a.name.starts_with(prefix);
            let b_exact = b.name.starts_with(prefix);
            b_exact
                .cmp(&a_exact)
                .then_with(|| a.name.len().cmp(&b.name.len()))
                .then_with(|| a.kind.definition_rank().cmp(&b.kind.definition_rank()))
                .then_with(|| a.name.cmp(&b.name))
        });
        results
    }

    /// Case-insensitive substring lookup across all workspace symbols.
    pub fn lookup_substring(&self, query: &str, limit: usize) -> Vec<SymbolView> {
        if limit == 0 || query.is_empty() {
            return Vec::new();
        }
        let Some(shard) = self.active_shard.as_ref() else {
            return Vec::new();
        };
        let archived = shard.archived();
        let q_lower = query.to_ascii_lowercase();
        let mut results = Vec::new();
        let mut seen = HashSet::new();

        for sym_id in archived.name_sorted_symbols.iter() {
            let Some(rec) = archived.symbols.get(sym_id.0.to_native() as usize) else {
                continue;
            };
            let kind = SymbolKind::from_archived(&rec.kind);
            if matches!(kind, SymbolKind::Parameter) {
                continue;
            }
            let name = archived.strings.get_str(NameId(rec.name.0.to_native()));
            let lower = name.to_ascii_lowercase();
            if !lower.contains(&q_lower) {
                continue;
            }
            let key = (name.to_owned(), kind, rec.file.0.to_native());
            if !seen.insert(key) {
                continue;
            }
            results.push(materialize_symbol(&self.root, archived, rec));
            if results.len() >= limit {
                break;
            }
        }
        results
    }

    /// Exact symbol name lookup (case-sensitive) ranked by definition priority.
    pub fn lookup_exact(&self, name: &str) -> Vec<SymbolView> {
        let Some(shard) = self.active_shard.as_ref() else {
            return Vec::new();
        };
        let archived = shard.archived();
        let target_lower = name.to_ascii_lowercase();
        let sorted = &archived.name_sorted_symbols;

        let start = sorted.partition_point(|sym_id| {
            let Some(rec) = archived.symbols.get(sym_id.0.to_native() as usize) else {
                return false;
            };
            let sym_name = archived.strings.get_str(NameId(rec.name.0.to_native()));
            sym_name.to_ascii_lowercase() < target_lower
        });

        let mut results = Vec::new();
        for sym_id in &sorted[start..] {
            let Some(rec) = archived.symbols.get(sym_id.0.to_native() as usize) else {
                continue;
            };
            let sym_name = archived.strings.get_str(NameId(rec.name.0.to_native()));
            if sym_name.to_ascii_lowercase() != target_lower {
                break;
            }
            if sym_name == name {
                results.push(materialize_symbol(&self.root, archived, rec));
            }
        }

        results.sort_by(|a, b| {
            a.kind
                .definition_rank()
                .cmp(&b.kind.definition_rank())
                .then_with(|| a.file_path.cmp(&b.file_path))
                .then_with(|| a.line.cmp(&b.line))
        });
        results
    }
}

/// Builds an `IndexShard` in parallel using `rayon` for one-shot cold indexing.
pub fn build_index_shard<F, P>(
    normalized_root: &str,
    files: &[FileFingerprint],
    extract: F,
    progress: P,
) -> IndexShard
where
    F: Fn(&Path, &str, &str) -> Vec<RawSymbol> + Sync,
    P: Fn(usize, usize) + Sync,
{
    let total = files.len();
    progress(0, total);
    let done_counter = AtomicUsize::new(0);
    let report_step = (total / 12).clamp(1, 32);

    let extracted_per_file: Vec<Vec<RawSymbol>> = files
        .par_iter()
        .map(|fp| {
            let syms = match read_text_if_non_binary(&fp.path) {
                Some(source) => extract(&fp.path, &fp.module_name, &source),
                None => Vec::new(),
            };
            let done = done_counter.fetch_add(1, Ordering::Relaxed) + 1;
            if done == total || done.is_multiple_of(report_step) {
                progress(done, total);
            }
            syms
        })
        .collect();

    let mut strings = StringTableBuilder::default();
    let mut file_entries = Vec::with_capacity(files.len());
    let mut symbols = Vec::new();
    let mut file_symbol_ranges = Vec::with_capacity(files.len());
    let mut module_files = Vec::with_capacity(files.len());

    for (file_idx, (fp, raw_syms)) in files.iter().zip(extracted_per_file.into_iter()).enumerate() {
        let file_id = FileId(file_idx as u32);
        let path_id = strings.intern(&fp.rel_path);
        let mod_id = strings.intern(&fp.module_name);
        file_entries.push(FileEntry {
            path: path_id,
            module_name: mod_id,
            mtime_secs: fp.mtime_secs,
            size: fp.size,
        });
        if !fp.module_name.is_empty() {
            module_files.push((mod_id, file_id));
        }

        let base_sym_idx = symbols.len();
        let range_start = base_sym_idx as u32;
        for (local_idx, raw) in raw_syms.into_iter().enumerate() {
            let sym_id = SymbolId((base_sym_idx + local_idx) as u32);
            let name_id = strings.intern(&raw.name);
            let sig_preview = raw.sig_preview.as_deref().map(|s| strings.intern(s));
            let parent = raw
                .parent_local_idx
                .map(|p| SymbolId((base_sym_idx + p) as u32));
            symbols.push(SymbolRecord {
                id: sym_id,
                name: name_id,
                kind: raw.kind,
                parent,
                file: file_id,
                line: raw.line,
                col: raw.col,
                name_span: raw.name_span,
                sig_preview,
                doc_span: raw.doc_span,
            });
        }
        let range_end = symbols.len() as u32;
        file_symbol_ranges.push((range_start, range_end));
    }

    let table = strings.finish();

    // Helper closure for reading interned strings while sorting.
    let get_str = |id: NameId| -> &str {
        let idx = id.0 as usize;
        let s = table.offsets[idx] as usize;
        let e = table.offsets[idx + 1] as usize;
        std::str::from_utf8(&table.bytes[s..e]).unwrap_or("")
    };

    let mut name_sorted_symbols: Vec<SymbolId> = symbols.iter().map(|s| s.id).collect();
    name_sorted_symbols.sort_by(|a, b| {
        let sa = &symbols[a.0 as usize];
        let sb = &symbols[b.0 as usize];
        let na = get_str(sa.name);
        let nb = get_str(sb.name);
        na.to_ascii_lowercase()
            .cmp(&nb.to_ascii_lowercase())
            .then_with(|| na.cmp(nb))
            .then_with(|| sa.kind.definition_rank().cmp(&sb.kind.definition_rank()))
            .then_with(|| sa.file.cmp(&sb.file))
            .then_with(|| sa.line.cmp(&sb.line))
    });

    module_files
        .sort_by(|(na, fa), (nb, fb)| get_str(*na).cmp(get_str(*nb)).then_with(|| fa.cmp(fb)));

    let file_reexport_ranges = vec![(0u32, 0u32); file_entries.len()];
    let file_all_ranges = vec![(0u32, 0u32); file_entries.len()];

    IndexShard {
        root_path: normalized_root.to_owned(),
        strings: table,
        files: file_entries,
        symbols,
        file_symbol_ranges,
        name_sorted_symbols,
        module_files,
        reexports: Vec::new(),
        file_reexport_ranges,
        class_bases: Vec::new(),
        all_exports: Vec::new(),
        file_all_ranges,
    }
}

fn shard_matches_fingerprints(
    archived: &schema::ArchivedIndexShard,
    files: &[FileFingerprint],
) -> bool {
    if archived.files.len() != files.len() {
        return false;
    }
    archived.files.iter().zip(files.iter()).all(|(entry, fp)| {
        let rel = archived.strings.get_str(NameId(entry.path.0.to_native()));
        rel == fp.rel_path
            && entry.mtime_secs.to_native() == fp.mtime_secs
            && entry.size.to_native() == fp.size
    })
}

fn materialize_symbol(
    root: &Path,
    archived: &schema::ArchivedIndexShard,
    rec: &schema::ArchivedSymbolRecord,
) -> SymbolView {
    let file_id = FileId(rec.file.0.to_native());
    let file_rel = archived
        .files
        .get(file_id.0 as usize)
        .map(|f| archived.strings.get_str(NameId(f.path.0.to_native())))
        .unwrap_or("");
    let parent_id = rec.parent.as_ref().map(|p| SymbolId(p.0.to_native()));
    let parent_name = parent_id.and_then(|pid| {
        archived.symbols.get(pid.0 as usize).map(|p| {
            archived
                .strings
                .get_str(NameId(p.name.0.to_native()))
                .to_owned()
        })
    });
    let sig_preview = rec.sig_preview.as_ref().map(|sid| {
        archived
            .strings
            .get_str(NameId(sid.0.to_native()))
            .to_owned()
    });

    SymbolView {
        id: SymbolId(rec.id.0.to_native()),
        name: archived
            .strings
            .get_str(NameId(rec.name.0.to_native()))
            .to_owned(),
        kind: SymbolKind::from_archived(&rec.kind),
        parent: parent_id,
        parent_name,
        file: file_id,
        file_path: root.join(file_rel),
        line: rec.line.to_native(),
        col: rec.col.to_native(),
        name_span: (rec.name_span.0.to_native(), rec.name_span.1.to_native()),
        sig_preview,
        doc_span: rec
            .doc_span
            .as_ref()
            .map(|span| (span.0.to_native(), span.1.to_native())),
    }
}

fn normalize_rel_path(root: &Path, path: &Path) -> Option<String> {
    if let Ok(rel) = path.strip_prefix(root) {
        return Some(rel.to_string_lossy().replace('\\', "/"));
    }
    let canon_root = std::fs::canonicalize(root).ok()?;
    let canon_path = std::fs::canonicalize(path).ok()?;
    let rel = canon_path.strip_prefix(canon_root).ok()?;
    Some(rel.to_string_lossy().replace('\\', "/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("pyrust_ide_index_test_{label}_{nanos}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn dummy_extractor(_path: &Path, module_name: &str, source: &str) -> Vec<RawSymbol> {
        let mut out = vec![RawSymbol {
            name: module_name.to_owned(),
            kind: SymbolKind::Module,
            parent_local_idx: None,
            line: 0,
            col: 0,
            name_span: (0, 0),
            sig_preview: None,
            doc_span: None,
        }];
        for (line_idx, line) in source.lines().enumerate() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("def ") {
                if let Some(name) = rest.split('(').next() {
                    out.push(RawSymbol {
                        name: name.trim().to_owned(),
                        kind: SymbolKind::Function,
                        parent_local_idx: None,
                        line: line_idx as u32,
                        col: 4,
                        name_span: (0, name.len() as u32),
                        sig_preview: Some("()".to_owned()),
                        doc_span: Some((10, 30)),
                    });
                }
            } else if let Some(rest) = trimmed.strip_prefix("class ") {
                if let Some(name) = rest.split(&[':', '('][..]).next() {
                    out.push(RawSymbol {
                        name: name.trim().to_owned(),
                        kind: SymbolKind::Class,
                        parent_local_idx: None,
                        line: line_idx as u32,
                        col: 6,
                        name_span: (0, name.len() as u32),
                        sig_preview: None,
                        doc_span: None,
                    });
                }
            }
        }
        out
    }

    #[test]
    fn workspace_walk_ignores_excluded_dirs() {
        let root = make_temp_dir("walk");
        fs::create_dir_all(root.join("pkg")).unwrap();
        fs::write(root.join("pkg/mod_a.py"), "def alpha(): pass\n").unwrap();
        fs::write(root.join("pkg/__init__.py"), "").unwrap();

        for ignored in &[
            ".venv",
            "venv",
            "__pycache__",
            ".git",
            "target",
            ".idea",
            "node_modules",
        ] {
            let dir = root.join(ignored);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("ignored.py"), "def should_skip(): pass\n").unwrap();
        }

        let files = collect_python_files(&root);
        let rels: Vec<&str> = files.iter().map(|f| f.rel_path.as_str()).collect();
        assert_eq!(rels, vec!["pkg/__init__.py", "pkg/mod_a.py"]);
        assert_eq!(files[0].module_name, "pkg");
        assert_eq!(files[1].module_name, "pkg.mod_a");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn workspace_file_catalog_includes_project_files_and_filters_ignored() {
        let root = make_temp_dir("catalog");
        fs::create_dir_all(root.join("pkg")).unwrap();
        fs::write(root.join("pkg/app.py"), "def run(): pass\n").unwrap();
        fs::write(root.join("pkg/types.pyi"), "x: int\n").unwrap();
        fs::write(root.join("demo.ipynb"), "{}").unwrap();
        fs::write(root.join("pyproject.toml"), "[project]\nname='x'\n").unwrap();
        fs::write(root.join("config.json"), "{}").unwrap();
        fs::write(root.join("README.md"), "# hi\n").unwrap();
        fs::write(root.join("notes.txt"), "hi\n").unwrap();
        fs::write(root.join("model.pt"), b"\0\0\0").unwrap();
        fs::write(root.join("archive.zip"), b"PK\0\0").unwrap();
        fs::write(root.join("doc.pdf"), b"%PDF\0").unwrap();
        fs::write(root.join("lib.dll"), b"MZ\0\0").unwrap();
        fs::write(root.join("compiled.pyc"), b"\0\0").unwrap();
        fs::write(root.join("compiled.pyo"), b"\0\0").unwrap();

        for ignored in &[".venv", "venv", "env", "__pycache__", ".git", "target", ".idea", ".vscode", "node_modules"] {
            let dir = root.join(ignored);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("skip.py"), "pass\n").unwrap();
        }

        let catalog = collect_project_files(&root);
        assert_eq!(
            catalog,
            vec![
                "README.md",
                "config.json",
                "demo.ipynb",
                "notes.txt",
                "pkg/app.py",
                "pkg/types.pyi",
                "pyproject.toml",
            ]
        );

        let cache = make_temp_dir("catalog_cache");
        let mut idx =
            WorkspaceIndex::open_or_build_in_dir(root.clone(), cache.clone(), dummy_extractor, |_, _| {})
                .unwrap();
        let added = root.join("settings.yaml");
        fs::write(&added, "debug: true\n").unwrap();
        idx.add_project_file(&added);
        assert!(idx.project_files().iter().any(|p| p == "settings.yaml"));
        // Ignored extensions must not sneak in via incremental registration.
        idx.add_project_file(&root.join("weights.onnx"));
        assert!(!idx.project_files().iter().any(|p| p == "weights.onnx"));

        drop(idx);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn shard_write_mmap_read_and_lookup() {
        let root = make_temp_dir("roundtrip_ws");
        let cache = make_temp_dir("roundtrip_cache");
        fs::write(
            root.join("helpers.py"),
            "class DataLoader:\n    pass\n\ndef load_data():\n    pass\n",
        )
        .unwrap();

        let index = WorkspaceIndex::open_or_build_in_dir(
            root.clone(),
            cache.clone(),
            dummy_extractor,
            |_, _| {},
        )
        .unwrap();
        assert!(!index.loaded_from_cache());
        assert_eq!(index.file_count(), 1);
        assert!(index.symbol_count() >= 3);

        let prefix = index.lookup_prefix("load", 10);
        assert_eq!(prefix.len(), 1);
        assert_eq!(prefix[0].name, "load_data");
        assert_eq!(prefix[0].kind, SymbolKind::Function);
        assert_eq!(prefix[0].doc_span, Some((10, 30)));

        let sub = index.lookup_substring("loader", 10);
        assert_eq!(sub.len(), 1);
        assert_eq!(sub[0].name, "DataLoader");
        assert_eq!(sub[0].kind, SymbolKind::Class);

        let exact = index.lookup_exact("load_data");
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].line, 3);

        assert_eq!(index.resolve_module_file("helpers").map(|f| f.0), Some(0));

        // Reopen should hit the cached mmap shard without reparsing.
        drop(index);
        let index2 = WorkspaceIndex::open_or_build_in_dir(
            root.clone(),
            cache.clone(),
            |_, _, _| panic!("should have reused cached shard"),
            |_, _| {},
        )
        .unwrap();
        assert!(index2.loaded_from_cache());
        assert_eq!(index2.lookup_exact("DataLoader").len(), 1);

        drop(index2);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn corrupt_and_outdated_shards_recover_gracefully() {
        let root = make_temp_dir("corrupt_ws");
        let cache = make_temp_dir("corrupt_cache");
        fs::write(root.join("app.py"), "def greet():\n    pass\n").unwrap();

        let index = WorkspaceIndex::open_or_build_in_dir(
            root.clone(),
            cache.clone(),
            dummy_extractor,
            |_, _| {},
        )
        .unwrap();
        let shard_file = index.shard_path().unwrap().to_path_buf();
        drop(index);

        // 1. Corrupt payload byte -> CRC32 failure triggers clean rebuild.
        let mut bytes = fs::read(&shard_file).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xFF;
        fs::write(&shard_file, &bytes).unwrap();
        assert!(matches!(
            MappedShard::open_and_validate(&shard_file, None),
            Err(ShardError::ChecksumMismatch { .. })
        ));

        let rebuilt = WorkspaceIndex::open_or_build_in_dir(
            root.clone(),
            cache.clone(),
            dummy_extractor,
            |_, _| {},
        )
        .unwrap();
        assert!(!rebuilt.loaded_from_cache());
        assert_eq!(rebuilt.lookup_exact("greet").len(), 1);
        let shard_file_2 = rebuilt.shard_path().unwrap().to_path_buf();
        assert_ne!(shard_file, shard_file_2);
        drop(rebuilt);

        // 2. Bump schema version in header -> clean rebuild.
        let mut bytes = fs::read(&shard_file_2).unwrap();
        bytes[8..12].copy_from_slice(&999u32.to_le_bytes());
        fs::write(&shard_file_2, &bytes).unwrap();
        assert!(matches!(
            MappedShard::open_and_validate(&shard_file_2, None),
            Err(ShardError::BadVersion { found: 999, .. })
        ));

        let rebuilt2 = WorkspaceIndex::open_or_build_in_dir(
            root.clone(),
            cache.clone(),
            dummy_extractor,
            |_, _| {},
        )
        .unwrap();
        assert!(!rebuilt2.loaded_from_cache());
        assert_eq!(rebuilt2.lookup_exact("greet").len(), 1);
        let shard_file_3 = rebuilt2.shard_path().unwrap().to_path_buf();

        // 3. Test live Windows-safe rebuild while previous shard is still mapped.
        let mut rebuilt3 = rebuilt2;
        rebuilt3.rebuild(dummy_extractor, |_, _| {}).unwrap();
        let shard_file_4 = rebuilt3.shard_path().unwrap().to_path_buf();
        assert_ne!(shard_file_3, shard_file_4);
        assert!(!shard_file_3.exists());
        assert!(shard_file_4.exists());

        drop(rebuilt3);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn cold_store_prefers_pyi_skips_noise_reuses_cache_and_recovers_corruption() {
        let site_pkgs = make_temp_dir("cold_site");
        let cache = make_temp_dir("cold_cache");
        let pkg = site_pkgs.join("mypkg");
        fs::create_dir_all(pkg.join("tests")).unwrap();
        fs::create_dir_all(pkg.join("__pycache__")).unwrap();
        fs::create_dir_all(site_pkgs.join("mypkg-1.0.dist-info")).unwrap();
        fs::write(
            site_pkgs.join("mypkg-1.0.dist-info/METADATA"),
            "Name: mypkg\nVersion: 1.0\n",
        )
        .unwrap();

        // Both `.py` and `.pyi` exist -> only `.pyi` should be indexed!
        fs::write(pkg.join("__init__.py"), "def wrong_py(): pass\n").unwrap();
        fs::write(
            pkg.join("__init__.pyi"),
            "from .core import Widget\n",
        )
        .unwrap();
        fs::write(pkg.join("core.py"), "class Widget:\n    pass\n").unwrap();
        fs::write(pkg.join("tests/test_core.py"), "def test_skip(): pass\n").unwrap();
        fs::write(pkg.join("__pycache__/core.py"), "def cache_skip(): pass\n").unwrap();

        // PEP 561 `-stubs` package for another package.
        let stub_pkg = site_pkgs.join("demo-stubs");
        fs::create_dir_all(&stub_pkg).unwrap();
        fs::write(stub_pkg.join("__init__.pyi"), "class StubThing:\n    pass\n").unwrap();

        let cold_extractor = |path: &Path, mod_name: &str, source: &str| {
            let mut ext = RawFileExtraction::default();
            ext.symbols.push(RawSymbol {
                name: mod_name.to_owned(),
                kind: SymbolKind::Module,
                parent_local_idx: None,
                line: 0,
                col: 0,
                name_span: (0, 0),
                sig_preview: None,
                doc_span: None,
            });
            for (line_idx, line) in source.lines().enumerate() {
                let t = line.trim();
                if let Some(rest) = t.strip_prefix("from .core import ") {
                    ext.reexports.push(RawReexport {
                        exported_name: rest.trim().to_owned(),
                        target_module: "mypkg.core".to_owned(),
                        target_name: Some(rest.trim().to_owned()),
                        is_from: true,
                    });
                } else if let Some(rest) = t.strip_prefix("class ") {
                    if let Some(name) = rest.split(&[':', '('][..]).next() {
                        ext.symbols.push(RawSymbol {
                            name: name.trim().to_owned(),
                            kind: SymbolKind::Class,
                            parent_local_idx: None,
                            line: line_idx as u32,
                            col: 6,
                            name_span: (0, name.len() as u32),
                            sig_preview: None,
                            doc_span: None,
                        });
                    }
                } else if let Some(rest) = t.strip_prefix("def ") {
                    if let Some(name) = rest.split('(').next() {
                        ext.symbols.push(RawSymbol {
                            name: name.trim().to_owned(),
                            kind: SymbolKind::Function,
                            parent_local_idx: None,
                            line: line_idx as u32,
                            col: 4,
                            name_span: (0, name.len() as u32),
                            sig_preview: None,
                            doc_span: None,
                        });
                    }
                }
            }
            let _ = path;
            ext
        };

        let mut store = ColdIndexStore::new(
            cache.clone(),
            "3.12".to_owned(),
            None,
            vec![site_pkgs.clone()],
        );
        assert!(store.has_installed_package("mypkg"));
        assert!(store.has_installed_package("demo"));
        assert!(store.ensure_package_indexed("mypkg", cold_extractor).unwrap());
        assert!(store.ensure_package_indexed("demo", cold_extractor).unwrap());

        let exports = store.module_exports("mypkg").unwrap();
        assert!(exports.file_path.ends_with("__init__.pyi"));
        assert!(exports.reexports.iter().any(|r| r.exported_name == "Widget"));
        assert!(store.lookup_symbol_prefix("wrong_py", 10).is_empty());
        assert!(store.lookup_symbol_prefix("test_skip", 10).is_empty());
        assert!(store.lookup_symbol_prefix("cache_skip", 10).is_empty());
        assert!(store.resolve_module("demo").is_some());
        assert!(!store
            .lookup_symbol_prefix("StubThing", 10)
            .is_empty());

        // Reopen hits cached shard without invoking extractor.
        drop(store);
        let mut store2 = ColdIndexStore::new(
            cache.clone(),
            "3.12".to_owned(),
            None,
            vec![site_pkgs.clone()],
        );
        assert!(store2
            .ensure_package_indexed("mypkg", |_, _, _| panic!("should hit cold cache"))
            .unwrap());

        // Corrupt the shard -> clean recovery on reopen.
        let pkgs_dir = cache.join("pkgs");
        let mypkg_shard = shard::list_named_shards(&pkgs_dir, "mypkg-")[0].clone();
        drop(store2);
        let mut bytes = fs::read(&mypkg_shard).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xAA;
        fs::write(&mypkg_shard, &bytes).unwrap();

        let mut store3 = ColdIndexStore::new(
            cache.clone(),
            "3.12".to_owned(),
            None,
            vec![site_pkgs.clone()],
        );
        assert!(store3.ensure_package_indexed("mypkg", cold_extractor).unwrap());
        assert!(store3.module_exports("mypkg").is_some());

        drop(store3);
        let _ = fs::remove_dir_all(&site_pkgs);
        let _ = fs::remove_dir_all(&cache);
    }
}
