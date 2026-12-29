use crate::schema::{
    ArchivedIndexShard, ClassBaseRecord, FileEntry, FileId, IndexShard, NameId, RawFileExtraction,
    ReexportRecord, StringTableBuilder, SymbolId, SymbolKind, SymbolRecord,
};
use crate::shard::{
    cleanup_named_shards, list_named_shards, normalize_root_string, write_named_shard, MappedShard,
};
use crate::walk::{module_name_from_rel_path, read_text_if_non_binary};
use rayon::prelude::*;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

const MAX_COLD_FILE_BYTES: u64 = 1_536 * 1024;
const COLD_NOISE_DIRS: &[&str] = &[
    "tests",
    "test",
    "testing",
    "benchmarks",
    "benchmark",
    "docs",
    "doc",
    "examples",
    "example",
    "__pycache__",
    "node_modules",
];
const STDLIB_SKIP_DIRS: &[&str] = &[
    "site-packages",
    "dist-packages",
    "idlelib",
    "turtledemo",
    "ensurepip",
    "lib2to3",
];

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PackageKey {
    Stdlib,
    Package(String),
}

impl PackageKey {
    pub fn display_name(&self) -> &str {
        match self {
            Self::Stdlib => "stdlib",
            Self::Package(name) => name.as_str(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColdSymbolView {
    pub id: SymbolId,
    pub package_key: PackageKey,
    pub name: String,
    pub kind: SymbolKind,
    pub parent_name: Option<String>,
    pub file_path: PathBuf,
    pub line: u32,
    pub col: u32,
    pub sig_preview: Option<String>,
    pub doc_span: Option<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReexportView {
    pub exported_name: String,
    pub target_module: String,
    pub target_name: Option<String>,
    pub is_from: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleExports {
    pub package_key: PackageKey,
    pub file_path: PathBuf,
    pub symbols: Vec<ColdSymbolView>,
    pub reexports: Vec<ReexportView>,
    pub all_exports: Vec<String>,
}

/// Disk discovery metadata for one installed third-party package (plus optional PEP 561 stubs).
#[derive(Debug, Clone)]
pub struct InstalledPackageSpec {
    pub name: String,
    pub runtime_dir: Option<PathBuf>,
    pub runtime_file: Option<PathBuf>,
    pub stubs_dir: Option<PathBuf>,
    pub stubs_file: Option<PathBuf>,
    pub dist_info_dir: Option<PathBuf>,
}

#[derive(Debug, Clone)]
struct ColdSourceFile {
    path: PathBuf,
    /// Stored in `FileEntry.path`: absolute path when merging across directories, else relative.
    stored_path: String,
    module_name: String,
    mtime_secs: u64,
    size: u64,
}

/// Cold World disk-backed shard store (`stdlib` + per-package `.pyidx` shards).
pub struct ColdIndexStore {
    cache_dir: PathBuf,
    python_version: String,
    stdlib_dir: Option<PathBuf>,
    site_packages_dirs: Vec<PathBuf>,
    normalized_lib_roots: Vec<String>,
    stdlib_shard: Option<MappedShard>,
    package_shards: HashMap<String, MappedShard>,
    installed_packages: HashMap<String, InstalledPackageSpec>,
}

impl ColdIndexStore {
    pub fn new(
        cache_dir: PathBuf,
        python_version: String,
        stdlib_dir: Option<PathBuf>,
        site_packages_dirs: Vec<PathBuf>,
    ) -> Self {
        let mut normalized_lib_roots = Vec::new();
        if let Some(ref std_dir) = stdlib_dir {
            normalized_lib_roots.push(normalize_root_string(std_dir));
        }
        for sp in &site_packages_dirs {
            normalized_lib_roots.push(normalize_root_string(sp));
        }
        let installed_packages = discover_installed_packages(&site_packages_dirs);
        Self {
            cache_dir,
            python_version,
            stdlib_dir,
            site_packages_dirs,
            normalized_lib_roots,
            stdlib_shard: None,
            package_shards: HashMap::new(),
            installed_packages,
        }
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    pub fn python_version(&self) -> &str {
        &self.python_version
    }

    pub fn stdlib_dir(&self) -> Option<&Path> {
        self.stdlib_dir.as_deref()
    }

    pub fn site_packages_dirs(&self) -> &[PathBuf] {
        &self.site_packages_dirs
    }

    pub fn is_stdlib_loaded(&self) -> bool {
        self.stdlib_shard.is_some()
    }

    pub fn has_package_loaded(&self, pkg: &str) -> bool {
        self.package_shards.contains_key(pkg)
    }

    pub fn has_installed_package(&self, pkg: &str) -> bool {
        self.installed_packages.contains_key(pkg)
    }

    pub fn package_spec(&self, pkg: &str) -> Option<&InstalledPackageSpec> {
        self.installed_packages.get(pkg)
    }

    pub fn installed_package_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.installed_packages.keys().cloned().collect();
        names.sort();
        names
    }

    pub fn loaded_package_count(&self) -> usize {
        self.package_shards.len()
    }

    /// Returns `true` if `path` lies inside the active interpreter's `stdlib` or `site-packages`.
    pub fn is_external_library_path(&self, path: &Path) -> bool {
        let norm = normalize_root_string(path);
        self.normalized_lib_roots.iter().any(|root| {
            norm == *root
                || norm
                    .strip_prefix(root.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    }

    /// Installs a pre-built/loaded shard (built on a background worker thread) into this store.
    /// Drops any previous shard mapping for the same key first (Windows-safe).
    pub fn install_shard(&mut self, key: PackageKey, shard: MappedShard) {
        match key {
            PackageKey::Stdlib => {
                let keep = shard.path().to_path_buf();
                let old = self.stdlib_shard.replace(shard);
                drop(old);
                let prefix = stdlib_shard_prefix(&self.python_version);
                cleanup_named_shards(&self.cache_dir, &prefix, Some(&keep));
            }
            PackageKey::Package(pkg) => {
                let keep = shard.path().to_path_buf();
                let old = self.package_shards.insert(pkg.clone(), shard);
                drop(old);
                let prefix = package_shard_prefix(&pkg);
                cleanup_named_shards(&self.cache_dir.join("pkgs"), &prefix, Some(&keep));
            }
        }
    }

    pub fn unload_all(&mut self) {
        self.stdlib_shard = None;
        self.package_shards.clear();
    }

    /// Loads from cache or builds the `stdlib` shard synchronously (used in tests or direct calls).
    pub fn ensure_stdlib_indexed<F>(&mut self, extract: F) -> io::Result<bool>
    where
        F: Fn(&Path, &str, &str) -> RawFileExtraction + Sync,
    {
        if self.stdlib_shard.is_some() {
            return Ok(false);
        }
        let Some(stdlib_dir) = self.stdlib_dir.clone() else {
            return Ok(false);
        };
        let cancel = AtomicBool::new(false);
        let Some(mapped) = load_or_build_stdlib_shard(
            &self.cache_dir,
            &self.python_version,
            &stdlib_dir,
            extract,
            &cancel,
        )?
        else {
            return Ok(false);
        };
        self.install_shard(PackageKey::Stdlib, mapped);
        Ok(true)
    }

    /// Loads from cache or builds a single package shard synchronously.
    pub fn ensure_package_indexed<F>(&mut self, pkg: &str, extract: F) -> io::Result<bool>
    where
        F: Fn(&Path, &str, &str) -> RawFileExtraction + Sync,
    {
        if self.package_shards.contains_key(pkg) {
            return Ok(false);
        }
        let Some(spec) = self.installed_packages.get(pkg).cloned() else {
            return Ok(false);
        };
        let cancel = AtomicBool::new(false);
        let Some(mapped) = load_or_build_package_shard(&self.cache_dir, &spec, extract, &cancel)?
        else {
            return Ok(false);
        };
        self.install_shard(PackageKey::Package(pkg.to_owned()), mapped);
        Ok(true)
    }

    pub fn list_top_level_modules(&self, prefix: &str) -> Vec<String> {
        let lower = prefix.to_ascii_lowercase();
        let mut out = BTreeSet::new();

        for name in self.installed_packages.keys() {
            if lower.is_empty() || name.to_ascii_lowercase().starts_with(&lower) {
                out.insert(name.clone());
            }
        }
        if let Some(shard) = &self.stdlib_shard {
            let archived = shard.archived();
            for entry in archived.module_files.iter() {
                let mod_name = archived.strings.get_str(NameId(entry.0 .0.to_native()));
                if mod_name.is_empty() || mod_name.contains('.') {
                    continue;
                }
                if mod_name.starts_with('_') && !prefix.starts_with('_') {
                    continue;
                }
                if lower.is_empty() || mod_name.to_ascii_lowercase().starts_with(&lower) {
                    out.insert(mod_name.to_owned());
                }
            }
        }

        out.into_iter().collect()
    }

    pub fn list_submodules(&self, parent_module: &str, prefix: &str) -> Vec<String> {
        let parent_dot = format!("{parent_module}.");
        let lower = prefix.to_ascii_lowercase();
        let mut out = BTreeSet::new();

        for (_, shard) in self.candidate_shards_for_module(parent_module) {
            let archived = shard.archived();
            let start = archived.module_files.partition_point(|entry| {
                let name = archived.strings.get_str(NameId(entry.0 .0.to_native()));
                name < parent_dot.as_str()
            });
            for entry in &archived.module_files[start..] {
                let name = archived.strings.get_str(NameId(entry.0 .0.to_native()));
                let Some(rest) = name.strip_prefix(&parent_dot) else {
                    break;
                };
                let direct = rest.split('.').next().unwrap_or(rest);
                if direct.is_empty() {
                    continue;
                }
                if direct.starts_with('_') && !prefix.starts_with('_') {
                    continue;
                }
                if lower.is_empty() || direct.to_ascii_lowercase().starts_with(&lower) {
                    out.insert(direct.to_owned());
                }
            }
        }

        out.into_iter().collect()
    }

    pub fn resolve_module(&self, dotted_name: &str) -> Option<(PackageKey, FileId, PathBuf)> {
        if dotted_name.is_empty() {
            return None;
        }
        for (key, shard) in self.candidate_shards_for_module(dotted_name) {
            let archived = shard.archived();
            if let Some(file_id) = find_module_file_id(archived, dotted_name) {
                if let Some(path) = shard_file_path(archived, file_id) {
                    return Some((key, file_id, path));
                }
            }
        }
        None
    }

    pub fn module_exports(&self, dotted_name: &str) -> Option<ModuleExports> {
        if dotted_name.is_empty() {
            return None;
        }
        for (key, shard) in self.candidate_shards_for_module(dotted_name) {
            let archived = shard.archived();
            let Some(file_id) = find_module_file_id(archived, dotted_name) else {
                continue;
            };
            let file_path = shard_file_path(archived, file_id)?;

            let mut symbols = Vec::new();
            if let Some(range) = archived.file_symbol_ranges.get(file_id.0 as usize) {
                let s = range.0.to_native() as usize;
                let e = range.1.to_native() as usize;
                if let Some(slice) = archived.symbols.get(s..e) {
                    for rec in slice {
                        if rec.parent.is_some() {
                            continue;
                        }
                        let kind = SymbolKind::from_archived(&rec.kind);
                        if kind == SymbolKind::Module {
                            continue;
                        }
                        symbols.push(materialize_cold_symbol(&key, archived, rec));
                    }
                }
            }

            let mut reexports = Vec::new();
            if let Some(range) = archived.file_reexport_ranges.get(file_id.0 as usize) {
                let s = range.0.to_native() as usize;
                let e = range.1.to_native() as usize;
                if let Some(slice) = archived.reexports.get(s..e) {
                    for rec in slice {
                        reexports.push(ReexportView {
                            exported_name: archived
                                .strings
                                .get_str(NameId(rec.exported_name.0.to_native()))
                                .to_owned(),
                            target_module: archived
                                .strings
                                .get_str(NameId(rec.target_module.0.to_native()))
                                .to_owned(),
                            target_name: rec.target_name.as_ref().map(|nid| {
                                archived
                                    .strings
                                    .get_str(NameId(nid.0.to_native()))
                                    .to_owned()
                            }),
                            is_from: rec.is_from,
                        });
                    }
                }
            }

            let mut all_exports = Vec::new();
            if let Some(range) = archived.file_all_ranges.get(file_id.0 as usize) {
                let s = range.0.to_native() as usize;
                let e = range.1.to_native() as usize;
                if let Some(slice) = archived.all_exports.get(s..e) {
                    for nid in slice {
                        all_exports.push(
                            archived
                                .strings
                                .get_str(NameId(nid.0.to_native()))
                                .to_owned(),
                        );
                    }
                }
            }

            return Some(ModuleExports {
                package_key: key,
                file_path,
                symbols,
                reexports,
                all_exports,
            });
        }
        None
    }

    pub fn find_class_in_module(
        &self,
        dotted_module: &str,
        class_name: &str,
    ) -> Option<(PackageKey, ColdSymbolView)> {
        let (key, shard) = self
            .candidate_shards_for_module(dotted_module)
            .into_iter()
            .find(|(_, s)| find_module_file_id(s.archived(), dotted_module).is_some())?;
        let archived = shard.archived();
        let file_id = find_module_file_id(archived, dotted_module)?;
        let range = archived.file_symbol_ranges.get(file_id.0 as usize)?;
        let s = range.0.to_native() as usize;
        let e = range.1.to_native() as usize;
        let slice = archived.symbols.get(s..e)?;
        let rec = slice.iter().find(|rec| {
            SymbolKind::from_archived(&rec.kind) == SymbolKind::Class
                && archived.strings.get_str(NameId(rec.name.0.to_native())) == class_name
        })?;
        let sym = materialize_cold_symbol(&key, archived, rec);
        Some((key, sym))
    }

    /// Resolves methods and class attributes for `class_name` within `pkg_key`'s shard,
    /// including base classes defined in the same shard (up to depth 6).
    pub fn class_members(&self, pkg_key: &PackageKey, class_name: &str) -> Vec<ColdSymbolView> {
        let Some(shard) = self.shard_for_key(pkg_key) else {
            return Vec::new();
        };
        let archived = shard.archived();
        let mut results = Vec::new();
        let mut seen_members = HashSet::new();
        let mut visited_classes = HashSet::new();
        collect_shard_class_members(
            pkg_key,
            archived,
            class_name,
            &mut visited_classes,
            &mut seen_members,
            &mut results,
        );
        results
    }

    /// Bounded prefix lookup across loaded cold shards.
    pub fn lookup_symbol_prefix(&self, prefix: &str, limit: usize) -> Vec<ColdSymbolView> {
        if limit == 0 || prefix.is_empty() {
            return Vec::new();
        }
        let prefix_lower = prefix.to_ascii_lowercase();
        let mut results = Vec::new();
        let mut seen = HashSet::new();

        for (key, shard) in self.all_loaded_shards() {
            if results.len() >= limit {
                break;
            }
            let archived = shard.archived();
            let sorted = &archived.name_sorted_symbols;
            let start = sorted.partition_point(|sym_id| {
                let Some(rec) = archived.symbols.get(sym_id.0.to_native() as usize) else {
                    return false;
                };
                let name = archived.strings.get_str(NameId(rec.name.0.to_native()));
                name.to_ascii_lowercase() < prefix_lower
            });
            for sym_id in &sorted[start..] {
                let Some(rec) = archived.symbols.get(sym_id.0.to_native() as usize) else {
                    continue;
                };
                let name = archived.strings.get_str(NameId(rec.name.0.to_native()));
                if !name.to_ascii_lowercase().starts_with(&prefix_lower) {
                    break;
                }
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
                let dedup = (name.to_owned(), kind, key.display_name().to_owned());
                if !seen.insert(dedup) {
                    continue;
                }
                results.push(materialize_cold_symbol(&key, archived, rec));
                if results.len() >= limit {
                    break;
                }
            }
        }
        results
    }

    /// Visits symbols directly from loaded cold shards with zero per-symbol heap allocation.
    pub fn visit_symbol_candidates<F>(&self, mut f: F)
    where
        F: FnMut(&PackageKey, &str, SymbolKind, &Path, Option<&str>, Option<&str>, u32, u32),
    {
        for (key, shard) in self.all_loaded_shards() {
            let archived = shard.archived();
            let root = Path::new(archived.root_path.as_str());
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
                let file_id = FileId(rec.file.0.to_native());
                let Some(file_entry) = archived.files.get(file_id.0 as usize) else {
                    continue;
                };
                let rel = archived.strings.get_str(NameId(file_entry.path.0.to_native()));
                let file_path = if Path::new(rel).is_absolute() {
                    PathBuf::from(rel)
                } else {
                    root.join(rel)
                };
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
                    &key,
                    name,
                    kind,
                    &file_path,
                    parent_name,
                    sig_preview,
                    rec.line.to_native(),
                    rec.col.to_native(),
                );
            }
        }
    }

    fn shard_for_key(&self, key: &PackageKey) -> Option<&MappedShard> {
        match key {
            PackageKey::Stdlib => self.stdlib_shard.as_ref(),
            PackageKey::Package(name) => self.package_shards.get(name),
        }
    }

    fn candidate_shards_for_module(&self, dotted_name: &str) -> Vec<(PackageKey, &MappedShard)> {
        let top = dotted_name.split('.').next().unwrap_or(dotted_name);
        let mut out = Vec::new();
        if let Some(pkg_shard) = self.package_shards.get(top) {
            out.push((PackageKey::Package(top.to_owned()), pkg_shard));
        }
        if let Some(std_shard) = &self.stdlib_shard {
            out.push((PackageKey::Stdlib, std_shard));
        }
        out
    }

    fn all_loaded_shards(&self) -> Vec<(PackageKey, &MappedShard)> {
        let mut out = Vec::with_capacity(self.package_shards.len() + 1);
        for (name, shard) in &self.package_shards {
            out.push((PackageKey::Package(name.clone()), shard));
        }
        if let Some(std_shard) = &self.stdlib_shard {
            out.push((PackageKey::Stdlib, std_shard));
        }
        out
    }
}

/// Loads a cached `stdlib` shard or builds it cleanly into a new versioned file on disk.
pub fn load_or_build_stdlib_shard<F>(
    cache_dir: &Path,
    python_version: &str,
    stdlib_dir: &Path,
    extract: F,
    cancel: &AtomicBool,
) -> io::Result<Option<MappedShard>>
where
    F: Fn(&Path, &str, &str) -> RawFileExtraction + Sync,
{
    if cancel.load(Ordering::Relaxed) || !stdlib_dir.is_dir() {
        return Ok(None);
    }
    let root_norm = normalize_root_string(stdlib_dir);
    let fp = fingerprint_dir_shallow("stdlib", python_version, stdlib_dir);
    let prefix = stdlib_shard_prefix(python_version);
    let fp_prefix = format!("{prefix}{fp:016x}-");

    if let Some(cached) = try_load_cold_cached(cache_dir, &fp_prefix, &root_norm) {
        return Ok(Some(cached));
    }

    let files = collect_cold_dir_files(stdlib_dir, stdlib_dir, None, true);
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let shard = build_cold_index_shard(&root_norm, &files, extract, cancel);
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let new_path = write_named_shard(cache_dir, &fp_prefix, &shard)?;
    let mapped = MappedShard::open_and_validate(&new_path, Some(&root_norm))
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    Ok(Some(mapped))
}

/// Loads a cached per-package shard or builds it cleanly into a new versioned file on disk.
pub fn load_or_build_package_shard<F>(
    cache_dir: &Path,
    spec: &InstalledPackageSpec,
    extract: F,
    cancel: &AtomicBool,
) -> io::Result<Option<MappedShard>>
where
    F: Fn(&Path, &str, &str) -> RawFileExtraction + Sync,
{
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let pkgs_dir = cache_dir.join("pkgs");
    let root_hint = spec
        .runtime_dir
        .as_deref()
        .or(spec.stubs_dir.as_deref())
        .or(spec.runtime_file.as_deref())
        .or(spec.stubs_file.as_deref())
        .and_then(|p| p.parent())
        .unwrap_or(cache_dir);
    let root_norm = normalize_root_string(root_hint);
    let fp = compute_package_fingerprint(spec);
    let prefix = package_shard_prefix(&spec.name);
    let fp_prefix = format!("{prefix}{fp:016x}-");

    if let Some(cached) = try_load_cold_cached(&pkgs_dir, &fp_prefix, &root_norm) {
        return Ok(Some(cached));
    }

    let files = collect_package_source_files(spec, root_hint);
    if files.is_empty() || cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let shard = build_cold_index_shard(&root_norm, &files, extract, cancel);
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let new_path = write_named_shard(&pkgs_dir, &fp_prefix, &shard)?;
    let mapped = MappedShard::open_and_validate(&new_path, Some(&root_norm))
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    Ok(Some(mapped))
}

fn try_load_cold_cached(cache_dir: &Path, fp_prefix: &str, expected_root: &str) -> Option<MappedShard> {
    for candidate in list_named_shards(cache_dir, fp_prefix) {
        match MappedShard::open_and_validate(&candidate, Some(expected_root)) {
            Ok(mapped) => return Some(mapped),
            Err(_) => {
                let _ = fs::remove_file(&candidate);
            }
        }
    }
    None
}

fn build_cold_index_shard<F>(
    root_norm: &str,
    files: &[ColdSourceFile],
    extract: F,
    cancel: &AtomicBool,
) -> IndexShard
where
    F: Fn(&Path, &str, &str) -> RawFileExtraction + Sync,
{
    let extracted_per_file: Vec<RawFileExtraction> = files
        .par_iter()
        .map(|fp| {
            if cancel.load(Ordering::Relaxed) {
                return RawFileExtraction::default();
            }
            match read_text_if_non_binary(&fp.path) {
                Some(source) => extract(&fp.path, &fp.module_name, &source),
                None => RawFileExtraction::default(),
            }
        })
        .collect();

    let mut strings = StringTableBuilder::default();
    let mut file_entries = Vec::with_capacity(files.len());
    let mut symbols = Vec::new();
    let mut file_symbol_ranges = Vec::with_capacity(files.len());
    let mut module_files = Vec::with_capacity(files.len());
    let mut reexports = Vec::new();
    let mut file_reexport_ranges = Vec::with_capacity(files.len());
    let mut class_bases = Vec::new();
    let mut all_exports = Vec::new();
    let mut file_all_ranges = Vec::with_capacity(files.len());

    for (file_idx, (fp, raw_ext)) in files.iter().zip(extracted_per_file.into_iter()).enumerate() {
        let file_id = FileId(file_idx as u32);
        let path_id = strings.intern(&fp.stored_path);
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
        let sym_start = base_sym_idx as u32;
        for (local_idx, raw) in raw_ext.symbols.into_iter().enumerate() {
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
        file_symbol_ranges.push((sym_start, symbols.len() as u32));

        let re_start = reexports.len() as u32;
        for re in raw_ext.reexports {
            let exported_name = strings.intern(&re.exported_name);
            let target_module = strings.intern(&re.target_module);
            let target_name = re.target_name.as_deref().map(|s| strings.intern(s));
            reexports.push(ReexportRecord {
                file: file_id,
                exported_name,
                target_module,
                target_name,
                is_from: re.is_from,
            });
        }
        file_reexport_ranges.push((re_start, reexports.len() as u32));

        for (local_cls_idx, base_name) in raw_ext.class_bases {
            let cls_id = SymbolId((base_sym_idx + local_cls_idx) as u32);
            let base_id = strings.intern(&base_name);
            class_bases.push(ClassBaseRecord {
                class_id: cls_id,
                base_name: base_id,
            });
        }

        let all_start = all_exports.len() as u32;
        for name in raw_ext.all_exports {
            all_exports.push(strings.intern(&name));
        }
        file_all_ranges.push((all_start, all_exports.len() as u32));
    }

    let table = strings.finish();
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
    class_bases.sort_by_key(|rec| rec.class_id);

    IndexShard {
        root_path: root_norm.to_owned(),
        strings: table,
        files: file_entries,
        symbols,
        file_symbol_ranges,
        name_sorted_symbols,
        module_files,
        reexports,
        file_reexport_ranges,
        class_bases,
        all_exports,
        file_all_ranges,
    }
}

/// Discovers installed packages across `site-packages` directories (top-level entries only).
pub fn discover_installed_packages(site_packages_dirs: &[PathBuf]) -> HashMap<String, InstalledPackageSpec> {
    let mut packages: HashMap<String, InstalledPackageSpec> = HashMap::new();
    let mut dist_infos: HashMap<String, PathBuf> = HashMap::new();

    for sp_dir in site_packages_dirs {
        let Ok(read_dir) = fs::read_dir(sp_dir) else {
            continue;
        };
        for entry in read_dir.flatten() {
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            let lower = name.to_ascii_lowercase();

            if ft.is_dir() {
                if lower.ends_with(".dist-info") {
                    let stem = &lower[..lower.len() - ".dist-info".len()];
                    if let Some((pkg_part, _ver)) = stem.split_once('-') {
                        dist_infos.entry(normalize_dist_name(pkg_part)).or_insert(path);
                    }
                    continue;
                }
                if is_cold_noise_dir(&name) {
                    continue;
                }
                if let Some(base) = name.strip_suffix("-stubs") {
                    if !base.is_empty() {
                        let spec = packages.entry(base.to_owned()).or_insert_with(|| {
                            InstalledPackageSpec {
                                name: base.to_owned(),
                                runtime_dir: None,
                                runtime_file: None,
                                stubs_dir: None,
                                stubs_file: None,
                                dist_info_dir: None,
                            }
                        });
                        if spec.stubs_dir.is_none() {
                            spec.stubs_dir = Some(path);
                        }
                    }
                    continue;
                }
                if name.starts_with('_') || name.contains('.') {
                    continue;
                }
                let spec = packages.entry(name.clone()).or_insert_with(|| InstalledPackageSpec {
                    name,
                    runtime_dir: None,
                    runtime_file: None,
                    stubs_dir: None,
                    stubs_file: None,
                    dist_info_dir: None,
                });
                if spec.runtime_dir.is_none() {
                    spec.runtime_dir = Some(path);
                }
            } else if ft.is_file() {
                if let Some(stem) = name.strip_suffix(".pyi") {
                    if is_valid_module_stem(stem) {
                        let spec = packages.entry(stem.to_owned()).or_insert_with(|| {
                            InstalledPackageSpec {
                                name: stem.to_owned(),
                                runtime_dir: None,
                                runtime_file: None,
                                stubs_dir: None,
                                stubs_file: None,
                                dist_info_dir: None,
                            }
                        });
                        if spec.stubs_file.is_none() {
                            spec.stubs_file = Some(path);
                        }
                    }
                } else if let Some(stem) = name.strip_suffix(".py") {
                    if is_valid_module_stem(stem) {
                        let spec = packages.entry(stem.to_owned()).or_insert_with(|| {
                            InstalledPackageSpec {
                                name: stem.to_owned(),
                                runtime_dir: None,
                                runtime_file: None,
                                stubs_dir: None,
                                stubs_file: None,
                                dist_info_dir: None,
                            }
                        });
                        if spec.runtime_file.is_none() {
                            spec.runtime_file = Some(path);
                        }
                    }
                }
            }
        }
    }

    for (pkg_name, spec) in &mut packages {
        let norm = normalize_dist_name(pkg_name);
        if let Some(di) = dist_infos.get(&norm) {
            spec.dist_info_dir = Some(di.clone());
        }
    }

    packages
}

fn collect_package_source_files(spec: &InstalledPackageSpec, root_hint: &Path) -> Vec<ColdSourceFile> {
    let mut covered_modules: HashSet<String> = HashSet::new();
    let mut files: Vec<ColdSourceFile> = Vec::new();

    // 1. Stub files / directories take absolute priority over runtime `.py` files.
    if let Some(stubs_file) = &spec.stubs_file {
        if let Some(cf) = build_single_cold_file(stubs_file, root_hint, &spec.name) {
            covered_modules.insert(cf.module_name.clone());
            files.push(cf);
        }
    }
    if let Some(stubs_dir) = &spec.stubs_dir {
        let base_root = stubs_dir.parent().unwrap_or(root_hint);
        let stub_files = collect_cold_dir_files(stubs_dir, base_root, Some(&spec.name), false);
        for mut cf in stub_files {
            // If stubs live in a different `site-packages` root than runtime, store absolute path.
            if base_root != root_hint {
                cf.stored_path = cf.path.to_string_lossy().replace('\\', "/");
            }
            covered_modules.insert(cf.module_name.clone());
            files.push(cf);
        }
    }

    // 2. Runtime files / directories fill any modules not already covered by stubs.
    if let Some(runtime_file) = &spec.runtime_file {
        if !covered_modules.contains(&spec.name) {
            if let Some(cf) = build_single_cold_file(runtime_file, root_hint, &spec.name) {
                covered_modules.insert(cf.module_name.clone());
                files.push(cf);
            }
        }
    }
    if let Some(runtime_dir) = &spec.runtime_dir {
        let base_root = runtime_dir.parent().unwrap_or(root_hint);
        for mut cf in collect_cold_dir_files(runtime_dir, base_root, None, false) {
            if covered_modules.contains(&cf.module_name) {
                continue;
            }
            if base_root != root_hint {
                cf.stored_path = cf.path.to_string_lossy().replace('\\', "/");
            }
            covered_modules.insert(cf.module_name.clone());
            files.push(cf);
        }
    }

    files.sort_by(|a, b| a.module_name.cmp(&b.module_name).then_with(|| a.stored_path.cmp(&b.stored_path)));
    files
}

fn build_single_cold_file(path: &Path, root_hint: &Path, module_name: &str) -> Option<ColdSourceFile> {
    let meta = fs::metadata(path).ok()?;
    let size = meta.len();
    if size > MAX_COLD_FILE_BYTES {
        return None;
    }
    let mtime_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let stored_path = match path.strip_prefix(root_hint) {
        Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
        Err(_) => path.to_string_lossy().replace('\\', "/"),
    };
    Some(ColdSourceFile {
        path: path.to_path_buf(),
        stored_path,
        module_name: module_name.to_owned(),
        mtime_secs,
        size,
    })
}

/// Walks `walk_root`, applying noise filtering and per-directory `.pyi`-over-`.py` priority.
fn collect_cold_dir_files(
    walk_root: &Path,
    rel_base: &Path,
    module_root_override: Option<&str>,
    is_stdlib: bool,
) -> Vec<ColdSourceFile> {
    let mut results = Vec::new();
    let mut stack = vec![walk_root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };

        // Group `.pyi` and `.py` by stem within this directory so `.pyi` wins cleanly.
        let mut by_stem: HashMap<String, (Option<(PathBuf, u64, u64)>, Option<(PathBuf, u64, u64)>)> =
            HashMap::new();

        for entry in read_dir.flatten() {
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if ft.is_dir() {
                if is_cold_noise_dir(&name) {
                    continue;
                }
                if is_stdlib && STDLIB_SKIP_DIRS.contains(&name.to_ascii_lowercase().as_str()) {
                    continue;
                }
                stack.push(path);
                continue;
            }
            if !ft.is_file() {
                continue;
            }

            let is_pyi = name.ends_with(".pyi");
            let is_py = name.ends_with(".py");
            if !is_pyi && !is_py {
                continue;
            }
            let stem = if is_pyi {
                &name[..name.len() - 4]
            } else {
                &name[..name.len() - 3]
            };
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let size = meta.len();
            if size > MAX_COLD_FILE_BYTES {
                continue;
            }
            let mtime_secs = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);

            let slot = by_stem.entry(stem.to_owned()).or_insert((None, None));
            if is_pyi {
                slot.0 = Some((path, mtime_secs, size));
            } else {
                slot.1 = Some((path, mtime_secs, size));
            }
        }

        for (_, (pyi_opt, py_opt)) in by_stem {
            let Some((path, mtime_secs, size)) = pyi_opt.or(py_opt) else {
                continue;
            };
            let rel = path
                .strip_prefix(rel_base)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");

            let module_name = if let Some(override_root) = module_root_override {
                let inner_rel = path
                    .strip_prefix(walk_root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                let sub_mod = module_name_from_rel_path(&inner_rel);
                if sub_mod.is_empty() {
                    override_root.to_owned()
                } else {
                    format!("{override_root}.{sub_mod}")
                }
            } else {
                module_name_from_rel_path(&rel)
            };

            results.push(ColdSourceFile {
                path,
                stored_path: rel,
                module_name,
                mtime_secs,
                size,
            });
        }
    }

    results.sort_by(|a, b| a.module_name.cmp(&b.module_name).then_with(|| a.stored_path.cmp(&b.stored_path)));
    results
}

fn compute_package_fingerprint(spec: &InstalledPackageSpec) -> u64 {
    let mut crc = crc32fast::Hasher::new();
    let mut fnv: u64 = 0xcbf29ce484222325;
    let mut feed = |bytes: &[u8]| {
        crc.update(bytes);
        for &b in bytes {
            fnv ^= b as u64;
            fnv = fnv.wrapping_mul(0x100000001b3);
        }
    };

    feed(spec.name.as_bytes());
    let mut used_dist_info = false;
    if let Some(di) = &spec.dist_info_dir {
        for meta_name in ["METADATA", "RECORD"] {
            let p = di.join(meta_name);
            if let Ok(meta) = fs::metadata(&p) {
                used_dist_info = true;
                feed(meta_name.as_bytes());
                feed(&meta.len().to_le_bytes());
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                feed(&mtime.to_le_bytes());
            }
        }
    }

    if !used_dist_info {
        for dir in [spec.stubs_dir.as_deref(), spec.runtime_dir.as_deref()]
            .into_iter()
            .flatten()
        {
            feed_shallow_dir_entries(dir, &mut feed);
        }
        for file in [spec.stubs_file.as_deref(), spec.runtime_file.as_deref()]
            .into_iter()
            .flatten()
        {
            if let Ok(meta) = fs::metadata(file) {
                feed(file.to_string_lossy().as_bytes());
                feed(&meta.len().to_le_bytes());
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                feed(&mtime.to_le_bytes());
            }
        }
    } else if spec.stubs_dir.is_some() || spec.stubs_file.is_some() {
        // Mix stubs dir metadata so installing `*-stubs` invalidates the old package shard.
        if let Some(sdir) = &spec.stubs_dir {
            feed(b"stubs_dir");
            feed_shallow_dir_entries(sdir, &mut feed);
        }
        if let Some(sfile) = &spec.stubs_file {
            if let Ok(meta) = fs::metadata(sfile) {
                feed(b"stubs_file");
                feed(&meta.len().to_le_bytes());
            }
        }
    }

    let c = crc.finalize() as u64;
    (c << 32) ^ fnv
}

fn fingerprint_dir_shallow(label: &str, version: &str, dir: &Path) -> u64 {
    let mut crc = crc32fast::Hasher::new();
    let mut fnv: u64 = 0xcbf29ce484222325;
    let mut feed = |bytes: &[u8]| {
        crc.update(bytes);
        for &b in bytes {
            fnv ^= b as u64;
            fnv = fnv.wrapping_mul(0x100000001b3);
        }
    };
    feed(label.as_bytes());
    feed(version.as_bytes());
    feed_shallow_dir_entries(dir, &mut feed);
    let c = crc.finalize() as u64;
    (c << 32) ^ fnv
}

fn feed_shallow_dir_entries(dir: &Path, feed: &mut impl FnMut(&[u8])) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<(String, u64, u64)> = Vec::new();
    let mut count: u64 = 0;
    for entry in read_dir.flatten() {
        count += 1;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".py") || name.ends_with(".pyi") {
            if let Ok(meta) = entry.metadata() {
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                entries.push((name, meta.len(), mtime));
            }
        }
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    feed(&count.to_le_bytes());
    for (name, size, mtime) in entries {
        feed(name.as_bytes());
        feed(&size.to_le_bytes());
        feed(&mtime.to_le_bytes());
    }
}

fn find_module_file_id(archived: &ArchivedIndexShard, dotted_name: &str) -> Option<FileId> {
    let idx = archived
        .module_files
        .binary_search_by(|entry| {
            let name = archived.strings.get_str(NameId(entry.0 .0.to_native()));
            name.cmp(dotted_name)
        })
        .ok()?;
    Some(FileId(archived.module_files[idx].1 .0.to_native()))
}

fn shard_file_path(archived: &ArchivedIndexShard, file_id: FileId) -> Option<PathBuf> {
    let entry = archived.files.get(file_id.0 as usize)?;
    let rel = archived.strings.get_str(NameId(entry.path.0.to_native()));
    if Path::new(rel).is_absolute() {
        Some(PathBuf::from(rel))
    } else {
        Some(Path::new(archived.root_path.as_str()).join(rel))
    }
}

fn materialize_cold_symbol(
    key: &PackageKey,
    archived: &ArchivedIndexShard,
    rec: &crate::schema::ArchivedSymbolRecord,
) -> ColdSymbolView {
    let file_id = FileId(rec.file.0.to_native());
    let file_path = shard_file_path(archived, file_id).unwrap_or_default();
    let parent_name = rec.parent.as_ref().and_then(|pid| {
        archived.symbols.get(pid.0.to_native() as usize).map(|p| {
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
    ColdSymbolView {
        id: SymbolId(rec.id.0.to_native()),
        package_key: key.clone(),
        name: archived
            .strings
            .get_str(NameId(rec.name.0.to_native()))
            .to_owned(),
        kind: SymbolKind::from_archived(&rec.kind),
        parent_name,
        file_path,
        line: rec.line.to_native(),
        col: rec.col.to_native(),
        sig_preview,
        doc_span: rec
            .doc_span
            .as_ref()
            .map(|span| (span.0.to_native(), span.1.to_native())),
    }
}

fn collect_shard_class_members(
    pkg_key: &PackageKey,
    archived: &ArchivedIndexShard,
    class_name: &str,
    visited_classes: &mut HashSet<String>,
    seen_members: &mut HashSet<String>,
    results: &mut Vec<ColdSymbolView>,
) {
    if !visited_classes.insert(class_name.to_owned()) || visited_classes.len() > 6 {
        return;
    }

    let target_lower = class_name.to_ascii_lowercase();
    let sorted = &archived.name_sorted_symbols;
    let start = sorted.partition_point(|sym_id| {
        let Some(rec) = archived.symbols.get(sym_id.0.to_native() as usize) else {
            return false;
        };
        archived
            .strings
            .get_str(NameId(rec.name.0.to_native()))
            .to_ascii_lowercase()
            < target_lower
    });

    let mut matched_class_ids: Vec<(SymbolId, FileId)> = Vec::new();
    for sym_id in &sorted[start..] {
        let Some(rec) = archived.symbols.get(sym_id.0.to_native() as usize) else {
            continue;
        };
        let sym_name = archived.strings.get_str(NameId(rec.name.0.to_native()));
        if sym_name.to_ascii_lowercase() != target_lower {
            break;
        }
        if sym_name == class_name && SymbolKind::from_archived(&rec.kind) == SymbolKind::Class {
            matched_class_ids.push((SymbolId(rec.id.0.to_native()), FileId(rec.file.0.to_native())));
        }
    }

    let Some((cls_id, file_id)) = matched_class_ids.first().copied() else {
        return;
    };

    if let Some(range) = archived.file_symbol_ranges.get(file_id.0 as usize) {
        let s = range.0.to_native() as usize;
        let e = range.1.to_native() as usize;
        if let Some(slice) = archived.symbols.get(s..e) {
            for rec in slice {
                if rec.parent.as_ref().map(|p| p.0.to_native()) != Some(cls_id.0) {
                    continue;
                }
                let kind = SymbolKind::from_archived(&rec.kind);
                if matches!(kind, SymbolKind::Parameter | SymbolKind::Module) {
                    continue;
                }
                let name = archived.strings.get_str(NameId(rec.name.0.to_native()));
                if seen_members.insert(name.to_owned()) {
                    results.push(materialize_cold_symbol(pkg_key, archived, rec));
                }
            }
        }
    }

    // Recurse into base classes stored in `class_bases` (sorted by `class_id`).
    let base_start = archived
        .class_bases
        .partition_point(|cb| cb.class_id.0.to_native() < cls_id.0);
    let mut base_names = Vec::new();
    for cb in &archived.class_bases[base_start..] {
        if cb.class_id.0.to_native() != cls_id.0 {
            break;
        }
        base_names.push(
            archived
                .strings
                .get_str(NameId(cb.base_name.0.to_native()))
                .to_owned(),
        );
    }
    for base in base_names {
        collect_shard_class_members(
            pkg_key,
            archived,
            &base,
            visited_classes,
            seen_members,
            results,
        );
    }
}

fn is_cold_noise_dir(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    COLD_NOISE_DIRS.contains(&lower.as_str())
        || lower.ends_with(".dist-info")
        || lower.ends_with(".egg-info")
        || lower.ends_with(".data")
}

fn is_valid_module_stem(stem: &str) -> bool {
    !stem.is_empty()
        && !stem.starts_with('_')
        && stem
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn normalize_dist_name(name: &str) -> String {
    name.to_ascii_lowercase().replace(['-', '.'], "_")
}

fn sanitize_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn stdlib_shard_prefix(python_version: &str) -> String {
    format!("stdlib-{}-", sanitize_name(python_version))
}

fn package_shard_prefix(pkg_name: &str) -> String {
    format!("{}-", sanitize_name(pkg_name))
}
