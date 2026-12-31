pub mod about;
pub mod copy4ai;
pub mod fs_ops;
pub mod fuzzy;
pub mod git;
pub mod i18n;
pub mod packs;
pub mod settings;
pub mod updates;
pub use about::{
    APP_NAME, APP_VERSION, AUTHOR_GITHUB_HANDLE, AUTHOR_GITHUB_URL, AUTHOR_NAME,
    COPY4AI_AUTHOR, COPY4AI_LICENSE_SUMMARY, COPY4AI_NAME, COPY4AI_URL, GITHUB_RELEASES_API_URL,
    PROJECT_GITHUB_URL, PYREFLY_AUTHOR, PYREFLY_LICENSE_SUMMARY, PYREFLY_NAME, PYREFLY_REPO_URL,
    PYREFLY_URL,
};
pub use copy4ai::{
    build_copy4ai_payload, estimate_tokens, format_thousands, language_tag_for_path,
    markdown_fence_for, Copy4AiError, Copy4AiOptions, Copy4AiResult,
    DEFAULT_COPY4AI_MAX_FILE_BYTES, DEFAULT_COPY4AI_MAX_TOTAL_BYTES,
    DEFAULT_COPY4AI_MAX_TREE_DEPTH,
};
pub use fs_ops::{
    copy_entry, create_file, create_file_with_contents, create_folder, create_new_file,
    delete_entry, format_windows_explorer_select_arg, is_same_or_descendant, minimal_notebook_json,
    move_entry, rename_entry, resolve_new_file_name, reveal_in_file_manager, validate_entry_name,
    NewFileKind,
};
pub use fuzzy::{fuzzy_match, FuzzyMatch};
pub use i18n::{builtin_persian_locale_json, tr, LocaleTable, UiLanguage};
pub use packs::{
    delete_custom_font, delete_custom_theme, delete_icon_pack, download_persian_pack,
    export_theme_json, fonts_dir, format_hex_color, icons_dir, import_font_file,
    import_icon_pack_folder, import_icon_pack_zip, list_custom_fonts, list_custom_themes,
    list_icon_packs, locales_dir, packs_dir, parse_hex_color, safe_zip_entry_components,
    themes_dir, validate_and_import_theme, validate_font_bytes, CustomFontInfo,
    CustomThemeColors, CustomThemeFile, IconPackMeta, PersianPackResult, VAZIRMATN_FILENAME,
    VAZIRMATN_REGULAR_URL,
};
pub use settings::{
    config_dir, load_session, load_session_from_path, load_settings, load_settings_from_path,
    save_session, save_session_to_path, save_settings, save_settings_to_path, session_path,
    settings_path, AutoSaveMode, FileLabelDisplayMode, IdeSession, IdeSettings,
    NotificationAutoDismiss, ThemeId, WelcomeTabMode, WorkspaceSession, DEFAULT_SCROLL_SPEED,
    MAX_RECENT_WORKSPACES, MAX_SCROLL_SPEED, MAX_SESSION_OPEN_FILES, MAX_WORKSPACE_SESSIONS,
    MIN_SCROLL_SPEED,
};
pub use updates::{
    check_latest_release_async, is_newer_version, parse_latest_release_json, parse_semver,
    ReleaseInfo, UpdateCheckResult,
};
pub use git::{
    DiffHunk, DiffLine, DiffLineKind, FileDiff, GhAuthStatus, GitChangeKind, GitCommand,
    GitCommitEntry, GitEvent, GitFileStatus, GitRepoSummary, GitSnapshot, GutterDiffMark,
};

use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub doc_id: Option<u64>,
    pub path: Option<PathBuf>,
    /// 0-based start line
    pub line: u32,
    /// 0-based start char column
    pub col: u32,
    /// 0-based end line
    pub end_line: u32,
    /// 0-based end char column
    pub end_col: u32,
    pub start_byte: u32,
    pub end_byte: u32,
    pub severity: DiagnosticSeverity,
    pub code: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CompletionKind {
    Module,
    Class,
    Function,
    Method,
    Variable,
    Parameter,
    ImportAlias,
    Keyword,
    Builtin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionItem {
    pub label: String,
    pub kind: CompletionKind,
    pub detail: Option<String>,
    pub insert_text: Option<String>,
    pub documentation: Option<String>,
}

impl CompletionItem {
    pub fn simple(label: String, kind: CompletionKind, detail: Option<String>) -> Self {
        Self {
            label,
            kind,
            detail,
            insert_text: None,
            documentation: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PyreflyStatus {
    Disabled,
    NotFound,
    Starting { path: PathBuf },
    Active { path: PathBuf },
    Failed { path: Option<PathBuf>, reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionList {
    pub doc_id: u64,
    pub version: u64,
    pub request_id: u64,
    pub replace_start_byte: usize,
    pub replace_end_byte: usize,
    pub items: Vec<CompletionItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinitionLocation {
    pub doc_id: Option<u64>,
    pub path: Option<PathBuf>,
    /// 0-based line
    pub line: u32,
    /// 0-based char column
    pub col: u32,
    pub is_external_library: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterpreterEnv {
    pub python_path: PathBuf,
    pub version: String,
    pub is_venv: bool,
    pub stdlib_dir: Option<PathBuf>,
    pub site_packages_dirs: Vec<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QuickOpenMode {
    Files,
    WorkspaceSymbols,
    DocumentSymbols,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QuickOpenKind {
    File,
    Module,
    Class,
    Function,
    Method,
    Variable,
    Parameter,
    ImportAlias,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickOpenItem {
    pub title: String,
    pub subtitle: String,
    pub kind: QuickOpenKind,
    pub path: Option<PathBuf>,
    pub doc_id: Option<u64>,
    /// 0-based line
    pub line: Option<usize>,
    /// 0-based char column
    pub col: Option<usize>,
    /// Matched Unicode character indices inside `title`.
    pub match_indices: Vec<usize>,
}

/// Commands sent from UI thread to the background `AnalysisHost` worker.
#[derive(Debug)]
pub enum BackendCommand {
    OpenWorkspace(PathBuf),
    SetInterpreter(InterpreterEnv),
    ConfigurePyrefly {
        enabled: bool,
        custom_path: Option<String>,
    },
    OpenDocument {
        doc_id: u64,
        path: Option<PathBuf>,
        version: u64,
        content: Arc<str>,
    },
    DocumentChanged {
        doc_id: u64,
        path: Option<PathBuf>,
        version: u64,
        content: Arc<str>,
    },
    DocumentSaved {
        doc_id: u64,
        path: PathBuf,
        version: u64,
        content: Arc<str>,
    },
    DocumentClosed {
        doc_id: u64,
    },
    RequestCompletions {
        doc_id: u64,
        version: u64,
        request_id: u64,
        cursor_byte: usize,
        manual: bool,
    },
    RequestGotoDefinition {
        doc_id: u64,
        version: u64,
        request_id: u64,
        cursor_byte: usize,
    },
    QuickOpenQuery {
        request_id: u64,
        mode: QuickOpenMode,
        query: String,
        active_doc_id: Option<u64>,
        recent_files: Vec<PathBuf>,
    },
    Shutdown,
}

/// Events sent from the background `AnalysisHost` worker back to UI.
#[derive(Debug)]
pub enum BackendEvent {
    StatusMessage(String),
    IndexingProgress {
        done: usize,
        total: usize,
    },
    ColdIndexingProgress {
        done: usize,
        total: usize,
        current_pkg: String,
    },
    PyreflyStatusChanged(PyreflyStatus),
    DiagnosticsUpdated {
        doc_id: u64,
        version: u64,
        diagnostics: Vec<Diagnostic>,
    },
    CompletionsReady(CompletionList),
    GotoDefinitionResult {
        request_id: u64,
        location: Option<DefinitionLocation>,
    },
    QuickOpenResults {
        request_id: u64,
        items: Vec<QuickOpenItem>,
    },
}
