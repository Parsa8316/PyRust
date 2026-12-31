mod completions;
mod diagnostics;
mod extract;
mod goto_definition;
mod parser;
mod pyrefly_lsp;
mod quick_open;

pub use pyrefly_lsp::{
    byte_offset_to_lsp_position, discover_pyrefly, discover_pyrefly_executable,
    encode_lsp_message, file_uri_to_path, filter_and_rank_completions, is_python_lsp_path,
    lsp_position_to_char_and_byte, normalize_pyrefly_user_path, parse_completion_response,
    parse_definition_response, parse_hover_response, parse_publish_diagnostics, path_to_file_uri,
    LspMessageDecoder, PyreflyClient, PyreflyDiscovery, PyreflyEvent,
};

use extract::{extract_cold_file, extract_file, FileExtraction};
use ide_core::{CompletionList, DefinitionLocation, Diagnostic, InterpreterEnv, QuickOpenItem};
use ide_index::{
    default_cold_cache_dir, module_name_from_rel_path, ColdIndexStore, ColdSymbolView,
    MappedShard, PackageKey, RawFileExtraction, RawSymbol, SymbolId, SymbolKind, WorkspaceIndex,
};
use parser::{parse_ephemeral, ParsedDocument};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) const MAX_REEXPORT_DEPTH: usize = 4;

/// Extracts compact symbol records for disk-backed indexing (`ide-index`).
pub fn extract_file_symbols(_path: &Path, module_name: &str, source: &str) -> Vec<RawSymbol> {
    parse_ephemeral(source, |doc| extract_file(doc, module_name).symbols).unwrap_or_default()
}

/// Surface-only extractor for Cold World shards (`stdlib` and third-party packages).
pub fn extract_cold_file_symbols(path: &Path, module_name: &str, source: &str) -> RawFileExtraction {
    let is_pkg_init = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n == "__init__.py" || n == "__init__.pyi");
    parse_ephemeral(source, |doc| extract_cold_file(doc, module_name, is_pkg_init))
        .unwrap_or_default()
}

#[derive(Debug, Clone)]
pub(crate) enum ColdTarget {
    Module {
        file_path: PathBuf,
    },
    Symbol {
        pkg_key: PackageKey,
        sym: ColdSymbolView,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct ColdExportEntry {
    pub(crate) name: String,
    pub(crate) kind: SymbolKind,
    pub(crate) detail: Option<String>,
}

pub(crate) struct OpenDocState {
    pub(crate) path: Option<PathBuf>,
    pub(crate) version: u64,
    pub(crate) parsed: ParsedDocument,
    pub(crate) extraction: FileExtraction,
    pub(crate) diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone)]
pub(crate) struct ResolvedSymbol {
    pub(crate) name: String,
    pub(crate) kind: SymbolKind,
    pub(crate) line: u32,
    pub(crate) col: u32,
    pub(crate) sig_preview: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) enum ClassLocator {
    Local(usize),
    Index(SymbolId),
}

/// Stateful incremental Python analyzer owned by the background worker thread.
pub struct AnalysisHost {
    workspace_root: Option<PathBuf>,
    cache_dir_override: Option<PathBuf>,
    cold_cache_dir_override: Option<PathBuf>,
    pub(crate) index: Option<WorkspaceIndex>,
    pub(crate) cold_store: Option<ColdIndexStore>,
    pub(crate) open_docs: HashMap<u64, OpenDocState>,
    pub(crate) path_to_open_doc: HashMap<PathBuf, u64>,
    pub(crate) saved_overrides: HashMap<PathBuf, FileExtraction>,
}

impl Default for AnalysisHost {
    fn default() -> Self {
        Self::new()
    }
}

impl AnalysisHost {
    pub fn new() -> Self {
        Self {
            workspace_root: None,
            cache_dir_override: None,
            cold_cache_dir_override: None,
            index: None,
            cold_store: None,
            open_docs: HashMap::new(),
            path_to_open_doc: HashMap::new(),
            saved_overrides: HashMap::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_cache_dir(cache_dir: PathBuf) -> Self {
        Self {
            cache_dir_override: Some(cache_dir.clone()),
            cold_cache_dir_override: Some(cache_dir.join("cold")),
            ..Self::new()
        }
    }

    /// Configures the active Python interpreter environment for Cold World indexing.
    /// Drops all previously mapped cold shards before initializing the new package catalog.
    pub fn set_interpreter(&mut self, env: InterpreterEnv) {
        if let Some(store) = self.cold_store.as_mut() {
            store.unload_all();
        }
        let cache_dir = self
            .cold_cache_dir_override
            .clone()
            .unwrap_or_else(default_cold_cache_dir);
        self.cold_store = Some(ColdIndexStore::new(
            cache_dir,
            env.version,
            env.stdlib_dir,
            env.site_packages_dirs,
        ));
    }

    /// Installs a background-built cold shard into the active `ColdIndexStore`.
    pub fn install_cold_shard(&mut self, key: PackageKey, shard: MappedShard) {
        if let Some(store) = self.cold_store.as_mut() {
            store.install_shard(key, shard);
        }
    }

    pub fn is_external_library_path(&self, path: &Path) -> bool {
        self.cold_store
            .as_ref()
            .is_some_and(|store| store.is_external_library_path(path))
    }

    pub fn has_cold_package_installed(&self, pkg: &str) -> bool {
        self.cold_store
            .as_ref()
            .is_some_and(|store| store.has_installed_package(pkg))
    }

    pub fn has_cold_package_loaded(&self, pkg: &str) -> bool {
        self.cold_store
            .as_ref()
            .is_some_and(|store| store.has_package_loaded(pkg))
    }

    /// Returns unique top-level imported module names currently present in open/saved docs.
    pub fn imported_packages_in_open_docs(&self) -> Vec<String> {
        let mut pkgs = BTreeSet::new();
        for state in self.open_docs.values() {
            collect_top_imports_from_extraction(&state.extraction, &mut pkgs);
        }
        for ext in self.saved_overrides.values() {
            collect_top_imports_from_extraction(ext, &mut pkgs);
        }
        pkgs.into_iter().collect()
    }

    pub fn workspace_root(&self) -> Option<&Path> {
        self.workspace_root.as_deref()
    }

    /// Opens and indexes a workspace folder using `ide-index` (reusing valid cached shards).
    /// Returns `(indexed_files, indexed_symbols, loaded_from_cache)`.
    pub fn open_workspace<P>(
        &mut self,
        root: PathBuf,
        progress: P,
    ) -> io::Result<(usize, usize, bool)>
    where
        P: Fn(usize, usize) + Sync,
    {
        let root = normalize_path(&root);
        let idx = match &self.cache_dir_override {
            Some(cache_dir) => WorkspaceIndex::open_or_build_in_dir(
                root.clone(),
                cache_dir.clone(),
                extract_file_symbols,
                progress,
            )?,
            None => WorkspaceIndex::open_or_build(root.clone(), extract_file_symbols, progress)?,
        };
        let stats = (
            idx.file_count(),
            idx.symbol_count(),
            idx.loaded_from_cache(),
        );
        self.workspace_root = Some(root);
        self.saved_overrides.clear();
        self.index = Some(idx);
        Ok(stats)
    }

    pub fn update_document(
        &mut self,
        doc_id: u64,
        path: Option<PathBuf>,
        version: u64,
        content: Arc<str>,
    ) -> Vec<Diagnostic> {
        let path = path.map(|path| normalize_path(&path));
        let module_name = self.module_name_for_path(path.as_deref());
        let new_source = content.as_ref().to_owned();

        // Update existing parsed document incrementally when possible.
        let parsed = if let Some(existing) = self.open_docs.remove(&doc_id) {
            if let Some(old_path) = existing.path {
                self.path_to_open_doc.remove(&old_path);
            }
            let mut p = existing.parsed;
            if !p.reparse(new_source.clone()) {
                ParsedDocument::parse(new_source)
            } else {
                Some(p)
            }
        } else {
            ParsedDocument::parse(new_source)
        };

        let Some(parsed) = parsed else {
            return Vec::new();
        };

        let extraction = extract_file(&parsed, &module_name);
        let diags = self.compute_diagnostics(&parsed, Some(doc_id), path.as_deref());

        if let Some(ref p) = path {
            self.path_to_open_doc.insert(p.clone(), doc_id);
        }
        self.open_docs.insert(
            doc_id,
            OpenDocState {
                path,
                version,
                parsed,
                extraction,
                diagnostics: diags.clone(),
            },
        );
        diags
    }

    /// Recomputes diagnostics for every open document (e.g. after Cold World stdlib/packages finish).
    pub fn recompute_all_diagnostics(&mut self) -> Vec<(u64, u64, Vec<Diagnostic>)> {
        let keys: Vec<u64> = self.open_docs.keys().copied().collect();
        let ws_modules: HashSet<String> =
            self.list_workspace_top_modules("").into_iter().collect();
        let cold_stdlib_ready = self
            .cold_store
            .as_ref()
            .is_some_and(ColdIndexStore::is_stdlib_loaded);
        let mut updates = Vec::with_capacity(keys.len());
        for doc_id in keys {
            let diags = {
                let Some(state) = self.open_docs.get(&doc_id) else {
                    continue;
                };
                let resolve_cold = |top: &str| {
                    self.cold_store.as_ref().is_some_and(|store| {
                        store.has_installed_package(top) || store.resolve_module(top).is_some()
                    })
                };
                let ctx = diagnostics::DiagnosticsContext {
                    doc_id: Some(doc_id),
                    path: state.path.as_deref(),
                    workspace_modules: &ws_modules,
                    cold_stdlib_ready,
                    resolve_cold_module: &resolve_cold,
                };
                diagnostics::collect_diagnostics(&state.parsed, &ctx)
            };
            if let Some(state) = self.open_docs.get_mut(&doc_id) {
                state.diagnostics = diags.clone();
                updates.push((doc_id, state.version, diags));
            }
        }
        updates
    }

    fn compute_diagnostics(
        &self,
        parsed: &ParsedDocument,
        doc_id: Option<u64>,
        path: Option<&Path>,
    ) -> Vec<Diagnostic> {
        let ws_modules: HashSet<String> =
            self.list_workspace_top_modules("").into_iter().collect();
        let cold_stdlib_ready = self
            .cold_store
            .as_ref()
            .is_some_and(ColdIndexStore::is_stdlib_loaded);
        let resolve_cold = |top: &str| {
            self.cold_store.as_ref().is_some_and(|store| {
                store.has_installed_package(top) || store.resolve_module(top).is_some()
            })
        };
        let ctx = diagnostics::DiagnosticsContext {
            doc_id,
            path,
            workspace_modules: &ws_modules,
            cold_stdlib_ready,
            resolve_cold_module: &resolve_cold,
        };
        diagnostics::collect_diagnostics(parsed, &ctx)
    }

    pub fn save_document(
        &mut self,
        doc_id: u64,
        path: PathBuf,
        version: u64,
        content: Arc<str>,
    ) -> Vec<Diagnostic> {
        let path = normalize_path(&path);
        let diags = self.update_document(doc_id, Some(path.clone()), version, content);
        if let Some(state) = self.open_docs.get(&doc_id) {
            self.saved_overrides.insert(path.clone(), state.extraction.clone());
        }
        if let Some(idx) = &mut self.index {
            idx.add_project_file(&path);
        }
        diags
    }

    pub fn close_document(&mut self, doc_id: u64) {
        if let Some(removed) = self.open_docs.remove(&doc_id) {
            if let Some(path) = removed.path {
                self.path_to_open_doc.remove(&path);
                // Keep saved extraction overlay if file exists in workspace? Only remove if no longer saved.
            }
        }
    }

    pub fn diagnostics(&self, doc_id: u64) -> Vec<Diagnostic> {
        self.open_docs
            .get(&doc_id)
            .map(|d| d.diagnostics.clone())
            .unwrap_or_default()
    }

    pub fn completions(
        &self,
        doc_id: u64,
        version: u64,
        request_id: u64,
        cursor_byte: usize,
        manual: bool,
    ) -> CompletionList {
        completions::compute_completions(self, doc_id, version, request_id, cursor_byte, manual)
    }

    pub fn goto_definition(&self, doc_id: u64, cursor_byte: usize) -> Option<DefinitionLocation> {
        goto_definition::resolve_goto_definition(self, doc_id, cursor_byte)
    }

    /// Returns `(line_0based, utf16_col, replace_start_byte, replace_end_byte)` for LSP requests.
    pub fn lsp_cursor_context(
        &self,
        doc_id: u64,
        cursor_byte: usize,
    ) -> Option<(u32, u32, usize, usize)> {
        let state = self.open_docs.get(&doc_id)?;
        let source = state.parsed.source();
        let clamped = completions::snap_to_char_boundary(source, cursor_byte.min(source.len()));
        let (line, utf16_col) = byte_offset_to_lsp_position(source, clamped);
        let (replace_start, _, _) = completions::parse_completion_context(source, clamped);
        Some((line, utf16_col, replace_start, clamped))
    }

    /// Extracts the identifier prefix slice immediately preceding `cursor_byte` for filtering LSP items.
    pub fn completion_prefix(&self, doc_id: u64, cursor_byte: usize) -> String {
        let Some(state) = self.open_docs.get(&doc_id) else {
            return String::new();
        };
        let source = state.parsed.source();
        let clamped = completions::snap_to_char_boundary(source, cursor_byte.min(source.len()));
        completions::parse_completion_context(source, clamped).1
    }

    /// Returns the current text buffer of an open document (used for LSP sync and UTF-16 mapping).
    pub fn open_doc_source(&self, doc_id: u64) -> Option<&str> {
        self.open_docs.get(&doc_id).map(|d| d.parsed.source())
    }

    /// Lists `(doc_id, path)` for all currently open Python documents that exist on disk.
    pub fn open_python_doc_ids_and_paths(&self) -> Vec<(u64, PathBuf)> {
        self.open_docs
            .iter()
            .filter_map(|(&id, state)| {
                let path = state.path.as_ref()?;
                is_python_lsp_path(path).then(|| (id, path.clone()))
            })
            .collect()
    }

    /// Finds an open document matching `path` (normalized for Windows drive/verbatim quirks).
    pub fn open_doc_id_for_path(&self, path: &Path) -> Option<u64> {
        let norm = normalize_path(path);
        self.path_to_open_doc.get(&norm).copied()
    }

    pub fn search_files(&self, query: &str, recent_paths: &[PathBuf]) -> Vec<QuickOpenItem> {
        quick_open::search_files(self, query, recent_paths)
    }

    pub fn search_workspace_symbols(&self, query: &str) -> Vec<QuickOpenItem> {
        quick_open::search_workspace_symbols(self, query)
    }

    pub fn document_symbols(&self, doc_id: u64, query: &str) -> Vec<QuickOpenItem> {
        quick_open::document_symbols(self, doc_id, query)
    }

    pub(crate) fn module_name_for_path(&self, path: Option<&Path>) -> String {
        let Some(p) = path else {
            return String::new();
        };
        if let Some(root) = &self.workspace_root {
            if let Ok(rel) = p.strip_prefix(root) {
                return module_name_from_rel_path(&rel.to_string_lossy().replace('\\', "/"));
            }
        }
        p.file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    pub(crate) fn location_for_path(
        &self,
        path: PathBuf,
        line: u32,
        col: u32,
    ) -> DefinitionLocation {
        let path = normalize_path(&path);
        let doc_id = self.path_to_open_doc.get(&path).copied();
        let is_external_library = self.is_external_library_path(&path);
        DefinitionLocation {
            doc_id,
            path: Some(path),
            line,
            col,
            is_external_library,
        }
    }

    pub(crate) fn list_workspace_top_modules(&self, prefix: &str) -> Vec<String> {
        let lower = prefix.to_ascii_lowercase();
        let mut out = BTreeSet::new();
        if let Some(idx) = &self.index {
            for rel in idx.project_files() {
                if !ide_index::is_python_path(Path::new(rel)) {
                    continue;
                }
                let mod_name = module_name_from_rel_path(rel);
                let top = mod_name.split('.').next().unwrap_or(&mod_name);
                if !top.is_empty() && (lower.is_empty() || top.to_ascii_lowercase().starts_with(&lower)) {
                    out.insert(top.to_owned());
                }
            }
        }
        out.into_iter().collect()
    }

    pub(crate) fn list_workspace_submodules(&self, parent: &str, prefix: &str) -> Vec<String> {
        let parent_dot = format!("{parent}.");
        let lower = prefix.to_ascii_lowercase();
        let mut out = BTreeSet::new();
        if let Some(idx) = &self.index {
            for rel in idx.project_files() {
                if !ide_index::is_python_path(Path::new(rel)) {
                    continue;
                }
                let mod_name = module_name_from_rel_path(rel);
                if let Some(rest) = mod_name.strip_prefix(&parent_dot) {
                    let direct = rest.split('.').next().unwrap_or(rest);
                    if !direct.is_empty()
                        && (lower.is_empty() || direct.to_ascii_lowercase().starts_with(&lower))
                    {
                        out.insert(direct.to_owned());
                    }
                }
            }
        }
        out.into_iter().collect()
    }

    pub(crate) fn resolve_cold_symbol(
        &self,
        dotted_module: &str,
        name: &str,
        max_depth: usize,
    ) -> Option<ColdTarget> {
        let mut visited = HashSet::new();
        self.resolve_cold_symbol_inner(dotted_module, name, max_depth, &mut visited)
    }

    fn resolve_cold_symbol_inner(
        &self,
        dotted_module: &str,
        name: &str,
        depth_left: usize,
        visited: &mut HashSet<(String, String)>,
    ) -> Option<ColdTarget> {
        let store = self.cold_store.as_ref()?;
        if !visited.insert((dotted_module.to_owned(), name.to_owned())) {
            return None;
        }

        // 1. Direct symbol definition inside `dotted_module` (prefer non-alias definitions).
        if let Some(exports) = store.module_exports(dotted_module) {
            if let Some(sym) = exports
                .symbols
                .iter()
                .find(|s| s.name == name && s.kind != SymbolKind::ImportAlias)
            {
                return Some(ColdTarget::Symbol {
                    pkg_key: exports.package_key,
                    sym: sym.clone(),
                });
            }

            if depth_left > 0 {
                // 2. Explicit re-export (`from .core import DataFrame` or `import sub as s`).
                for re in &exports.reexports {
                    if re.exported_name == name {
                        if let Some(target_name) = &re.target_name {
                            if let Some(found) = self.resolve_cold_symbol_inner(
                                &re.target_module,
                                target_name,
                                depth_left - 1,
                                visited,
                            ) {
                                return Some(found);
                            }
                        } else if !re.is_from {
                            if let Some((_, _, path)) = store.resolve_module(&re.target_module) {
                                return Some(ColdTarget::Module { file_path: path });
                            }
                        }
                    }
                }

                // 3. Star re-exports (`from ._api import *`).
                for re in &exports.reexports {
                    if re.exported_name == "*" {
                        if let Some(found) = self.resolve_cold_symbol_inner(
                            &re.target_module,
                            name,
                            depth_left - 1,
                            visited,
                        ) {
                            return Some(found);
                        }
                    }
                }
            }
        }

        // 4. Submodule check (`from sklearn import model_selection`).
        let sub_mod = format!("{dotted_module}.{name}");
        if let Some((_, _, path)) = store.resolve_module(&sub_mod) {
            return Some(ColdTarget::Module { file_path: path });
        }

        None
    }

    pub(crate) fn collect_cold_exports(
        &self,
        dotted_module: &str,
        max_entries: usize,
    ) -> Vec<ColdExportEntry> {
        let mut out: HashMap<String, ColdExportEntry> = HashMap::new();
        let mut visited_mods = HashSet::new();
        self.collect_cold_exports_inner(
            dotted_module,
            MAX_REEXPORT_DEPTH,
            max_entries,
            &mut visited_mods,
            &mut out,
        );
        out.into_values().collect()
    }

    fn collect_cold_exports_inner(
        &self,
        dotted_module: &str,
        depth_left: usize,
        max_entries: usize,
        visited_mods: &mut HashSet<String>,
        out: &mut HashMap<String, ColdExportEntry>,
    ) {
        let Some(store) = self.cold_store.as_ref() else {
            return;
        };
        if out.len() >= max_entries || !visited_mods.insert(dotted_module.to_owned()) {
            return;
        }

        // Direct submodules exposed under this package.
        for sub in store.list_submodules(dotted_module, "") {
            out.entry(sub.clone()).or_insert_with(|| ColdExportEntry {
                name: sub,
                kind: SymbolKind::Module,
                detail: Some("module".to_owned()),
            });
            if out.len() >= max_entries {
                return;
            }
        }

        let Some(exports) = store.module_exports(dotted_module) else {
            return;
        };
        for sym in exports.symbols {
            if sym.name.starts_with('_') && sym.name != "__init__" && sym.name != "__version__" {
                continue;
            }
            out.entry(sym.name.clone()).or_insert_with(|| ColdExportEntry {
                name: sym.name,
                kind: sym.kind,
                detail: sym.sig_preview,
            });
            if out.len() >= max_entries {
                return;
            }
        }

        for re in &exports.reexports {
            if out.len() >= max_entries {
                return;
            }
            if re.exported_name == "*" {
                if depth_left > 0 {
                    self.collect_cold_exports_inner(
                        &re.target_module,
                        depth_left - 1,
                        max_entries,
                        visited_mods,
                        out,
                    );
                }
                continue;
            }
            if re.exported_name.starts_with('_') {
                continue;
            }
            if out.contains_key(&re.exported_name) {
                continue;
            }
            let (kind, detail) = if depth_left > 0 {
                if let Some(target_name) = &re.target_name {
                    match self.resolve_cold_symbol(&re.target_module, target_name, depth_left) {
                        Some(ColdTarget::Symbol { sym, .. }) => (sym.kind, sym.sig_preview),
                        Some(ColdTarget::Module { .. }) => {
                            (SymbolKind::Module, Some("module".to_owned()))
                        }
                        None => (SymbolKind::ImportAlias, Some(re.target_module.clone())),
                    }
                } else {
                    (SymbolKind::Module, Some(re.target_module.clone()))
                }
            } else {
                (SymbolKind::ImportAlias, Some(re.target_module.clone()))
            };
            out.insert(
                re.exported_name.clone(),
                ColdExportEntry {
                    name: re.exported_name.clone(),
                    kind,
                    detail,
                },
            );
        }

        for name in exports.all_exports {
            if out.len() >= max_entries {
                return;
            }
            out.entry(name.clone()).or_insert_with(|| ColdExportEntry {
                name,
                kind: SymbolKind::Variable,
                detail: Some("export".to_owned()),
            });
        }
    }

    pub(crate) fn resolve_module_alias(
        &self,
        extraction: &FileExtraction,
        expr: &str,
    ) -> Option<(String, usize)> {
        let head = expr.split('.').next().unwrap_or(expr);
        let binding = extraction.imports.iter().find(|imp| imp.local_name == head)?;
        let mut module_name = if binding.is_from {
            let imported = binding.imported_name.as_deref()?;
            if binding.module_path.is_empty() {
                imported.to_owned()
            } else {
                format!("{}.{}", binding.module_path, imported)
            }
        } else {
            binding.module_path.clone()
        };
        if let Some(rest) = expr.strip_prefix(head).and_then(|s| s.strip_prefix('.')) {
            module_name.push('.');
            module_name.push_str(rest);
        }
        Some((module_name, binding.relative_level))
    }

    /// Resolves a receiver (`df`, `pd.DataFrame`, `MyClass`) to a class inside a Cold World shard.
    pub(crate) fn resolve_cold_class(
        &self,
        extraction: &FileExtraction,
        scope_stack: &[usize],
        receiver: &str,
    ) -> Option<(PackageKey, ColdSymbolView)> {
        let _store = self.cold_store.as_ref()?;

        // 1. Check qualified hints on `receiver` (e.g. `df = pd.DataFrame()` or `df: pd.DataFrame`).
        let qual_hint = scope_stack
            .iter()
            .find_map(|&s| {
                extraction
                    .qualified_type_hints
                    .get(&(Some(s), receiver.to_owned()))
            })
            .or_else(|| {
                extraction
                    .qualified_type_hints
                    .get(&(None, receiver.to_owned()))
            });
        if let Some((qual, cls_name)) = qual_hint {
            if let Some((mod_name, _)) = self.resolve_module_alias(extraction, qual) {
                if let Some(ColdTarget::Symbol { pkg_key, sym }) =
                    self.resolve_cold_symbol(&mod_name, cls_name, MAX_REEXPORT_DEPTH)
                {
                    if sym.kind == SymbolKind::Class {
                        return Some((pkg_key, sym));
                    }
                }
            }
        }

        // 2. Check simple hints on `receiver` (e.g. `from pandas import DataFrame; df = DataFrame()`).
        let simple_hint = scope_stack
            .iter()
            .find_map(|&s| extraction.type_hints.get(&(Some(s), receiver.to_owned())))
            .or_else(|| extraction.type_hints.get(&(None, receiver.to_owned())))
            .map(String::as_str)
            .unwrap_or(receiver);

        // Handle direct qualified class expression `pd.DataFrame.`.
        if let Some((qual, cls_name)) = simple_hint.rsplit_once('.') {
            if let Some((mod_name, _)) = self.resolve_module_alias(extraction, qual) {
                if let Some(ColdTarget::Symbol { pkg_key, sym }) =
                    self.resolve_cold_symbol(&mod_name, cls_name, MAX_REEXPORT_DEPTH)
                {
                    if sym.kind == SymbolKind::Class {
                        return Some((pkg_key, sym));
                    }
                }
            }
        }

        if let Some(binding) = extraction
            .imports
            .iter()
            .find(|imp| imp.local_name == simple_hint && imp.is_from)
        {
            let target_name = binding.imported_name.as_deref().unwrap_or(simple_hint);
            if let Some(ColdTarget::Symbol { pkg_key, sym }) =
                self.resolve_cold_symbol(&binding.module_path, target_name, MAX_REEXPORT_DEPTH)
            {
                if sym.kind == SymbolKind::Class {
                    return Some((pkg_key, sym));
                }
            }
        }

        None
    }

    pub(crate) fn resolve_module_file_path(
        &self,
        current_path: Option<&Path>,
        module_path: &str,
        relative_level: usize,
    ) -> Option<PathBuf> {
        if relative_level > 0 {
            let mut base_dir = current_path?.parent()?;
            for _ in 1..relative_level {
                base_dir = base_dir.parent()?;
            }
            return probe_module_under_dir(base_dir, module_path);
        }

        if module_path.is_empty() {
            return None;
        }

        if let Some(root) = &self.workspace_root {
            if let Some(found) = probe_module_under_dir(root, module_path) {
                return Some(found);
            }
        }

        if let Some(dir) = current_path.and_then(|p| p.parent()) {
            if let Some(found) = probe_module_under_dir(dir, module_path) {
                return Some(found);
            }
        }

        if let Some(idx) = &self.index {
            if let Some(file_id) = idx.resolve_module_file(module_path) {
                return idx.file_path(file_id);
            }
        }

        // Also check open unsaved/named buffers by file stem.
        let tail = module_path.rsplit('.').next().unwrap_or(module_path);
        for (path, _) in &self.path_to_open_doc {
            if path.file_stem().and_then(|s| s.to_str()) == Some(tail) {
                return Some(path.clone());
            }
        }

        None
    }

    pub(crate) fn extraction_for_path(&self, path: &Path) -> Option<&FileExtraction> {
        let path = normalize_path(path);
        if let Some(&doc_id) = self.path_to_open_doc.get(&path) {
            return self.open_docs.get(&doc_id).map(|d| &d.extraction);
        }
        self.saved_overrides.get(&path)
    }

    pub(crate) fn top_level_symbols_in_file(&self, path: &Path) -> Vec<ResolvedSymbol> {
        if let Some(ext) = self.extraction_for_path(path) {
            return ext
                .symbols
                .iter()
                .filter(|s| s.parent_local_idx.is_none() && s.kind != SymbolKind::Module)
                .map(|s| ResolvedSymbol {
                    name: s.name.clone(),
                    kind: s.kind,
                    line: s.line,
                    col: s.col,
                    sig_preview: s.sig_preview.clone(),
                })
                .collect();
        }

        if let Some(idx) = &self.index {
            return idx
                .symbols_for_path(path)
                .into_iter()
                .filter(|s| s.parent.is_none() && s.kind != SymbolKind::Module)
                .map(|s| ResolvedSymbol {
                    name: s.name,
                    kind: s.kind,
                    line: s.line,
                    col: s.col,
                    sig_preview: s.sig_preview,
                })
                .collect();
        }
        Vec::new()
    }

    pub(crate) fn find_symbol_in_file(
        &self,
        path: &Path,
        name: &str,
    ) -> Option<DefinitionLocation> {
        if let Some(ext) = self.extraction_for_path(path) {
            if let Some(sym) = ext
                .symbols
                .iter()
                .find(|s| s.parent_local_idx.is_none() && s.name == name)
            {
                return Some(self.location_for_path(path.to_path_buf(), sym.line, sym.col));
            }
            return None;
        }
        if let Some(idx) = &self.index {
            if let Some(sym) = idx
                .symbols_for_path(path)
                .into_iter()
                .find(|s| s.parent.is_none() && s.name == name)
            {
                return Some(self.location_for_path(sym.file_path, sym.line, sym.col));
            }
        }
        None
    }

    pub(crate) fn find_symbol_in_overlays(
        &self,
        exclude_doc_id: Option<u64>,
        name: &str,
    ) -> Option<DefinitionLocation> {
        for (&doc_id, state) in &self.open_docs {
            if exclude_doc_id == Some(doc_id) {
                continue;
            }
            if let Some(sym) = state.extraction.symbols.iter().find(|s| {
                s.parent_local_idx.is_none()
                    && !matches!(s.kind, SymbolKind::Module | SymbolKind::ImportAlias)
                    && s.name == name
            }) {
                return Some(DefinitionLocation {
                    doc_id: Some(doc_id),
                    path: state.path.clone(),
                    line: sym.line,
                    col: sym.col,
                    is_external_library: state
                        .path
                        .as_deref()
                        .is_some_and(|p| self.is_external_library_path(p)),
                });
            }
        }

        for (path, ext) in &self.saved_overrides {
            if self.path_to_open_doc.contains_key(path) {
                continue;
            }
            if let Some(sym) = ext.symbols.iter().find(|s| {
                s.parent_local_idx.is_none()
                    && !matches!(s.kind, SymbolKind::Module | SymbolKind::ImportAlias)
                    && s.name == name
            }) {
                return Some(self.location_for_path(path.clone(), sym.line, sym.col));
            }
        }
        None
    }

    pub(crate) fn find_class_in_workspace(
        &self,
        current_ext: &FileExtraction,
        current_path: Option<&Path>,
        class_name: &str,
    ) -> Option<(PathBuf, ClassLocator)> {
        // Prefer explicitly imported module first.
        if let Some(binding) = current_ext
            .imports
            .iter()
            .find(|imp| imp.local_name == class_name && imp.is_from)
        {
            if let Some(mod_path) = self.resolve_module_file_path(
                current_path,
                &binding.module_path,
                binding.relative_level,
            ) {
                let target_name = binding.imported_name.as_deref().unwrap_or(class_name);
                if let Some(loc) = self.find_class_in_file(&mod_path, target_name) {
                    return Some((mod_path, loc));
                }
            }
        }

        // Check open docs and saved overrides.
        for state in self.open_docs.values() {
            if let Some(ref p) = state.path {
                if let Some(cidx) = state
                    .extraction
                    .symbols
                    .iter()
                    .position(|s| s.kind == SymbolKind::Class && s.name == class_name)
                {
                    return Some((p.clone(), ClassLocator::Local(cidx)));
                }
            }
        }
        for (path, ext) in &self.saved_overrides {
            if let Some(cidx) = ext
                .symbols
                .iter()
                .position(|s| s.kind == SymbolKind::Class && s.name == class_name)
            {
                return Some((path.clone(), ClassLocator::Local(cidx)));
            }
        }

        // Check disk-backed shard index.
        if let Some(idx) = &self.index {
            if let Some(sym) = idx
                .lookup_exact(class_name)
                .into_iter()
                .find(|s| s.kind == SymbolKind::Class)
            {
                return Some((sym.file_path, ClassLocator::Index(sym.id)));
            }
        }

        None
    }

    fn find_class_in_file(&self, path: &Path, class_name: &str) -> Option<ClassLocator> {
        if let Some(ext) = self.extraction_for_path(path) {
            return ext
                .symbols
                .iter()
                .position(|s| s.kind == SymbolKind::Class && s.name == class_name)
                .map(ClassLocator::Local);
        }
        if let Some(idx) = &self.index {
            return idx
                .symbols_for_path(path)
                .into_iter()
                .find(|s| s.kind == SymbolKind::Class && s.name == class_name)
                .map(|s| ClassLocator::Index(s.id));
        }
        None
    }

    pub(crate) fn class_members_in_file(
        &self,
        path: &Path,
        class_loc: ClassLocator,
    ) -> Vec<ResolvedSymbol> {
        match class_loc {
            ClassLocator::Local(cidx) => self
                .extraction_for_path(path)
                .map(|ext| {
                    ext.symbols
                        .iter()
                        .filter(|s| {
                            s.parent_local_idx == Some(cidx)
                                && !matches!(s.kind, SymbolKind::Parameter | SymbolKind::Module)
                        })
                        .map(|s| ResolvedSymbol {
                            name: s.name.clone(),
                            kind: s.kind,
                            line: s.line,
                            col: s.col,
                            sig_preview: s.sig_preview.clone(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            ClassLocator::Index(sym_id) => self
                .index
                .as_ref()
                .map(|idx| {
                    idx.symbols_for_path(path)
                        .into_iter()
                        .filter(|s| {
                            s.parent == Some(sym_id)
                                && !matches!(s.kind, SymbolKind::Parameter | SymbolKind::Module)
                        })
                        .map(|s| ResolvedSymbol {
                            name: s.name,
                            kind: s.kind,
                            line: s.line,
                            col: s.col,
                            sig_preview: s.sig_preview,
                        })
                        .collect()
                })
                .unwrap_or_default(),
        }
    }
}

fn collect_top_imports_from_extraction(ext: &FileExtraction, out: &mut BTreeSet<String>) {
    for imp in &ext.imports {
        if imp.relative_level > 0 {
            continue;
        }
        let top = imp.module_path.split('.').next().unwrap_or("");
        if !top.is_empty() {
            out.insert(top.to_owned());
        }
    }
}

/// Fast lightweight import scan across Python files in `workspace_root` (no full AST parse).
pub fn scan_workspace_imported_packages(workspace_root: &Path) -> Vec<String> {
    let mut pkgs = BTreeSet::new();
    for fp in ide_index::collect_python_files(workspace_root) {
        let Some(text) = ide_index::read_text_if_non_binary(&fp.path) else {
            continue;
        };
        for line in text.lines() {
            let trimmed = line.trim_start();
            if let Some(rest) = trimmed.strip_prefix("import ") {
                for part in rest.split(',') {
                    let mod_name = part
                        .trim()
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .split('.')
                        .next()
                        .unwrap_or("");
                    if is_valid_pkg_ident(mod_name) {
                        pkgs.insert(mod_name.to_owned());
                    }
                }
            } else if let Some(rest) = trimmed.strip_prefix("from ") {
                if rest.starts_with('.') {
                    continue;
                }
                let mod_name = rest
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .split('.')
                    .next()
                    .unwrap_or("");
                if is_valid_pkg_ident(mod_name) {
                    pkgs.insert(mod_name.to_owned());
                }
            }
        }
    }
    pkgs.into_iter().collect()
}

fn is_valid_pkg_ident(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('_')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn normalize_path(path: &Path) -> PathBuf {
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let path_text = path.to_string_lossy();
    let normalized = if let Some(rest) = path_text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path_text.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        path_text.into_owned()
    };
    PathBuf::from(normalized)
}

fn probe_module_under_dir(base_dir: &Path, module_path: &str) -> Option<PathBuf> {
    if module_path.is_empty() {
        for init in &["__init__.py", "__init__.pyi"] {
            let candidate = base_dir.join(init);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        return None;
    }

    let mut target = base_dir.to_path_buf();
    for seg in module_path.split('.') {
        target.push(seg);
    }

    for ext in &["py", "pyi", "pyw"] {
        let candidate = target.with_extension(ext);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    for init in &["__init__.py", "__init__.pyi"] {
        let candidate = target.join(init);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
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
        let dir = std::env::temp_dir().join(format!("pyrust_ide_python_test_{label}_{nanos}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn extracts_symbols_methods_attrs_params_and_doc_spans() {
        let source = r#"
class Service:
    """Service docs."""
    version = 1

    def __init__(self, endpoint: str):
        self.endpoint = endpoint

    def fetch_data(self, limit: int = 10) -> list:
        """Fetch rows."""
        local_items = []
        return local_items

def helper(x: int) -> int:
    return x + 1
"#;
        let syms = extract_file_symbols(Path::new("svc.py"), "svc", source);
        let find = |name: &str| syms.iter().find(|s| s.name == name);

        let cls = find("Service").unwrap();
        assert_eq!(cls.kind, SymbolKind::Class);
        assert!(cls.doc_span.is_some());

        let method = find("fetch_data").unwrap();
        assert_eq!(method.kind, SymbolKind::Method);
        assert!(method.doc_span.is_some());
        assert!(method
            .sig_preview
            .as_deref()
            .is_some_and(|sig| sig.contains("limit: int = 10")));

        let attr = find("endpoint").unwrap();
        assert!(matches!(
            attr.kind,
            SymbolKind::Parameter | SymbolKind::Variable
        ));
        assert!(syms
            .iter()
            .any(|s| s.name == "endpoint" && s.kind == SymbolKind::Variable));
        assert!(syms
            .iter()
            .any(|s| s.name == "local_items" && s.kind == SymbolKind::Variable));
        assert_eq!(find("helper").unwrap().kind, SymbolKind::Function);
    }

    #[test]
    fn syntax_diagnostics_reports_missing_and_error_nodes() {
        let mut host = AnalysisHost::new();
        let broken = "def broken(a, b)\n    return a + b\n\nx = (\n";
        let diags = host.update_document(1, None, 1, Arc::from(broken));
        assert!(!diags.is_empty());
        assert!(diags.iter().any(|d| d.line == 0 || d.line == 3));

        let clean = "def ok(a, b):\n    return a + b\n";
        let diags_after = host.update_document(1, None, 2, Arc::from(clean));
        assert!(diags_after.is_empty());
    }

    #[test]
    fn live_diagnostics_cover_incomplete_python_and_clear_after_fix() {
        let mut host = AnalysisHost::new();
        let cases = ["def test(", "if x", "a = (1 +", "return ("];
        for (index, source) in cases.into_iter().enumerate() {
            let diagnostics = host.update_document(70 + index as u64, None, 1, Arc::from(source));
            assert!(
                !diagnostics.is_empty(),
                "expected diagnostics for incomplete source: {source:?}"
            );
            assert!(diagnostics
                .iter()
                .all(|diag| diag.doc_id == Some(70 + index as u64)));
            assert!(diagnostics.iter().all(|diag| diag.path.is_none()));
            assert!(diagnostics
                .iter()
                .all(|diag| diag.severity == ide_core::DiagnosticSeverity::Error));
            assert!(diagnostics
                .iter()
                .all(|diag| diag.end_line > diag.line || diag.end_col > diag.col));
        }

        let fixed = host.update_document(70, None, 2, Arc::from("def test():\n    pass\n"));
        assert!(fixed.is_empty());
        assert!(host.diagnostics(70).is_empty());

        assert!(host
            .update_document(80, None, 1, Arc::from("def test():\n    pass\n"))
            .is_empty());
        let incremental = host.update_document(80, None, 2, Arc::from("def test("));
        assert!(!incremental.is_empty());
        assert!(host
            .update_document(80, None, 3, Arc::from("def test():\n    pass\n"))
            .is_empty());
    }

    #[test]
    fn diagnostics_catch_indentation_tab_and_block_header_errors() {
        let mut host = AnalysisHost::new();

        // Exact user repro: missing body indent on line 2 (`E102`) AND unexpected indent on line 3 (`E103`).
        let repro = "def p():\nprint (5)\n    print (7)\np()\n";
        let diags = host.update_document(101, None, 1, Arc::from(repro));
        assert!(
            diags
                .iter()
                .any(|d| d.code.as_deref() == Some("E102") && d.line == 1),
            "expected E102 on line 2, got: {diags:?}"
        );
        assert!(
            diags
                .iter()
                .any(|d| d.code.as_deref() == Some("E103") && d.line == 2),
            "expected E103 on line 3, got: {diags:?}"
        );
        assert!(
            !diags.iter().any(|d| d.code.as_deref() == Some("E104")),
            "did not expect cascading E104 on p(), got: {diags:?}"
        );

        // Bad dedent (`E104`).
        let bad_dedent = "def outer():\n    if True:\n        x = 1\n        print(x)\n  y = 2\n  print(y)\n";
        let diags = host.update_document(102, None, 1, Arc::from(bad_dedent));
        assert!(
            diags
                .iter()
                .any(|d| d.code.as_deref() == Some("E104") && d.line == 4),
            "expected E104 on line 5, got: {diags:?}"
        );

        // Mixed tabs and spaces (`E101`).
        let mixed_tabs = "def f():\n    \tprint(1)\n";
        let diags = host.update_document(103, None, 1, Arc::from(mixed_tabs));
        assert!(
            diags
                .iter()
                .any(|d| d.code.as_deref() == Some("E101") && d.line == 1),
            "expected E101 on line 2, got: {diags:?}"
        );

        // Valid multiline parens, triple-quoted strings, and backslash continuations produce zero errors.
        let valid_multiline = concat!(
            "def compute(\n",
            "    alpha: int,\n",
            "    beta: int,\n",
            ") -> int:\n",
            "    \"\"\"\n",
            "Docstring line at column 0:\n",
            "    indented inside docstring\n",
            "    \"\"\"\n",
            "    total = alpha + \\\n",
            "        beta\n",
            "    items = [\n",
            "        total,\n",
            "    ]\n",
            "    return sum(items)\n",
        );
        let diags = host.update_document(104, None, 1, Arc::from(valid_multiline));
        assert!(
            diags.is_empty(),
            "expected zero diagnostics on valid multiline Python, got: {diags:?}"
        );
    }

    #[test]
    fn diagnostics_semantic_checks_and_no_false_positives() {
        let mut host = AnalysisHost::new();

        // Undefined name (`F821`).
        let undef = "prnit(5)\n";
        let diags = host.update_document(201, None, 1, Arc::from(undef));
        assert!(
            diags
                .iter()
                .any(|d| d.code.as_deref() == Some("F821") && d.message.contains("prnit")),
            "expected F821 for prnit, got: {diags:?}"
        );

        // Valid builtins, closures, comprehensions, for, with, except as, match/case -> zero diagnostics.
        let idiomatic = concat!(
            "def make_adder(base: int):\n",
            "    def inner(x: int) -> int:\n",
            "        return base + x\n",
            "    return inner\n",
            "\n",
            "def run(items: list[int], path: str):\n",
            "    doubled = [n * 2 for n in items if n > 0]\n",
            "    total = len(doubled)\n",
            "    for idx, val in enumerate(doubled):\n",
            "        total += idx + val\n",
            "    try:\n",
            "        with open(path) as handle:\n",
            "            data = handle.read()\n",
            "            print(data)\n",
            "    except OSError as err:\n",
            "        print(err)\n",
            "    print(make_adder(1)(total), __name__)\n",
        );
        let diags = host.update_document(202, None, 1, Arc::from(idiomatic));
        assert!(
            diags.is_empty(),
            "expected zero diagnostics on idiomatic Python, got: {diags:?}"
        );

        // Star import suppresses F821.
        let star = "from some_mod import *\nprint(mystery_symbol)\n";
        let diags = host.update_document(203, None, 1, Arc::from(star));
        assert!(
            !diags.iter().any(|d| d.code.as_deref() == Some("F821")),
            "star import should suppress F821, got: {diags:?}"
        );

        // E201 (dup param), E202 (dup kwarg), E203 (return/break/await), W201..W206, and `# noqa`.
        let rich = concat!(
            "import unused_mod\n",
            "import suppressed_mod  # noqa\n",
            "\n",
            "def dup_fn(a, a, items=[]):\n",
            "    unused_local = 123\n",
            "    return a, items\n",
            "    print(a)\n",
            "\n",
            "def greet(name, greeting='hi'):\n",
            "    return f'{greeting} {name}'\n",
            "\n",
            "try:\n",
            "    greet(name='a', name='b')\n",
            "    greet('a', 'b', 'c')\n",
            "except:\n",
            "    pass\n",
            "\n",
            "return 1\n",
            "break\n",
            "x = await greet('ok')\n",
            "print(x)\n",
        );
        let diags = host.update_document(204, None, 1, Arc::from(rich));
        let codes: Vec<&str> = diags
            .iter()
            .filter_map(|d| d.code.as_deref())
            .collect();
        for expected in [
            "E201", "E202", "E203", "W201", "W202", "W203", "W204", "W205", "W206",
        ] {
            assert!(
                codes.contains(&expected),
                "expected diagnostic {expected}, got: {diags:?}"
            );
        }
        assert!(
            !diags
                .iter()
                .any(|d| d.code.as_deref() == Some("W201") && d.message.contains("suppressed_mod")),
            "# noqa should suppress W201 for suppressed_mod, got: {diags:?}"
        );
        // W101 must NOT fire when cold stdlib is not loaded yet.
        assert!(
            !codes.contains(&"W101"),
            "W101 should be gated on cold stdlib readiness, got: {diags:?}"
        );
    }

    #[test]
    fn diagnostics_w101_fires_only_when_cold_stdlib_ready() {
        let ws = make_temp_dir("diag_w101_ws");
        let cache = make_temp_dir("diag_w101_cache");
        let stdlib = make_temp_dir("diag_w101_stdlib");
        let site = make_temp_dir("diag_w101_site");
        fs::write(stdlib.join("json.py"), "def loads(s): pass\n").unwrap();
        fs::create_dir_all(site.join("my_installed_pkg")).unwrap();
        fs::write(site.join("my_installed_pkg/__init__.py"), "VALUE = 1\n").unwrap();

        let mut host = AnalysisHost::with_cache_dir(cache.clone());
        host.open_workspace(ws.clone(), |_, _| {}).unwrap();
        let src = concat!(
            "import sys\n",
            "import json\n",
            "import my_installed_pkg\n",
            "import nonexistent_xyz_module\n",
            "print(sys, json, my_installed_pkg, nonexistent_xyz_module)\n",
        );

        // Before cold stdlib shard is installed, zero W101 warnings.
        let before = host.update_document(301, Some(ws.join("m.py")), 1, Arc::from(src));
        assert!(
            !before.iter().any(|d| d.code.as_deref() == Some("W101")),
            "expected no W101 before stdlib shard ready, got: {before:?}"
        );

        // Install stdlib shard -> only `nonexistent_xyz_module` triggers W101.
        host.set_interpreter(InterpreterEnv {
            python_path: PathBuf::from("python"),
            version: "3.12".to_owned(),
            is_venv: true,
            stdlib_dir: Some(stdlib.clone()),
            site_packages_dirs: vec![site.clone()],
        });
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let std_shard = ide_index::load_or_build_stdlib_shard(
            &cache.join("cold"),
            "3.12",
            &stdlib,
            extract_cold_file_symbols,
            &cancel,
        )
        .unwrap()
        .unwrap();
        host.install_cold_shard(PackageKey::Stdlib, std_shard);

        let updates = host.recompute_all_diagnostics();
        let after = updates
            .into_iter()
            .find(|(id, _, _)| *id == 301)
            .map(|(_, _, d)| d)
            .unwrap_or_default();
        let w101: Vec<&Diagnostic> = after
            .iter()
            .filter(|d| d.code.as_deref() == Some("W101"))
            .collect();
        assert_eq!(w101.len(), 1, "expected exactly 1 W101, got: {after:?}");
        assert!(w101[0].message.contains("nonexistent_xyz_module"));

        drop(host);
        let _ = fs::remove_dir_all(&ws);
        let _ = fs::remove_dir_all(&cache);
        let _ = fs::remove_dir_all(&stdlib);
        let _ = fs::remove_dir_all(&site);
    }

    #[test]
    fn completions_rank_locals_module_workspace_and_self_members() {
        let ws = make_temp_dir("comp_ws");
        let cache = make_temp_dir("comp_cache");
        fs::write(ws.join("utils.py"), "def util_compute():\n    return 42\n").unwrap();

        let mut host = AnalysisHost::with_cache_dir(cache.clone());
        let (files, _syms, _cached) = host.open_workspace(ws.clone(), |_, _| {}).unwrap();
        assert_eq!(files, 1);

        let code = concat!(
            "class Worker:\n",
            "    def __init__(self):\n",
            "        self.util_state = 1\n",
            "    def util_run(self):\n",
            "        util_local = 2\n",
            "        ut\n",
            "        self.ut\n",
        );
        host.update_document(1, Some(ws.join("main.py")), 1, Arc::from(code));

        // Identifier completion at end of `ut`.
        let id_cursor = code.find("        ut\n").unwrap() + "        ut".len();
        let list = host.completions(1, 1, 1, id_cursor, false);
        let labels: Vec<&str> = list.items.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.contains(&"util_local"));
        assert!(labels.contains(&"util_compute"));
        let local_pos = labels.iter().position(|&l| l == "util_local").unwrap();
        let ws_pos = labels.iter().position(|&l| l == "util_compute").unwrap();
        assert!(
            local_pos < ws_pos,
            "local symbol should outrank workspace symbol"
        );

        // Attribute completion at end of `self.ut`.
        let dot_cursor = code.find("self.ut").unwrap() + "self.ut".len();
        let dot_list = host.completions(1, 1, 2, dot_cursor, false);
        let dot_labels: Vec<&str> = dot_list.items.iter().map(|i| i.label.as_str()).collect();
        assert!(dot_labels.contains(&"util_state"));
        assert!(dot_labels.contains(&"util_run"));

        drop(host);
        let _ = fs::remove_dir_all(&ws);
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn goto_definition_resolves_local_class_and_cross_file_imports() {
        let ws = make_temp_dir("goto_ws");
        let cache = make_temp_dir("goto_cache");
        let helpers_path = ws.join("helpers.py");
        fs::write(
            &helpers_path,
            "class Greeter:\n    def say_hi(self):\n        return 'hi'\n\ndef make_greeting():\n    return 'hello'\n",
        )
        .unwrap();

        let mut host = AnalysisHost::with_cache_dir(cache.clone());
        host.open_workspace(ws.clone(), |_, _| {}).unwrap();

        let main_code = concat!(
            "from helpers import Greeter, make_greeting\n",
            "\n",
            "def run(count):\n",
            "    local_val = count + 1\n",
            "    g = Greeter()\n",
            "    g.say_hi()\n",
            "    make_greeting()\n",
            "    return local_val\n",
        );
        host.update_document(10, Some(ws.join("main.py")), 1, Arc::from(main_code));

        // 1. Local variable -> definition inside `run`.
        let local_use = main_code.rfind("local_val").unwrap() + 2;
        let loc_local = host.goto_definition(10, local_use).unwrap();
        assert_eq!(loc_local.doc_id, Some(10));
        assert_eq!(loc_local.line, 3);

        // 2. Imported function -> `helpers.py` line 4.
        let fn_use = main_code.rfind("make_greeting").unwrap() + 3;
        let loc_fn = host.goto_definition(10, fn_use).unwrap();
        assert_eq!(loc_fn.path, Some(normalize_path(&helpers_path)));
        assert_eq!(loc_fn.line, 4);

        // 3. Method on constructor-inferred variable `g.say_hi()` -> `helpers.py` line 1.
        let method_use = main_code.rfind("say_hi").unwrap() + 2;
        let loc_method = host.goto_definition(10, method_use).unwrap();
        assert_eq!(loc_method.path, Some(normalize_path(&helpers_path)));
        assert_eq!(loc_method.line, 1);

        drop(host);
        let _ = fs::remove_dir_all(&ws);
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn goto_definition_resolves_unsaved_symbols_at_identifier_boundaries() {
        let mut host = AnalysisHost::new();
        let source = concat!(
            "def greet(name):\n",
            "    return name\n",
            "\n",
            "class Greeter:\n",
            "    pass\n",
            "\n",
            "print(greet(\"Python\"))\n",
            "Greeter()\n",
        );
        host.update_document(41, None, 1, Arc::from(source));

        let greet_use = source.rfind("greet").unwrap();
        for cursor_byte in [greet_use, greet_use + 2, greet_use + "greet".len()] {
            let location = host.goto_definition(41, cursor_byte).unwrap();
            assert_eq!(location.doc_id, Some(41));
            assert_eq!(location.path, None);
            assert_eq!((location.line, location.col), (0, 4));
        }

        let class_use = source.rfind("Greeter").unwrap();
        for cursor_byte in [class_use, class_use + 3, class_use + "Greeter".len()] {
            let location = host.goto_definition(41, cursor_byte).unwrap();
            assert_eq!(location.doc_id, Some(41));
            assert_eq!(location.path, None);
            assert_eq!((location.line, location.col), (3, 6));
        }
    }

    #[test]
    fn goto_definition_matches_open_documents_with_normalized_windows_paths() {
        let ws = make_temp_dir("goto_windows_paths");
        let cache = make_temp_dir("goto_windows_paths_cache");
        let main_path = ws.join("main.py");
        let helper_path = ws.join("helpers.py");
        let main_code = "from helpers import external_func\nexternal_func()\n";
        let helper_code = "def external_func():\n    return 7\n";
        fs::write(&main_path, main_code).unwrap();
        fs::write(&helper_path, helper_code).unwrap();

        let mut host = AnalysisHost::with_cache_dir(cache.clone());
        host.open_workspace(ws.clone(), |_, _| {}).unwrap();
        host.update_document(
            51,
            Some(alternate_path(&main_path)),
            1,
            Arc::from(main_code),
        );
        host.update_document(
            52,
            Some(alternate_path(&helper_path)),
            1,
            Arc::from(helper_code),
        );

        let use_byte = main_code.rfind("external_func").unwrap() + 4;
        let location = host.goto_definition(51, use_byte).unwrap();
        assert_eq!(location.doc_id, Some(52));
        assert_eq!(location.path, Some(normalize_path(&helper_path)));
        assert_eq!((location.line, location.col), (0, 4));

        drop(host);
        let _ = fs::remove_dir_all(&ws);
        let _ = fs::remove_dir_all(&cache);
    }

    fn alternate_path(path: &Path) -> PathBuf {
        #[cfg(windows)]
        {
            let path = path.to_string_lossy().replace('/', "\\");
            if path.starts_with(r"\\?\") {
                PathBuf::from(path)
            } else {
                PathBuf::from(format!(r"\\?\{path}"))
            }
        }
        #[cfg(not(windows))]
        {
            path.to_path_buf()
        }
    }

    #[test]
    fn incomplete_dot_access_still_provides_completions_and_diagnostics() {
        let mut host = AnalysisHost::new();
        let code = concat!(
            "class Engine:\n",
            "    def start(self):\n",
            "        self.running = True\n",
            "    def check(self):\n",
            "        self.\n",
        );
        let diags = host.update_document(5, None, 1, Arc::from(code));
        assert!(!diags.is_empty());

        let cursor = code.find("self.").unwrap() + "self.".len();
        let list = host.completions(5, 1, 1, cursor, false);
        let labels: Vec<&str> = list.items.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.contains(&"start"));
        assert!(labels.contains(&"running"));
        assert!(labels.contains(&"check"));
    }

    #[test]
    fn quick_open_searches_files_workspace_symbols_and_document_outline() {
        let ws = make_temp_dir("quick_open_ws");
        let cache = make_temp_dir("quick_open_cache");
        fs::create_dir_all(ws.join("pkg")).unwrap();
        let helpers_path = ws.join("pkg/helpers.py");
        let app_path = ws.join("app.py");
        let config_path = ws.join("pyproject.toml");
        fs::write(
            &helpers_path,
            "TOP_CONST = 42\n\nclass DataService:\n    def load_items(self, limit: int):\n        local_tmp = limit\n        return local_tmp\n",
        )
        .unwrap();
        fs::write(&app_path, "def main():\n    pass\n").unwrap();
        fs::write(&config_path, "[project]\nname = 'demo'\n").unwrap();

        let mut host = AnalysisHost::with_cache_dir(cache.clone());
        host.open_workspace(ws.clone(), |_, _| {}).unwrap();

        // 1. search_files: empty query prioritizes recent files first.
        let recent = vec![config_path.clone(), helpers_path.clone()];
        let empty_files = host.search_files("", &recent);
        assert_eq!(empty_files[0].title, "pyproject.toml");
        assert_eq!(empty_files[1].title, "helpers.py");

        // Fuzzy filename match highlights characters inside `title`.
        let matched_files = host.search_files("hlp", &recent);
        assert_eq!(matched_files[0].title, "helpers.py");
        assert_eq!(matched_files[0].match_indices, vec![0, 2, 3]);

        // 2. search_workspace_symbols: finds shard class/method/top-level var, excludes local_tmp.
        let ws_syms = host.search_workspace_symbols("load");
        assert!(ws_syms
            .iter()
            .any(|item| item.title == "load_items" && item.subtitle.contains("DataService")));
        assert!(host.search_workspace_symbols("local_tmp").is_empty());
        assert!(host
            .search_workspace_symbols("TOP_CONST")
            .iter()
            .any(|item| item.title == "TOP_CONST"));

        // Unsaved open document overlay appears immediately and overrides stale shard lines.
        let unsaved = "class BrandNew:\n    def run_now(self):\n        pass\n";
        host.update_document(99, None, 1, Arc::from(unsaved));
        let unsaved_hit = host.search_workspace_symbols("BrandNew");
        assert_eq!(unsaved_hit.len(), 1);
        assert_eq!(unsaved_hit[0].doc_id, Some(99));

        // Saved new file gets registered incrementally into workspace catalog.
        let new_file = ws.join("extra.json");
        fs::write(&new_file, "{}").unwrap();
        host.save_document(100, new_file.clone(), 1, Arc::from("{}"));
        assert!(host
            .search_files("extra", &[])
            .iter()
            .any(|i| i.title == "extra.json"));

        // 3. document_symbols: ordered by line number when query is empty, filtered when non-empty.
        let outline = host.document_symbols(99, "");
        let titles: Vec<&str> = outline.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, vec!["BrandNew", "run_now"]);
        assert!(outline[1].subtitle.contains("BrandNew"));

        let filtered = host.document_symbols(99, "rn");
        assert_eq!(filtered[0].title, "run_now");
        assert!(!filtered[0].match_indices.is_empty());

        drop(host);
        let _ = fs::remove_dir_all(&ws);
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn cold_world_supports_imports_aliases_reexports_class_members_and_goto_def() {
        let ws = make_temp_dir("cold_py_ws");
        let cache = make_temp_dir("cold_py_cache");
        let stdlib = make_temp_dir("cold_py_stdlib");
        let site = make_temp_dir("cold_py_site");

        fs::write(stdlib.join("sys.py"), "executable: str = ''\nversion: str = ''\n").unwrap();

        let pkg = site.join("fakepd");
        fs::create_dir_all(pkg.join("core")).unwrap();
        fs::write(
            pkg.join("__init__.py"),
            "from .core.frame import DataFrame\nfrom ._api import *\n",
        )
        .unwrap();
        fs::write(pkg.join("_api.py"), "def read_csv(path: str):\n    return path\n").unwrap();
        fs::create_dir_all(pkg.join("core")).unwrap();
        fs::write(pkg.join("core/__init__.py"), "").unwrap();
        fs::write(
            pkg.join("core/frame.py"),
            concat!(
                "class NDFrame:\n",
                "    def shift(self, periods: int = 1):\n",
                "        return self\n",
                "\n",
                "class DataFrame(NDFrame):\n",
                "    def __init__(self, data=None):\n",
                "        self.columns = []\n",
                "    def dropna(self):\n",
                "        return self\n",
                "    def head(self, n: int = 5):\n",
                "        return self\n",
            ),
        )
        .unwrap();

        let mut host = AnalysisHost::with_cache_dir(cache.clone());
        host.open_workspace(ws.clone(), |_, _| {}).unwrap();
        host.set_interpreter(InterpreterEnv {
            python_path: PathBuf::from("python"),
            version: "3.12".to_owned(),
            is_venv: true,
            stdlib_dir: Some(stdlib.clone()),
            site_packages_dirs: vec![site.clone()],
        });

        let cancel = std::sync::atomic::AtomicBool::new(false);
        let std_shard = ide_index::load_or_build_stdlib_shard(
            &cache.join("cold"),
            "3.12",
            &stdlib,
            extract_cold_file_symbols,
            &cancel,
        )
        .unwrap()
        .unwrap();
        host.install_cold_shard(PackageKey::Stdlib, std_shard);
        let pkg_spec = host
            .cold_store
            .as_ref()
            .unwrap()
            .package_spec("fakepd")
            .unwrap()
            .clone();
        let pkg_shard = ide_index::load_or_build_package_shard(
            &cache.join("cold"),
            &pkg_spec,
            extract_cold_file_symbols,
            &cancel,
        )
        .unwrap()
        .unwrap();
        host.install_cold_shard(PackageKey::Package("fakepd".to_owned()), pkg_shard);

        let code = concat!(
            "import sys\n",
            "import fakepd as pd\n",
            "from fakepd import \n",
            "import fa\n",
            "df = pd.DataFrame()\n",
            "pd.\n",
            "df.\n",
            "pd.DataFrame\n",
            "df.dropna\n",
            "sys.executable\n",
        );
        host.update_document(1, Some(ws.join("main.py")), 1, Arc::from(code));

        // 1. `from fakepd import ` -> suggests re-exported DataFrame + star-reexported read_csv + core submodule.
        let from_cursor = code.find("from fakepd import ").unwrap() + "from fakepd import ".len();
        let from_items: Vec<String> = host
            .completions(1, 1, 1, from_cursor, true)
            .items
            .into_iter()
            .map(|i| i.label)
            .collect();
        assert!(from_items.contains(&"DataFrame".to_owned()));
        assert!(from_items.contains(&"read_csv".to_owned()));
        assert!(from_items.contains(&"core".to_owned()));

        // 2. `import fa` -> suggests installed package `fakepd`.
        let imp_cursor = code.find("import fa").unwrap() + "import fa".len();
        let imp_items: Vec<String> = host
            .completions(1, 1, 2, imp_cursor, true)
            .items
            .into_iter()
            .map(|i| i.label)
            .collect();
        assert!(imp_items.contains(&"fakepd".to_owned()));

        // 3. `pd.` alias member completions follow re-exports.
        let pd_dot = code.find("pd.\n").unwrap() + "pd.".len();
        let pd_items: Vec<String> = host
            .completions(1, 1, 3, pd_dot, false)
            .items
            .into_iter()
            .map(|i| i.label)
            .collect();
        assert!(pd_items.contains(&"DataFrame".to_owned()));
        assert!(pd_items.contains(&"read_csv".to_owned()));

        // 4. `df = pd.DataFrame(); df.` resolves class members + `__init__` attrs + base class `shift`.
        let df_dot = code.find("df.\n").unwrap() + "df.".len();
        let df_items: Vec<String> = host
            .completions(1, 1, 4, df_dot, false)
            .items
            .into_iter()
            .map(|i| i.label)
            .collect();
        assert!(df_items.contains(&"dropna".to_owned()));
        assert!(df_items.contains(&"head".to_owned()));
        assert!(df_items.contains(&"columns".to_owned()));
        assert!(df_items.contains(&"shift".to_owned()));

        // 5. Go to Definition through re-export chains & stdlib marks `is_external_library = true`.
        let df_def_use = code.rfind("pd.DataFrame").unwrap() + "pd.Data".len();
        let df_loc = host.goto_definition(1, df_def_use).unwrap();
        assert!(df_loc.is_external_library);
        assert!(df_loc
            .path
            .as_deref()
            .is_some_and(|p| p.ends_with("frame.py")));

        let dropna_use = code.rfind("df.dropna").unwrap() + "df.drop".len();
        let dropna_loc = host.goto_definition(1, dropna_use).unwrap();
        assert!(dropna_loc.is_external_library);
        assert!(dropna_loc
            .path
            .as_deref()
            .is_some_and(|p| p.ends_with("frame.py")));

        let sys_use = code.rfind("sys.executable").unwrap() + "sys.exec".len();
        let sys_loc = host.goto_definition(1, sys_use).unwrap();
        assert!(sys_loc.is_external_library);
        assert!(sys_loc
            .path
            .as_deref()
            .is_some_and(|p| p.ends_with("sys.py")));

        // 6. Quick Open `# Symbols` protects against flooding with cold symbols.
        assert!(host.search_workspace_symbols("dr").is_empty());

        drop(host);
        let _ = fs::remove_dir_all(&ws);
        let _ = fs::remove_dir_all(&cache);
        let _ = fs::remove_dir_all(&stdlib);
        let _ = fs::remove_dir_all(&site);
    }

    #[test]
    fn persian_utf8_diagnostics_completions_goto_and_clearing() {
        let mut host = AnalysisHost::new();
        // Includes leading Persian char `ی`, `ک`, Persian comments/strings, escaped `\ی`, emoji, and CRLF.
        let broken = concat!(
            "# سلام کتابخانه  # noqa\r\n",
            "ی\r\n",
            "def محاسبه_سود(مقدار):\r\n",
            "    متن = \"ی ک 🚀\\ی\"\r\n",
            "    return متن\r\n",
            "\r\n",
            "def show():\r\n",
            "    print(\"سلام\")\r\n",
            "    ی = محاسبه_سود(1)\r\n",
            "    return ی\r\n",
        );
        let diags = host.update_document(77, None, 1, Arc::from(broken));
        assert!(
            diags.iter().any(|d| d.line == 1 && d.code.as_deref() == Some("F821")),
            "expected F821 for stray `ی` on line 2 without panicking, got: {diags:?}"
        );

        // Fix the error and confirm diagnostics clear completely to empty (`[]`).
        let fixed_clean = concat!(
            "# سلام کتابخانه\r\n",
            "def target_fn(val):\r\n",
            "    \"\"\"توضیحات فارسی 🚀\"\"\"\r\n",
            "    label = \"ی ک \\ی\"\r\n",
            "    return f\"{label}: {val}\"\r\n",
            "\r\n",
            "def caller():\r\n",
            "    x = \"سلام\"  # فارسی\r\n",
            "    return target_fn(x)\r\n",
        );
        let cleared = host.update_document(77, None, 2, Arc::from(fixed_clean));
        assert!(
            cleared.is_empty(),
            "expected diagnostics to clear to empty after fixing Persian file, got: {cleared:?}"
        );

        // Autocomplete & Go to Definition on a buffer with Persian text, emoji, and CRLF.
        let with_prefix = format!("{fixed_clean}    ta\r\n");
        host.update_document(77, None, 3, Arc::from(with_prefix.as_str()));
        let comp_cursor = with_prefix.rfind("ta").unwrap() + 2;
        let list = host.completions(77, 3, 1, comp_cursor, true);
        assert!(
            list.items.iter().any(|i| i.label == "target_fn"),
            "expected target_fn completion, got: {:?}",
            list.items
        );

        let goto_cursor = with_prefix.rfind("target_fn").unwrap() + 3;
        let loc = host.goto_definition(77, goto_cursor).expect("goto target_fn");
        assert_eq!(loc.doc_id, Some(77));
        assert_eq!(loc.line, 1);
    }
}
