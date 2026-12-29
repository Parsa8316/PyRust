use rkyv::{Archive, Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(
    Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord,
)]
pub struct FileId(pub u32);

#[derive(
    Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord,
)]
pub struct NameId(pub u32);

#[derive(
    Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord,
)]
pub struct SymbolId(pub u32);

#[derive(
    Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord,
)]
pub enum SymbolKind {
    Module,
    Class,
    Function,
    Method,
    Variable,
    Parameter,
    ImportAlias,
}

impl SymbolKind {
    pub(crate) fn from_archived(kind: &ArchivedSymbolKind) -> Self {
        match kind {
            ArchivedSymbolKind::Module => Self::Module,
            ArchivedSymbolKind::Class => Self::Class,
            ArchivedSymbolKind::Function => Self::Function,
            ArchivedSymbolKind::Method => Self::Method,
            ArchivedSymbolKind::Variable => Self::Variable,
            ArchivedSymbolKind::Parameter => Self::Parameter,
            ArchivedSymbolKind::ImportAlias => Self::ImportAlias,
        }
    }

    pub fn definition_rank(self) -> u8 {
        match self {
            Self::Class => 0,
            Self::Function => 1,
            Self::Method => 2,
            Self::Module => 3,
            Self::Variable => 4,
            Self::ImportAlias => 5,
            Self::Parameter => 6,
        }
    }
}

/// Compact contiguous string arena; stores zero per-symbol `String` allocations.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct StringTable {
    pub bytes: Vec<u8>,
    /// Length is `count + 1` (trailing sentinel). Entry `id` lives at `offsets[id]..offsets[id + 1]`.
    pub offsets: Vec<u32>,
}

impl Default for StringTable {
    fn default() -> Self {
        Self {
            bytes: Vec::new(),
            offsets: vec![0],
        }
    }
}

impl ArchivedStringTable {
    pub fn get_str(&self, id: NameId) -> &str {
        let idx = id.0 as usize;
        let (Some(start), Some(end)) = (self.offsets.get(idx), self.offsets.get(idx + 1)) else {
            return "";
        };
        let s = start.to_native() as usize;
        let e = end.to_native() as usize;
        self.bytes
            .get(s..e)
            .and_then(|slice| std::str::from_utf8(slice).ok())
            .unwrap_or("")
    }

    pub fn len(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Builder helper for interning strings during shard construction.
pub struct StringTableBuilder {
    bytes: Vec<u8>,
    offsets: Vec<u32>,
    dedup: HashMap<String, NameId>,
}

impl Default for StringTableBuilder {
    fn default() -> Self {
        Self {
            bytes: Vec::new(),
            offsets: vec![0],
            dedup: HashMap::new(),
        }
    }
}

impl StringTableBuilder {
    pub fn intern(&mut self, value: &str) -> NameId {
        if let Some(&id) = self.dedup.get(value) {
            return id;
        }
        let next_id = self.offsets.len().saturating_sub(1) as u32;
        self.bytes.extend_from_slice(value.as_bytes());
        let end = u32::try_from(self.bytes.len()).unwrap_or(u32::MAX);
        self.offsets.push(end);
        let id = NameId(next_id);
        self.dedup.insert(value.to_owned(), id);
        id
    }

    pub fn finish(self) -> StringTable {
        StringTable {
            bytes: self.bytes,
            offsets: self.offsets,
        }
    }
}

#[derive(Archive, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub path: NameId,
    pub module_name: NameId,
    pub mtime_secs: u64,
    pub size: u64,
}

#[derive(Archive, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct SymbolRecord {
    pub id: SymbolId,
    pub name: NameId,
    pub kind: SymbolKind,
    pub parent: Option<SymbolId>,
    pub file: FileId,
    /// 0-based line number
    pub line: u32,
    /// 0-based char column
    pub col: u32,
    /// Byte span `(start, end)` of the symbol name token in source.
    pub name_span: (u32, u32),
    /// Optional compact signature preview (interned, no per-symbol allocation).
    pub sig_preview: Option<NameId>,
    /// Optional docstring byte span `(start, end)`. Raw docstring text is never stored.
    pub doc_span: Option<(u32, u32)>,
}

#[derive(Archive, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ReexportRecord {
    pub file: FileId,
    /// Local name exposed by this module (`"*"` for star imports).
    pub exported_name: NameId,
    /// Target dotted module path (already resolved relative to this file).
    pub target_module: NameId,
    /// Original symbol name in `target_module` (`None` for whole-module imports or `*`).
    pub target_name: Option<NameId>,
    /// `true` for `from mod import sym` / `from mod import *`, `false` for `import mod as alias`.
    pub is_from: bool,
}

#[derive(Archive, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ClassBaseRecord {
    pub class_id: SymbolId,
    pub base_name: NameId,
}

/// Immutable per-workspace or cold-package shard written with `rkyv` and read via `memmap2`.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct IndexShard {
    pub root_path: String,
    pub strings: StringTable,
    pub files: Vec<FileEntry>,
    pub symbols: Vec<SymbolRecord>,
    /// For each `FileId`, the `[start, end)` slice in `symbols`.
    pub file_symbol_ranges: Vec<(u32, u32)>,
    /// Symbol IDs sorted by `(name_lowercase, name, kind_rank, file, line)`.
    pub name_sorted_symbols: Vec<SymbolId>,
    /// `(module_name, FileId)` entries sorted by module name string.
    pub module_files: Vec<(NameId, FileId)>,
    /// Re-exports and import aliases (populated for cold shards).
    pub reexports: Vec<ReexportRecord>,
    /// For each `FileId`, the `[start, end)` slice in `reexports`.
    pub file_reexport_ranges: Vec<(u32, u32)>,
    /// Class base-name records sorted by `class_id`.
    pub class_bases: Vec<ClassBaseRecord>,
    /// Interned `__all__` export names.
    pub all_exports: Vec<NameId>,
    /// For each `FileId`, the `[start, end)` slice in `all_exports`.
    pub file_all_ranges: Vec<(u32, u32)>,
}

/// Re-export record produced by a cold surface extractor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawReexport {
    pub exported_name: String,
    pub target_module: String,
    pub target_name: Option<String>,
    pub is_from: bool,
}

/// Surface extraction payload produced by a cold parser extractor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RawFileExtraction {
    pub symbols: Vec<RawSymbol>,
    pub reexports: Vec<RawReexport>,
    /// `(symbol_local_idx, base_class_name)` pairs within `symbols`.
    pub class_bases: Vec<(usize, String)>,
    pub all_exports: Vec<String>,
}

/// Input symbol produced by a parser extractor when building a shard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawSymbol {
    pub name: String,
    pub kind: SymbolKind,
    /// Index into the same file's `Vec<RawSymbol>` for enclosing class/function scope.
    pub parent_local_idx: Option<usize>,
    pub line: u32,
    pub col: u32,
    pub name_span: (u32, u32),
    pub sig_preview: Option<String>,
    pub doc_span: Option<(u32, u32)>,
}

/// Small owned DTO returned from shard lookups so mmap lifetimes do not escape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolView {
    pub id: SymbolId,
    pub name: String,
    pub kind: SymbolKind,
    pub parent: Option<SymbolId>,
    pub parent_name: Option<String>,
    pub file: FileId,
    pub file_path: PathBuf,
    pub line: u32,
    pub col: u32,
    pub name_span: (u32, u32),
    pub sig_preview: Option<String>,
    pub doc_span: Option<(u32, u32)>,
}
