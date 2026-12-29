use std::path::PathBuf;

/// Options controlling project-wide search and replace behavior.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchOptions {
    pub query: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
    /// Comma-separated optional glob patterns (for example `*.py, *.toml`).
    pub include_glob: String,
    /// Comma-separated optional glob patterns (for example `tests/*, migrations/*`).
    pub exclude_glob: String,
    pub respect_gitignore: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            query: String::new(),
            case_sensitive: false,
            whole_word: false,
            use_regex: false,
            include_glob: String::new(),
            exclude_glob: String::new(),
            respect_gitignore: true,
        }
    }
}

/// A single match inside a file or open unsaved buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchMatch {
    /// 0-based line index.
    pub line: usize,
    /// 0-based byte column on the full original line.
    pub col_byte: usize,
    /// 0-based Unicode char column on the full original line.
    pub col_char: usize,
    /// Match length in Unicode chars (for editor selection on jump).
    pub match_len_chars: usize,
    /// Start byte offset inside `line_text` (valid UTF-8 char boundary).
    pub match_start_byte: usize,
    /// End byte offset inside `line_text` (valid UTF-8 char boundary).
    pub match_end_byte: usize,
    /// Display line preview (trimmed/capped for minified single-line files).
    pub line_text: String,
    /// Exact `(start_byte, end_byte)` span inside the full file/buffer bytes.
    pub file_byte_range: (usize, usize),
}

/// Grouped matches belonging to one workspace file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSearchResults {
    pub path: PathBuf,
    pub rel_path: String,
    pub matches: Vec<SearchMatch>,
}

/// Result summary emitted by a search pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchSummary {
    pub request_id: u64,
    pub files: Vec<FileSearchResults>,
    pub total_matches: usize,
    pub total_files: usize,
    pub truncated: bool,
    pub elapsed_ms: u64,
    pub error: Option<String>,
}

impl SearchSummary {
    pub fn empty(request_id: u64) -> Self {
        Self {
            request_id,
            files: Vec::new(),
            total_matches: 0,
            total_files: 0,
            truncated: false,
            elapsed_ms: 0,
            error: None,
        }
    }

    pub fn with_error(request_id: u64, error: String) -> Self {
        Self {
            request_id,
            files: Vec::new(),
            total_matches: 0,
            total_files: 0,
            truncated: false,
            elapsed_ms: 0,
            error: Some(error),
        }
    }
}

/// Outcome of replacing matches across files on disk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReplaceReport {
    pub files_changed: usize,
    pub replacements: usize,
    pub errors: Vec<String>,
}
