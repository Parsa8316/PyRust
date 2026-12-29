mod completions;
mod diagnostics;
mod extract;
mod goto_definition;
mod parser;
mod quick_open;

use extract::{extract_file, FileExtraction};
use ide_core::{CompletionList, DefinitionLocation, Diagnostic, QuickOpenItem};
use ide_index::{module_name_from_rel_path, RawSymbol, SymbolId, SymbolKind, WorkspaceIndex};
use parser::{parse_ephemeral, ParsedDocument};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Extracts compact symbol records for disk-backed indexing (`ide-index`).
pub fn extract_file_symbols(_path: &Path, module_name: &str, source: &str) -> Vec<RawSymbol> {
    parse_ephemeral(source, |doc| extract_file(doc, module_name).symbols).unwrap_or_default()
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
    pub(crate) index: Option<WorkspaceIndex>,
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
            index: None,
            open_docs: HashMap::new(),
            path_to_open_doc: HashMap::new(),
            saved_overrides: HashMap::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_cache_dir(cache_dir: PathBuf) -> Self {
        Self {
            cache_dir_override: Some(cache_dir),
            ..Self::new()
        }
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
        let diags = diagnostics::collect_syntax_diagnostics(&parsed, Some(doc_id), path.as_deref());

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
        DefinitionLocation {
            doc_id,
            path: Some(path),
            line,
            col,
        }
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
}
