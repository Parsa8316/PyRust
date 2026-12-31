use crate::debug_view::{DebugPanelState, DebugViewAction};
use crate::dock::{
    bottom_panel_tab_bar_rect, create_default_layout, editor_leaf_positions, editor_tabs_to_close,
    ensure_tool_window_open, ensure_welcome_tab, has_any_bottom_tool, has_any_editor_tab,
    insert_editor_tab, remove_bottom_tools, remove_top_panel_tabs, remove_welcome_tab,
    reset_default_layout_keeping_editors, restore_bottom_panel, restore_top_panel,
    sole_welcome_header_strip, top_editor_tab_bar_rect, DockActions, IdeTab, IdeTabViewer,
    TabContextAction, TerminalEntry,
};
use crate::editor_view::{
    AutocompleteAction, AutocompletePopupState, EditorViewConfig, FindBarState,
    DEFAULT_EDITOR_FONT_SIZE, MAX_EDITOR_FONT_SIZE, MIN_EDITOR_FONT_SIZE,
};
use crate::git_publish::{show_git_publish_modal, GitPublishAction, GitPublishState, GitPublishTab};
use crate::git_view::{GitPanelState, GitViewAction};
use crate::help_view::{
    show_about_licenses_modal, show_panels_help_modal, AboutLicensesAction, AboutLicensesState,
    PanelsHelpAction, PanelsHelpState,
};
use crate::icons::{icon_button, ToolIcon};
use crate::new_project::{show_new_project_modal, EnvMode, NewProjectAction, NewProjectState};
use crate::notebook_view::NotebookAction;
use crate::notifications::{
    NotificationAction, NotificationKind, NotificationManager, TriggeredNotification,
};
use crate::packages_view::{
    show_packages_confirm_modal, PackagesConfirmAction, PackagesConfirmState, PackagesPanelState,
    PackagesViewAction,
};
use crate::project_tree::{GitTreeDecorations, ProjectTree, ProjectTreeAction};
use crate::quick_open::{show_quick_open, PaletteMode, QuickOpenAction, QuickOpenState};
use crate::search_view::{
    show_replace_all_confirm_modal, ReplaceAllConfirmState, ReplaceConfirmAction,
    SearchPanelState, SearchViewAction,
};
use crate::settings_view::{
    show_settings_modal, SettingsCategory, SettingsModalAction, SettingsModalState,
    SettingsPacksView,
};
use crate::svg_icons::IconPackCache;
use crate::terminal_view::TerminalManager;
use crate::theme::{
    apply_editor_font, apply_theme_to_egui, discover_system_coding_fonts, DiscoveredFont, IdeTheme,
};
#[cfg(target_os = "windows")]
use crate::theme::{apply_windows_title_bar_theme, title_bar_theme_key, TitleBarThemeKey};
#[cfg(target_os = "windows")]
use raw_window_handle::HasWindowHandle;
use crate::tree_dialog::{show_tree_dialog, TreeDialogAction, TreeDialogState};
use crate::ui_kit::{danger_button, ghost_button_colored, subtle_button_sized};
use crate::welcome_view::WelcomeAction;
use crossbeam_channel::{Receiver, Sender};
use egui::{Color32, RichText};
use egui_dock::{DockArea, DockState, Style};
use ide_core::{
    build_copy4ai_payload, check_latest_release_async, config_dir, copy_entry, create_folder,
    create_new_file, delete_custom_font, delete_custom_theme, delete_entry, delete_icon_pack,
    download_persian_pack, export_theme_json, format_thousands, import_font_file,
    import_icon_pack_folder, import_icon_pack_zip, is_same_or_descendant, list_custom_fonts,
    list_custom_themes, list_icon_packs, load_session, load_settings, locales_dir, move_entry,
    packs_dir, rename_entry, reveal_in_file_manager, save_session, save_settings,
    validate_and_import_theme, AutoSaveMode, BackendCommand, BackendEvent, CompletionList,
    Copy4AiError, Copy4AiOptions, Copy4AiResult, CustomFontInfo, CustomThemeFile,
    DefinitionLocation, Diagnostic, GitChangeKind, GitCommand, GitEvent, GitSnapshot,
    GutterDiffMark, IconPackMeta, IdeSession, IdeSettings, InterpreterEnv, LocaleTable,
    PersianPackResult, PyreflyStatus, QuickOpenMode, UiLanguage, UpdateCheckResult, WelcomeTabMode,
    WorkspaceSession, APP_VERSION, GITHUB_RELEASES_API_URL, PROJECT_GITHUB_URL,
};
use ide_debug::{
    breakpoint_path_key, DebugCommand, DebugEvent, DebugSession, DebugState, OutputCategory,
};
use ide_editor::{CellKind, CellOutput, OpenDocument};
use ide_git::{open_url_in_browser, GitWorker};
use ide_index::{
    default_cold_cache_dir, discover_installed_packages, load_or_build_package_shard,
    load_or_build_stdlib_shard, normalize_root_string, MappedShard, PackageKey,
};
use ide_python::{
    discover_pyrefly, extract_cold_file_symbols, filter_and_rank_completions,
    parse_publish_diagnostics, scan_workspace_imported_packages, AnalysisHost, PyreflyClient,
    PyreflyDiscovery, PyreflyEvent,
};
use ide_runtime::{
    base_interpreters, check_outdated_packages_async, create_project_async, create_venv_async,
    detect_run_configs, detect_uv_executable, discover_interpreters_async, inspect_interpreter,
    is_pyvenv_dir, lexical_dedup_key, list_installed_packages_async, parse_package_specs,
    probe_interpreter_env_async, select_best_workspace_venv_index, InterpreterKind, KernelOutput,
    NotebookKernel, PackageActionKind, PackageManager, ProjectTemplate, PythonInterpreter,
    RepaintFn, RunConfig, RuntimeEvent, ScriptRunner, ScriptTarget, TerminalLineKind,
};
use ide_search::{
    replace_in_text, replace_single_range, SearchCommand, SearchEvent, SearchOptions, SearchWorker,
};
use ide_terminal::{TerminalEnvConfig, VenvTarget};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const MAX_TERMINAL_LINES: usize = 3_000;
const MAX_RECENT_FILES: usize = 32;
const MAX_VENV_TIER2_PACKAGES: usize = 150;
const EDIT_DEBOUNCE_MS: u64 = 180;
const PYREFLY_COMPLETION_TIMEOUT: Duration = Duration::from_millis(300);
const PYREFLY_GOTO_TIMEOUT: Duration = Duration::from_millis(500);
const MAX_PYREFLY_COMPLETIONS: usize = 50;

pub struct PyRustApp {
    dock_state: DockState<IdeTab>,
    workspace_root: PathBuf,
    project_tree: ProjectTree,
    documents: HashMap<u64, OpenDocument>,
    next_doc_id: u64,
    active_doc_id: Option<u64>,

    // Diagnostics, autocomplete, quick open, new project & go-to-definition state
    diagnostics_by_doc: HashMap<u64, Vec<Diagnostic>>,
    gutter_marks_by_doc: HashMap<u64, Vec<GutterDiffMark>>,
    git_worker: GitWorker,
    git_snapshot: Option<GitSnapshot>,
    git_panel_state: GitPanelState,
    git_publish: Option<GitPublishState>,
    git_tree_decorations: GitTreeDecorations,
    search_worker: SearchWorker,
    search_state: SearchPanelState,
    replace_confirm: Option<ReplaceAllConfirmState>,
    pending_replace_open_totals: Option<(usize, usize)>,
    autocomplete: Option<AutocompletePopupState>,
    find_bar: Option<FindBarState>,
    quick_open: Option<QuickOpenState>,
    new_project: Option<NewProjectState>,
    tree_dialog: Option<TreeDialogState>,
    settings_modal: Option<SettingsModalState>,
    panels_help: Option<PanelsHelpState>,
    about_licenses: Option<AboutLicensesState>,
    bottom_panel_collapsed: bool,
    saved_bottom_tabs: Vec<IdeTab>,
    saved_bottom_active: Option<IdeTab>,
    top_panel_collapsed: bool,
    saved_top_tabs: Vec<IdeTab>,
    saved_top_active: Option<IdeTab>,
    settings: IdeSettings,
    session: IdeSession,
    theme: IdeTheme,
    #[cfg(target_os = "windows")]
    last_applied_title_bar: Option<TitleBarThemeKey>,
    available_fonts: Vec<DiscoveredFont>,
    custom_themes: Vec<CustomThemeFile>,
    custom_fonts: Vec<CustomFontInfo>,
    icon_packs: Vec<IconPackMeta>,
    icon_cache: IconPackCache,
    locale: LocaleTable,
    applied_font_family: String,
    applied_persian_fallback: bool,
    applied_ui_language: UiLanguage,
    applied_welcome_mode: WelcomeTabMode,
    applied_enable_pyrefly: bool,
    applied_pyrefly_path: Option<String>,
    pyrefly_status: PyreflyStatus,
    pack_feedback: Option<(bool, String)>,
    persian_download_running: bool,
    persian_download_status: Option<String>,
    persian_rx: Option<Receiver<Result<PersianPackResult, String>>>,
    copy4ai_rx: Option<Receiver<Result<Copy4AiResult, Copy4AiError>>>,
    notifications: NotificationManager,
    update_rx: Option<Receiver<UpdateCheckResult>>,
    checking_updates: bool,
    update_check_manual: bool,
    update_urls: HashMap<u64, String>,
    pending_restore_interpreter: Option<PathBuf>,
    pending_restore_run_config: Option<String>,
    last_dirty_edit_at: Option<Instant>,
    was_window_focused: bool,
    recent_files: Vec<PathBuf>,
    next_request_id: u64,
    latest_completion_req: u64,
    latest_goto_req: u64,
    latest_quick_open_req: u64,
    pending_focus_scroll: Option<u64>,
    pending_focus_doc: Option<u64>,

    // وضعیت مفسر، اجرای اسکریپت و کرنل نوت‌بوک‌ها
    interpreters: Vec<PythonInterpreter>,
    selected_interpreter: Option<usize>,
    env_scan_gen: u64,
    user_picked_interpreter: Option<PathBuf>,
    active_env: Option<InterpreterEnv>,
    cold_index_status: Option<String>,
    uv_path: Option<PathBuf>,
    uv_available: bool,
    run_configs: Vec<RunConfig>,
    selected_run_config: usize,
    creating_venv: bool,
    package_manager: PackageManager,
    packages_state: PackagesPanelState,
    packages_confirm: Option<PackagesConfirmState>,
    debug_session: DebugSession,
    debug_state: DebugPanelState,
    breakpoints: HashMap<PathBuf, BTreeSet<usize>>,
    unsaved_breakpoints: HashMap<u64, BTreeSet<usize>>,
    debug_temp_map: HashMap<String, u64>,
    script_runner: ScriptRunner,
    kernels: HashMap<u64, NotebookKernel>,

    status_text: String,
    terminal_lines: VecDeque<TerminalEntry>,
    terminal_manager: TerminalManager,
    cmd_tx: Sender<BackendCommand>,
    event_rx: Receiver<BackendEvent>,
    backend_thread: Option<thread::JoinHandle<()>>,
    backend_disconnected: bool,
    runtime_tx: Sender<RuntimeEvent>,
    runtime_rx: Receiver<RuntimeEvent>,
    repaint: RepaintFn,
}

impl PyRustApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        launch_target: Option<crate::CliLaunchTarget>,
    ) -> Self {
        let mut settings = load_settings();
        let mut session = load_session();
        let available_fonts = discover_system_coding_fonts();
        let custom_themes = list_custom_themes();
        let custom_fonts = list_custom_fonts();
        let icon_packs = list_icon_packs();
        let locale = LocaleTable::load_with_locales_dir(settings.ui_language, &locales_dir());
        let theme = resolve_theme_from_settings(&settings, &custom_themes);
        if settings
            .custom_theme_name
            .as_deref()
            .is_some_and(|n| !custom_themes.iter().any(|ct| ct.name == n))
        {
            settings.custom_theme_name = None;
        }
        let mut icon_cache = IconPackCache::new();
        let active_pack = icon_packs
            .iter()
            .find(|p| p.name == settings.icon_pack)
            .cloned();
        icon_cache.sync_pack(active_pack, theme.is_light);

        apply_theme_to_egui(&cc.egui_ctx, &theme, settings.ui_font_size);
        #[cfg(target_os = "windows")]
        let last_applied_title_bar = apply_windows_title_bar_theme(cc.window_handle(), &theme);
        // Reserve Ctrl+= / Ctrl++ / Ctrl+- / Ctrl+0 for editor font zoom instead of scaling all chrome.
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        apply_editor_font(
            &cc.egui_ctx,
            &settings.editor_font_family,
            &available_fonts,
            &custom_fonts,
            settings.persian_font_enabled,
        );
        let applied_font_family = settings.editor_font_family.clone();
        let applied_persian_fallback = settings.persian_font_enabled;
        let applied_ui_language = settings.ui_language;
        let applied_welcome_mode = settings.welcome_tab_mode;
        let applied_enable_pyrefly = settings.enable_pyrefly;
        let applied_pyrefly_path = settings.pyrefly_path.clone();
        let initial_pyrefly_status = if !settings.enable_pyrefly {
            PyreflyStatus::Disabled
        } else if let Some(ref custom) = settings.pyrefly_path {
            PyreflyStatus::Starting {
                path: PathBuf::from(custom),
            }
        } else {
            PyreflyStatus::NotFound
        };

        let (cmd_tx, cmd_rx) = crossbeam_channel::unbounded::<BackendCommand>();
        let (event_tx, event_rx) = crossbeam_channel::unbounded::<BackendEvent>();
        let (runtime_tx, runtime_rx) = crossbeam_channel::unbounded::<RuntimeEvent>();

        let egui_ctx = cc.egui_ctx.clone();
        let repaint: RepaintFn = Arc::new(move || egui_ctx.request_repaint());
        let backend_thread = spawn_backend_worker(cmd_rx, event_tx, cc.egui_ctx.clone());

        let last_ws = if settings.reopen_last_workspace {
            session
                .last_workspace
                .clone()
                .filter(|p| p.is_dir())
                .map(|p| normalize_path(&p))
        } else {
            None
        };
        let (initial_dir, cli_open_file) = match launch_target {
            Some(crate::CliLaunchTarget::Directory(dir)) => (dir, None),
            Some(crate::CliLaunchTarget::File { workspace, file }) => {
                let ws = match last_ws {
                    Some(prev) if file.starts_with(&prev) => prev,
                    _ => workspace,
                };
                (ws, Some(file))
            }
            None => (
                last_ws.unwrap_or_else(|| {
                    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
                    normalize_path(&cwd)
                }),
                None,
            ),
        };
        let saved_ws = session.workspace_session(&initial_dir).cloned();
        session.record_recent_workspace(initial_dir.clone());
        let _ = save_session(&session);

        let initial_run_configs = detect_run_configs(&initial_dir);
        let uv_path = detect_uv_executable();
        let uv_available = uv_path.is_some();
        let initial_env_scan_gen = 1_u64;
        discover_interpreters_async(
            initial_dir.clone(),
            initial_env_scan_gen,
            runtime_tx.clone(),
            Arc::clone(&repaint),
        );

        let _ = cmd_tx.send(BackendCommand::OpenWorkspace(initial_dir.clone()));
        let _ = cmd_tx.send(BackendCommand::ConfigurePyrefly {
            enabled: settings.enable_pyrefly,
            custom_path: settings.pyrefly_path.clone(),
        });

        let git_worker = GitWorker::spawn(Arc::clone(&repaint));
        git_worker.send(GitCommand::SetWorkspace(initial_dir.clone()));
        let search_worker = SearchWorker::spawn(Arc::clone(&repaint));
        let debug_session = DebugSession::spawn(Arc::clone(&repaint));

        let mut terminal_manager = TerminalManager::default();
        terminal_manager.apply_preferred_shell(&settings.preferred_shell);

        let mut app = Self {
            dock_state: create_default_layout(None),
            workspace_root: initial_dir.clone(),
            project_tree: ProjectTree::new(initial_dir),
            documents: HashMap::new(),
            next_doc_id: 1,
            active_doc_id: None,
            diagnostics_by_doc: HashMap::new(),
            gutter_marks_by_doc: HashMap::new(),
            git_worker,
            git_snapshot: None,
            git_panel_state: GitPanelState::default(),
            git_publish: None,
            git_tree_decorations: GitTreeDecorations::default(),
            search_worker,
            search_state: SearchPanelState::default(),
            replace_confirm: None,
            pending_replace_open_totals: None,
            autocomplete: None,
            find_bar: None,
            quick_open: None,
            new_project: None,
            tree_dialog: None,
            settings_modal: None,
            panels_help: None,
            about_licenses: None,
            bottom_panel_collapsed: false,
            saved_bottom_tabs: Vec::new(),
            saved_bottom_active: None,
            top_panel_collapsed: false,
            saved_top_tabs: Vec::new(),
            saved_top_active: None,
            pending_restore_interpreter: saved_ws
                .as_ref()
                .and_then(|ws| ws.selected_interpreter.clone()),
            pending_restore_run_config: saved_ws
                .as_ref()
                .and_then(|ws| ws.selected_run_config_label.clone()),
            last_dirty_edit_at: None,
            was_window_focused: true,
            recent_files: Vec::new(),
            applied_font_family,
            applied_persian_fallback,
            applied_ui_language,
            applied_welcome_mode,
            applied_enable_pyrefly,
            applied_pyrefly_path,
            pyrefly_status: initial_pyrefly_status,
            available_fonts,
            custom_themes,
            custom_fonts,
            icon_packs,
            icon_cache,
            locale,
            pack_feedback: None,
            persian_download_running: false,
            persian_download_status: None,
            persian_rx: None,
            copy4ai_rx: None,
            notifications: NotificationManager::new(),
            update_rx: None,
            checking_updates: false,
            update_check_manual: false,
            update_urls: HashMap::new(),
            theme,
            #[cfg(target_os = "windows")]
            last_applied_title_bar,
            settings,
            session,
            next_request_id: 1,
            latest_completion_req: 0,
            latest_goto_req: 0,
            latest_quick_open_req: 0,
            pending_focus_scroll: None,
            pending_focus_doc: None,
            interpreters: Vec::new(),
            selected_interpreter: None,
            env_scan_gen: initial_env_scan_gen,
            user_picked_interpreter: None,
            active_env: None,
            cold_index_status: None,
            uv_path,
            uv_available,
            run_configs: initial_run_configs,
            selected_run_config: 0,
            creating_venv: false,
            package_manager: PackageManager::new(),
            packages_state: PackagesPanelState::new(uv_available),
            packages_confirm: None,
            debug_session,
            debug_state: DebugPanelState::default(),
            breakpoints: HashMap::new(),
            unsaved_breakpoints: HashMap::new(),
            debug_temp_map: HashMap::new(),
            script_runner: ScriptRunner::new(),
            kernels: HashMap::new(),
            status_text: "Scanning Python interpreters...".to_owned(),
            terminal_lines: VecDeque::from([TerminalEntry {
                kind: TerminalLineKind::System,
                text: "PyRust IDE ready. Press F5 to run the active file or cell.".to_owned(),
            }]),
            terminal_manager,
            cmd_tx,
            event_rx,
            backend_thread,
            backend_disconnected: false,
            runtime_tx,
            runtime_rx,
            repaint,
        };
        app.packages_state.use_uv = app.uv_available && app.settings.use_uv_when_available;
        app.apply_pending_run_config();
        app.restore_workspace_session(
            saved_ws.as_ref(),
            app.settings.restore_open_tabs,
            cli_open_file.is_none(),
        );
        if let Some(file) = cli_open_file {
            if let Some(doc_id) = app.open_file(file) {
                if let Some(loc) = app.dock_state.find_tab(&IdeTab::Editor(doc_id)) {
                    app.dock_state.set_active_tab(loc);
                }
                app.active_doc_id = Some(doc_id);
                app.pending_focus_doc = Some(doc_id);
            } else if app.documents.is_empty()
                && app.settings.welcome_tab_mode != WelcomeTabMode::Disabled
            {
                ensure_welcome_tab(&mut app.dock_state);
            }
        }
        if app.settings.notifications_enabled && app.settings.notify_star_prompt {
            app.push_star_notification();
        }
        if app.settings.notifications_enabled && app.settings.notify_updates {
            app.trigger_update_check(false);
        }
        app
    }

    fn editor_view_config(&self) -> EditorViewConfig {
        EditorViewConfig {
            editor_font_size: self.settings.editor_font_size,
            line_height_multiplier: self.settings.line_height_multiplier,
            scroll_speed: self.settings.scroll_speed,
            tab_size: self.settings.tab_size,
            auto_close_pairs: self.settings.auto_close_pairs,
            show_indent_guides: self.settings.show_indent_guides,
            show_occurrence_highlights: self.settings.show_occurrence_highlights,
            show_gutter_git_diff: self.settings.show_gutter_git_diff,
            show_code_folding: self.settings.show_code_folding,
            caret_blink: self.settings.caret_blink,
        }
    }

    fn sync_icon_pack_cache(&mut self) {
        let active_pack = self
            .icon_packs
            .iter()
            .find(|p| p.name == self.settings.icon_pack)
            .cloned();
        self.icon_cache.sync_pack(active_pack, self.theme.is_light);
    }

    fn reload_locale(&mut self) {
        self.locale =
            LocaleTable::load_with_locales_dir(self.settings.ui_language, &locales_dir());
        self.applied_ui_language = self.settings.ui_language;
    }

    fn push_star_notification(&mut self) {
        self.notifications.push(
            NotificationKind::StarPrompt,
            "Enjoying PyRust IDE?",
            "Support PyRust by giving the project a star on GitHub!",
            vec![
                NotificationAction::primary("ok", "OK"),
                NotificationAction::subtle("no", "No"),
                NotificationAction::ghost("never", "Don't show again"),
            ],
        );
    }

    fn push_update_notification(&mut self, tag: &str, html_url: String) {
        let id = self.notifications.push(
            NotificationKind::Update,
            format!("Update Available ({tag})"),
            "A newer version of PyRust IDE is available on GitHub.",
            vec![
                NotificationAction::primary("ok", "OK"),
                NotificationAction::subtle("no", "No"),
                NotificationAction::ghost("never", "Don't show again"),
            ],
        );
        self.update_urls.insert(id, html_url);
    }

    fn trigger_update_check(&mut self, manual: bool) {
        if self.checking_updates {
            return;
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.update_rx = Some(rx);
        self.checking_updates = true;
        self.update_check_manual = manual;
        let repaint = Arc::clone(&self.repaint);
        if manual {
            self.status_text = "Checking GitHub for updates...".to_owned();
        }
        check_latest_release_async(
            APP_VERSION.to_owned(),
            GITHUB_RELEASES_API_URL.to_owned(),
            PROJECT_GITHUB_URL.to_owned(),
            move |res| {
                let _ = tx.send(res);
            },
            move || repaint(),
        );
    }

    fn handle_notification_event(&mut self, ev: TriggeredNotification) {
        let TriggeredNotification {
            id,
            kind,
            action_id,
        } = ev;
        self.notifications.dismiss(id);
        let release_url = self.update_urls.remove(&id);

        let Some(action) = action_id else {
            return;
        };

        match kind {
            NotificationKind::StarPrompt => match action.as_str() {
                "ok" => {
                    if let Err(err) = open_url_in_browser(PROJECT_GITHUB_URL) {
                        self.status_text = format!("Cannot open browser: {err}");
                    }
                    self.settings.notify_star_prompt = false;
                    let _ = save_settings(&self.settings);
                }
                "never" => {
                    self.settings.notify_star_prompt = false;
                    let _ = save_settings(&self.settings);
                }
                _ => {}
            },
            NotificationKind::Update => match action.as_str() {
                "ok" => {
                    let url = release_url.as_deref().unwrap_or(PROJECT_GITHUB_URL);
                    if let Err(err) = open_url_in_browser(url) {
                        self.status_text = format!("Cannot open browser: {err}");
                    }
                }
                "never" => {
                    self.settings.notify_updates = false;
                    let _ = save_settings(&self.settings);
                }
                _ => {}
            },
            NotificationKind::Info | NotificationKind::Success | NotificationKind::Warning => {}
        }
    }

    #[cfg(target_os = "windows")]
    fn sync_windows_title_bar(&mut self, frame: &eframe::Frame) {
        let key = title_bar_theme_key(&self.theme);
        if self.last_applied_title_bar == Some(key) {
            return;
        }
        if let Some(applied) = apply_windows_title_bar_theme(frame.window_handle(), &self.theme) {
            self.last_applied_title_bar = Some(applied);
        }
    }

    fn poll_copy4ai(&mut self, ctx: &egui::Context) {
        let result = match self.copy4ai_rx.as_ref() {
            Some(rx) => match rx.try_recv() {
                Ok(res) => Some(res),
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    self.copy4ai_rx = None;
                    None
                }
                Err(crossbeam_channel::TryRecvError::Empty) => None,
            },
            None => None,
        };
        let Some(res) = result else {
            return;
        };
        self.copy4ai_rx = None;
        let is_fa = self.locale.language() == UiLanguage::Persian;
        match res {
            Ok(payload) => {
                ctx.copy_text(payload.output);
                let tokens = format_thousands(payload.estimated_tokens);
                let files_n = payload.file_count;
                let msg = if is_fa {
                    let mut m = format!("{files_n} فایل (~{tokens} توکن) برای هوش مصنوعی کپی شد");
                    if payload.truncated_by_cap {
                        m.push_str(" (به دلیل سقف حجم محدود شد)");
                    }
                    m
                } else {
                    let file_word = if files_n == 1 { "file" } else { "files" };
                    let mut m = format!("Copied {files_n} {file_word} (~{tokens} tokens) for AI");
                    if payload.truncated_by_cap {
                        m.push_str(" (truncated at size cap)");
                    }
                    m
                };
                self.status_text = msg.clone();
                self.notifications.push(
                    NotificationKind::Success,
                    self.locale.get("copy4ai.toast.title").to_owned(),
                    msg,
                    vec![],
                );
            }
            Err(err) => {
                let msg = if is_fa {
                    err.summary_fa()
                } else {
                    err.summary_en()
                };
                self.status_text = msg.clone();
                self.notifications.push(
                    NotificationKind::Warning,
                    self.locale.get("copy4ai.toast.warn_title").to_owned(),
                    msg,
                    vec![],
                );
            }
        }
    }

    fn start_copy_for_ai(&mut self, targets: Vec<PathBuf>) {
        if targets.is_empty() {
            return;
        }
        let ws_root = self.workspace_root.clone();
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.copy4ai_rx = Some(rx);
        self.status_text = self.locale.get("copy4ai.toast.working").to_owned();
        let repaint = Arc::clone(&self.repaint);
        thread::Builder::new()
            .name("ide-copy4ai".to_owned())
            .spawn(move || {
                let res = build_copy4ai_payload(&ws_root, &targets, &Copy4AiOptions::default());
                let _ = tx.send(res);
                repaint();
            })
            .ok();
    }

    fn apply_live_settings(&mut self, ctx: &egui::Context) {
        self.theme = resolve_theme_from_settings(&self.settings, &self.custom_themes);
        apply_theme_to_egui(ctx, &self.theme, self.settings.ui_font_size);
        self.sync_icon_pack_cache();
        if self.applied_font_family != self.settings.editor_font_family
            || self.applied_persian_fallback != self.settings.persian_font_enabled
        {
            apply_editor_font(
                ctx,
                &self.settings.editor_font_family,
                &self.available_fonts,
                &self.custom_fonts,
                self.settings.persian_font_enabled,
            );
            self.applied_font_family = self.settings.editor_font_family.clone();
            self.applied_persian_fallback = self.settings.persian_font_enabled;
        }
        if self.applied_ui_language != self.settings.ui_language {
            self.reload_locale();
        }
        if self.applied_enable_pyrefly != self.settings.enable_pyrefly
            || self.applied_pyrefly_path != self.settings.pyrefly_path
        {
            self.applied_enable_pyrefly = self.settings.enable_pyrefly;
            self.applied_pyrefly_path = self.settings.pyrefly_path.clone();
            let _ = save_settings(&self.settings);
            let _ = self.cmd_tx.send(BackendCommand::ConfigurePyrefly {
                enabled: self.settings.enable_pyrefly,
                custom_path: self.settings.pyrefly_path.clone(),
            });
        }
        self.terminal_manager
            .apply_preferred_shell(&self.settings.preferred_shell);
        self.packages_state.use_uv = self.uv_available && self.settings.use_uv_when_available;
        if !self.settings.show_code_folding {
            for doc in self.documents.values_mut() {
                if let OpenDocument::Text(text_doc) = doc {
                    text_doc.unfold_all();
                }
            }
        }
        if self.applied_welcome_mode != self.settings.welcome_tab_mode {
            let prev = self.applied_welcome_mode;
            let next = self.settings.welcome_tab_mode;
            self.applied_welcome_mode = next;
            if !has_any_editor_tab(&self.dock_state) {
                if next == WelcomeTabMode::Disabled {
                    remove_welcome_tab(&mut self.dock_state);
                } else if prev == WelcomeTabMode::Disabled {
                    ensure_welcome_tab(&mut self.dock_state);
                }
            }
        }
    }

    fn open_settings_modal(&mut self) {
        self.close_quick_open(false);
        self.dismiss_autocomplete(None);
        self.pack_feedback = None;
        self.custom_themes = list_custom_themes();
        self.custom_fonts = list_custom_fonts();
        self.icon_packs = list_icon_packs();
        self.settings_modal = Some(SettingsModalState::open(&self.settings));
    }

    fn open_settings_modal_at(&mut self, category: SettingsCategory) {
        self.close_quick_open(false);
        self.dismiss_autocomplete(None);
        self.pack_feedback = None;
        self.custom_themes = list_custom_themes();
        self.custom_fonts = list_custom_fonts();
        self.icon_packs = list_icon_packs();
        self.settings_modal = Some(SettingsModalState::open_at_category(&self.settings, category));
    }

    fn collapse_bottom_panel(&mut self) {
        if self.top_panel_collapsed {
            self.expand_top_panel();
        }
        if self.bottom_panel_collapsed && !has_any_bottom_tool(&self.dock_state) {
            return;
        }
        let (tabs, active) = remove_bottom_tools(&mut self.dock_state);
        if !tabs.is_empty() {
            self.saved_bottom_tabs = tabs;
            self.saved_bottom_active = active;
        }
        self.bottom_panel_collapsed = true;
    }

    fn expand_bottom_panel(&mut self, focus_tab: Option<IdeTab>) {
        let target = focus_tab.or_else(|| self.saved_bottom_active.clone());
        restore_bottom_panel(&mut self.dock_state, &self.saved_bottom_tabs, target);
        self.bottom_panel_collapsed = false;
    }

    fn toggle_bottom_panel(&mut self) {
        if self.bottom_panel_collapsed || !has_any_bottom_tool(&self.dock_state) {
            self.expand_bottom_panel(None);
        } else {
            self.collapse_bottom_panel();
        }
    }

    fn collapse_top_panel(&mut self) {
        if self.top_panel_collapsed {
            return;
        }
        if self.bottom_panel_collapsed || !has_any_bottom_tool(&self.dock_state) {
            return;
        }
        if let Some((tabs, active)) = remove_top_panel_tabs(&mut self.dock_state) {
            self.saved_top_tabs = tabs;
            self.saved_top_active = active;
            self.top_panel_collapsed = true;
            self.dismiss_autocomplete(None);
        }
    }

    fn expand_top_panel(&mut self) {
        if !self.top_panel_collapsed {
            return;
        }
        let open_ids: HashSet<u64> = self.documents.keys().copied().collect();
        let allow_welcome = self.settings.welcome_tab_mode != WelcomeTabMode::Disabled;
        restore_top_panel(
            &mut self.dock_state,
            &self.saved_top_tabs,
            self.saved_top_active.take(),
            &open_ids,
            allow_welcome,
        );
        self.saved_top_tabs.clear();
        self.top_panel_collapsed = false;
    }

    fn toggle_top_panel(&mut self) {
        if self.top_panel_collapsed {
            self.expand_top_panel();
        } else {
            self.collapse_top_panel();
        }
    }

    fn ensure_tool_tab(&mut self, tab: IdeTab) {
        let is_bottom = tab.is_bottom_tool();
        ensure_tool_window_open(&mut self.dock_state, tab, &mut self.saved_bottom_tabs);
        if is_bottom {
            self.bottom_panel_collapsed = false;
        }
    }

    fn close_tool_tab(&mut self, tab: IdeTab) {
        if let Some(loc) = self.dock_state.find_tab(&tab) {
            self.dock_state.remove_tab(loc);
        }
        if tab.is_bottom_tool() && !has_any_bottom_tool(&self.dock_state) {
            if self.top_panel_collapsed {
                self.expand_top_panel();
            }
            self.bottom_panel_collapsed = true;
        }
    }

    fn reset_default_layout(&mut self) {
        let open_ids: Vec<u64> = self.documents.keys().copied().collect();
        self.dock_state = reset_default_layout_keeping_editors(open_ids, self.active_doc_id);
        if self.documents.is_empty() && self.settings.welcome_tab_mode != WelcomeTabMode::Disabled
        {
            ensure_welcome_tab(&mut self.dock_state);
        }
        self.bottom_panel_collapsed = false;
        self.saved_bottom_tabs = IdeTab::BOTTOM_TOOL_TABS.to_vec();
        self.saved_bottom_active = Some(IdeTab::Run);
        self.top_panel_collapsed = false;
        self.saved_top_tabs.clear();
        self.saved_top_active = None;
        self.status_text = "Reset layout to defaults".to_owned();
    }

    fn open_file_dialog(&mut self) {
        if let Some(file) = rfd::FileDialog::new().pick_file() {
            if let Some(doc_id) = self.open_file(file) {
                self.pending_focus_doc = Some(doc_id);
            }
        }
    }

    fn close_editor_doc(&mut self, doc_id: u64) {
        if let Some(loc) = self.dock_state.find_tab(&IdeTab::Editor(doc_id)) {
            self.dock_state.remove_tab(loc);
        }
        self.saved_top_tabs.retain(|t| t != &IdeTab::Editor(doc_id));
        if self.saved_top_active == Some(IdeTab::Editor(doc_id)) {
            self.saved_top_active = None;
        }
        self.documents.remove(&doc_id);
        self.documents.shrink_to_fit();
        if let Some(kernel) = self.kernels.remove(&doc_id) {
            kernel.shutdown();
        }
        self.kernels.shrink_to_fit();
        self.diagnostics_by_doc.remove(&doc_id);
        self.diagnostics_by_doc.shrink_to_fit();
        self.gutter_marks_by_doc.remove(&doc_id);
        self.gutter_marks_by_doc.shrink_to_fit();
        self.unsaved_breakpoints.remove(&doc_id);
        self.unsaved_breakpoints.shrink_to_fit();
        self.debug_temp_map.retain(|_, &mut id| id != doc_id);
        self.debug_temp_map.shrink_to_fit();
        self.dismiss_autocomplete(Some(doc_id));
        let _ = self
            .cmd_tx
            .send(BackendCommand::DocumentClosed { doc_id });
        if self.active_doc_id == Some(doc_id) {
            self.active_doc_id = self.documents.keys().next().copied();
        }
        if !self.top_panel_collapsed
            && self.documents.is_empty()
            && !has_any_editor_tab(&self.dock_state)
            && self.settings.welcome_tab_mode != WelcomeTabMode::Disabled
        {
            ensure_welcome_tab(&mut self.dock_state);
        }
    }

    fn apply_pending_run_config(&mut self) {
        if let Some(ref label) = self.pending_restore_run_config {
            if let Some(idx) = self.run_configs.iter().position(|c| &c.label() == label) {
                self.selected_run_config = idx;
            }
            self.pending_restore_run_config = None;
        }
    }

    fn restore_workspace_session(
        &mut self,
        ws_opt: Option<&WorkspaceSession>,
        restore_tabs: bool,
        fallback_scratch: bool,
    ) {
        self.breakpoints.clear();
        self.unsaved_breakpoints.clear();
        self.debug_temp_map.clear();

        if let Some(ws) = ws_opt {
            for (path_str, lines) in &ws.breakpoints {
                let p = normalize_path(Path::new(path_str));
                if !p.is_file() {
                    continue;
                }
                let set: BTreeSet<usize> = lines.iter().copied().filter(|&l| l > 0).collect();
                if !set.is_empty() {
                    self.breakpoints.insert(p, set);
                }
            }
        }

        let mut restored_any = false;
        if restore_tabs {
            if let Some(ws) = ws_opt {
                let mut active_restored = None;
                let active_norm = ws.active_file.as_deref().map(normalize_path);
                for file in &ws.open_files {
                    let norm = normalize_path(file);
                    if !norm.is_file() {
                        continue;
                    }
                    if let Some(doc_id) = self.open_file(norm.clone()) {
                        restored_any = true;
                        if active_norm.as_deref() == Some(norm.as_path()) {
                            active_restored = Some(doc_id);
                        }
                    }
                }
                if let Some(doc_id) = active_restored {
                    if let Some(loc) = self.dock_state.find_tab(&IdeTab::Editor(doc_id)) {
                        self.dock_state.set_active_tab(loc);
                    }
                    self.active_doc_id = Some(doc_id);
                }
            }
        }

        if !restored_any && fallback_scratch {
            if self.settings.welcome_tab_mode != WelcomeTabMode::Disabled {
                ensure_welcome_tab(&mut self.dock_state);
            } else {
                self.dock_state = create_default_layout(None);
            }
            self.active_doc_id = None;
        }
    }

    fn snapshot_and_save_session(&mut self) {
        let mut open_files = Vec::new();
        for doc in self.documents.values() {
            if let Some(p) = doc.path() {
                open_files.push(normalize_path(p));
            }
        }
        open_files.sort();
        open_files.dedup();
        let active_file = self
            .active_doc_id
            .and_then(|id| self.documents.get(&id))
            .and_then(|d| d.path())
            .map(normalize_path);
        let selected_interpreter = self
            .current_interpreter()
            .map(|i| lexical_normalize_path(&i.path));
        let selected_run_config_label = self
            .run_configs
            .get(self.selected_run_config)
            .map(RunConfig::label);
        let mut bp_map = HashMap::new();
        for (path, lines) in &self.breakpoints {
            if !lines.is_empty() {
                let sorted: Vec<usize> = lines.iter().copied().collect();
                bp_map.insert(normalize_path(path).to_string_lossy().into_owned(), sorted);
            }
        }
        let ws = WorkspaceSession {
            open_files,
            active_file,
            selected_interpreter,
            selected_run_config_label,
            breakpoints: bp_map,
        };
        self.session.set_workspace_session(&self.workspace_root, ws);
        let _ = save_session(&self.session);
    }

    fn save_all_dirty_saved_documents(&mut self) {
        let dirty_ids: Vec<u64> = self
            .documents
            .iter()
            .filter_map(|(&id, doc)| match doc {
                OpenDocument::Text(t) if !t.read_only && t.path.is_some() && t.is_dirty() => {
                    Some(id)
                }
                _ => None,
            })
            .collect();
        if dirty_ids.is_empty() {
            self.last_dirty_edit_at = None;
            return;
        }
        let trim = self.settings.trim_trailing_whitespace_on_save;
        let ensure_nl = self.settings.ensure_final_newline_on_save;
        let mut any_saved = false;
        for doc_id in dirty_ids {
            let saved_info = if let Some(OpenDocument::Text(text_doc)) =
                self.documents.get_mut(&doc_id)
            {
                text_doc.apply_save_formatting(trim, ensure_nl);
                match text_doc.save() {
                    Ok(saved_path) => Some((
                        saved_path,
                        text_doc.version,
                        text_doc.is_python(),
                        text_doc.to_string_content(),
                    )),
                    Err(err) => {
                        self.status_text = format!("Auto-save failed: {err}");
                        None
                    }
                }
            } else {
                None
            };
            if let Some((saved_path, version, is_python, content)) = saved_info {
                any_saved = true;
                if is_python {
                    let _ = self.cmd_tx.send(BackendCommand::DocumentSaved {
                        doc_id,
                        path: saved_path.clone(),
                        version,
                        content: Arc::from(content.as_str()),
                    });
                }
                self.git_worker.send(GitCommand::ComputeGutterDiff {
                    doc_id,
                    version,
                    path: saved_path,
                    content,
                });
            }
        }
        if any_saved {
            self.last_dirty_edit_at = None;
            self.git_worker.send(GitCommand::Refresh);
        }
    }

    fn switch_workspace(&mut self, norm_folder: PathBuf, restore_tabs: bool) {
        self.snapshot_and_save_session();

        let saved_ws = self.session.workspace_session(&norm_folder).cloned();
        self.session.record_recent_workspace(norm_folder.clone());
        let _ = save_session(&self.session);

        if restore_tabs {
            self.script_runner.stop();
            for (_, kernel) in self.kernels.drain() {
                kernel.shutdown();
            }
            for old_id in self.documents.keys().copied().collect::<Vec<_>>() {
                let _ = self
                    .cmd_tx
                    .send(BackendCommand::DocumentClosed { doc_id: old_id });
            }
            self.documents.clear();
            self.diagnostics_by_doc.clear();
            self.gutter_marks_by_doc.clear();
            self.active_doc_id = None;
            self.top_panel_collapsed = false;
            self.saved_top_tabs.clear();
            self.saved_top_active = None;
            self.dock_state = create_default_layout(None);
        }

        self.workspace_root = norm_folder.clone();
        self.project_tree.set_root(norm_folder.clone());
        self.close_quick_open(true);
        self.git_publish = None;
        self.tree_dialog = None;
        self.replace_confirm = None;
        self.packages_confirm = None;
        self.settings_modal = None;
        self.debug_session.send(DebugCommand::Stop);
        self.search_worker.send(SearchCommand::Cancel);
        self.search_state.reset_for_workspace();
        self.dismiss_autocomplete(None);
        self.last_dirty_edit_at = None;

        self.pending_restore_interpreter = saved_ws
            .as_ref()
            .and_then(|ws| ws.selected_interpreter.clone());
        self.pending_restore_run_config = saved_ws
            .as_ref()
            .and_then(|ws| ws.selected_run_config_label.clone());
        self.user_picked_interpreter = None;
        self.interpreters.clear();
        self.selected_interpreter = None;
        self.active_env = None;
        self.packages_state.invalidate_for_interpreter_change();

        let open_paths: HashSet<PathBuf> = self
            .documents
            .values()
            .filter_map(|doc| doc.path().map(normalize_path))
            .collect();
        self.recent_files
            .retain(|p| p.starts_with(&norm_folder) || open_paths.contains(p));
        let has_open_editor = self
            .documents
            .keys()
            .any(|id| self.dock_state.find_tab(&IdeTab::Editor(*id)).is_some());
        if !has_open_editor {
            self.dock_state = create_default_layout(None);
        }
        self.refresh_run_configs(None);
        self.apply_pending_run_config();
        self.status_text = format!("Opened workspace: {}", norm_folder.display());
        self.git_panel_state.reset_for_workspace();
        self.git_worker
            .send(GitCommand::SetWorkspace(norm_folder.clone()));
        let _ = self
            .cmd_tx
            .send(BackendCommand::OpenWorkspace(norm_folder.clone()));
        self.restore_workspace_session(
            saved_ws.as_ref(),
            restore_tabs && self.settings.restore_open_tabs,
            false,
        );
        self.queue_gutter_diff_for_all_open();
        self.env_scan_gen = self.env_scan_gen.wrapping_add(1);
        discover_interpreters_async(
            norm_folder,
            self.env_scan_gen,
            self.runtime_tx.clone(),
            Arc::clone(&self.repaint),
        );
    }

    fn current_interpreter(&self) -> Option<&PythonInterpreter> {
        self.selected_interpreter
            .and_then(|idx| self.interpreters.get(idx))
    }

    fn push_terminal(&mut self, kind: TerminalLineKind, text: impl Into<String>) {
        push_bounded_line(
            &mut self.terminal_lines,
            TerminalEntry {
                kind,
                text: text.into(),
            },
            MAX_TERMINAL_LINES,
        );
    }

    fn focus_terminal_tab(&mut self) {
        self.ensure_tool_tab(IdeTab::Run);
    }

    fn current_terminal_env(&self) -> TerminalEnvConfig {
        let (python_env_root, is_conda, env_label) = match self.current_interpreter() {
            Some(interp) if interp.is_virtual_env() => {
                let is_conda = interp.kind == InterpreterKind::CondaEnv;
                let root = if is_conda {
                    interp.path.parent().and_then(|p| {
                        if cfg!(windows) {
                            Some(p.to_path_buf())
                        } else {
                            p.parent().map(PathBuf::from)
                        }
                    })
                } else {
                    interp.path.parent().and_then(|p| p.parent()).map(PathBuf::from)
                };
                (root, is_conda, interp.env_name.clone())
            }
            _ => (None, false, None),
        };
        TerminalEnvConfig {
            cwd: self.workspace_root.clone(),
            python_env_root,
            is_conda,
            env_label,
        }
    }

    fn open_interactive_terminal(&mut self) {
        self.ensure_tool_tab(IdeTab::Terminal);
        let env = self.current_terminal_env();
        self.terminal_manager
            .ensure_initial_session(env, Arc::clone(&self.repaint));
        self.terminal_manager.request_focus();
    }

    fn open_git_publish_modal(&mut self, tab: GitPublishTab) {
        self.close_quick_open(false);
        self.dismiss_autocomplete(None);
        let folder_name = self
            .workspace_root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "project".to_owned());
        let (rname, rurl) = self
            .git_snapshot
            .as_ref()
            .map(|s| {
                (
                    s.summary.remote_name.as_deref(),
                    s.summary.remote_url.as_deref(),
                )
            })
            .unwrap_or((None, None));
        self.git_publish = Some(GitPublishState::open(tab, &folder_name, rname, rurl));
        if tab == GitPublishTab::GitHubCli {
            self.git_worker.send(GitCommand::CheckGhStatus);
        }
    }

    fn reload_clean_open_documents(&mut self) {
        let targets: Vec<(u64, PathBuf)> = self
            .documents
            .iter()
            .filter_map(|(&id, doc)| {
                if doc.is_dirty() {
                    return None;
                }
                doc.path().map(|p| (id, normalize_path(p)))
            })
            .collect();

        for (doc_id, path) in targets {
            if !path.exists() {
                continue;
            }
            if let Ok(reloaded) = OpenDocument::from_file(path.clone()) {
                if let OpenDocument::Text(ref text_doc) = reloaded {
                    if text_doc.is_python() {
                        let _ = self.cmd_tx.send(BackendCommand::OpenDocument {
                            doc_id,
                            path: text_doc.path.clone(),
                            version: text_doc.version,
                            content: Arc::from(text_doc.to_string_content()),
                        });
                    }
                    self.git_worker.send(GitCommand::ComputeGutterDiff {
                        doc_id,
                        version: text_doc.version,
                        path,
                        content: text_doc.to_string_content(),
                    });
                }
                self.documents.insert(doc_id, reloaded);
            }
        }
        self.project_tree.refresh();
    }

    fn focus_git_tab(&mut self) {
        self.ensure_tool_tab(IdeTab::Git);
    }

    fn queue_gutter_diff_for_all_open(&self) {
        for (&doc_id, doc) in &self.documents {
            if let OpenDocument::Text(text_doc) = doc {
                if let Some(path) = text_doc.path.as_ref() {
                    self.git_worker.send(GitCommand::ComputeGutterDiff {
                        doc_id,
                        version: text_doc.version,
                        path: path.clone(),
                        content: text_doc.to_string_content(),
                    });
                }
            }
        }
    }

    fn rebuild_git_tree_decorations(&mut self) {
        let mut decorations = GitTreeDecorations::default();
        let Some(ref snap) = self.git_snapshot else {
            self.git_tree_decorations = decorations;
            return;
        };
        let repo_root = normalize_path(&snap.summary.repo_root);
        for status in &snap.statuses {
            let kind = status
                .unstaged
                .or(status.staged)
                .unwrap_or(GitChangeKind::Modified);
            let abs = normalize_path(&status.abs_path);
            decorations.file_status.insert(abs.clone(), kind);
            let mut cur = abs.parent();
            while let Some(dir) = cur {
                decorations.dirty_dirs.insert(dir.to_path_buf());
                if dir == repo_root {
                    break;
                }
                cur = dir.parent();
            }
        }
        self.git_tree_decorations = decorations;
    }

    fn handle_discarded_file(&mut self, discarded_path: &Path) {
        let target = normalize_path(discarded_path);
        let matching_id = self.documents.iter().find_map(|(&id, doc)| {
            doc.path()
                .is_some_and(|p| normalize_path(p) == target)
                .then_some(id)
        });
        if let Some(doc_id) = matching_id {
            if target.exists() {
                if let Ok(reloaded) = OpenDocument::from_file(target.clone()) {
                    if let OpenDocument::Text(ref text_doc) = reloaded {
                        if text_doc.is_python() {
                            let _ = self.cmd_tx.send(BackendCommand::OpenDocument {
                                doc_id,
                                path: text_doc.path.clone(),
                                version: text_doc.version,
                                content: Arc::from(text_doc.to_string_content()),
                            });
                        }
                        self.git_worker.send(GitCommand::ComputeGutterDiff {
                            doc_id,
                            version: text_doc.version,
                            path: target.clone(),
                            content: text_doc.to_string_content(),
                        });
                    }
                    self.documents.insert(doc_id, reloaded);
                }
            } else {
                // Untracked file deleted: drop document and close its tab cleanly.
                if let Some(loc) = self.dock_state.find_tab(&IdeTab::Editor(doc_id)) {
                    self.dock_state.remove_tab(loc);
                }
                self.documents.remove(&doc_id);
                self.kernels.remove(&doc_id);
                self.diagnostics_by_doc.remove(&doc_id);
                self.gutter_marks_by_doc.remove(&doc_id);
                let _ = self
                    .cmd_tx
                    .send(BackendCommand::DocumentClosed { doc_id });
            }
        }
        self.project_tree.refresh();
    }

    fn open_new_project_modal(&mut self) {
        self.close_quick_open(false);
        self.dismiss_autocomplete(None);
        let default_parent = self
            .settings
            .default_projects_dir
            .clone()
            .filter(|p| p.is_dir())
            .or_else(|| self.workspace_root.parent().map(PathBuf::from))
            .unwrap_or_else(|| self.workspace_root.clone());
        self.new_project = Some(NewProjectState::new(
            default_parent,
            self.uv_available && self.settings.use_uv_when_available,
        ));
    }

    fn refresh_run_configs(&mut self, prefer_template: Option<ProjectTemplate>) {
        self.run_configs = detect_run_configs(&self.workspace_root);
        self.selected_run_config = match prefer_template {
            Some(ProjectTemplate::Django { .. }) => self
                .run_configs
                .iter()
                .position(|c| matches!(c, RunConfig::DjangoServer { .. }))
                .unwrap_or(0),
            Some(ProjectTemplate::FastApi) => self
                .run_configs
                .iter()
                .position(|c| matches!(c, RunConfig::FastApiServer { .. }))
                .unwrap_or(0),
            Some(ProjectTemplate::Flask) => self
                .run_configs
                .iter()
                .position(|c| matches!(c, RunConfig::FlaskServer { .. }))
                .unwrap_or(0),
            _ => self.selected_run_config.min(self.run_configs.len().saturating_sub(1)),
        };
    }

    fn open_folder_dialog(&mut self) {
        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
            let norm_folder = normalize_path(&folder);
            self.switch_workspace(norm_folder, false);
        }
    }

    fn browse_custom_interpreter(&mut self) {
        let mut dialog = rfd::FileDialog::new().set_title("Select Python Interpreter");
        #[cfg(windows)]
        {
            dialog = dialog.add_filter("Python Executable", &["exe"]);
        }

        if let Some(path) = dialog.pick_file() {
            if let Some(info) = inspect_interpreter(path.clone(), InterpreterKind::Custom) {
                let info_key = lexical_dedup_key(&info.path);
                let prev_key = self
                    .current_interpreter()
                    .map(|i| lexical_dedup_key(&i.path));
                if let Some(existing) = self
                    .interpreters
                    .iter()
                    .position(|i| lexical_dedup_key(&i.path) == info_key)
                {
                    self.selected_interpreter = Some(existing);
                } else {
                    self.interpreters.push(info.clone());
                    self.selected_interpreter = Some(self.interpreters.len() - 1);
                }
                self.user_picked_interpreter = Some(info.path.clone());
                if prev_key.as_deref() != Some(info_key.as_str()) {
                    self.active_env = None;
                    self.packages_state.invalidate_for_interpreter_change();
                }
                self.status_text = format!("Selected interpreter: {}", info.short_label());
                self.trigger_probe_current_interpreter();
                self.snapshot_and_save_session();
            } else {
                let msg = format!("Not a valid Python interpreter: {}", path.display());
                self.status_text = msg.clone();
                self.push_terminal(TerminalLineKind::Stderr, msg);
            }
        }
    }

    fn trigger_create_venv(&mut self) {
        if self.creating_venv {
            return;
        }
        let bases = base_interpreters(&self.interpreters);
        let base = bases
            .first()
            .or_else(|| self.current_interpreter())
            .map(|i| i.path.clone());

        let Some(base_python) = base else {
            let msg =
                "No base Python interpreter found to create .venv. Use 'Browse Python...' first.";
            self.status_text = msg.to_owned();
            self.push_terminal(TerminalLineKind::Stderr, msg);
            return;
        };

        self.creating_venv = true;
        let use_uv = self.uv_available && self.settings.use_uv_when_available;
        self.status_text = if use_uv {
            "Creating .venv virtual environment (uv)...".to_owned()
        } else {
            "Creating .venv virtual environment...".to_owned()
        };
        self.focus_terminal_tab();
        create_venv_async(
            base_python,
            self.workspace_root.clone(),
            use_uv,
            self.runtime_tx.clone(),
            Arc::clone(&self.repaint),
        );
    }

    fn run_active(&mut self) {
        let Some(python) = self.current_interpreter().map(|i| i.path.clone()) else {
            self.status_text = "No Python interpreter selected!".to_owned();
            self.push_terminal(
                TerminalLineKind::Stderr,
                "Please select or browse a Python interpreter first.",
            );
            self.focus_terminal_tab();
            return;
        };

        let active_cfg = self
            .run_configs
            .get(self.selected_run_config)
            .cloned()
            .unwrap_or(RunConfig::CurrentFile);

        match active_cfg {
            RunConfig::DjangoServer {
                manage_py,
                host_port,
            } => {
                let cwd = manage_py
                    .parent()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| self.workspace_root.clone());
                let target = ScriptTarget::ModuleArgs {
                    args: vec![
                        manage_py.to_string_lossy().into_owned(),
                        "runserver".to_owned(),
                        host_port.clone(),
                    ],
                    label: format!("Django runserver ({host_port})"),
                };
                self.status_text = format!("Running Django server on http://{host_port}/");
                self.focus_terminal_tab();
                self.script_runner.run(
                    python,
                    target,
                    cwd,
                    self.runtime_tx.clone(),
                    Arc::clone(&self.repaint),
                );
                return;
            }
            RunConfig::FastApiServer { module_app, cwd } => {
                let target = ScriptTarget::ModuleArgs {
                    args: vec![
                        "-m".to_owned(),
                        "uvicorn".to_owned(),
                        module_app.clone(),
                        "--reload".to_owned(),
                    ],
                    label: format!("FastAPI uvicorn ({module_app})"),
                };
                self.status_text = format!("Running FastAPI ({module_app})...");
                self.focus_terminal_tab();
                self.script_runner.run(
                    python,
                    target,
                    cwd,
                    self.runtime_tx.clone(),
                    Arc::clone(&self.repaint),
                );
                return;
            }
            RunConfig::FlaskServer { app_file } => {
                let cwd = app_file
                    .parent()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| self.workspace_root.clone());
                let app_name = app_file
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "app.py".to_owned());
                let target = ScriptTarget::ModuleArgs {
                    args: vec![
                        "-m".to_owned(),
                        "flask".to_owned(),
                        "--app".to_owned(),
                        app_name,
                        "run".to_owned(),
                        "--debug".to_owned(),
                    ],
                    label: "Flask dev server".to_owned(),
                };
                self.status_text = "Running Flask dev server...".to_owned();
                self.focus_terminal_tab();
                self.script_runner.run(
                    python,
                    target,
                    cwd,
                    self.runtime_tx.clone(),
                    Arc::clone(&self.repaint),
                );
                return;
            }
            RunConfig::CurrentFile => {}
        }

        let Some(doc_id) = self.active_doc_id else {
            return;
        };
        let is_notebook = matches!(self.documents.get(&doc_id), Some(OpenDocument::Notebook(_)));
        if is_notebook {
            if let Some(OpenDocument::Notebook(nb)) = self.documents.get(&doc_id) {
                let active_cell = nb.active_cell;
                self.handle_notebook_action(doc_id, NotebookAction::RunCell(active_cell));
            }
            return;
        }

        // ذخیره خودکار فایل در صورت تغییر پیش از اجرا
        // ذخیره خودکار فایل در صورت تغییر پیش از اجرا
        let (target, cwd, save_err) = {
            let Some(OpenDocument::Text(doc)) = self.documents.get_mut(&doc_id) else {
                return;
            };
            let save_err = if doc.path.is_some() && doc.is_dirty() {
                doc.save().err()
            } else {
                None
            };
            let (target, cwd) = if let Some(path) = doc.path.clone() {
                let dir = path
                    .parent()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| self.workspace_root.clone());
                (ScriptTarget::File(path), dir)
            } else {
                (
                    ScriptTarget::InlineCode {
                        label: doc.title.clone(),
                        code: doc.to_string_content(),
                    },
                    self.workspace_root.clone(),
                )
            };
            (target, cwd, save_err)
        };

        if let Some(err) = save_err {
            self.push_terminal(
                TerminalLineKind::Stderr,
                format!("Auto-save failed before run: {err}"),
            );
        }

        self.status_text = "Running Python script...".to_owned();
        self.focus_terminal_tab();
        self.script_runner.run(
            python,
            target,
            cwd,
            self.runtime_tx.clone(),
            Arc::clone(&self.repaint),
        );
    }

    fn handle_notebook_action(&mut self, doc_id: u64, action: NotebookAction) {
        match action {
            NotebookAction::StopKernel => {
                if let Some(k) = self.kernels.remove(&doc_id) {
                    k.shutdown();
                }
                if let Some(OpenDocument::Notebook(nb)) = self.documents.get_mut(&doc_id) {
                    nb.clear_running_flags();
                }
                self.status_text = "Notebook kernel stopped".to_owned();
            }
            NotebookAction::RestartKernel => {
                if let Some(k) = self.kernels.remove(&doc_id) {
                    k.shutdown();
                }
                if let Some(OpenDocument::Notebook(nb)) = self.documents.get_mut(&doc_id) {
                    nb.clear_running_flags();
                }
                if self.ensure_kernel(doc_id) {
                    self.status_text = "Notebook kernel restarted".to_owned();
                }
            }
            NotebookAction::RunCell(cell_idx) => {
                if !self.ensure_kernel(doc_id) {
                    return;
                }
                let code_opt = {
                    let Some(OpenDocument::Notebook(nb)) = self.documents.get_mut(&doc_id) else {
                        return;
                    };
                    let Some(cell) = nb.cells.get(cell_idx) else {
                        return;
                    };
                    if cell.kind != CellKind::Code {
                        return;
                    }
                    let code = cell.doc.to_string_content();
                    nb.mark_cell_running(cell_idx);
                    Some(code)
                };

                if let (Some(code), Some(kernel)) = (code_opt, self.kernels.get(&doc_id)) {
                    kernel.execute_cell(cell_idx, code);
                    self.status_text = format!("Executing cell {}...", cell_idx + 1);
                }
            }
            NotebookAction::RunAll => {
                if !self.ensure_kernel(doc_id) {
                    return;
                }
                let mut tasks = Vec::new();
                if let Some(OpenDocument::Notebook(nb)) = self.documents.get_mut(&doc_id) {
                    for idx in 0..nb.cells.len() {
                        if nb.cells[idx].kind == CellKind::Code {
                            let code = nb.cells[idx].doc.to_string_content();
                            nb.cells[idx].running = true;
                            tasks.push((idx, code));
                        }
                    }
                }
                if let Some(kernel) = self.kernels.get(&doc_id) {
                    for (idx, code) in tasks {
                        kernel.execute_cell(idx, code);
                    }
                    self.status_text = "Executing all notebook cells...".to_owned();
                }
            }
        }
    }

    fn ensure_kernel(&mut self, doc_id: u64) -> bool {
        let Some(python_path) = self.current_interpreter().map(|i| i.path.clone()) else {
            self.status_text = "No Python interpreter selected!".to_owned();
            self.push_terminal(
                TerminalLineKind::Stderr,
                "Select a Python interpreter before running notebook cells.",
            );
            return false;
        };

        // اگر مفسر تغییر کرده باشد، کرنل قبلی را ری‌استارت می‌کنیم
        if let Some(existing) = self.kernels.get(&doc_id) {
            if existing.python_path() == python_path {
                return true;
            }
            if let Some(old) = self.kernels.remove(&doc_id) {
                old.shutdown();
            }
        }

        let cwd = self
            .documents
            .get(&doc_id)
            .and_then(|d| d.path())
            .and_then(|p| p.parent())
            .map(PathBuf::from)
            .unwrap_or_else(|| self.workspace_root.clone());

        match NotebookKernel::spawn(
            doc_id,
            python_path.clone(),
            cwd,
            self.runtime_tx.clone(),
            Arc::clone(&self.repaint),
        ) {
            Ok(kernel) => {
                self.push_terminal(
                    TerminalLineKind::System,
                    format!("Started notebook kernel ({})", python_path.display()),
                );
                self.kernels.insert(doc_id, kernel);
                true
            }
            Err(err) => {
                self.status_text = err.clone();
                self.push_terminal(TerminalLineKind::Stderr, err);
                false
            }
        }
    }

    fn record_recent_file(&mut self, path: &Path) {
        let norm = normalize_path(path);
        self.recent_files.retain(|p| p != &norm);
        self.recent_files.insert(0, norm);
        self.recent_files.truncate(MAX_RECENT_FILES);
    }

    fn open_quick_open(&mut self, mode: PaletteMode) {
        self.dismiss_autocomplete(None);
        if let Some(state) = self.quick_open.as_mut() {
            state.switch_mode(mode);
        } else {
            self.quick_open = Some(QuickOpenState::open_with_mode(mode));
        }
    }

    fn close_quick_open(&mut self, restore_focus: bool) {
        self.quick_open = None;
        self.latest_quick_open_req += 1;
        if restore_focus {
            self.pending_focus_doc = self.active_doc_id;
        }
    }

    fn has_workspace_venv(&self) -> bool {
        self.interpreters
            .iter()
            .any(|i| i.kind == InterpreterKind::WorkspaceVenv)
            || is_pyvenv_dir(&self.workspace_root.join(".venv"))
    }

    fn trigger_probe_current_interpreter(&mut self) {
        if let Some(interp) = self.current_interpreter().cloned() {
            let interp_key = lexical_dedup_key(&interp.path);
            let already_probed = self
                .active_env
                .as_ref()
                .is_some_and(|env| lexical_dedup_key(&env.python_path) == interp_key);
            if !already_probed {
                probe_interpreter_env_async(
                    interp,
                    self.runtime_tx.clone(),
                    Arc::clone(&self.repaint),
                );
            }
        }
    }

    fn is_library_path(&self, path: &Path) -> bool {
        let Some(env) = self.active_env.as_ref() else {
            return false;
        };
        let norm = normalize_root_string(path);
        let matches_root = |root: &Path| {
            let nr = normalize_root_string(root);
            norm == nr
                || norm
                    .strip_prefix(nr.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        };
        env.stdlib_dir.as_deref().is_some_and(matches_root)
            || env.site_packages_dirs.iter().any(|p| matches_root(p))
    }

    fn open_file(&mut self, path: PathBuf) -> Option<u64> {
        self.open_file_with_mode(path, false)
    }

    fn open_file_with_mode(&mut self, path: PathBuf, force_read_only: bool) -> Option<u64> {
        if self.top_panel_collapsed {
            self.expand_top_panel();
        }
        let path = normalize_path(&path);
        let read_only = force_read_only || self.is_library_path(&path);
        if let Some((&existing_id, _)) = self.documents.iter().find(|(_, doc)| {
            doc.path()
                .is_some_and(|open_path| normalize_path(open_path) == path)
        }) {
            if read_only {
                if let Some(OpenDocument::Text(text_doc)) = self.documents.get_mut(&existing_id) {
                    text_doc.read_only = true;
                }
            }
            if let Some(location) = self.dock_state.find_tab(&IdeTab::Editor(existing_id)) {
                self.dock_state.set_active_tab(location);
            } else {
                self.push_editor_tab(existing_id);
            }
            self.active_doc_id = Some(existing_id);
            self.record_recent_file(&path);
            return Some(existing_id);
        }

        match OpenDocument::from_file(path.clone()) {
            Ok(mut doc) => {
                let doc_id = self.next_doc_id;
                self.next_doc_id += 1;
                if let OpenDocument::Text(ref mut text_doc) = doc {
                    text_doc.read_only = read_only;
                    let content = text_doc.to_string_content();
                    if text_doc.is_python() {
                        let _ = self.cmd_tx.send(BackendCommand::OpenDocument {
                            doc_id,
                            path: text_doc.path.clone(),
                            version: text_doc.version,
                            content: Arc::from(content.as_str()),
                        });
                    }
                    self.git_worker.send(GitCommand::ComputeGutterDiff {
                        doc_id,
                        version: text_doc.version,
                        path: path.clone(),
                        content,
                    });
                }
                self.status_text = format!("Opened {}", doc.title());
                self.documents.insert(doc_id, doc);
                self.push_editor_tab(doc_id);
                self.active_doc_id = Some(doc_id);
                self.record_recent_file(&path);
                Some(doc_id)
            }
            Err(err) => {
                let msg = format!("Cannot open {}: {err}", path.display());
                self.status_text = msg.clone();
                self.push_terminal(TerminalLineKind::Stderr, msg);
                None
            }
        }
    }

    fn jump_to_location(&mut self, loc: DefinitionLocation) {
        if self.top_panel_collapsed {
            self.expand_top_panel();
        }
        let target_doc_id =
            if let Some(id) = loc.doc_id.filter(|id| self.documents.contains_key(id)) {
                if loc.is_external_library {
                    if let Some(OpenDocument::Text(text_doc)) = self.documents.get_mut(&id) {
                        text_doc.read_only = true;
                    }
                }
                if let Some(tab_loc) = self.dock_state.find_tab(&IdeTab::Editor(id)) {
                    self.dock_state.set_active_tab(tab_loc);
                }
                self.active_doc_id = Some(id);
                if let Some(path) = loc.path.as_deref() {
                    self.record_recent_file(path);
                }
                Some(id)
            } else if let Some(path) = loc.path {
                self.open_file_with_mode(path, loc.is_external_library)
            } else {
                None
            };

        if let Some(doc_id) = target_doc_id {
            if let Some(OpenDocument::Text(text_doc)) = self.documents.get_mut(&doc_id) {
                text_doc.unfold_containing(loc.line as usize);
                text_doc.set_cursor_line_col(loc.line as usize, loc.col as usize, false);
                self.pending_focus_scroll = Some(doc_id);
                self.autocomplete = None;
            }
        }
    }

    fn dismiss_autocomplete(&mut self, doc_id: Option<u64>) {
        let should_clear = match (doc_id, self.autocomplete.as_ref()) {
            (Some(target), Some(ac)) => ac.doc_id == target,
            (None, _) => true,
            (Some(_), None) => false,
        };
        if should_clear {
            self.autocomplete = None;
            self.latest_completion_req = self.next_request_id;
            self.next_request_id += 1;
        }
    }

    fn accept_autocomplete(&mut self, doc_id: u64, item_index: usize) {
        let Some(ac) = self.autocomplete.take() else {
            return;
        };
        self.latest_completion_req = self.next_request_id;
        self.next_request_id += 1;
        if ac.doc_id != doc_id {
            return;
        }
        let Some(item) = ac.items.get(item_index) else {
            return;
        };

        let update = if let Some(OpenDocument::Text(text_doc)) = self.documents.get_mut(&doc_id) {
            if text_doc.version != ac.version {
                return;
            }
            text_doc.replace_byte_range(
                ac.replace_start_byte,
                ac.replace_end_byte,
                item.insert_text.as_deref().unwrap_or(&item.label),
            );
            Some((
                text_doc.path.clone(),
                text_doc.version,
                Arc::from(text_doc.to_string_content()),
            ))
        } else {
            None
        };

        if let Some((path, version, content)) = update {
            let _ = self.cmd_tx.send(BackendCommand::DocumentChanged {
                doc_id,
                path,
                version,
                content,
            });
        }
    }

    fn push_editor_tab(&mut self, doc_id: u64) {
        insert_editor_tab(&mut self.dock_state, doc_id, self.documents.keys().copied());
    }

    fn save_active_document(&mut self) {
        let Some(doc_id) = self.active_doc_id else {
            return;
        };
        let (result, saved_sync) = {
            let Some(doc) = self.documents.get_mut(&doc_id) else {
                return;
            };
            if doc.is_read_only() {
                self.status_text = "Read-only library file cannot be saved.".to_owned();
                return;
            }

            let default_name = doc.title().to_owned();
            let result = if doc.path().is_some() {
                if let OpenDocument::Text(text_doc) = doc {
                    text_doc.apply_save_formatting(
                        self.settings.trim_trailing_whitespace_on_save,
                        self.settings.ensure_final_newline_on_save,
                    );
                }
                doc.save()
            } else if let Some(target_path) = rfd::FileDialog::new()
                .set_file_name(&default_name)
                .save_file()
            {
                if let OpenDocument::Text(text_doc) = doc {
                    text_doc.apply_save_formatting(
                        self.settings.trim_trailing_whitespace_on_save,
                        self.settings.ensure_final_newline_on_save,
                    );
                }
                doc.save_as(target_path)
            } else {
                return;
            };

            let sync = match doc {
                OpenDocument::Text(text_doc) if text_doc.is_python() => {
                    Some((text_doc.version, Arc::from(text_doc.to_string_content())))
                }
                _ => None,
            };
            (result, sync)
        };

        match result {
            Ok(saved_path) => {
                let norm_saved = normalize_path(&saved_path);
                if let Some(migrated) = self.unsaved_breakpoints.remove(&doc_id) {
                    let target_key = breakpoint_path_key(&norm_saved);
                    let existing_key = self
                        .breakpoints
                        .keys()
                        .find(|k| breakpoint_path_key(k) == target_key)
                        .cloned()
                        .unwrap_or_else(|| norm_saved.clone());
                    let entry = self.breakpoints.entry(existing_key.clone()).or_default();
                    entry.extend(migrated);
                    let lines: Vec<usize> = entry.iter().copied().collect();
                    self.debug_session.send(DebugCommand::UpdateBreakpoints {
                        path: existing_key,
                        lines,
                    });
                }
                self.debug_temp_map.retain(|_, &mut id| id != doc_id);
                let msg = format!("Saved {}", saved_path.display());
                self.status_text = msg.clone();
                self.push_terminal(TerminalLineKind::System, msg);
                self.project_tree.refresh();
                self.record_recent_file(&saved_path);
                self.git_worker.send(GitCommand::Refresh);
                if let Some((version, content)) = saved_sync {
                    let _ = self.cmd_tx.send(BackendCommand::DocumentSaved {
                        doc_id,
                        path: saved_path.clone(),
                        version,
                        content: Arc::clone(&content),
                    });
                }
                if let Some(OpenDocument::Text(text_doc)) = self.documents.get(&doc_id) {
                    self.git_worker.send(GitCommand::ComputeGutterDiff {
                        doc_id,
                        version: text_doc.version,
                        path: saved_path,
                        content: text_doc.to_string_content(),
                    });
                }
            }
            Err(err) => {
                let msg = format!("Save failed: {err}");
                self.status_text = msg.clone();
                self.push_terminal(TerminalLineKind::Stderr, msg);
            }
        }
    }

    fn poll_events(&mut self) {
        loop {
            let event = match self.event_rx.try_recv() {
                Ok(ev) => ev,
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    if !self.backend_disconnected {
                        self.backend_disconnected = true;
                        let msg = "Backend worker disconnected unexpectedly".to_owned();
                        self.status_text = msg.clone();
                        self.pyrefly_status = PyreflyStatus::Failed {
                            path: None,
                            reason: msg,
                        };
                    }
                    break;
                }
            };
            match event {
                BackendEvent::StatusMessage(msg) => {
                    self.status_text = msg;
                }
                BackendEvent::IndexingProgress { done, total } => {
                    self.status_text = format!("Indexing workspace: {done}/{total}");
                }
                BackendEvent::ColdIndexingProgress {
                    done,
                    total,
                    current_pkg,
                } => {
                    if total > 0 && done < total {
                        self.cold_index_status = Some(format!(
                            "Indexing stdlib & packages: {done}/{total} ({current_pkg})..."
                        ));
                    } else {
                        self.cold_index_status = None;
                    }
                }
                BackendEvent::PyreflyStatusChanged(status) => {
                    self.pyrefly_status = status;
                }
                BackendEvent::DiagnosticsUpdated {
                    doc_id,
                    version,
                    diagnostics,
                } => {
                    let is_current = self
                        .documents
                        .get(&doc_id)
                        .is_some_and(|d| d.version() == version);
                    if is_current {
                        if diagnostics.is_empty() {
                            self.diagnostics_by_doc.remove(&doc_id);
                        } else {
                            self.diagnostics_by_doc.insert(doc_id, diagnostics);
                        }
                    }
                }
                BackendEvent::CompletionsReady(list) => {
                    if list.request_id != self.latest_completion_req {
                        continue;
                    }
                    let matches_doc = self.active_doc_id == Some(list.doc_id)
                        && self
                            .documents
                            .get(&list.doc_id)
                            .is_some_and(|d| d.version() == list.version);
                    if !matches_doc {
                        continue;
                    }
                    if list.items.is_empty() {
                        self.autocomplete = None;
                    } else {
                        self.autocomplete = Some(AutocompletePopupState {
                            doc_id: list.doc_id,
                            version: list.version,
                            replace_start_byte: list.replace_start_byte,
                            replace_end_byte: list.replace_end_byte,
                            items: list.items,
                            selected: 0,
                        });
                    }
                }
                BackendEvent::GotoDefinitionResult {
                    request_id,
                    location,
                } => {
                    if request_id != self.latest_goto_req {
                        continue;
                    }
                    if let Some(loc) = location {
                        self.jump_to_location(loc);
                    } else {
                        self.status_text = "Definition not found".to_owned();
                    }
                }
                BackendEvent::QuickOpenResults { request_id, items } => {
                    if request_id != self.latest_quick_open_req {
                        continue;
                    }
                    if let Some(qo) = self.quick_open.as_mut() {
                        qo.apply_results(request_id, items);
                    }
                }
            }
        }

        while let Ok(event) = self.runtime_rx.try_recv() {
            match event {
                RuntimeEvent::InterpretersDiscovered {
                    workspace_gen,
                    interpreters: list,
                } => {
                    if workspace_gen != self.env_scan_gen {
                        continue;
                    }
                    let prev_key = self
                        .current_interpreter()
                        .map(|i| lexical_dedup_key(&i.path));
                    let restore_path = self.pending_restore_interpreter.take();
                    let user_pick_key = self
                        .user_picked_interpreter
                        .as_deref()
                        .map(lexical_dedup_key);
                    self.interpreters = list;
                    let best_ws_venv = select_best_workspace_venv_index(&self.interpreters);

                    // Priority:
                    // 1. Explicit interpreter picked by the user in this session (if still found).
                    // 2. Saved session interpreter ONLY if inside workspace, non-System, or no workspace venv exists.
                    // 3. Highest-priority WorkspaceVenv (.venv > venv > env > .env > other pyvenv.cfg).
                    // 4. Previous interpreter if still present, else first discovered interpreter.
                    let chosen = user_pick_key
                        .as_deref()
                        .and_then(|pk| {
                            self.interpreters
                                .iter()
                                .position(|i| lexical_dedup_key(&i.path) == pk)
                        })
                        .or_else(|| {
                            restore_path.as_deref().and_then(|target| {
                                let target_key = lexical_dedup_key(target);
                                let idx = self
                                    .interpreters
                                    .iter()
                                    .position(|i| lexical_dedup_key(&i.path) == target_key)?;
                                let interp = &self.interpreters[idx];
                                let allowed = is_path_inside_workspace(
                                    &interp.path,
                                    &self.workspace_root,
                                ) || interp.kind != InterpreterKind::System
                                    || best_ws_venv.is_none();
                                allowed.then_some(idx)
                            })
                        })
                        .or(best_ws_venv)
                        .or_else(|| {
                            prev_key.as_deref().and_then(|pk| {
                                self.interpreters
                                    .iter()
                                    .position(|i| lexical_dedup_key(&i.path) == pk)
                            })
                        })
                        .or_else(|| (!self.interpreters.is_empty()).then_some(0));

                    self.selected_interpreter = chosen;
                    let new_key = self
                        .current_interpreter()
                        .map(|i| lexical_dedup_key(&i.path));
                    if new_key != prev_key {
                        self.active_env = None;
                        self.packages_state.invalidate_for_interpreter_change();
                    }

                    self.status_text = match self.current_interpreter() {
                        Some(py) => format!("Interpreter: {}", py.short_label()),
                        None => "No Python interpreter found".to_owned(),
                    };
                    self.trigger_probe_current_interpreter();
                }
                RuntimeEvent::InterpreterEnvReady(env_opt) => {
                    if let Some(env) = env_opt {
                        let matches_current = self.current_interpreter().is_some_and(|i| {
                            lexical_dedup_key(&i.path) == lexical_dedup_key(&env.python_path)
                        });
                        if matches_current {
                            self.active_env = Some(env.clone());
                            let _ = self.cmd_tx.send(BackendCommand::SetInterpreter(env));
                        }
                    }
                }
                RuntimeEvent::VenvCreated(res) => {
                    self.creating_venv = false;
                    match res {
                        Ok(info) => {
                            let info_key = lexical_dedup_key(&info.path);
                            self.interpreters
                                .retain(|i| lexical_dedup_key(&i.path) != info_key);
                            self.interpreters.insert(0, info.clone());
                            self.selected_interpreter = Some(0);
                            self.user_picked_interpreter = Some(info.path.clone());
                            self.project_tree.refresh();
                            self.status_text = format!("Active: {}", info.short_label());
                            self.active_env = None;
                            self.packages_state.invalidate_for_interpreter_change();
                            self.trigger_probe_current_interpreter();
                            self.snapshot_and_save_session();
                        }
                        Err(err) => {
                            self.status_text = format!("venv error: {err}");
                        }
                    }
                }
                RuntimeEvent::ProjectCreationStep(step) => {
                    self.status_text = step.clone();
                    if let Some(np) = self.new_project.as_mut() {
                        np.step_text = step;
                    }
                }
                RuntimeEvent::ProjectCreated(res) => match res {
                    Ok(created) => {
                        self.new_project = None;
                        self.script_runner.stop();
                        for (_, kernel) in self.kernels.drain() {
                            kernel.shutdown();
                        }
                        for old_id in self.documents.keys().copied().collect::<Vec<_>>() {
                            let _ = self
                                .cmd_tx
                                .send(BackendCommand::DocumentClosed { doc_id: old_id });
                        }
                        self.documents.clear();
                        self.diagnostics_by_doc.clear();
                        self.gutter_marks_by_doc.clear();
                        self.git_panel_state.reset_for_workspace();
                        self.git_publish = None;
                        self.tree_dialog = None;
                        self.replace_confirm = None;
                        self.packages_confirm = None;
                        self.debug_session.send(DebugCommand::Stop);
                        self.search_worker.send(SearchCommand::Cancel);
                        self.search_state.reset_for_workspace();
                        self.autocomplete = None;
                        self.find_bar = None;
                        self.quick_open = None;
                        self.recent_files.clear();
                        self.active_doc_id = None;
                        self.top_panel_collapsed = false;
                        self.saved_top_tabs.clear();
                        self.saved_top_active = None;
                        self.dock_state = create_default_layout(None);

                        let norm_root = normalize_path(&created.project_dir);
                        self.snapshot_and_save_session();
                        self.workspace_root = norm_root.clone();
                        self.session.record_recent_workspace(norm_root.clone());
                        let _ = save_session(&self.session);
                        self.project_tree.set_root(norm_root.clone());
                        self.refresh_run_configs(Some(created.template));
                        self.git_worker.send(GitCommand::SetWorkspace(norm_root.clone()));
                        let _ = self
                            .cmd_tx
                            .send(BackendCommand::OpenWorkspace(norm_root.clone()));

                        self.user_picked_interpreter = None;
                        self.interpreters.clear();
                        self.selected_interpreter = None;
                        self.active_env = None;
                        self.packages_state.invalidate_for_interpreter_change();
                        if let Some(interp) = created.interpreter {
                            let info_key = lexical_dedup_key(&interp.path);
                            self.interpreters
                                .retain(|i| lexical_dedup_key(&i.path) != info_key);
                            self.interpreters.insert(0, interp);
                            self.selected_interpreter = Some(0);
                            self.trigger_probe_current_interpreter();
                        }
                        self.env_scan_gen = self.env_scan_gen.wrapping_add(1);
                        discover_interpreters_async(
                            norm_root.clone(),
                            self.env_scan_gen,
                            self.runtime_tx.clone(),
                            Arc::clone(&self.repaint),
                        );

                        if let Some(entry) = created.entry_file {
                            if let Some(doc_id) = self.open_file(entry) {
                                self.dock_state = create_default_layout(Some(doc_id));
                                self.pending_focus_doc = Some(doc_id);
                            }
                        }
                        self.status_text = format!(
                            "Created project: {}",
                            norm_root
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| norm_root.display().to_string())
                        );
                    }
                    Err(err) => {
                        self.status_text = format!("New project failed: {err}");
                        if let Some(np) = self.new_project.as_mut() {
                            np.creating = false;
                            np.error_text = Some(err);
                        }
                    }
                },
                RuntimeEvent::TerminalLine { kind, text } => {
                    self.push_terminal(kind, text);
                }
                RuntimeEvent::ScriptFinished { exit_code } => {
                    self.status_text = match exit_code {
                        Some(0) => "Finished (exit code 0)".to_owned(),
                        Some(c) => format!("Finished with exit code {c}"),
                        None => "Script stopped".to_owned(),
                    };
                }
                RuntimeEvent::CellFinished {
                    doc_id,
                    cell_idx,
                    execution_count,
                    outputs,
                } => {
                    if let Some(OpenDocument::Notebook(nb)) = self.documents.get_mut(&doc_id) {
                        let converted = outputs.into_iter().map(convert_kernel_output).collect();
                        nb.apply_cell_result(cell_idx, execution_count, converted);
                    }
                    self.status_text =
                        format!("Cell {} completed [{}]", cell_idx + 1, execution_count);
                }
                RuntimeEvent::KernelStopped { doc_id } => {
                    self.kernels.remove(&doc_id);
                    if let Some(OpenDocument::Notebook(nb)) = self.documents.get_mut(&doc_id) {
                        nb.clear_running_flags();
                    }
                }
                RuntimeEvent::PackagesListed {
                    python_path,
                    result,
                } => {
                    if self
                        .current_interpreter()
                        .is_some_and(|i| i.path == python_path)
                    {
                        self.packages_state.apply_listed(python_path, result);
                    } else {
                        self.packages_state.loading = false;
                    }
                }
                RuntimeEvent::OutdatedPackagesChecked {
                    python_path,
                    result,
                } => {
                    if self
                        .current_interpreter()
                        .is_some_and(|i| i.path == python_path)
                    {
                        self.packages_state.apply_outdated(result);
                    } else {
                        self.packages_state.checking_outdated = false;
                    }
                }
                RuntimeEvent::PackageLogLine {
                    kind,
                    text,
                    replace_last,
                } => {
                    self.packages_state.push_log(kind, text, replace_last);
                }
                RuntimeEvent::PackageProgress(progress) => {
                    self.packages_state.set_progress(progress);
                }
                RuntimeEvent::PackageOperationFinished(res) => {
                    self.packages_state.set_progress(None);
                    self.packages_state.last_feedback = Some((res.ok, res.summary.clone()));
                    self.status_text = res.summary.clone();
                    if res.ok {
                        if res.mutates_env {
                            if matches!(
                                res.action,
                                PackageActionKind::Install | PackageActionKind::Upgrade
                            ) {
                                self.packages_state.install_input.clear();
                            }
                            self.refresh_installed_packages();
                            self.active_env = None;
                            self.trigger_probe_current_interpreter();
                        }
                        if res.action == PackageActionKind::FreezeRequirements {
                            self.project_tree.refresh();
                        }
                    }
                }
            }
        }

        while let Ok(event) = self.git_worker.try_recv() {
            match event {
                GitEvent::SnapshotUpdated(snap_opt) => {
                    if let Some(ref snap) = snap_opt {
                        self.git_panel_state.sync_selection_with_snapshot(snap);
                    } else {
                        self.git_panel_state.selected_file = None;
                        self.git_panel_state.active_diff = None;
                    }
                    self.git_snapshot = snap_opt;
                    self.rebuild_git_tree_decorations();
                    self.project_tree.refresh();
                    if let Some((rel_path, staged)) = self.git_panel_state.selected_file.clone() {
                        self.git_worker
                            .send(GitCommand::LoadFileDiff { rel_path, staged });
                    }
                    self.queue_gutter_diff_for_all_open();
                }
                GitEvent::GutterDiffUpdated {
                    doc_id,
                    version,
                    marks,
                } => {
                    let is_current = self
                        .documents
                        .get(&doc_id)
                        .is_some_and(|d| d.version() == version);
                    if is_current {
                        if marks.is_empty() {
                            self.gutter_marks_by_doc.remove(&doc_id);
                        } else {
                            self.gutter_marks_by_doc.insert(doc_id, marks);
                        }
                    }
                }
                GitEvent::FileDiffLoaded {
                    rel_path,
                    staged,
                    diff,
                } => {
                    self.git_panel_state.apply_diff(rel_path, staged, diff);
                }
                GitEvent::ActionStarted(msg) => {
                    self.git_panel_state.busy_status = Some(msg.clone());
                    self.status_text = msg.clone();
                    if let Some(gp) = self.git_publish.as_mut() {
                        gp.busy = true;
                        gp.status_text = msg;
                    }
                }
                GitEvent::GhStatusChecked(status) => {
                    if let Some(gp) = self.git_publish.as_mut() {
                        gp.checking_gh = false;
                        gp.gh_status = Some(status);
                    }
                }
                GitEvent::ActionResult {
                    ok,
                    message,
                    detail,
                    discarded_path,
                    working_tree_changed,
                } => {
                    self.git_panel_state.busy_status = None;
                    if ok
                        && (message.starts_with("Commit created.")
                            || message.starts_with("Commit amended."))
                    {
                        self.git_panel_state.commit_message.clear();
                        self.git_panel_state.amend = false;
                    }
                    if let Some(gp) = self.git_publish.as_mut() {
                        gp.busy = false;
                        if ok
                            && (message.starts_with("Published")
                                || message.starts_with("Added remote")
                                || message.starts_with("Updated remote"))
                        {
                            self.git_publish = None;
                        } else if !ok {
                            gp.error_text = Some(message.clone());
                        }
                    }
                    if !ok || detail.is_some() {
                        let kind = if ok {
                            TerminalLineKind::System
                        } else {
                            TerminalLineKind::Stderr
                        };
                        let log_text = detail.as_deref().unwrap_or(message.as_str());
                        self.push_terminal(kind, format!("[git] {log_text}"));
                    }
                    self.git_panel_state.last_feedback = Some((ok, message.clone()));
                    self.status_text = message;
                    if let Some(path) = discarded_path {
                        self.handle_discarded_file(&path);
                    } else if ok && working_tree_changed {
                        self.reload_clean_open_documents();
                    }
                }
            }
        }

        while let Ok(event) = self.search_worker.try_recv() {
            match event {
                SearchEvent::Searching { request_id } => {
                    if request_id == self.search_state.latest_request_id {
                        self.search_state.searching = true;
                    }
                }
                SearchEvent::Results(summary) => {
                    self.search_state.apply_summary(summary);
                }
                SearchEvent::ReplaceFinished {
                    files_changed,
                    replacements,
                    errors,
                } => {
                    let (open_files, open_reps) =
                        self.pending_replace_open_totals.take().unwrap_or((0, 0));
                    let total_files = open_files + files_changed;
                    let total_reps = open_reps + replacements;
                    let msg = if errors.is_empty() {
                        format!(
                            "Replaced {total_reps} occurrence{} in {total_files} file{}",
                            if total_reps == 1 { "" } else { "s" },
                            if total_files == 1 { "" } else { "s" }
                        )
                    } else {
                        for err in &errors {
                            self.push_terminal(
                                TerminalLineKind::Stderr,
                                format!("[search] {err}"),
                            );
                        }
                        format!(
                            "Replaced {total_reps} occurrence(s) in {total_files} file(s) ({} error(s))",
                            errors.len()
                        )
                    };
                    self.search_state.last_feedback = Some((errors.is_empty(), msg.clone()));
                    self.status_text = msg;
                    if files_changed > 0 || open_files > 0 {
                        let _ = self
                            .cmd_tx
                            .send(BackendCommand::OpenWorkspace(self.workspace_root.clone()));
                        self.git_worker.send(GitCommand::Refresh);
                    }
                    if !self.search_state.options.query.is_empty() {
                        self.trigger_project_search();
                    }
                }
            }
        }

        while let Ok(ev) = self.debug_session.try_recv() {
            match ev {
                DebugEvent::Started { engine } => {
                    self.debug_state.engine = Some(engine);
                    self.status_text = format!("Debugging ({})", engine.label());
                }
                DebugEvent::StateChanged(next) => {
                    if let DebugState::Paused {
                        file: Some(ref f),
                        line: Some(l),
                        ..
                    } = next
                    {
                        self.jump_to_debug_line(f.clone(), l);
                    }
                    self.debug_state.on_state_changed(next);
                }
                DebugEvent::StackFrames(frames) => {
                    self.debug_state.selected_frame_id = frames.first().map(|f| f.id);
                    self.debug_state.frames = frames;
                }
                DebugEvent::ScopesLoaded { frame_id, scopes } => {
                    if self.debug_state.selected_frame_id == Some(frame_id)
                        || self.debug_state.selected_frame_id.is_none()
                    {
                        self.debug_state.scopes = scopes;
                    }
                }
                DebugEvent::VariablesLoaded {
                    variables_reference,
                    variables,
                } => {
                    self.debug_state
                        .vars_by_ref
                        .insert(variables_reference, variables);
                }
                DebugEvent::EvalResult { expression, result } => {
                    let log_text = match &result {
                        Ok(v) => format!("{expression} => {v}\n"),
                        Err(e) => format!("{expression} => ERROR: {e}\n"),
                    };
                    self.debug_state
                        .push_output(OutputCategory::Console, log_text);
                    self.debug_state.watch_history.push((expression, result));
                }
                DebugEvent::Output { category, text } => {
                    self.debug_state.push_output(category, text);
                }
                DebugEvent::Error(err) => {
                    self.debug_state.last_error = Some(err.clone());
                    self.debug_state
                        .push_output(OutputCategory::Stderr, format!("{err}\n"));
                    self.status_text = format!("Debug error: {err}");
                }
            }
        }

        let mut finished_persian: Option<Result<PersianPackResult, String>> = None;
        if let Some(ref rx) = self.persian_rx {
            if let Ok(res) = rx.try_recv() {
                finished_persian = Some(res);
            }
        }
        if let Some(res) = finished_persian {
            self.persian_rx = None;
            self.persian_download_running = false;
            match res {
                Ok(ok) => {
                    self.custom_fonts = list_custom_fonts();
                    self.reload_locale();
                    let status = match ok.font_error {
                        None => "Downloaded Persian locale (fa.json) and Vazirmatn font.".to_owned(),
                        Some(err) => format!(
                            "Installed fa.json; Vazirmatn download failed ({err}). Using OS Persian font fallback."
                        ),
                    };
                    self.persian_download_status = Some(status.clone());
                    self.pack_feedback = Some((true, status.clone()));
                    self.status_text = status;
                    // Mark font fallback dirty so next live update reloads Vazirmatn immediately.
                    self.applied_persian_fallback = !self.settings.persian_font_enabled;
                }
                Err(err) => {
                    let msg = format!("Persian pack failed: {err}");
                    self.persian_download_status = Some(msg.clone());
                    self.pack_feedback = Some((false, msg.clone()));
                    self.status_text = msg;
                }
            }
        }

        let finished_update = self
            .update_rx
            .as_ref()
            .and_then(|rx| rx.try_recv().ok());
        if let Some(res) = finished_update {
            self.update_rx = None;
            self.checking_updates = false;
            let manual = self.update_check_manual;
            self.update_check_manual = false;
            match res {
                UpdateCheckResult::UpdateAvailable(info) => {
                    if manual || (self.settings.notifications_enabled && self.settings.notify_updates)
                    {
                        self.push_update_notification(&info.tag_name, info.html_url);
                        if manual {
                            self.status_text = format!(
                                "Update available: {} (close dialogs to view toast)",
                                info.tag_name
                            );
                        }
                    }
                }
                UpdateCheckResult::UpToDate(ver) => {
                    if manual {
                        let msg = format!("You're up to date (v{ver}).");
                        self.status_text = msg.clone();
                        self.notifications.push(
                            NotificationKind::Success,
                            "Up to Date",
                            msg,
                            vec![NotificationAction::primary("ok", "OK")],
                        );
                    }
                }
                UpdateCheckResult::Error(err) => {
                    if manual {
                        let msg = format!("Unable to check for updates: {err}");
                        self.status_text = msg.clone();
                        self.notifications.push(
                            NotificationKind::Warning,
                            "Update Check Failed",
                            "Could not reach GitHub releases. Check your internet connection and try again.",
                            vec![NotificationAction::primary("ok", "OK")],
                        );
                    }
                }
            }
        }
    }
}

impl eframe::App for PyRustApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.poll_events();
        self.poll_copy4ai(ctx);

        // Global Settings shortcut (`Ctrl+,`)
        if self.new_project.is_none()
            && self.git_publish.is_none()
            && self.tree_dialog.is_none()
            && self.replace_confirm.is_none()
            && self.packages_confirm.is_none()
            && self.panels_help.is_none()
            && self.about_licenses.is_none()
            && self.quick_open.is_none()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma))
        {
            if self.settings_modal.is_some() {
                if let Some(modal) = self.settings_modal.take() {
                    self.settings = modal.original;
                    self.apply_live_settings(ctx);
                }
            } else {
                self.open_settings_modal();
            }
        }

        // میانبر New Project (`Ctrl+Alt+N`)
        if self.new_project.is_none()
            && self.git_publish.is_none()
            && self.tree_dialog.is_none()
            && self.replace_confirm.is_none()
            && self.packages_confirm.is_none()
            && self.panels_help.is_none()
            && self.about_licenses.is_none()
            && self.settings_modal.is_none()
            && ctx.input_mut(|i| {
                i.consume_key(
                    egui::Modifiers::COMMAND | egui::Modifiers::ALT,
                    egui::Key::N,
                )
            })
        {
            self.open_new_project_modal();
        }

        // میانبرهای سراسری Quick Open & Navigation (only when other modals are closed)
        if self.new_project.is_none()
            && self.git_publish.is_none()
            && self.tree_dialog.is_none()
            && self.replace_confirm.is_none()
            && self.packages_confirm.is_none()
            && self.panels_help.is_none()
            && self.about_licenses.is_none()
            && self.settings_modal.is_none()
        {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::F12)) {
                self.open_interactive_terminal();
            } else if ctx.input_mut(|i| {
                i.consume_key(
                    egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                    egui::Key::F,
                )
            }) {
                self.open_search_panel(false);
            } else if ctx.input_mut(|i| {
                i.consume_key(
                    egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                    egui::Key::R,
                )
            }) {
                self.open_search_panel(true);
            } else if ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::P)
                    || i.consume_key(
                        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                        egui::Key::N,
                    )
            }) {
                self.open_quick_open(PaletteMode::Files);
            } else if ctx.input_mut(|i| {
                i.consume_key(
                    egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                    egui::Key::O,
                )
            }) {
                self.open_quick_open(PaletteMode::WorkspaceSymbols);
            } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F12)) {
                self.open_quick_open(PaletteMode::DocumentSymbols);
            } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::G)) {
                self.open_quick_open(PaletteMode::GoToLine);
            }
        }

        // Snapshot modal state before rendering `DockArea` so editors cannot receive
        // keyboard or pointer events (or steal focus) even on the closing frame.
        let modal_open = self.quick_open.is_some()
            || self.new_project.is_some()
            || self.git_publish.is_some()
            || self.tree_dialog.is_some()
            || self.replace_confirm.is_some()
            || self.packages_confirm.is_some()
            || self.settings_modal.is_some()
            || self.panels_help.is_some()
            || self.about_licenses.is_some();

        // میانبرهای سراسری
        if !modal_open {
            // Check Ctrl+Shift+J before Ctrl+J so Shift isn't swallowed by the non-shifted shortcut.
            if ctx.input_mut(|i| {
                i.consume_key(
                    egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                    egui::Key::J,
                )
            }) {
                self.toggle_top_panel();
            } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::J)) {
                self.toggle_bottom_panel();
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::W)) {
                if let Some(doc_id) = self.active_doc_id {
                    self.close_editor_doc(doc_id);
                }
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S)) {
                self.save_active_document();
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F9)) {
                self.toggle_breakpoint_at_cursor();
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::F9)) {
                self.debug_active();
            }
            if self.debug_state.is_active()
                && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F2))
            {
                self.debug_session.send(DebugCommand::Stop);
            }
            if self.debug_state.is_paused() {
                if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F8)) {
                    self.debug_session.send(DebugCommand::StepOver);
                } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F7)) {
                    self.debug_session.send(DebugCommand::StepInto);
                } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::F8)) {
                    self.debug_session.send(DebugCommand::StepOut);
                } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F5)) {
                    self.debug_session.send(DebugCommand::Continue);
                }
            } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F5)) {
                self.run_active();
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Num0)) {
                self.settings.editor_font_size = DEFAULT_EDITOR_FONT_SIZE;
            } else if ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::Equals)
                    || i.consume_key(
                        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                        egui::Key::Equals,
                    )
                    || i.consume_key(egui::Modifiers::COMMAND, egui::Key::Plus)
                    || i.consume_key(
                        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                        egui::Key::Plus,
                    )
            }) {
                self.settings.editor_font_size = (self.settings.editor_font_size + 1.0_f32)
                    .clamp(MIN_EDITOR_FONT_SIZE, MAX_EDITOR_FONT_SIZE);
            } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Minus)) {
                self.settings.editor_font_size = (self.settings.editor_font_size - 1.0_f32)
                    .clamp(MIN_EDITOR_FONT_SIZE, MAX_EDITOR_FONT_SIZE);
            }
        }

        // Render Quick Open modal BEFORE DockArea so Escape / Up / Down / Enter are consumed first.
        if let Some(mut qo_state) = self.quick_open.take() {
            let active_text_doc = self
                .active_doc_id
                .and_then(|id| self.documents.get(&id))
                .and_then(|doc| match doc {
                    OpenDocument::Text(d) => Some(d),
                    OpenDocument::Notebook(_) => None,
                });
            let qo_action = show_quick_open(ctx, &mut qo_state, self.active_doc_id, active_text_doc);
            match qo_action {
                QuickOpenAction::None => {
                    self.quick_open = Some(qo_state);
                }
                QuickOpenAction::Close => {
                    self.close_quick_open(true);
                    ctx.request_repaint();
                }
                QuickOpenAction::QueryBackend { mode, query } => {
                    let req_id = self.next_request_id;
                    self.next_request_id += 1;
                    self.latest_quick_open_req = req_id;
                    qo_state.active_request_id = req_id;
                    let _ = self.cmd_tx.send(BackendCommand::QuickOpenQuery {
                        request_id: req_id,
                        mode,
                        query,
                        active_doc_id: self.active_doc_id,
                        recent_files: self.recent_files.clone(),
                    });
                    self.quick_open = Some(qo_state);
                }
                QuickOpenAction::Accept(item) => {
                    self.close_quick_open(false);
                    if item.line.is_some() {
                        self.jump_to_location(DefinitionLocation {
                            doc_id: item.doc_id,
                            path: item.path,
                            line: item.line.unwrap_or(0) as u32,
                            col: item.col.unwrap_or(0) as u32,
                            is_external_library: false,
                        });
                    } else if let Some(path) = item.path {
                        if let Some(opened_id) = self.open_file(path) {
                            self.pending_focus_doc = Some(opened_id);
                        }
                    }
                    ctx.request_repaint();
                }
            }
        }

        // Render New Project modal BEFORE DockArea with strict z-order and input isolation.
        if let Some(mut np_state) = self.new_project.take() {
            let np_action = show_new_project_modal(
                ctx,
                &mut np_state,
                &self.interpreters,
                self.uv_available,
                &self.theme,
            );
            match np_action {
                NewProjectAction::None => {
                    self.new_project = Some(np_state);
                }
                NewProjectAction::Close => {
                    self.pending_focus_doc = self.active_doc_id;
                    ctx.request_repaint();
                }
                NewProjectAction::BrowseLocation => {
                    if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                        np_state.location = folder.display().to_string();
                    }
                    self.new_project = Some(np_state);
                }
                NewProjectAction::BrowseInterpreter => {
                    let mut dialog = rfd::FileDialog::new().set_title("Select Python Interpreter");
                    #[cfg(windows)]
                    {
                        dialog = dialog.add_filter("Python Executable", &["exe"]);
                    }
                    if let Some(path) = dialog.pick_file() {
                        if let Some(info) = inspect_interpreter(path.clone(), InterpreterKind::Custom)
                        {
                            let existing_pos = self
                                .interpreters
                                .iter()
                                .position(|i| i.path == info.path);
                            let idx = if let Some(pos) = existing_pos {
                                pos
                            } else {
                                self.interpreters.push(info.clone());
                                self.interpreters.len() - 1
                            };
                            match np_state.env_mode {
                                EnvMode::Existing => np_state.selected_existing_idx = idx,
                                EnvMode::NewVenv => {
                                    let bases = base_interpreters(&self.interpreters);
                                    if let Some(bpos) =
                                        bases.iter().position(|b| b.path == info.path)
                                    {
                                        np_state.selected_base_idx = bpos;
                                    }
                                }
                            }
                        } else {
                            np_state.error_text =
                                Some(format!("Not a valid Python interpreter: {}", path.display()));
                        }
                    }
                    self.new_project = Some(np_state);
                }
                NewProjectAction::Create(cfg) => {
                    np_state.creating = true;
                    np_state.error_text = None;
                    np_state.step_text = "Starting project creation...".to_owned();
                    self.focus_terminal_tab();
                    create_project_async(
                        cfg,
                        self.runtime_tx.clone(),
                        Arc::clone(&self.repaint),
                    );
                    self.new_project = Some(np_state);
                }
            }
        }

        // Render Git Publish / Add Remote modal BEFORE DockArea with single-area z-order safety.
        if let Some(mut gp_state) = self.git_publish.take() {
            let has_commits = self
                .git_snapshot
                .as_ref()
                .is_some_and(|s| s.summary.has_commits);
            let gp_action = show_git_publish_modal(ctx, &mut gp_state, has_commits, &self.theme);
            match gp_action {
                GitPublishAction::None => {
                    self.git_publish = Some(gp_state);
                }
                GitPublishAction::Close => {
                    self.pending_focus_doc = self.active_doc_id;
                    ctx.request_repaint();
                }
                GitPublishAction::RecheckGh => {
                    self.git_worker.send(GitCommand::CheckGhStatus);
                    self.git_publish = Some(gp_state);
                }
                GitPublishAction::Publish {
                    repo_name,
                    description,
                    is_private,
                    initial_commit_if_empty,
                } => {
                    gp_state.busy = true;
                    gp_state.status_text = "Publishing to GitHub...".to_owned();
                    self.git_worker.send(GitCommand::PublishToGitHub {
                        repo_name,
                        description,
                        is_private,
                        initial_commit_if_empty,
                    });
                    self.git_publish = Some(gp_state);
                }
                GitPublishAction::AddRemote { name, url } => {
                    gp_state.busy = true;
                    gp_state.status_text = format!("Adding remote '{name}'...");
                    self.git_worker.send(GitCommand::AddRemote { name, url });
                    self.git_publish = Some(gp_state);
                }
            }
        }

        // Render Project Explorer modal BEFORE DockArea with strict single-area z-order safety.
        if let Some(mut td_state) = self.tree_dialog.take() {
            let td_action = show_tree_dialog(ctx, &mut td_state, &self.theme, &self.locale);
            match td_action {
                TreeDialogAction::None => {
                    self.tree_dialog = Some(td_state);
                }
                TreeDialogAction::Cancel => {
                    ctx.request_repaint();
                }
                TreeDialogAction::ConfirmCreateFile {
                    parent_dir,
                    name,
                    kind,
                } => {
                    match create_new_file(&parent_dir, &name, kind) {
                        Ok(created) => {
                            let created = normalize_path(&created);
                            self.sync_after_create_or_copy(&created, true);
                            self.status_text = format!("Created file: {name}");
                        }
                        Err(err) => {
                            td_state.error_text = Some(err);
                            self.tree_dialog = Some(td_state);
                        }
                    }
                    ctx.request_repaint();
                }
                TreeDialogAction::ConfirmCreateFolder { parent_dir, name } => {
                    match create_folder(&parent_dir, &name) {
                        Ok(created) => {
                            let created = normalize_path(&created);
                            self.sync_after_create_or_copy(&created, false);
                            self.status_text = format!("Created folder: {name}");
                        }
                        Err(err) => {
                            td_state.error_text = Some(err);
                            self.tree_dialog = Some(td_state);
                        }
                    }
                    ctx.request_repaint();
                }
                TreeDialogAction::ConfirmRename { target, new_name } => {
                    match rename_entry(&target, &new_name) {
                        Ok(new_path) => {
                            let old_norm = normalize_path(&target);
                            let new_norm = normalize_path(&new_path);
                            self.sync_after_relocate(&old_norm, &new_norm);
                            self.status_text = format!("Renamed to {new_name}");
                        }
                        Err(err) => {
                            td_state.error_text = Some(err);
                            self.tree_dialog = Some(td_state);
                        }
                    }
                    ctx.request_repaint();
                }
                TreeDialogAction::ConfirmDelete { target } => {
                    if is_same_or_descendant(&target, &self.workspace_root) {
                        td_state.error_text =
                            Some("Cannot delete the workspace root folder.".to_owned());
                        self.tree_dialog = Some(td_state);
                    } else {
                        match delete_entry(&target) {
                            Ok(()) => {
                                let name = target
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| target.display().to_string());
                                self.sync_after_delete(&target);
                                self.status_text = format!("Deleted {name}");
                            }
                            Err(err) => {
                                td_state.error_text = Some(err);
                                self.tree_dialog = Some(td_state);
                            }
                        }
                    }
                    ctx.request_repaint();
                }
            }
        }

        // Render Replace All confirmation modal BEFORE DockArea with strict single-area z-order.
        if let Some(mut rc_state) = self.replace_confirm.take() {
            match show_replace_all_confirm_modal(ctx, &mut rc_state, &self.theme) {
                ReplaceConfirmAction::None => {
                    self.replace_confirm = Some(rc_state);
                }
                ReplaceConfirmAction::Cancel => {
                    ctx.request_repaint();
                }
                ReplaceConfirmAction::Confirm {
                    target_files,
                    options,
                    replacement,
                } => {
                    self.execute_replace_targets(target_files, options, replacement);
                    ctx.request_repaint();
                }
            }
        }

        // Render Packages confirmation modal BEFORE DockArea with strict single-area z-order.
        if let Some(mut pc_state) = self.packages_confirm.take() {
            match show_packages_confirm_modal(ctx, &mut pc_state, &self.theme) {
                PackagesConfirmAction::None => {
                    self.packages_confirm = Some(pc_state);
                }
                PackagesConfirmAction::Cancel => {
                    ctx.request_repaint();
                }
                PackagesConfirmAction::ConfirmUninstall(packages) => {
                    if let Some(py) = self.current_interpreter() {
                        let py_path = py.path.clone();
                        let use_uv = self.packages_state.use_uv && self.uv_available;
                        self.package_manager.uninstall(
                            py_path,
                            packages,
                            use_uv,
                            self.workspace_root.clone(),
                            self.runtime_tx.clone(),
                            Arc::clone(&self.repaint),
                        );
                    }
                    ctx.request_repaint();
                }
                PackagesConfirmAction::ConfirmOverwriteRequirements(output_path) => {
                    if let Some(py) = self.current_interpreter() {
                        let py_path = py.path.clone();
                        let use_uv = self.packages_state.use_uv && self.uv_available;
                        self.package_manager.freeze_requirements(
                            py_path,
                            output_path,
                            use_uv,
                            self.workspace_root.clone(),
                            self.runtime_tx.clone(),
                            Arc::clone(&self.repaint),
                        );
                    }
                    ctx.request_repaint();
                }
            }
        }

        // Render Settings modal BEFORE DockArea with strict single-area z-order safety.
        if let Some(mut sm_state) = self.settings_modal.take() {
            let cfg_dir = config_dir();
            let packs_view = SettingsPacksView {
                custom_themes: &self.custom_themes,
                custom_fonts: &self.custom_fonts,
                icon_packs: &self.icon_packs,
                locale: &self.locale,
                persian_downloading: self.persian_download_running,
                persian_status: self.persian_download_status.as_deref(),
                pack_feedback: self
                    .pack_feedback
                    .as_ref()
                    .map(|(ok, msg)| (*ok, msg.as_str())),
                checking_updates: self.checking_updates,
                pyrefly_status: &self.pyrefly_status,
            };
            let sm_action = show_settings_modal(
                ctx,
                &mut sm_state,
                &self.theme,
                &self.available_fonts,
                &packs_view,
                &cfg_dir,
            );
            match sm_action {
                SettingsModalAction::None => {
                    if self.applied_persian_fallback != self.settings.persian_font_enabled {
                        self.apply_live_settings(ctx);
                    }
                    self.settings_modal = Some(sm_state);
                }
                SettingsModalAction::LiveChanged => {
                    self.settings = sm_state.draft.clone().sanitized();
                    self.apply_live_settings(ctx);
                    self.settings_modal = Some(sm_state);
                }
                SettingsModalAction::SaveAndClose => {
                    self.settings = sm_state.draft.sanitized();
                    self.apply_live_settings(ctx);
                    if let Err(err) = save_settings(&self.settings) {
                        self.status_text = format!("Failed to save settings: {err}");
                    } else {
                        self.status_text = "Settings saved".to_owned();
                    }
                    self.pending_focus_doc = self.active_doc_id;
                    ctx.request_repaint();
                }
                SettingsModalAction::CancelRestore => {
                    let pyrefly_changed = self.applied_enable_pyrefly != sm_state.original.enable_pyrefly
                        || self.applied_pyrefly_path != sm_state.original.pyrefly_path;
                    self.settings = sm_state.original;
                    self.apply_live_settings(ctx);
                    if pyrefly_changed {
                        let _ = save_settings(&self.settings);
                    }
                    self.pending_focus_doc = self.active_doc_id;
                    ctx.request_repaint();
                }
                SettingsModalAction::BrowseDefaultProjectsDir => {
                    if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                        sm_state.draft.default_projects_dir = Some(normalize_path(&folder));
                        self.settings = sm_state.draft.clone().sanitized();
                        self.apply_live_settings(ctx);
                    }
                    self.settings_modal = Some(sm_state);
                }
                SettingsModalAction::BrowsePyreflyPath => {
                    let mut dialog = rfd::FileDialog::new().set_title("Select pyrefly executable");
                    #[cfg(windows)]
                    {
                        dialog = dialog.add_filter("Executable", &["exe"]);
                    }
                    if let Some(file) = dialog.pick_file() {
                        sm_state.draft.pyrefly_path =
                            Some(normalize_path(&file).to_string_lossy().into_owned());
                        self.settings = sm_state.draft.clone().sanitized();
                        self.apply_live_settings(ctx);
                    }
                    self.settings_modal = Some(sm_state);
                }
                SettingsModalAction::OpenUrl(url) => {
                    if let Err(err) = open_url_in_browser(&url) {
                        self.status_text = format!("Cannot open browser: {err}");
                    }
                    self.settings_modal = Some(sm_state);
                }
                SettingsModalAction::OpenConfigFolder => {
                    let _ = std::fs::create_dir_all(&cfg_dir);
                    if let Err(err) = reveal_in_file_manager(&cfg_dir) {
                        self.status_text = format!("Cannot open config folder: {err}");
                    }
                    self.settings_modal = Some(sm_state);
                }
                SettingsModalAction::ImportTheme => {
                    if let Some(src) = rfd::FileDialog::new()
                        .set_title("Import Theme JSON")
                        .add_filter("Theme JSON", &["json"])
                        .pick_file()
                    {
                        match validate_and_import_theme(&src) {
                            Ok(imported) => {
                                self.custom_themes = list_custom_themes();
                                sm_state.draft.custom_theme_name = Some(imported.name.clone());
                                self.settings = sm_state.draft.clone().sanitized();
                                self.apply_live_settings(ctx);
                                self.pack_feedback =
                                    Some((true, format!("Imported theme '{}'.", imported.name)));
                            }
                            Err(err) => {
                                self.pack_feedback = Some((false, err));
                            }
                        }
                    }
                    self.settings_modal = Some(sm_state);
                }
                SettingsModalAction::ExportThemeTemplate => {
                    let default_name = format!(
                        "{}.json",
                        self.settings
                            .custom_theme_name
                            .as_deref()
                            .unwrap_or(self.settings.theme.display_name())
                            .to_ascii_lowercase()
                            .replace(' ', "-")
                    );
                    if let Some(dest) = rfd::FileDialog::new()
                        .set_title("Export Theme Template")
                        .set_file_name(&default_name)
                        .add_filter("Theme JSON", &["json"])
                        .save_file()
                    {
                        let template = self.theme.to_custom_file("My Custom Theme");
                        match export_theme_json(&template, &dest) {
                            Ok(()) => {
                                self.pack_feedback = Some((
                                    true,
                                    format!("Exported theme template to {}.", dest.display()),
                                ));
                            }
                            Err(err) => self.pack_feedback = Some((false, err)),
                        }
                    }
                    self.settings_modal = Some(sm_state);
                }
                SettingsModalAction::DeleteCustomTheme(name) => {
                    match delete_custom_theme(&name) {
                        Ok(()) => {
                            self.custom_themes = list_custom_themes();
                            if sm_state.draft.custom_theme_name.as_deref() == Some(name.as_str()) {
                                sm_state.draft.custom_theme_name = None;
                            }
                            self.settings = sm_state.draft.clone().sanitized();
                            self.apply_live_settings(ctx);
                            self.pack_feedback = Some((true, format!("Deleted theme '{name}'.")));
                        }
                        Err(err) => self.pack_feedback = Some((false, err)),
                    }
                    self.settings_modal = Some(sm_state);
                }
                SettingsModalAction::ImportFont => {
                    if let Some(src) = rfd::FileDialog::new()
                        .set_title("Import Coding / UI Font")
                        .add_filter("Fonts", &["ttf", "otf"])
                        .pick_file()
                    {
                        match import_font_file(&src) {
                            Ok(dest) => {
                                self.custom_fonts = list_custom_fonts();
                                let font_name = dest
                                    .file_stem()
                                    .map(|s| s.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| "Custom".to_owned());
                                sm_state.draft.editor_font_family = font_name.clone();
                                self.settings = sm_state.draft.clone().sanitized();
                                self.applied_font_family.clear();
                                self.apply_live_settings(ctx);
                                self.pack_feedback =
                                    Some((true, format!("Imported font '{font_name}'.")));
                            }
                            Err(err) => self.pack_feedback = Some((false, err)),
                        }
                    }
                    self.settings_modal = Some(sm_state);
                }
                SettingsModalAction::DeleteCustomFont(name) => {
                    match delete_custom_font(&name) {
                        Ok(()) => {
                            self.custom_fonts = list_custom_fonts();
                            if sm_state.draft.editor_font_family == name {
                                sm_state.draft.editor_font_family = "Auto".to_owned();
                            }
                            self.settings = sm_state.draft.clone().sanitized();
                            self.applied_font_family.clear();
                            self.apply_live_settings(ctx);
                            self.pack_feedback = Some((true, format!("Deleted font '{name}'.")));
                        }
                        Err(err) => self.pack_feedback = Some((false, err)),
                    }
                    self.settings_modal = Some(sm_state);
                }
                SettingsModalAction::ImportIconPackZip => {
                    if let Some(zip_path) = rfd::FileDialog::new()
                        .set_title("Import Icon Pack (.zip)")
                        .add_filter("Icon Pack Zip", &["zip"])
                        .pick_file()
                    {
                        match import_icon_pack_zip(&zip_path, None) {
                            Ok(meta) => {
                                self.icon_packs = list_icon_packs();
                                sm_state.draft.icon_pack = meta.name.clone();
                                self.settings = sm_state.draft.clone().sanitized();
                                self.apply_live_settings(ctx);
                                self.pack_feedback = Some((
                                    true,
                                    format!(
                                        "Imported icon pack '{}' ({} icons).",
                                        meta.name, meta.icon_count
                                    ),
                                ));
                            }
                            Err(err) => self.pack_feedback = Some((false, err)),
                        }
                    }
                    self.settings_modal = Some(sm_state);
                }
                SettingsModalAction::ImportIconPackFolder => {
                    if let Some(folder) = rfd::FileDialog::new()
                        .set_title("Import Icon Pack Folder")
                        .pick_folder()
                    {
                        match import_icon_pack_folder(&folder, None) {
                            Ok(meta) => {
                                self.icon_packs = list_icon_packs();
                                sm_state.draft.icon_pack = meta.name.clone();
                                self.settings = sm_state.draft.clone().sanitized();
                                self.apply_live_settings(ctx);
                                self.pack_feedback = Some((
                                    true,
                                    format!(
                                        "Imported icon pack '{}' ({} icons).",
                                        meta.name, meta.icon_count
                                    ),
                                ));
                            }
                            Err(err) => self.pack_feedback = Some((false, err)),
                        }
                    }
                    self.settings_modal = Some(sm_state);
                }
                SettingsModalAction::DeleteIconPack(name) => {
                    match delete_icon_pack(&name) {
                        Ok(()) => {
                            self.icon_packs = list_icon_packs();
                            if sm_state.draft.icon_pack == name {
                                sm_state.draft.icon_pack = "Built-in".to_owned();
                            }
                            self.settings = sm_state.draft.clone().sanitized();
                            self.apply_live_settings(ctx);
                            self.pack_feedback =
                                Some((true, format!("Deleted icon pack '{name}'.")));
                        }
                        Err(err) => self.pack_feedback = Some((false, err)),
                    }
                    self.settings_modal = Some(sm_state);
                }
                SettingsModalAction::DownloadPersianPack => {
                    if !self.persian_download_running {
                        let (tx, rx) =
                            crossbeam_channel::bounded::<Result<PersianPackResult, String>>(1);
                        self.persian_rx = Some(rx);
                        self.persian_download_running = true;
                        self.persian_download_status = None;
                        self.pack_feedback = None;
                        let repaint = Arc::clone(&self.repaint);
                        thread::Builder::new()
                            .name("ide-persian-pack".to_owned())
                            .spawn(move || {
                                let res = download_persian_pack();
                                let _ = tx.send(res);
                                repaint();
                            })
                            .ok();
                    }
                    self.settings_modal = Some(sm_state);
                }
                SettingsModalAction::OpenPacksFolder => {
                    let pdir = packs_dir();
                    let _ = std::fs::create_dir_all(&pdir);
                    if let Err(err) = reveal_in_file_manager(&pdir) {
                        self.pack_feedback =
                            Some((false, format!("Cannot open packs folder: {err}")));
                    }
                    self.settings_modal = Some(sm_state);
                }
                SettingsModalAction::CheckForUpdates => {
                    self.trigger_update_check(true);
                    self.settings_modal = Some(sm_state);
                }
                SettingsModalAction::PreviewNotification => {
                    self.push_star_notification();
                    self.status_text =
                        "Notification preview queued (close Settings to view).".to_owned();
                    self.settings_modal = Some(sm_state);
                }
                SettingsModalAction::OpenAbout => {
                    self.settings = sm_state.draft.sanitized();
                    self.apply_live_settings(ctx);
                    let _ = save_settings(&self.settings);
                    self.about_licenses = Some(AboutLicensesState::open());
                    ctx.request_repaint();
                }
            }
        }

        // Render Panels Help modal BEFORE DockArea with single-area z-order safety.
        if let Some(mut help_state) = self.panels_help.take() {
            match show_panels_help_modal(ctx, &mut help_state, &self.theme) {
                PanelsHelpAction::None => {
                    self.panels_help = Some(help_state);
                }
                PanelsHelpAction::Close => {
                    self.pending_focus_doc = self.active_doc_id;
                    ctx.request_repaint();
                }
            }
        }

        // Render About PyRust IDE modal BEFORE DockArea with single-area z-order safety.
        if let Some(mut about_state) = self.about_licenses.take() {
            match show_about_licenses_modal(
                ctx,
                &mut about_state,
                &self.icon_packs,
                self.checking_updates,
                &self.theme,
            ) {
                AboutLicensesAction::None => {
                    self.about_licenses = Some(about_state);
                }
                AboutLicensesAction::Close => {
                    self.pending_focus_doc = self.active_doc_id;
                    ctx.request_repaint();
                }
                AboutLicensesAction::OpenUrl(url) => {
                    if let Err(err) = open_url_in_browser(&url) {
                        self.status_text = format!("Cannot open browser: {err}");
                    }
                    self.about_licenses = Some(about_state);
                }
                AboutLicensesAction::CheckForUpdates => {
                    self.trigger_update_check(true);
                    self.about_licenses = Some(about_state);
                }
            }
        }

        let script_running = self.script_runner.is_running();

        // ۱. نوار منو و نوار ابزار اجرا (شبیه PyCharm)
        let mut recent_to_open: Option<PathBuf> = None;
        let mut clear_recent_clicked = false;
        let mut open_settings_clicked = false;
        let mut open_keymap_clicked = false;
        let mut open_panels_help_clicked = false;
        let mut open_about_licenses_clicked = false;
        let mut toggle_tool_tabs: Vec<(IdeTab, bool)> = Vec::new();
        let mut toggle_bottom_clicked = false;
        let mut toggle_top_clicked = false;
        let mut reset_layout_clicked = false;
        let menu_file_lbl = self.locale.get("menu.file").to_owned();
        let menu_run_lbl = self.locale.get("menu.run").to_owned();
        let menu_nav_lbl = self.locale.get("menu.navigate").to_owned();
        let menu_view_lbl = self.locale.get("menu.view").to_owned();
        let menu_help_lbl = self.locale.get("menu.help").to_owned();
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                ui.menu_button(menu_file_lbl, |ui| {
                    if ui.button(self.locale.get("menu.new_project")).clicked() {
                        ui.close_menu();
                        self.open_new_project_modal();
                    }
                    if ui.button(self.locale.get("menu.open_folder")).clicked() {
                        ui.close_menu();
                        self.open_folder_dialog();
                    }
                    ui.menu_button(self.locale.get("menu.recent_projects"), |ui| {
                        let recents = self.session.recent_workspaces.clone();
                        if recents.is_empty() {
                            ui.label(RichText::new(self.locale.get("menu.no_recent")).weak().small());
                        } else {
                            for path in recents {
                                let label = path
                                    .file_name()
                                    .map(|n| format!("{}  ({})", n.to_string_lossy(), path.display()))
                                    .unwrap_or_else(|| path.display().to_string());
                                if ui.button(label).clicked() {
                                    ui.close_menu();
                                    recent_to_open = Some(path);
                                }
                            }
                            ui.separator();
                            if ui.button(self.locale.get("menu.clear_recent")).clicked() {
                                ui.close_menu();
                                clear_recent_clicked = true;
                            }
                        }
                    });
                    if ui.button(self.locale.get("menu.save")).clicked() {
                        ui.close_menu();
                        self.save_active_document();
                    }
                    ui.separator();
                    if ui.button(self.locale.get("menu.settings")).clicked() {
                        ui.close_menu();
                        open_settings_clicked = true;
                    }
                    ui.separator();
                    if ui.button(self.locale.get("menu.quit")).clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });

                ui.menu_button(menu_run_lbl, |ui| {
                    if ui.button(self.locale.get("menu.run_active")).clicked() {
                        ui.close_menu();
                        self.run_active();
                    }
                    if ui.button(self.locale.get("menu.debug_active")).clicked() {
                        ui.close_menu();
                        self.debug_active();
                    }
                    if ui
                        .add_enabled(
                            script_running,
                            egui::Button::new(self.locale.get("menu.stop_script")),
                        )
                        .clicked()
                    {
                        ui.close_menu();
                        self.script_runner.stop();
                    }
                    ui.separator();
                    if ui
                        .add_enabled(
                            !self.creating_venv,
                            egui::Button::new(self.locale.get("menu.create_venv")),
                        )
                        .clicked()
                    {
                        ui.close_menu();
                        self.trigger_create_venv();
                    }
                    if ui.button(self.locale.get("menu.browse_python")).clicked() {
                        ui.close_menu();
                        self.browse_custom_interpreter();
                    }
                    if ui.button(self.locale.get("menu.open_terminal")).clicked() {
                        ui.close_menu();
                        self.open_interactive_terminal();
                    }
                    if ui.button(self.locale.get("menu.rescan_interpreters")).clicked() {
                        ui.close_menu();
                        self.env_scan_gen = self.env_scan_gen.wrapping_add(1);
                        discover_interpreters_async(
                            self.workspace_root.clone(),
                            self.env_scan_gen,
                            self.runtime_tx.clone(),
                            Arc::clone(&self.repaint),
                        );
                    }
                });

                ui.menu_button(menu_nav_lbl, |ui| {
                    if ui.button(self.locale.get("menu.go_to_file")).clicked() {
                        ui.close_menu();
                        self.open_quick_open(PaletteMode::Files);
                    }
                    if ui.button(self.locale.get("menu.go_to_symbol")).clicked() {
                        ui.close_menu();
                        self.open_quick_open(PaletteMode::WorkspaceSymbols);
                    }
                    if ui.button(self.locale.get("menu.file_structure")).clicked() {
                        ui.close_menu();
                        self.open_quick_open(PaletteMode::DocumentSymbols);
                    }
                    ui.separator();
                    if ui.button(self.locale.get("menu.find_in_files")).clicked() {
                        ui.close_menu();
                        self.open_search_panel(false);
                    }
                    if ui.button(self.locale.get("menu.replace_in_files")).clicked() {
                        ui.close_menu();
                        self.open_search_panel(true);
                    }
                    ui.separator();
                    if ui.button(self.locale.get("menu.go_to_line")).clicked() {
                        ui.close_menu();
                        self.open_quick_open(PaletteMode::GoToLine);
                    }
                    ui.separator();
                    ui.menu_button(self.locale.get("menu.folding"), |ui| {
                        let enabled = self.settings.show_code_folding;
                        if ui
                            .add_enabled(enabled, egui::Button::new("Fold (Ctrl+Shift+[)"))
                            .clicked()
                        {
                            ui.close_menu();
                            if let Some(OpenDocument::Text(t)) =
                                self.active_doc_id.and_then(|id| self.documents.get_mut(&id))
                            {
                                t.fold_at_cursor();
                            }
                            self.pending_focus_doc = self.active_doc_id;
                        }
                        if ui
                            .add_enabled(enabled, egui::Button::new("Unfold (Ctrl+Shift+])"))
                            .clicked()
                        {
                            ui.close_menu();
                            if let Some(OpenDocument::Text(t)) =
                                self.active_doc_id.and_then(|id| self.documents.get_mut(&id))
                            {
                                t.unfold_at_cursor();
                            }
                            self.pending_focus_doc = self.active_doc_id;
                        }
                        ui.separator();
                        if ui
                            .add_enabled(enabled, egui::Button::new("Fold All (Ctrl+Alt+[)"))
                            .clicked()
                        {
                            ui.close_menu();
                            if let Some(OpenDocument::Text(t)) =
                                self.active_doc_id.and_then(|id| self.documents.get_mut(&id))
                            {
                                t.fold_all();
                            }
                            self.pending_focus_doc = self.active_doc_id;
                        }
                        if ui
                            .add_enabled(enabled, egui::Button::new("Unfold All (Ctrl+Alt+])"))
                            .clicked()
                        {
                            ui.close_menu();
                            if let Some(OpenDocument::Text(t)) =
                                self.active_doc_id.and_then(|id| self.documents.get_mut(&id))
                            {
                                t.unfold_all();
                            }
                            self.pending_focus_doc = self.active_doc_id;
                        }
                        ui.separator();
                        if ui
                            .add_enabled(enabled, egui::Button::new("Fold Functions & Classes"))
                            .clicked()
                        {
                            ui.close_menu();
                            if let Some(OpenDocument::Text(t)) =
                                self.active_doc_id.and_then(|id| self.documents.get_mut(&id))
                            {
                                t.fold_functions_and_classes();
                            }
                            self.pending_focus_doc = self.active_doc_id;
                        }
                    });
                });

                ui.menu_button(menu_view_lbl, |ui| {
                    ui.menu_button(self.locale.get("menu.tool_windows"), |ui| {
                        let tools: &[(IdeTab, &str)] = &[
                            (IdeTab::ProjectTree, self.locale.get("tab.project")),
                            (IdeTab::Run, self.locale.get("tab.run")),
                            (IdeTab::Debug, self.locale.get("tab.debug")),
                            (IdeTab::Terminal, self.locale.get("tab.terminal")),
                            (IdeTab::Problems, self.locale.get("tab.problems")),
                            (IdeTab::Search, self.locale.get("tab.find")),
                            (IdeTab::Git, self.locale.get("tab.git")),
                            (IdeTab::Packages, self.locale.get("tab.packages")),
                        ];
                        for (tab, label) in tools {
                            let mut is_open = self.dock_state.find_tab(tab).is_some();
                            // Keep submenu open while toggling multiple checkboxes (no `close_menu()`,
                            // no competing `request_focus()`).
                            if ui.checkbox(&mut is_open, *label).changed() {
                                toggle_tool_tabs.push((tab.clone(), is_open));
                            }
                        }
                    });
                    ui.separator();
                    let panel_collapsed =
                        self.bottom_panel_collapsed || !has_any_bottom_tool(&self.dock_state);
                    let toggle_label = if panel_collapsed {
                        self.locale.get("menu.show_bottom")
                    } else {
                        self.locale.get("menu.collapse_bottom")
                    };
                    if ui.button(toggle_label).clicked() {
                        toggle_bottom_clicked = true;
                        ui.close_menu();
                    }
                    let top_toggle_label = if self.top_panel_collapsed {
                        self.locale.get("menu.show_editor")
                    } else {
                        self.locale.get("menu.collapse_editor")
                    };
                    let can_toggle_top = self.top_panel_collapsed || !panel_collapsed;
                    if ui
                        .add_enabled(can_toggle_top, egui::Button::new(top_toggle_label))
                        .clicked()
                    {
                        toggle_top_clicked = true;
                        ui.close_menu();
                    }
                    if ui.button(self.locale.get("menu.reset_layout")).clicked() {
                        reset_layout_clicked = true;
                        ui.close_menu();
                    }
                });

                ui.menu_button(menu_help_lbl, |ui| {
                    if ui.button(self.locale.get("menu.panels_help")).clicked() {
                        open_panels_help_clicked = true;
                        ui.close_menu();
                    }
                    if ui.button(self.locale.get("menu.keymap")).clicked() {
                        open_keymap_clicked = true;
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button(self.locale.get("menu.about_licenses")).clicked() {
                        open_about_licenses_clicked = true;
                        ui.close_menu();
                    }
                });

                // سمت راست نوار بالا: انتخاب سریع مفسر + ساخت .venv + دکمه Run/Stop
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    if script_running {
                        if danger_button(
                            ui,
                            &self.theme,
                            "Stop",
                            true,
                            egui::Vec2::ZERO,
                        )
                        .clicked()
                        {
                            self.script_runner.stop();
                        }
                    } else if ghost_button_colored(
                        ui,
                        &self.theme,
                        "Run",
                        Some(Color32::from_rgb(106, 200, 120)),
                        true,
                    )
                    .on_hover_text("Run selected configuration (F5)")
                    .clicked()
                    {
                        self.run_active();
                    }
                    if ghost_button_colored(
                        ui,
                        &self.theme,
                        "DBG",
                        Some(Color32::from_rgb(236, 194, 106)),
                        true,
                    )
                    .on_hover_text("Debug selected configuration (Shift+F9)")
                    .clicked()
                    {
                        self.debug_active();
                    }

                    if self.run_configs.len() > 1 {
                        let cur_label = self
                            .run_configs
                            .get(self.selected_run_config)
                            .map(RunConfig::label)
                            .unwrap_or_else(|| "Current File".to_owned());
                        egui::ComboBox::from_id_salt("run_config_selector")
                            .selected_text(cur_label)
                            .width(165.0)
                            .show_ui(ui, |ui| {
                                for (idx, cfg) in self.run_configs.iter().enumerate() {
                                    ui.selectable_value(
                                        &mut self.selected_run_config,
                                        idx,
                                        cfg.label(),
                                    );
                                }
                            });
                    }

                    ui.separator();

                    let has_workspace_venv = self.has_workspace_venv();

                    if !has_workspace_venv {
                        let btn_text = if self.creating_venv {
                            "Creating .venv..."
                        } else {
                            "+ .venv"
                        };
                        if subtle_button_sized(
                            ui,
                            &self.theme,
                            btn_text,
                            !self.creating_venv,
                            egui::Vec2::ZERO,
                        )
                        .on_hover_text("Create .venv virtual environment in current workspace")
                        .clicked()
                        {
                            self.trigger_create_venv();
                        }
                    }

                    let selected_label = self
                        .current_interpreter()
                        .map(|i| i.short_label())
                        .unwrap_or_else(|| "No Python".to_owned());

                    let mut browse_clicked = false;
                    let mut rescan_clicked = false;
                    let mut interp_changed = false;

                    egui::ComboBox::from_id_salt("interpreter_selector")
                        .selected_text(selected_label)
                        .width(190.0)
                        .show_ui(ui, |ui| {
                            for (idx, interp) in self.interpreters.iter().enumerate() {
                                let is_sel = self.selected_interpreter == Some(idx);
                                if ui.selectable_label(is_sel, interp.full_label()).clicked() {
                                    self.selected_interpreter = Some(idx);
                                    self.status_text =
                                        format!("Interpreter: {}", interp.short_label());
                                    interp_changed = !is_sel;
                                }
                            }
                            if !self.interpreters.is_empty() {
                                ui.separator();
                            }
                            if ui.button("Browse Python executable...").clicked() {
                                browse_clicked = true;
                            }
                            if ui.button("Rescan environments").clicked() {
                                rescan_clicked = true;
                            }
                        });

                    if interp_changed {
                        self.user_picked_interpreter =
                            self.current_interpreter().map(|i| i.path.clone());
                        self.active_env = None;
                        self.packages_state.invalidate_for_interpreter_change();
                        self.trigger_probe_current_interpreter();
                        self.snapshot_and_save_session();
                    }

                    if browse_clicked {
                        self.browse_custom_interpreter();
                    }
                    if rescan_clicked {
                        self.env_scan_gen = self.env_scan_gen.wrapping_add(1);
                        discover_interpreters_async(
                            self.workspace_root.clone(),
                            self.env_scan_gen,
                            self.runtime_tx.clone(),
                            Arc::clone(&self.repaint),
                        );
                    }
                });
            });
        });

        if open_settings_clicked {
            self.open_settings_modal();
        }
        if open_keymap_clicked {
            self.open_settings_modal_at(SettingsCategory::Keymap);
        }
        if open_panels_help_clicked {
            self.panels_help = Some(PanelsHelpState::open());
        }
        if open_about_licenses_clicked {
            self.icon_packs = list_icon_packs();
            self.about_licenses = Some(AboutLicensesState::open());
        }
        for (tab, should_open) in toggle_tool_tabs {
            if should_open {
                self.ensure_tool_tab(tab);
            } else {
                self.close_tool_tab(tab);
            }
        }
        if toggle_bottom_clicked {
            self.toggle_bottom_panel();
        }
        if toggle_top_clicked {
            self.toggle_top_panel();
        }
        if reset_layout_clicked {
            self.reset_default_layout();
        }
        if clear_recent_clicked {
            self.session.clear_recent_workspaces();
            let _ = save_session(&self.session);
            self.status_text = "Cleared recent projects list".to_owned();
        }
        if let Some(target_ws) = recent_to_open {
            if target_ws.is_dir() {
                self.switch_workspace(normalize_path(&target_ws), true);
            } else {
                self.status_text = format!("Workspace folder not found: {}", target_ws.display());
            }
        }

        // ۲. نوار وضعیت پایین
        let panel_is_collapsed =
            self.bottom_panel_collapsed || !has_any_bottom_tool(&self.dock_state);
        egui::TopBottomPanel::bottom("status_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(&self.status_text);
                if let Some(cold_msg) = &self.cold_index_status {
                    ui.separator();
                    ui.label(
                        RichText::new(cold_msg)
                            .small()
                            .color(Color32::from_rgb(138, 178, 232)),
                    );
                }
                if matches!(self.pyrefly_status, PyreflyStatus::Active { .. }) {
                    ui.separator();
                    ui.label(
                        RichText::new("Pyrefly")
                            .small()
                            .color(Color32::from_rgb(106, 196, 120)),
                    );
                }
                if let Some(ref snap) = self.git_snapshot {
                    ui.separator();
                    let branch = snap
                        .summary
                        .branch_name
                        .as_deref()
                        .unwrap_or("HEAD");
                    let dirty_mark = if snap.is_dirty() { "*" } else { "" };
                    let sync_badge = if snap.summary.remote_url.is_none() {
                        " (local)".to_owned()
                    } else if snap.summary.ahead > 0 || snap.summary.behind > 0 {
                        let mut parts = Vec::new();
                        if snap.summary.ahead > 0 {
                            parts.push(format!("+{}", snap.summary.ahead));
                        }
                        if snap.summary.behind > 0 {
                            parts.push(format!("-{}", snap.summary.behind));
                        }
                        format!(" {}", parts.join("/"))
                    } else {
                        String::new()
                    };
                    let color = if snap.is_dirty() {
                        Color32::from_rgb(106, 171, 115)
                    } else {
                        Color32::from_rgb(165, 172, 184)
                    };
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(format!("git: {branch}{sync_badge}{dirty_mark}"))
                                    .small()
                                    .monospace()
                                    .color(color),
                            )
                            .frame(false),
                        )
                        .on_hover_text("Open Git panel")
                        .clicked()
                    {
                        self.focus_git_tab();
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // When collapsed, place the Expand button at the far right edge (right of `UTF-8`).
                    if panel_is_collapsed {
                        if icon_button(
                            ui,
                            ToolIcon::ExpandPanel,
                            "Show Bottom Panel (Ctrl+J)",
                            !modal_open,
                            &self.theme,
                        )
                        .clicked()
                        {
                            self.expand_bottom_panel(None);
                        }
                        ui.add_space(6.0_f32);
                    }
                    let interp_text = self
                        .current_interpreter()
                        .map(|i| i.short_label())
                        .unwrap_or_else(|| "No Python".to_owned());

                    if let Some(doc) = self.active_doc_id.and_then(|id| self.documents.get(&id)) {
                        let cursor_info = doc.status_cursor_info();
                        let lang = doc.language_label();
                        let dirty = if doc.is_dirty() { " [Modified]" } else { "" };
                        let ro = if doc.is_read_only() {
                            " [Library | Read-Only]"
                        } else {
                            ""
                        };
                        ui.label(format!(
                            "{cursor_info} | {lang}{dirty}{ro} | {interp_text} | UTF-8"
                        ));
                    } else {
                        ui.label(format!("No active file | {interp_text} | UTF-8"));
                    }
                });
            });
        });

        // ۳. ناحیه مرکزی با پنل‌های داک‌شده
        let mut actions = DockActions::default();
        let active_file_path = self
            .active_doc_id
            .and_then(|id| self.documents.get(&id))
            .and_then(|d| d.path().map(PathBuf::from));
        let active_kernels: HashSet<u64> = self.kernels.keys().copied().collect();
        let (pending_focus_scroll, pending_focus_doc) = if modal_open {
            (None, None)
        } else {
            (self.pending_focus_scroll.take(), self.pending_focus_doc.take())
        };

        let mut collapse_bottom_from_header = false;
        let mut collapse_top_from_header = false;
        let mut expand_top_from_header = false;
        egui::CentralPanel::default()
            .frame(egui::Frame::none())
            .show(ctx, |ui| {
                let terminal_env = self.current_terminal_env();
                let active_venv = self.current_active_venv();
                let active_interp_clone = self.current_interpreter().cloned();
                let has_ws_venv = self.has_workspace_venv();
                let packages_running = self.package_manager.is_running();
                let editor_config = self.editor_view_config();
                let leaf_positions = editor_leaf_positions(&self.dock_state);
                let dock_style = Style::from_egui(ctx.style().as_ref());
                let tab_bar_bg = dock_style.tab_bar.bg_fill;
                let mut viewer = IdeTabViewer {
                    project_tree: &mut self.project_tree,
                    documents: &mut self.documents,
                    active_file_path: active_file_path.as_deref(),
                    terminal_lines: &self.terminal_lines,
                    terminal_manager: &mut self.terminal_manager,
                    terminal_env,
                    active_venv,
                    debug_state: &mut self.debug_state,
                    breakpoints: &self.breakpoints,
                    unsaved_breakpoints: &self.unsaved_breakpoints,
                    debug_temp_map: &self.debug_temp_map,
                    repaint: Arc::clone(&self.repaint),
                    diagnostics_by_doc: &self.diagnostics_by_doc,
                    gutter_marks_by_doc: &self.gutter_marks_by_doc,
                    git_state: &mut self.git_panel_state,
                    git_snapshot: self.git_snapshot.as_ref(),
                    git_tree_decorations: &self.git_tree_decorations,
                    icon_cache: &mut self.icon_cache,
                    locale: &self.locale,
                    search_state: &mut self.search_state,
                    packages_state: &mut self.packages_state,
                    active_interpreter: active_interp_clone.as_ref(),
                    has_workspace_venv: has_ws_venv,
                    workspace_root: &self.workspace_root,
                    uv_path: self.uv_path.as_deref(),
                    packages_running,
                    creating_venv: self.creating_venv,
                    autocomplete: self.autocomplete.as_ref(),
                    find_bar: &mut self.find_bar,
                    editor_config,
                    terminal_font_size: self.settings.terminal_font_size,
                    file_label_display: self.settings.file_label_display,
                    welcome_tab_mode: self.settings.welcome_tab_mode,
                    bottom_panel_open: !panel_is_collapsed,
                    editor_leaf_positions: &leaf_positions,
                    theme: &self.theme,
                    modal_open,
                    pending_focus_scroll,
                    pending_focus_doc,
                    script_running,
                    active_kernels: &active_kernels,
                    actions: &mut actions,
                };
                DockArea::new(&mut self.dock_state)
                    .style(dock_style)
                    .show_inside(ui, &mut viewer);

                // Hide ONLY the sole `Welcome` tab's header strip when `ShowWithoutHeader` is active.
                let mut headerless_welcome_covered = false;
                if self.settings.welcome_tab_mode == WelcomeTabMode::ShowWithoutHeader {
                    if let Some(strip_rect) = sole_welcome_header_strip(&self.dock_state) {
                        headerless_welcome_covered = true;
                        let cover = egui::Rect::from_min_max(
                            egui::Pos2::new(strip_rect.min.x + 0.5_f32, strip_rect.min.y),
                            egui::Pos2::new(strip_rect.max.x, strip_rect.max.y + 1.0_f32),
                        );
                        ui.interact(
                            cover,
                            egui::Id::new("pyrust_welcome_header_sink"),
                            egui::Sense::click_and_drag(),
                        );
                        ui.painter()
                            .rect_filled(cover, egui::Rounding::ZERO, self.theme.editor_bg);
                    }
                }

                // Header bar collapse/restore buttons:
                // - When top editor panel is COLLAPSED: bottom tab bar shows Restore (`v`).
                // - When both panels are EXPANDED: top tab bar shows Collapse (`^`), bottom shows Collapse (`v`).
                if self.top_panel_collapsed {
                    if let Some(bar_rect) = bottom_panel_tab_bar_rect(&self.dock_state) {
                        let back_rect = egui::Rect::from_min_max(
                            egui::Pos2::new(bar_rect.max.x - 30.0_f32, bar_rect.min.y),
                            egui::Pos2::new(
                                bar_rect.max.x,
                                (bar_rect.max.y - 1.0_f32).max(bar_rect.min.y),
                            ),
                        );
                        ui.painter()
                            .rect_filled(back_rect, egui::Rounding::ZERO, tab_bar_bg);
                        let btn_rect = egui::Rect::from_center_size(
                            egui::Pos2::new(bar_rect.max.x - 15.0_f32, bar_rect.center().y),
                            egui::vec2(22.0_f32, 22.0_f32),
                        );
                        ui.allocate_new_ui(
                            egui::UiBuilder::new()
                                .max_rect(btn_rect)
                                .layout(egui::Layout::centered_and_justified(
                                    egui::Direction::TopDown,
                                )),
                            |ui| {
                                if icon_button(
                                    ui,
                                    ToolIcon::CollapsePanel,
                                    "Restore Editor Panel (Ctrl+Shift+J)",
                                    !modal_open,
                                    &self.theme,
                                )
                                .clicked()
                                {
                                    expand_top_from_header = true;
                                }
                            },
                        );
                    }
                } else if !panel_is_collapsed {
                    if let Some(bar_rect) = bottom_panel_tab_bar_rect(&self.dock_state) {
                        let back_rect = egui::Rect::from_min_max(
                            egui::Pos2::new(bar_rect.max.x - 30.0_f32, bar_rect.min.y),
                            egui::Pos2::new(
                                bar_rect.max.x,
                                (bar_rect.max.y - 1.0_f32).max(bar_rect.min.y),
                            ),
                        );
                        ui.painter()
                            .rect_filled(back_rect, egui::Rounding::ZERO, tab_bar_bg);
                        let btn_rect = egui::Rect::from_center_size(
                            egui::Pos2::new(bar_rect.max.x - 15.0_f32, bar_rect.center().y),
                            egui::vec2(22.0_f32, 22.0_f32),
                        );
                        ui.allocate_new_ui(
                            egui::UiBuilder::new()
                                .max_rect(btn_rect)
                                .layout(egui::Layout::centered_and_justified(
                                    egui::Direction::TopDown,
                                )),
                            |ui| {
                                if icon_button(
                                    ui,
                                    ToolIcon::CollapsePanel,
                                    "Collapse Bottom Panel (Ctrl+J)",
                                    !modal_open,
                                    &self.theme,
                                )
                                .clicked()
                                {
                                    collapse_bottom_from_header = true;
                                }
                            },
                        );
                    }

                    if !headerless_welcome_covered {
                        if let Some(bar_rect) = top_editor_tab_bar_rect(&self.dock_state) {
                            let back_rect = egui::Rect::from_min_max(
                                egui::Pos2::new(bar_rect.max.x - 30.0_f32, bar_rect.min.y),
                                egui::Pos2::new(
                                    bar_rect.max.x,
                                    (bar_rect.max.y - 1.0_f32).max(bar_rect.min.y),
                                ),
                            );
                            ui.painter()
                                .rect_filled(back_rect, egui::Rounding::ZERO, tab_bar_bg);
                            let btn_rect = egui::Rect::from_center_size(
                                egui::Pos2::new(bar_rect.max.x - 15.0_f32, bar_rect.center().y),
                                egui::vec2(22.0_f32, 22.0_f32),
                            );
                            ui.allocate_new_ui(
                                egui::UiBuilder::new()
                                    .max_rect(btn_rect)
                                    .layout(egui::Layout::centered_and_justified(
                                        egui::Direction::TopDown,
                                    )),
                                |ui| {
                                    if icon_button(
                                        ui,
                                        ToolIcon::ExpandPanel,
                                        "Collapse Editor Panel (Ctrl+Shift+J)",
                                        !modal_open,
                                        &self.theme,
                                    )
                                    .clicked()
                                    {
                                        collapse_top_from_header = true;
                                    }
                                },
                            );
                        }
                    }
                }
            });

        if collapse_bottom_from_header {
            self.collapse_bottom_panel();
        }
        if collapse_top_from_header {
            self.collapse_top_panel();
        }
        if expand_top_from_header {
            self.expand_top_panel();
        }

        // Handle deferred right-click tab context menu actions.
        if let Some(tab_act) = actions.tab_context_action.take() {
            match tab_act {
                TabContextAction::CloseToolTab(tab) => self.close_tool_tab(tab),
                TabContextAction::CollapseBottomPanel => self.collapse_bottom_panel(),
                TabContextAction::CollapseTopPanel => self.collapse_top_panel(),
                TabContextAction::OpenPanelsHelp => {
                    self.panels_help = Some(PanelsHelpState::open());
                }
                TabContextAction::CloseEditorTabsBatch {
                    surface,
                    node,
                    anchor_doc_id,
                    mode,
                } => {
                    let targets = editor_tabs_to_close(
                        &self.dock_state,
                        surface,
                        node,
                        anchor_doc_id,
                        mode,
                    );
                    for doc_id in targets {
                        self.close_editor_doc(doc_id);
                    }
                }
                TabContextAction::CopyEditorPath(doc_id) => {
                    if let Some(path) = self.documents.get(&doc_id).and_then(|d| d.path()) {
                        let s = path.display().to_string();
                        ctx.copy_text(s.clone());
                        self.status_text = format!("Copied path: {s}");
                    }
                }
                TabContextAction::RevealEditorPath(doc_id) => {
                    if let Some(path) = self.documents.get(&doc_id).and_then(|d| d.path()) {
                        if let Err(err) = reveal_in_file_manager(path) {
                            self.status_text = err;
                        }
                    }
                }
                TabContextAction::CloseWelcomeTab => {
                    remove_welcome_tab(&mut self.dock_state);
                }
            }
        }

        if let Some(welcome_act) = actions.welcome_action.take() {
            match welcome_act {
                WelcomeAction::None => {}
                WelcomeAction::OpenFolder => self.open_folder_dialog(),
                WelcomeAction::OpenFile => self.open_file_dialog(),
                WelcomeAction::NewProject => self.open_new_project_modal(),
                WelcomeAction::CloseWelcome => {
                    remove_welcome_tab(&mut self.dock_state);
                }
            }
        }

        // آزادسازی فوری اسناد و بستن کرنلِ نوت‌بوک‌هایی که تبشان بسته شده است
        // Never treat tabs temporarily saved during Top Panel Collapse as closed.
        let closed_ids: Vec<u64> = self
            .documents
            .keys()
            .copied()
            .filter(|id| {
                self.dock_state.find_tab(&IdeTab::Editor(*id)).is_none()
                    && !(self.top_panel_collapsed
                        && self.saved_top_tabs.contains(&IdeTab::Editor(*id)))
            })
            .collect();
        for closed_id in closed_ids {
            self.close_editor_doc(closed_id);
        }

        if let Some(doc_id) = actions.active_doc {
            if self.documents.contains_key(&doc_id) {
                if self.active_doc_id != Some(doc_id)
                    && self
                        .autocomplete
                        .as_ref()
                        .is_some_and(|ac| ac.doc_id != doc_id)
                {
                    self.dismiss_autocomplete(None);
                }
                self.active_doc_id = Some(doc_id);
            }
        } else if self
            .active_doc_id
            .is_some_and(|id| !self.documents.contains_key(&id))
        {
            self.active_doc_id = self.documents.keys().next().copied();
            self.dismiss_autocomplete(None);
        }

        let mut any_saved_doc_edited = false;
        for update in actions.doc_updates {
            if update.path.is_some() {
                any_saved_doc_edited = true;
            }
            let _ = self.cmd_tx.send(BackendCommand::DocumentChanged {
                doc_id: update.doc_id,
                path: update.path,
                version: update.version,
                content: update.content,
            });
        }
        if !actions.git_doc_updates.is_empty() {
            any_saved_doc_edited = true;
        }
        if any_saved_doc_edited {
            self.last_dirty_edit_at = Some(Instant::now());
        }

        if let Some(dismiss_doc_id) = actions.dismiss_completion {
            self.dismiss_autocomplete(Some(dismiss_doc_id));
        }

        if let Some((doc_id, ac_act)) = actions.autocomplete_action {
            match ac_act {
                AutocompleteAction::Dismiss => {
                    self.dismiss_autocomplete(Some(doc_id));
                }
                AutocompleteAction::MoveUp => {
                    if let Some(ac) = self.autocomplete.as_mut() {
                        if ac.doc_id == doc_id && !ac.items.is_empty() {
                            ac.selected = if ac.selected == 0 {
                                ac.items.len() - 1
                            } else {
                                ac.selected - 1
                            };
                        }
                    }
                }
                AutocompleteAction::MoveDown => {
                    if let Some(ac) = self.autocomplete.as_mut() {
                        if ac.doc_id == doc_id && !ac.items.is_empty() {
                            ac.selected = (ac.selected + 1) % ac.items.len();
                        }
                    }
                }
                AutocompleteAction::Accept => {
                    let selected_idx = self
                        .autocomplete
                        .as_ref()
                        .filter(|ac| ac.doc_id == doc_id)
                        .map(|ac| ac.selected);
                    if let Some(idx) = selected_idx {
                        self.accept_autocomplete(doc_id, idx);
                    }
                }
            }
        }

        if let Some((doc_id, idx)) = actions.accept_completion_index {
            self.accept_autocomplete(doc_id, idx);
        }

        if let Some((doc_id, version, cursor_byte, manual)) = actions.trigger_completion {
            let req_id = self.next_request_id;
            self.next_request_id += 1;
            self.latest_completion_req = req_id;
            let _ = self.cmd_tx.send(BackendCommand::RequestCompletions {
                doc_id,
                version,
                request_id: req_id,
                cursor_byte,
                manual,
            });
        }

        if let Some((doc_id, version, cursor_byte)) = actions.goto_definition {
            let req_id = self.next_request_id;
            self.next_request_id += 1;
            self.latest_goto_req = req_id;
            let _ = self.cmd_tx.send(BackendCommand::RequestGotoDefinition {
                doc_id,
                version,
                request_id: req_id,
                cursor_byte,
            });
        }

        if let Some(loc) = actions.jump_to_location {
            self.jump_to_location(loc);
        }

        if actions.clear_terminal {
            self.terminal_lines.clear();
        }
        if actions.stop_script {
            self.script_runner.stop();
        }
        if let Some((doc_id, nb_act)) = actions.notebook_action {
            self.handle_notebook_action(doc_id, nb_act);
        }
        if let Some(new_size) = actions.new_editor_font_size {
            self.settings.editor_font_size =
                new_size.clamp(MIN_EDITOR_FONT_SIZE, MAX_EDITOR_FONT_SIZE);
        }
        for update in actions.git_doc_updates {
            if let Some(path) = update.path {
                self.git_worker.send(GitCommand::ComputeGutterDiff {
                    doc_id: update.doc_id,
                    version: update.version,
                    path,
                    content: update.content.to_string(),
                });
            }
        }
        if let Some(git_action) = actions.git_action {
            match git_action {
                GitViewAction::None => {}
                GitViewAction::InitRepo => self.git_worker.send(GitCommand::InitRepo),
                GitViewAction::Refresh => self.git_worker.send(GitCommand::Refresh),
                GitViewAction::Stage(paths) => self.git_worker.send(GitCommand::Stage(paths)),
                GitViewAction::StageAll => self.git_worker.send(GitCommand::StageAll),
                GitViewAction::Unstage(paths) => self.git_worker.send(GitCommand::Unstage(paths)),
                GitViewAction::UnstageAll => self.git_worker.send(GitCommand::UnstageAll),
                GitViewAction::Discard {
                    rel_path,
                    is_untracked,
                } => self.git_worker.send(GitCommand::Discard {
                    rel_path,
                    is_untracked,
                }),
                GitViewAction::Commit {
                    message,
                    amend,
                    stage_all,
                } => self.git_worker.send(GitCommand::Commit {
                    message,
                    amend,
                    stage_all,
                }),
                GitViewAction::CommitAndPush {
                    message,
                    amend,
                    stage_all,
                } => self.git_worker.send(GitCommand::CommitAndPush {
                    message,
                    amend,
                    stage_all,
                }),
                GitViewAction::Fetch => self.git_worker.send(GitCommand::Fetch),
                GitViewAction::Pull => self.git_worker.send(GitCommand::Pull),
                GitViewAction::Push => self.git_worker.send(GitCommand::Push),
                GitViewAction::Sync => self.git_worker.send(GitCommand::Sync),
                GitViewAction::StashPush => self.git_worker.send(GitCommand::StashPush(None)),
                GitViewAction::StashPop => self.git_worker.send(GitCommand::StashPop),
                GitViewAction::OpenPublishModal => {
                    self.open_git_publish_modal(GitPublishTab::GitHubCli);
                }
                GitViewAction::OpenAddRemoteModal => {
                    self.open_git_publish_modal(GitPublishTab::ManualRemote);
                }
                GitViewAction::OpenInBrowser(url) => {
                    if let Err(err) = open_url_in_browser(&url) {
                        self.status_text = err.clone();
                        self.push_terminal(TerminalLineKind::Stderr, err);
                    }
                }
                GitViewAction::SwitchBranch(b) => {
                    self.git_worker.send(GitCommand::SwitchBranch(b));
                }
                GitViewAction::CreateBranch(b) => {
                    self.git_worker.send(GitCommand::CreateBranch(b));
                }
                GitViewAction::SelectDiff { rel_path, staged } => {
                    self.git_worker
                        .send(GitCommand::LoadFileDiff { rel_path, staged });
                }
                GitViewAction::OpenFile(path) => {
                    self.open_file(path);
                }
            }
        }
        if let Some((doc_id, bp_path_opt, bp_line)) = actions.toggle_breakpoint {
            self.toggle_breakpoint_for_doc(doc_id, bp_path_opt.as_deref(), bp_line);
        }
        if let Some(dbg_action) = actions.debug_action {
            self.handle_debug_action(dbg_action);
        }
        if let Some(pkg_action) = actions.packages_action {
            self.handle_packages_action(pkg_action);
        }
        if let Some(search_action) = actions.search_action {
            self.handle_search_action(search_action);
        }
        for tree_action in actions.tree_actions {
            self.handle_tree_action(ctx, tree_action);
        }
        if let Some(path) = actions.open_file {
            self.open_file(path);
        }

        // Zero-idle-CPU Auto-Save: schedule repaint timers ONLY while a saved document is dirty.
        let window_focused = ctx.input(|i| i.focused);
        match self.settings.auto_save {
            AutoSaveMode::Off => {
                self.last_dirty_edit_at = None;
            }
            AutoSaveMode::OnFocusLost => {
                if self.was_window_focused && !window_focused {
                    self.save_all_dirty_saved_documents();
                }
            }
            AutoSaveMode::AfterDelay { delay_ms } => {
                let has_dirty_saved = self.documents.values().any(|doc| match doc {
                    OpenDocument::Text(t) => !t.read_only && t.path.is_some() && t.is_dirty(),
                    OpenDocument::Notebook(_) => false,
                });
                if !has_dirty_saved {
                    self.last_dirty_edit_at = None;
                } else {
                    let delay = Duration::from_millis(delay_ms.clamp(500, 30_000));
                    let started = *self.last_dirty_edit_at.get_or_insert_with(Instant::now);
                    let elapsed = started.elapsed();
                    if elapsed >= delay {
                        self.save_all_dirty_saved_documents();
                    } else {
                        ctx.request_repaint_after(delay - elapsed);
                    }
                }
            }
        }
        if let Some(ev) = self.notifications.show_toasts(
            ctx,
            &self.theme,
            26.0_f32,
            self.settings.notification_auto_dismiss,
            modal_open,
        ) {
            self.handle_notification_event(ev);
        }

        self.was_window_focused = window_focused;
        #[cfg(target_os = "windows")]
        self.sync_windows_title_bar(frame);
        #[cfg(not(target_os = "windows"))]
        let _ = frame;
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.snapshot_and_save_session();
        let _ = save_settings(&self.settings);
        self.script_runner.stop();
        self.package_manager.stop();
        self.debug_session.shutdown();
        for (_, kernel) in self.kernels.drain() {
            kernel.shutdown();
        }
        self.terminal_manager.kill_all();
        self.search_worker.send(SearchCommand::Shutdown);
        self.git_worker.send(GitCommand::Shutdown);
        let _ = self.cmd_tx.send(BackendCommand::Shutdown);
        if let Some(handle) = self.backend_thread.take() {
            let _ = handle.join();
        }
    }
}

impl PyRustApp {
    fn handle_tree_action(&mut self, ctx: &egui::Context, action: ProjectTreeAction) {
        match action {
            ProjectTreeAction::OpenFile(path) => {
                if let Some(doc_id) = self.open_file(path) {
                    self.pending_focus_doc = Some(doc_id);
                }
            }
            ProjectTreeAction::RequestNewFile(parent_dir) => {
                self.tree_dialog = Some(TreeDialogState::new_file(parent_dir));
            }
            ProjectTreeAction::RequestNewFolder(parent_dir) => {
                self.tree_dialog = Some(TreeDialogState::new_folder(parent_dir));
            }
            ProjectTreeAction::RequestRename { path, is_dir } => {
                if is_same_or_descendant(&path, &self.workspace_root) {
                    self.status_text = "Cannot rename the workspace root folder.".to_owned();
                } else {
                    self.tree_dialog = Some(TreeDialogState::rename(path, is_dir));
                }
            }
            ProjectTreeAction::RequestDelete { path, is_dir } => {
                if is_same_or_descendant(&path, &self.workspace_root) {
                    self.status_text = "Cannot delete the workspace root folder.".to_owned();
                } else {
                    self.tree_dialog = Some(TreeDialogState::delete(path, is_dir));
                }
            }
            ProjectTreeAction::Copy(path) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.project_tree.set_clipboard(path, false);
                self.status_text = format!("Copied {name}");
            }
            ProjectTreeAction::Cut(path) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.project_tree.set_clipboard(path, true);
                self.status_text = format!("Cut {name}");
            }
            ProjectTreeAction::Paste { target_dir } => {
                let Some(clip) = self.project_tree.clipboard().cloned() else {
                    return;
                };
                if clip.is_cut {
                    match move_entry(&clip.path, &target_dir) {
                        Ok(moved) => {
                            let old_norm = normalize_path(&clip.path);
                            let new_norm = normalize_path(&moved);
                            self.project_tree.clear_clipboard();
                            self.project_tree.expand_dir(&target_dir);
                            self.project_tree.set_selected_path(Some(new_norm.clone()));
                            self.sync_after_relocate(&old_norm, &new_norm);
                            self.status_text = format!(
                                "Moved {}",
                                new_norm
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_default()
                            );
                        }
                        Err(err) => {
                            self.status_text = err.clone();
                            self.push_terminal(TerminalLineKind::Stderr, format!("[fs] {err}"));
                        }
                    }
                } else {
                    match copy_entry(&clip.path, &target_dir) {
                        Ok(copied) => {
                            let copied = normalize_path(&copied);
                            self.sync_after_create_or_copy(&copied, false);
                            self.status_text = format!(
                                "Pasted {}",
                                copied
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_default()
                            );
                        }
                        Err(err) => {
                            self.status_text = err.clone();
                            self.push_terminal(TerminalLineKind::Stderr, format!("[fs] {err}"));
                        }
                    }
                }
            }
            ProjectTreeAction::Duplicate(path) => {
                let Some(parent) = path.parent().map(PathBuf::from) else {
                    return;
                };
                match copy_entry(&path, &parent) {
                    Ok(copied) => {
                        let copied = normalize_path(&copied);
                        self.sync_after_create_or_copy(&copied, false);
                        self.status_text = format!(
                            "Duplicated to {}",
                            copied
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default()
                        );
                    }
                    Err(err) => {
                        self.status_text = err.clone();
                        self.push_terminal(TerminalLineKind::Stderr, format!("[fs] {err}"));
                    }
                }
            }
            ProjectTreeAction::Move { src, target_dir } => {
                match move_entry(&src, &target_dir) {
                    Ok(moved) => {
                        let old_norm = normalize_path(&src);
                        let new_norm = normalize_path(&moved);
                        self.project_tree.expand_dir(&target_dir);
                        self.project_tree.set_selected_path(Some(new_norm.clone()));
                        self.sync_after_relocate(&old_norm, &new_norm);
                        self.status_text = format!(
                            "Moved {}",
                            new_norm
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default()
                        );
                    }
                    Err(err) => {
                        self.status_text = err.clone();
                        self.push_terminal(TerminalLineKind::Stderr, format!("[fs] {err}"));
                    }
                }
            }
            ProjectTreeAction::CopyPath(path) => {
                let s = path.display().to_string();
                ctx.copy_text(s.clone());
                self.status_text = format!("Copied path: {s}");
            }
            ProjectTreeAction::CopyRelativePath(path) => {
                let norm = normalize_path(&path);
                let rel = norm
                    .strip_prefix(&self.workspace_root)
                    .map(|r| r.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|_| path.display().to_string());
                ctx.copy_text(rel.clone());
                self.status_text = format!("Copied relative path: {rel}");
            }
            ProjectTreeAction::CopyForAi(targets) => {
                self.start_copy_for_ai(targets);
            }
            ProjectTreeAction::RevealInExplorer(path) => {
                if let Err(err) = reveal_in_file_manager(&path) {
                    self.status_text = err.clone();
                    self.push_terminal(TerminalLineKind::Stderr, format!("[fs] {err}"));
                }
            }
        }
    }

    fn sync_after_create_or_copy(&mut self, created_path: &Path, open_created: bool) {
        self.project_tree.expand_ancestors(created_path);
        self.project_tree
            .set_selected_path(Some(created_path.to_path_buf()));
        self.project_tree.refresh();
        if open_created && created_path.is_file() {
            if let Some(doc_id) = self.open_file(created_path.to_path_buf()) {
                self.pending_focus_doc = Some(doc_id);
            }
        }
        let _ = self
            .cmd_tx
            .send(BackendCommand::OpenWorkspace(self.workspace_root.clone()));
        self.git_worker.send(GitCommand::Refresh);
        self.refresh_run_configs(None);
    }

    fn sync_after_relocate(&mut self, old_base: &Path, new_base: &Path) {
        let old_norm = normalize_path(old_base);
        let new_norm = normalize_path(new_base);

        self.project_tree.relocate_state(&old_norm, &new_norm);
        self.project_tree.expand_ancestors(&new_norm);
        self.project_tree.set_selected_path(Some(new_norm.clone()));
        self.project_tree.refresh();

        let mut relocated_updates = Vec::new();
        for (&doc_id, doc) in &mut self.documents {
            if doc.relocate_path(&old_norm, &new_norm) {
                let info = match doc {
                    OpenDocument::Text(t) => (
                        t.path.clone(),
                        t.is_python(),
                        t.version,
                        Some(t.to_string_content()),
                    ),
                    OpenDocument::Notebook(n) => (n.path().map(PathBuf::from), false, n.version, None),
                };
                relocated_updates.push((doc_id, info));
            }
        }

        for (doc_id, (new_path_opt, is_python, version, content_opt)) in relocated_updates {
            if is_python {
                if let Some(content) = content_opt.as_deref() {
                    let _ = self.cmd_tx.send(BackendCommand::OpenDocument {
                        doc_id,
                        path: new_path_opt.clone(),
                        version,
                        content: Arc::from(content),
                    });
                }
            } else {
                let _ = self
                    .cmd_tx
                    .send(BackendCommand::DocumentClosed { doc_id });
                self.diagnostics_by_doc.remove(&doc_id);
                self.dismiss_autocomplete(Some(doc_id));
            }
            if let (Some(new_path), Some(content)) = (new_path_opt, content_opt) {
                self.git_worker.send(GitCommand::ComputeGutterDiff {
                    doc_id,
                    version,
                    path: new_path,
                    content,
                });
            }
        }

        for entry in &mut self.recent_files {
            let cur = normalize_path(entry);
            if cur == old_norm {
                *entry = new_norm.clone();
            } else if let Ok(rel) = cur.strip_prefix(&old_norm) {
                *entry = new_norm.join(rel);
            }
        }

        let _ = self
            .cmd_tx
            .send(BackendCommand::OpenWorkspace(self.workspace_root.clone()));
        self.git_worker.send(GitCommand::Refresh);
        self.refresh_run_configs(None);
    }

    fn sync_after_delete(&mut self, deleted_path: &Path) {
        let del_norm = normalize_path(deleted_path);
        self.project_tree.handle_deleted_path(&del_norm);
        self.project_tree.refresh();

        let to_close: Vec<u64> = self
            .documents
            .iter()
            .filter_map(|(&id, doc)| {
                doc.path()
                    .is_some_and(|p| is_same_or_descendant(&del_norm, p))
                    .then_some(id)
            })
            .collect();

        for doc_id in to_close {
            if let Some(loc) = self.dock_state.find_tab(&IdeTab::Editor(doc_id)) {
                self.dock_state.remove_tab(loc);
            }
            self.documents.remove(&doc_id);
            if let Some(kernel) = self.kernels.remove(&doc_id) {
                kernel.shutdown();
            }
            self.diagnostics_by_doc.remove(&doc_id);
            self.gutter_marks_by_doc.remove(&doc_id);
            self.dismiss_autocomplete(Some(doc_id));
            let _ = self
                .cmd_tx
                .send(BackendCommand::DocumentClosed { doc_id });
            if self.active_doc_id == Some(doc_id) {
                self.active_doc_id = self.documents.keys().next().copied();
            }
        }

        self.recent_files
            .retain(|p| !is_same_or_descendant(&del_norm, p));

        let _ = self
            .cmd_tx
            .send(BackendCommand::OpenWorkspace(self.workspace_root.clone()));
        self.git_worker.send(GitCommand::Refresh);
        self.refresh_run_configs(None);
    }

    fn open_search_panel(&mut self, replace_mode: bool) {
        self.ensure_tool_tab(IdeTab::Search);
        self.search_state.replace_expanded = replace_mode;
        self.search_state.focus_query_input = true;

        let selected_query = self
            .active_doc_id
            .and_then(|id| self.documents.get(&id))
            .and_then(|doc| match doc {
                OpenDocument::Text(t) => t.selected_text(),
                OpenDocument::Notebook(_) => None,
            })
            .filter(|s| !s.is_empty() && !s.contains('\n') && !s.contains('\r'));
        if let Some(sel) = selected_query {
            self.search_state.options.query = sel;
            self.trigger_project_search();
        }
    }

    fn collect_open_text_buffers(&self) -> HashMap<PathBuf, String> {
        let mut buffers = HashMap::new();
        for doc in self.documents.values() {
            if let OpenDocument::Text(text_doc) = doc {
                if let Some(path) = text_doc.path.as_ref() {
                    buffers.insert(normalize_path(path), text_doc.to_string_content());
                }
            }
        }
        buffers
    }

    fn trigger_project_search(&mut self) {
        if self.search_state.options.query.is_empty() {
            self.search_worker.send(SearchCommand::Cancel);
            self.search_state.searching = false;
            self.search_state.summary = None;
            self.search_state.selected_match = None;
            return;
        }
        let req_id = self.next_request_id;
        self.next_request_id += 1;
        self.search_state.latest_request_id = req_id;
        self.search_state.searching = true;
        self.search_worker.send(SearchCommand::Search {
            request_id: req_id,
            workspace: self.workspace_root.clone(),
            options: self.search_state.options.clone(),
            open_buffers: self.collect_open_text_buffers(),
        });
    }

    fn handle_search_action(&mut self, action: SearchViewAction) {
        match action {
            SearchViewAction::None => {}
            SearchViewAction::RunSearch => {
                self.trigger_project_search();
            }
            SearchViewAction::OpenMatch {
                path,
                line,
                col_char,
                match_len_chars,
            } => {
                if let Some(doc_id) = self.open_file(path) {
                    if let Some(OpenDocument::Text(text_doc)) = self.documents.get_mut(&doc_id) {
                        text_doc.unfold_containing(line);
                        text_doc.set_cursor_line_col(line, col_char, false);
                        if match_len_chars > 0 {
                            text_doc.set_cursor_line_col(line, col_char + match_len_chars, true);
                        }
                        self.pending_focus_scroll = Some(doc_id);
                        self.pending_focus_doc = Some(doc_id);
                        self.autocomplete = None;
                    }
                }
            }
            SearchViewAction::ReplaceSingle { path, byte_range } => {
                self.execute_replace_single(&path, byte_range);
            }
            SearchViewAction::ReplaceFile { path } => {
                let opts = self.search_state.options.clone();
                let replacement = self.search_state.replacement.clone();
                self.execute_replace_targets(vec![path], opts, replacement);
            }
            SearchViewAction::RequestReplaceAll => {
                if let Some(ref summary) = self.search_state.summary {
                    if summary.error.is_none() && summary.total_matches > 0 {
                        self.replace_confirm = Some(ReplaceAllConfirmState::from_summary(
                            summary,
                            self.search_state.options.clone(),
                            self.search_state.replacement.clone(),
                        ));
                    }
                }
            }
            SearchViewAction::FocusEditor => {
                self.pending_focus_doc = self.active_doc_id;
            }
        }
    }

    fn execute_replace_single(&mut self, path: &Path, byte_range: (usize, usize)) {
        let norm_path = normalize_path(path);
        let opts = self.search_state.options.clone();
        let replacement = self.search_state.replacement.clone();

        let open_id = self.documents.iter().find_map(|(&id, doc)| {
            doc.path()
                .is_some_and(|p| normalize_path(p) == norm_path)
                .then_some(id)
        });

        if let Some(doc_id) = open_id {
            let sync_payload = if let Some(OpenDocument::Text(text_doc)) = self.documents.get_mut(&doc_id) {
                if text_doc.read_only {
                    self.search_state.last_feedback =
                        Some((false, "Cannot replace inside a read-only file.".to_owned()));
                    return;
                }
                let current = text_doc.to_string_content();
                match replace_single_range(&current, byte_range, &opts, &replacement) {
                    Ok(updated) => {
                        if text_doc.replace_full_text(&updated) {
                            Some((
                                text_doc.path.clone(),
                                text_doc.version,
                                text_doc.is_python(),
                                text_doc.to_string_content(),
                            ))
                        } else {
                            None
                        }
                    }
                    Err(err) => {
                        self.search_state.last_feedback = Some((false, err.clone()));
                        self.status_text = err;
                        return;
                    }
                }
            } else {
                self.search_state.last_feedback =
                    Some((false, "Cannot replace inside a notebook tab.".to_owned()));
                return;
            };

            if let Some((path_opt, version, is_python, content)) = sync_payload {
                if is_python {
                    let _ = self.cmd_tx.send(BackendCommand::DocumentChanged {
                        doc_id,
                        path: path_opt.clone(),
                        version,
                        content: Arc::from(content.as_str()),
                    });
                }
                if let Some(p) = path_opt {
                    self.git_worker.send(GitCommand::ComputeGutterDiff {
                        doc_id,
                        version,
                        path: p,
                        content,
                    });
                }
                self.search_state.last_feedback =
                    Some((true, "Replaced 1 occurrence (undoable with Ctrl+Z).".to_owned()));
                self.status_text = "Replaced 1 occurrence".to_owned();
                self.trigger_project_search();
            }
            return;
        }

        // Closed file on disk: perform targeted single-range replacement.
        let bytes = match std::fs::read(&norm_path) {
            Ok(b) => b,
            Err(e) => {
                let err = format!("Cannot read '{}': {e}", norm_path.display());
                self.search_state.last_feedback = Some((false, err.clone()));
                self.status_text = err;
                return;
            }
        };
        if bytes.contains(&0) {
            self.search_state.last_feedback =
                Some((false, "Skipped binary file.".to_owned()));
            return;
        }
        let Ok(text) = String::from_utf8(bytes) else {
            self.search_state.last_feedback =
                Some((false, "File is not valid UTF-8.".to_owned()));
            return;
        };
        match replace_single_range(&text, byte_range, &opts, &replacement) {
            Ok(updated) => match std::fs::write(&norm_path, updated.as_bytes()) {
                Ok(()) => {
                    self.search_state.last_feedback =
                        Some((true, "Replaced 1 occurrence on disk.".to_owned()));
                    self.status_text = "Replaced 1 occurrence".to_owned();
                    let _ = self
                        .cmd_tx
                        .send(BackendCommand::OpenWorkspace(self.workspace_root.clone()));
                    self.git_worker.send(GitCommand::Refresh);
                    self.trigger_project_search();
                }
                Err(e) => {
                    let err = format!("Cannot write '{}': {e}", norm_path.display());
                    self.search_state.last_feedback = Some((false, err.clone()));
                    self.status_text = err;
                }
            },
            Err(err) => {
                self.search_state.last_feedback = Some((false, err.clone()));
                self.status_text = err;
            }
        }
    }

    fn execute_replace_targets(
        &mut self,
        target_files: Vec<PathBuf>,
        opts: SearchOptions,
        replacement: String,
    ) {
        let mut skip_open_paths = HashSet::new();
        let mut open_files_changed = 0usize;
        let mut open_replacements = 0usize;
        let mut doc_syncs = Vec::new();
        let target_norm: HashSet<PathBuf> = target_files.iter().map(|p| normalize_path(p)).collect();

        // Update matching open editable text documents directly in memory (single undo step).
        for (&doc_id, doc) in &mut self.documents {
            let Some(p) = doc.path() else {
                continue;
            };
            let norm = normalize_path(p);
            if !target_norm.contains(&norm) {
                continue;
            }
            skip_open_paths.insert(norm.clone());
            let OpenDocument::Text(text_doc) = doc else {
                continue;
            };
            if text_doc.read_only {
                continue;
            }
            let current = text_doc.to_string_content();
            if let Ok((updated, count)) = replace_in_text(&current, &opts, &replacement) {
                if count > 0 && text_doc.replace_full_text(&updated) {
                    open_files_changed += 1;
                    open_replacements += count;
                    doc_syncs.push((
                        doc_id,
                        text_doc.path.clone(),
                        text_doc.version,
                        text_doc.is_python(),
                        text_doc.to_string_content(),
                    ));
                }
            }
        }

        for (doc_id, path_opt, version, is_python, content) in doc_syncs {
            if is_python {
                let _ = self.cmd_tx.send(BackendCommand::DocumentChanged {
                    doc_id,
                    path: path_opt.clone(),
                    version,
                    content: Arc::from(content.as_str()),
                });
            }
            if let Some(p) = path_opt {
                self.git_worker.send(GitCommand::ComputeGutterDiff {
                    doc_id,
                    version,
                    path: p,
                    content,
                });
            }
        }

        let closed_targets: Vec<PathBuf> = target_files
            .into_iter()
            .filter(|p| !skip_open_paths.contains(&normalize_path(p)))
            .collect();

        if closed_targets.is_empty() {
            let msg = format!(
                "Replaced {open_replacements} occurrence{} in {open_files_changed} open file{} (Ctrl+Z to undo)",
                if open_replacements == 1 { "" } else { "s" },
                if open_files_changed == 1 { "" } else { "s" }
            );
            self.search_state.last_feedback = Some((true, msg.clone()));
            self.status_text = msg;
            if open_files_changed > 0 {
                self.git_worker.send(GitCommand::Refresh);
            }
            self.trigger_project_search();
            return;
        }

        self.pending_replace_open_totals = Some((open_files_changed, open_replacements));
        self.search_worker.send(SearchCommand::ReplaceOnDisk {
            workspace: self.workspace_root.clone(),
            target_files: closed_targets,
            options: opts,
            replacement,
            skip_open_paths,
        });
    }

    fn refresh_installed_packages(&mut self) {
        let Some(py) = self.current_interpreter() else {
            self.packages_state.invalidate_for_interpreter_change();
            return;
        };
        let py_path = py.path.clone();
        self.packages_state.loading = true;
        self.packages_state.list_error = None;
        list_installed_packages_async(
            py_path,
            self.runtime_tx.clone(),
            Arc::clone(&self.repaint),
        );
    }

    fn handle_packages_action(&mut self, action: PackagesViewAction) {
        match action {
            PackagesViewAction::None => {}
            PackagesViewAction::EnsureLoaded | PackagesViewAction::Refresh => {
                self.refresh_installed_packages();
            }
            PackagesViewAction::CheckOutdated => {
                let Some(py) = self.current_interpreter() else {
                    return;
                };
                let py_path = py.path.clone();
                let use_uv = self.packages_state.use_uv && self.uv_available;
                self.packages_state.checking_outdated = true;
                self.packages_state.outdated_error = None;
                check_outdated_packages_async(
                    py_path,
                    use_uv,
                    self.runtime_tx.clone(),
                    Arc::clone(&self.repaint),
                );
            }
            PackagesViewAction::InstallSpecs { raw, upgrade } => {
                let Some(py) = self.current_interpreter() else {
                    return;
                };
                let py_path = py.path.clone();
                match parse_package_specs(&raw) {
                    Ok(specs) => {
                        let use_uv = self.packages_state.use_uv && self.uv_available;
                        self.packages_state.last_feedback = None;
                        self.package_manager.install(
                            py_path,
                            specs,
                            upgrade,
                            use_uv,
                            self.workspace_root.clone(),
                            self.runtime_tx.clone(),
                            Arc::clone(&self.repaint),
                        );
                    }
                    Err(err) => {
                        self.packages_state.last_feedback = Some((false, err.clone()));
                        self.status_text = err;
                    }
                }
            }
            PackagesViewAction::UpgradePackage(pkg) => {
                let Some(py) = self.current_interpreter() else {
                    return;
                };
                let py_path = py.path.clone();
                let use_uv = self.packages_state.use_uv && self.uv_available;
                self.packages_state.last_feedback = None;
                self.package_manager.install(
                    py_path,
                    vec![pkg],
                    true,
                    use_uv,
                    self.workspace_root.clone(),
                    self.runtime_tx.clone(),
                    Arc::clone(&self.repaint),
                );
            }
            PackagesViewAction::RequestUninstall(packages) => {
                self.packages_confirm = Some(PackagesConfirmState::uninstall(packages));
            }
            PackagesViewAction::InstallRequirements(req_file) => {
                let Some(py) = self.current_interpreter() else {
                    return;
                };
                let py_path = py.path.clone();
                let use_uv = self.packages_state.use_uv && self.uv_available;
                self.packages_state.last_feedback = None;
                self.package_manager.install_requirements(
                    py_path,
                    req_file,
                    use_uv,
                    self.workspace_root.clone(),
                    self.runtime_tx.clone(),
                    Arc::clone(&self.repaint),
                );
            }
            PackagesViewAction::RequestExportRequirements(output_path) => {
                if output_path.exists() {
                    self.packages_confirm =
                        Some(PackagesConfirmState::overwrite_requirements(output_path));
                } else if let Some(py) = self.current_interpreter() {
                    let py_path = py.path.clone();
                    let use_uv = self.packages_state.use_uv && self.uv_available;
                    self.packages_state.last_feedback = None;
                    self.package_manager.freeze_requirements(
                        py_path,
                        output_path,
                        use_uv,
                        self.workspace_root.clone(),
                        self.runtime_tx.clone(),
                        Arc::clone(&self.repaint),
                    );
                }
            }
            PackagesViewAction::StopOperation => {
                self.package_manager.stop();
                self.status_text = "Stopping package operation...".to_owned();
            }
            PackagesViewAction::CreateVenv => {
                self.trigger_create_venv();
            }
            PackagesViewAction::ClearLog => {
                self.packages_state.log_lines.clear();
            }
        }
    }

    fn current_active_venv(&self) -> Option<VenvTarget> {
        let interp = self
            .current_interpreter()
            .filter(|i| i.is_virtual_env())
            .or_else(|| {
                self.interpreters
                    .iter()
                    .find(|i| i.kind == InterpreterKind::WorkspaceVenv)
            })?;
        let is_conda = interp.kind == InterpreterKind::CondaEnv;
        let root = if is_conda {
            interp.path.parent().and_then(|p| {
                if cfg!(windows) {
                    Some(p.to_path_buf())
                } else {
                    p.parent().map(PathBuf::from)
                }
            })
        } else {
            interp.path.parent().and_then(|p| p.parent()).map(PathBuf::from)
        }?;
        if is_conda {
            Some(VenvTarget::CondaEnv {
                root,
                name: interp.env_name.clone(),
            })
        } else {
            Some(VenvTarget::StandardVenv(root))
        }
    }

    fn toggle_breakpoint_for_doc(&mut self, doc_id: u64, path: Option<&Path>, line: usize) {
        if line == 0 {
            return;
        }
        if let Some(p) = path {
            self.toggle_breakpoint(p, line);
            return;
        }
        let set = self.unsaved_breakpoints.entry(doc_id).or_default();
        if !set.remove(&line) {
            set.insert(line);
        }
        let lines: Vec<usize> = set.iter().copied().collect();
        if lines.is_empty() {
            self.unsaved_breakpoints.remove(&doc_id);
        }
        // Mirror live breakpoint updates if this scratch tab has an active temp debug file.
        if let Some(temp_path) = self
            .debug_temp_map
            .iter()
            .find(|(_, &id)| id == doc_id)
            .map(|(k, _)| PathBuf::from(k))
        {
            self.debug_session.send(DebugCommand::UpdateBreakpoints {
                path: temp_path,
                lines,
            });
        }
        self.status_text = format!("Toggled breakpoint on line {line}");
    }

    fn toggle_breakpoint(&mut self, path: &Path, line: usize) {
        if line == 0 {
            return;
        }
        let norm = normalize_path(path);
        let target_key = breakpoint_path_key(&norm);
        let map_key = self
            .breakpoints
            .keys()
            .find(|k| breakpoint_path_key(k) == target_key)
            .cloned()
            .unwrap_or_else(|| norm.clone());
        let set = self.breakpoints.entry(map_key.clone()).or_default();
        if !set.remove(&line) {
            set.insert(line);
        }
        let lines: Vec<usize> = set.iter().copied().collect();
        if lines.is_empty() {
            self.breakpoints.remove(&map_key);
        }
        self.debug_session.send(DebugCommand::UpdateBreakpoints {
            path: map_key,
            lines,
        });
        self.snapshot_and_save_session();
    }

    fn toggle_breakpoint_at_cursor(&mut self) {
        let target = self
            .active_doc_id
            .and_then(|id| self.documents.get(&id).map(|doc| (id, doc)))
            .and_then(|(id, doc)| match doc {
                OpenDocument::Text(t) => Some((id, t.path.clone(), t.cursor_line_col().0 + 1)),
                OpenDocument::Notebook(_) => None,
            });
        if let Some((doc_id, path, line)) = target {
            self.toggle_breakpoint_for_doc(doc_id, path.as_deref(), line);
        } else {
            self.status_text = "Breakpoints are supported in Python text editors.".to_owned();
        }
    }

    fn jump_to_debug_line(&mut self, path: PathBuf, line_1_based: usize) {
        if self.top_panel_collapsed {
            self.expand_top_panel();
        }
        let key = breakpoint_path_key(&path);
        if let Some(&scratch_id) = self.debug_temp_map.get(&key) {
            if self.documents.contains_key(&scratch_id) {
                if let Some(tab_loc) = self.dock_state.find_tab(&IdeTab::Editor(scratch_id)) {
                    self.dock_state.set_active_tab(tab_loc);
                }
                self.active_doc_id = Some(scratch_id);
                if let Some(OpenDocument::Text(text_doc)) = self.documents.get_mut(&scratch_id) {
                    text_doc.unfold_containing(line_1_based.saturating_sub(1));
                    text_doc.set_cursor_line_col(line_1_based.saturating_sub(1), 0, false);
                    self.pending_focus_scroll = Some(scratch_id);
                }
                return;
            }
        }
        if let Some(doc_id) = self.open_file(path) {
            if let Some(OpenDocument::Text(text_doc)) = self.documents.get_mut(&doc_id) {
                text_doc.unfold_containing(line_1_based.saturating_sub(1));
                text_doc.set_cursor_line_col(line_1_based.saturating_sub(1), 0, false);
                self.pending_focus_scroll = Some(doc_id);
            }
        }
    }

    fn report_debug_error(&mut self, msg: String) {
        self.debug_state.last_error = Some(msg.clone());
        self.debug_state
            .push_output(OutputCategory::Stderr, format!("{msg}\n"));
        self.status_text = msg;
    }

    fn debug_active(&mut self) {
        // Always focus the Debug tab immediately so clicking `DBG` / `Shift+F9` gives clear feedback.
        self.ensure_tool_tab(IdeTab::Debug);
        self.debug_state.last_error = None;

        let Some(python_path) = self.current_interpreter().map(|i| i.path.clone()) else {
            self.report_debug_error("No Python interpreter selected! Select one from the top toolbar.".to_owned());
            return;
        };

        let active_cfg = self
            .run_configs
            .get(self.selected_run_config)
            .cloned()
            .unwrap_or(RunConfig::CurrentFile);

        let mut extra_bps: Option<(PathBuf, Vec<usize>)> = None;
        let (program, args, cwd) = match active_cfg {
            RunConfig::DjangoServer {
                manage_py,
                host_port,
            } => {
                if !manage_py.is_file() {
                    self.report_debug_error(format!(
                        "Cannot debug Django server: '{}' not found.",
                        manage_py.display()
                    ));
                    return;
                }
                let cwd = manage_py
                    .parent()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| self.workspace_root.clone());
                (
                    manage_py,
                    vec!["runserver".to_owned(), host_port, "--noreload".to_owned()],
                    cwd,
                )
            }
            RunConfig::FastApiServer { cwd, .. } => {
                let prog = cwd.join("main.py");
                if !prog.is_file() {
                    self.report_debug_error(format!(
                        "Cannot debug FastAPI: '{}' not found.",
                        prog.display()
                    ));
                    return;
                }
                (prog, Vec::new(), cwd)
            }
            RunConfig::FlaskServer { app_file } => {
                if !app_file.is_file() {
                    self.report_debug_error(format!(
                        "Cannot debug Flask: '{}' not found.",
                        app_file.display()
                    ));
                    return;
                }
                let cwd = app_file
                    .parent()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| self.workspace_root.clone());
                (app_file, Vec::new(), cwd)
            }
            RunConfig::CurrentFile => {
                let Some(doc_id) = self.active_doc_id else {
                    self.report_debug_error("Open a Python file to debug.".to_owned());
                    return;
                };
                let (is_notebook, is_python, is_dirty, existing_path, content) = {
                    let Some(doc) = self.documents.get(&doc_id) else {
                        self.report_debug_error("No active editor document to debug.".to_owned());
                        return;
                    };
                    match doc {
                        OpenDocument::Notebook(_) => (true, false, false, None, String::new()),
                        OpenDocument::Text(t) => (
                            false,
                            t.is_python(),
                            t.is_dirty(),
                            t.path.as_ref().map(|p| normalize_path(p)),
                            t.to_string_content(),
                        ),
                    }
                };
                if is_notebook {
                    self.report_debug_error(
                        "Cannot debug a Jupyter notebook (.ipynb) directly; open a .py file.".to_owned(),
                    );
                    return;
                }
                if !is_python {
                    self.report_debug_error("Active tab is not a Python file.".to_owned());
                    return;
                }

                if let Some(prog) = existing_path {
                    if is_dirty {
                        if let Some(OpenDocument::Text(t)) = self.documents.get_mut(&doc_id) {
                            if let Err(err) = t.save() {
                                self.report_debug_error(format!(
                                    "Failed to auto-save '{}' before debugging: {err}",
                                    prog.display()
                                ));
                                return;
                            }
                        }
                    }
                    let cwd = prog
                        .parent()
                        .map(PathBuf::from)
                        .unwrap_or_else(|| self.workspace_root.clone());
                    (prog, Vec::new(), cwd)
                } else {
                    // Unsaved scratch buffer (e.g. `scratch.py`): write to a temp file so
                    // debugging works out-of-the-box and maps breakpoints/paused lines back.
                    let temp_path = normalize_path(
                        &std::env::temp_dir().join(format!("pyrust_scratch_{doc_id}.py")),
                    );
                    if let Err(err) = std::fs::write(&temp_path, content.as_bytes()) {
                        self.report_debug_error(format!(
                            "Failed to write scratch file for debugging: {err}"
                        ));
                        return;
                    }
                    let temp_key = breakpoint_path_key(&temp_path);
                    self.debug_temp_map.insert(temp_key, doc_id);
                    if let Some(set) = self.unsaved_breakpoints.get(&doc_id) {
                        extra_bps = Some((temp_path.clone(), set.iter().copied().collect()));
                    }
                    (temp_path, Vec::new(), self.workspace_root.clone())
                }
            }
        };

        // Ensure any stale/finished debug session is cleared before launching a new one.
        self.debug_session.send(DebugCommand::Stop);
        self.debug_state.reset_for_new_session();
        self.debug_state.push_output(
            OutputCategory::Console,
            format!("Starting debugger for {}\n", program.display()),
        );
        self.status_text = format!(
            "Starting debugger: {}",
            program
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| program.display().to_string())
        );

        let mut bps: HashMap<PathBuf, Vec<usize>> = self
            .breakpoints
            .iter()
            .map(|(p, set)| (p.clone(), set.iter().copied().collect()))
            .collect();
        if let Some((tmp_path, lines)) = extra_bps {
            bps.insert(tmp_path, lines);
        }
        self.debug_session.send(DebugCommand::Start {
            python_path,
            program,
            args,
            cwd,
            breakpoints: bps,
            just_my_code: self.settings.debug_just_my_code,
        });
    }

    fn handle_debug_action(&mut self, action: DebugViewAction) {
        match action {
            DebugViewAction::None => {}
            DebugViewAction::Continue => self.debug_session.send(DebugCommand::Continue),
            DebugViewAction::StepOver => self.debug_session.send(DebugCommand::StepOver),
            DebugViewAction::StepInto => self.debug_session.send(DebugCommand::StepInto),
            DebugViewAction::StepOut => self.debug_session.send(DebugCommand::StepOut),
            DebugViewAction::Restart => self.debug_active(),
            DebugViewAction::Stop => self.debug_session.send(DebugCommand::Stop),
            DebugViewAction::SelectFrame(frame) => {
                self.debug_session
                    .send(DebugCommand::SelectFrame { frame_id: frame.id });
                if let Some(file) = frame.file {
                    self.jump_to_debug_line(file, frame.line);
                }
            }
            DebugViewAction::ExpandVariable(vref) => {
                self.debug_session.send(DebugCommand::ExpandVariable {
                    variables_reference: vref,
                });
            }
            DebugViewAction::Evaluate(expression) => {
                self.debug_session.send(DebugCommand::Evaluate {
                    expression,
                    frame_id: self.debug_state.selected_frame_id,
                });
            }
            DebugViewAction::JumpToBreakpoint { path, line } => {
                self.jump_to_debug_line(path, line);
            }
            DebugViewAction::RemoveBreakpoint { path, line } => {
                self.toggle_breakpoint(&path, line);
            }
            DebugViewAction::ClearAllBreakpoints => {
                let paths: Vec<PathBuf> = self.breakpoints.keys().cloned().collect();
                self.breakpoints.clear();
                for path in paths {
                    self.debug_session.send(DebugCommand::UpdateBreakpoints {
                        path,
                        lines: Vec::new(),
                    });
                }
            }
            DebugViewAction::ClearConsole => {
                self.debug_state.console_lines.clear();
            }
            DebugViewAction::InstallDebugpy => {
                if let Some(py) = self.current_interpreter() {
                    let py_path = py.path.clone();
                    let use_uv = self.packages_state.use_uv && self.uv_available;
                    self.ensure_tool_tab(IdeTab::Packages);
                    self.package_manager.install(
                        py_path,
                        vec!["debugpy".to_owned()],
                        false,
                        use_uv,
                        self.workspace_root.clone(),
                        self.runtime_tx.clone(),
                        Arc::clone(&self.repaint),
                    );
                }
            }
        }
    }
}

fn resolve_theme_from_settings(settings: &IdeSettings, custom_themes: &[CustomThemeFile]) -> IdeTheme {
    if let Some(name) = settings.custom_theme_name.as_deref() {
        if let Some(found) = custom_themes.iter().find(|t| t.name == name) {
            return IdeTheme::from_custom(found);
        }
    }
    IdeTheme::from_id(settings.theme)
}

fn lexical_normalize_path(path: &Path) -> PathBuf {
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

fn is_path_inside_workspace(path: &Path, workspace: &Path) -> bool {
    let p = lexical_dedup_key(path);
    let w = lexical_dedup_key(workspace);
    let w_trim = w.trim_end_matches('/');
    p == w_trim || p.strip_prefix(w_trim).is_some_and(|rest| rest.starts_with('/'))
}

pub(crate) fn normalize_path(path: &Path) -> PathBuf {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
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

fn convert_kernel_output(out: KernelOutput) -> CellOutput {
    match out {
        KernelOutput::Stream { is_stderr, text } => CellOutput::Stream { is_stderr, text },
        KernelOutput::PlainText(text) => CellOutput::PlainText(text),
        KernelOutput::Error {
            ename,
            evalue,
            traceback,
        } => CellOutput::Error {
            ename,
            evalue,
            traceback,
        },
    }
}

struct PendingEdit {
    path: Option<PathBuf>,
    version: u64,
    content: Arc<str>,
    deadline: Instant,
}

enum ColdWorkerMsg {
    ShardReady {
        generation: u64,
        key: PackageKey,
        shard: MappedShard,
    },
    Progress {
        generation: u64,
        done: usize,
        total: usize,
        current_pkg: String,
    },
    Finished {
        generation: u64,
        count: usize,
        is_venv: bool,
    },
}

enum ColdRequest {
    Package(String),
}

struct PendingLspCompletion {
    doc_id: u64,
    version: u64,
    request_id: u64,
    replace_start_byte: usize,
    replace_end_byte: usize,
    cursor_byte: usize,
    prefix: String,
    manual: bool,
    deadline: Instant,
}

struct PendingLspGoto {
    doc_id: u64,
    request_id: u64,
    cursor_byte: usize,
    deadline: Instant,
}

enum WorkerEvent {
    Cmd(BackendCommand),
    Cold(ColdWorkerMsg),
    Pyrefly(PyreflyEvent),
    FlushDue,
    Closed,
}

fn spawn_cold_indexer(
    generation: u64,
    cancel: Arc<AtomicBool>,
    env: InterpreterEnv,
    workspace_root: Option<PathBuf>,
    initial_imports: Vec<String>,
    cold_tx: Sender<ColdWorkerMsg>,
    cold_req_rx: Receiver<ColdRequest>,
) {
    thread::Builder::new()
        .name("ide-cold-index".into())
        .spawn(move || {
            let cache_dir = default_cold_cache_dir();
            let installed = discover_installed_packages(&env.site_packages_dirs);
            let mut tier1_pkgs: Vec<String> = Vec::new();
            let mut seen: HashSet<String> = HashSet::new();

            for imp in initial_imports {
                if installed.contains_key(&imp) && seen.insert(imp.clone()) {
                    tier1_pkgs.push(imp);
                }
            }
            if let Some(ref ws_root) = workspace_root {
                for imp in scan_workspace_imported_packages(ws_root) {
                    if installed.contains_key(&imp) && seen.insert(imp.clone()) {
                        tier1_pkgs.push(imp);
                    }
                }
            }
            tier1_pkgs.sort();

            let mut tier2_pkgs: Vec<String> = Vec::new();
            if env.is_venv {
                let mut rest: Vec<String> = installed
                    .keys()
                    .filter(|name| !seen.contains(*name))
                    .cloned()
                    .collect();
                rest.sort();
                rest.truncate(MAX_VENV_TIER2_PACKAGES);
                tier2_pkgs = rest;
            }

            let has_stdlib = env.stdlib_dir.is_some();
            let total = usize::from(has_stdlib) + tier1_pkgs.len() + tier2_pkgs.len();
            let mut done = 0usize;
            let mut indexed_pkgs = 0usize;
            let mut loaded_pkgs: HashSet<String> = HashSet::new();

            // Tier 1a: stdlib first.
            if let Some(ref stdlib_dir) = env.stdlib_dir {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let _ = cold_tx.send(ColdWorkerMsg::Progress {
                    generation,
                    done,
                    total,
                    current_pkg: "stdlib".to_owned(),
                });
                if let Ok(Some(shard)) = load_or_build_stdlib_shard(
                    &cache_dir,
                    &env.version,
                    stdlib_dir,
                    extract_cold_file_symbols,
                    &cancel,
                ) {
                    if !cancel.load(Ordering::Relaxed) {
                        let _ = cold_tx.send(ColdWorkerMsg::ShardReady {
                            generation,
                            key: PackageKey::Stdlib,
                            shard,
                        });
                    }
                }
                done += 1;
            }

            // Tier 1b: workspace-imported packages immediately.
            // Tier 2: remaining `.venv` packages (capped at `MAX_VENV_TIER2_PACKAGES`).
            for pkg in tier1_pkgs.into_iter().chain(tier2_pkgs.into_iter()) {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let Some(spec) = installed.get(&pkg) else {
                    done += 1;
                    continue;
                };
                let _ = cold_tx.send(ColdWorkerMsg::Progress {
                    generation,
                    done,
                    total,
                    current_pkg: pkg.clone(),
                });
                if let Ok(Some(shard)) = load_or_build_package_shard(
                    &cache_dir,
                    spec,
                    extract_cold_file_symbols,
                    &cancel,
                ) {
                    if !cancel.load(Ordering::Relaxed) {
                        loaded_pkgs.insert(pkg.clone());
                        indexed_pkgs += 1;
                        let _ = cold_tx.send(ColdWorkerMsg::ShardReady {
                            generation,
                            key: PackageKey::Package(pkg),
                            shard,
                        });
                    }
                }
                done += 1;
            }

            if !cancel.load(Ordering::Relaxed) {
                let _ = cold_tx.send(ColdWorkerMsg::Finished {
                    generation,
                    count: indexed_pkgs,
                    is_venv: env.is_venv,
                });
            }

            // Idle on blocking `recv()` until a new on-demand import request arrives or cancelled.
            while let Ok(req) = cold_req_rx.recv() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let ColdRequest::Package(pkg) = req;
                if loaded_pkgs.contains(&pkg) {
                    continue;
                }
                let Some(spec) = installed.get(&pkg) else {
                    continue;
                };
                let _ = cold_tx.send(ColdWorkerMsg::Progress {
                    generation,
                    done: 0,
                    total: 1,
                    current_pkg: pkg.clone(),
                });
                if let Ok(Some(shard)) = load_or_build_package_shard(
                    &cache_dir,
                    spec,
                    extract_cold_file_symbols,
                    &cancel,
                ) {
                    if !cancel.load(Ordering::Relaxed) {
                        loaded_pkgs.insert(pkg.clone());
                        let _ = cold_tx.send(ColdWorkerMsg::ShardReady {
                            generation,
                            key: PackageKey::Package(pkg),
                            shard,
                        });
                    }
                }
                let _ = cold_tx.send(ColdWorkerMsg::Progress {
                    generation,
                    done: 1,
                    total: 1,
                    current_pkg: String::new(),
                });
            }
        })
        .ok();
}

fn spawn_backend_worker(
    cmd_rx: Receiver<BackendCommand>,
    event_tx: Sender<BackendEvent>,
    egui_ctx: egui::Context,
) -> Option<thread::JoinHandle<()>> {
    thread::Builder::new()
        .name("ide-backend".into())
        .spawn(move || {
            let mut host = AnalysisHost::new();
            let mut pending_edits: HashMap<u64, PendingEdit> = HashMap::new();
            let mut doc_versions: HashMap<u64, u64> = HashMap::new();
            let debounce = Duration::from_millis(EDIT_DEBOUNCE_MS);

            let (cold_tx, cold_rx) = crossbeam_channel::unbounded::<ColdWorkerMsg>();
            let cold_gen = Arc::new(AtomicU64::new(0));
            let mut cold_cancel = Arc::new(AtomicBool::new(false));
            let mut cold_req_tx: Option<Sender<ColdRequest>> = None;
            let mut cold_queued_pkgs: HashSet<String> = HashSet::new();
            let mut active_env: Option<InterpreterEnv> = None;

            // Optional Pyrefly LSP client state (auto-fallback to built-in `AnalysisHost`).
            let mut pyrefly_enabled = true;
            let mut pyrefly_configured = false;
            let mut pyrefly_custom_path: Option<String> = None;
            let mut pyrefly_client: Option<PyreflyClient> = None;
            let mut pyrefly_rx: Option<Receiver<PyreflyEvent>> = None;
            let mut pyrefly_active_exe: Option<PathBuf> = None;
            let mut pyrefly_owned_docs: HashSet<u64> = HashSet::new();
            let mut pyrefly_pending_comp: HashMap<u64, PendingLspCompletion> = HashMap::new();
            let mut pyrefly_pending_goto: HashMap<u64, PendingLspGoto> = HashMap::new();
            let mut pyrefly_latest_comp_req: u64 = 0;
            let mut pyrefly_latest_goto_req: u64 = 0;
            let mut last_pyrefly_status: Option<PyreflyStatus> = None;

            let emit_pyrefly_status = |status: PyreflyStatus, last: &mut Option<PyreflyStatus>| {
                if last.as_ref() == Some(&status) {
                    return;
                }
                *last = Some(status.clone());
                let _ = event_tx.send(BackendEvent::PyreflyStatusChanged(status));
                egui_ctx.request_repaint();
            };

            let fallback_pyrefly_inflight =
                |host: &AnalysisHost,
                 pending_comp: &mut HashMap<u64, PendingLspCompletion>,
                 pending_goto: &mut HashMap<u64, PendingLspGoto>,
                 latest_comp: u64,
                 latest_goto: u64| {
                    for (_, req) in pending_comp.drain() {
                        if req.request_id == latest_comp {
                            let list = host.completions(
                                req.doc_id,
                                req.version,
                                req.request_id,
                                req.cursor_byte,
                                req.manual,
                            );
                            let _ = event_tx.send(BackendEvent::CompletionsReady(list));
                        }
                    }
                    for (_, req) in pending_goto.drain() {
                        if req.request_id == latest_goto {
                            let location = host.goto_definition(req.doc_id, req.cursor_byte);
                            let _ = event_tx.send(BackendEvent::GotoDefinitionResult {
                                request_id: req.request_id,
                                location,
                            });
                        }
                    }
                };

            let stop_pyrefly = |host: &mut AnalysisHost,
                                client: &mut Option<PyreflyClient>,
                                rx: &mut Option<Receiver<PyreflyEvent>>,
                                active_exe: &mut Option<PathBuf>,
                                owned_docs: &mut HashSet<u64>,
                                pending_comp: &mut HashMap<u64, PendingLspCompletion>,
                                pending_goto: &mut HashMap<u64, PendingLspGoto>,
                                latest_comp: u64,
                                latest_goto: u64| {
                if let Some(mut c) = client.take() {
                    c.shutdown();
                }
                *rx = None;
                *active_exe = None;
                fallback_pyrefly_inflight(host, pending_comp, pending_goto, latest_comp, latest_goto);
                if !owned_docs.is_empty() {
                    owned_docs.clear();
                    for (doc_id, version, diagnostics) in host.recompute_all_diagnostics() {
                        let _ = event_tx.send(BackendEvent::DiagnosticsUpdated {
                            doc_id,
                            version,
                            diagnostics,
                        });
                    }
                    egui_ctx.request_repaint();
                }
            };

            let queue_new_imports = |host: &AnalysisHost,
                                     req_tx: &Option<Sender<ColdRequest>>,
                                     queued: &mut HashSet<String>| {
                let Some(tx) = req_tx.as_ref() else {
                    return;
                };
                for pkg in host.imported_packages_in_open_docs() {
                    let installed = host.has_cold_package_installed(&pkg);
                    let loaded = host.has_cold_package_loaded(&pkg);
                    if installed && !loaded && queued.insert(pkg.clone()) {
                        let _ = tx.send(ColdRequest::Package(pkg));
                    }
                }
            };

            let flush_doc =
                |doc_id: u64,
                 pending: &mut HashMap<u64, PendingEdit>,
                 host: &mut AnalysisHost,
                 pyrefly_client: &mut Option<PyreflyClient>,
                 pyrefly_owned_docs: &HashSet<u64>| {
                    if let Some(edit) = pending.remove(&doc_id) {
                        let path_for_lsp = edit.path.clone();
                        let text_for_lsp = Arc::clone(&edit.content);
                        let diagnostics =
                            host.update_document(doc_id, edit.path, edit.version, edit.content);
                        if let Some(client) = pyrefly_client.as_mut() {
                            if client.is_initialized() {
                                if let Some(ref p) = path_for_lsp {
                                    client.did_change(doc_id, p, text_for_lsp.as_ref());
                                }
                            }
                        }
                        if !pyrefly_owned_docs.contains(&doc_id) {
                            let _ = event_tx.send(BackendEvent::DiagnosticsUpdated {
                                doc_id,
                                version: edit.version,
                                diagnostics,
                            });
                            egui_ctx.request_repaint();
                        }
                    }
                };

            let restart_cold_indexer = |env: InterpreterEnv,
                                        host: &mut AnalysisHost,
                                        cold_gen: &Arc<AtomicU64>,
                                        cold_cancel: &mut Arc<AtomicBool>,
                                        cold_req_tx: &mut Option<Sender<ColdRequest>>,
                                        cold_queued_pkgs: &mut HashSet<String>| {
                cold_cancel.store(true, Ordering::Release);
                *cold_req_tx = None;
                let next_gen = cold_gen.fetch_add(1, Ordering::AcqRel) + 1;
                let next_cancel = Arc::new(AtomicBool::new(false));
                *cold_cancel = Arc::clone(&next_cancel);
                cold_queued_pkgs.clear();

                let initial_imports = host.imported_packages_in_open_docs();
                let ws_root = host.workspace_root().map(Path::to_path_buf);
                host.set_interpreter(env.clone());

                let (req_tx, req_rx) = crossbeam_channel::unbounded::<ColdRequest>();
                *cold_req_tx = Some(req_tx);
                spawn_cold_indexer(
                    next_gen,
                    next_cancel,
                    env,
                    ws_root,
                    initial_imports,
                    cold_tx.clone(),
                    req_rx,
                );
            };

            let restart_pyrefly_if_needed =
                |force: bool,
                 host: &mut AnalysisHost,
                 active_env: &Option<InterpreterEnv>,
                 pyrefly_enabled: bool,
                 pyrefly_custom_path: &Option<String>,
                 pyrefly_client: &mut Option<PyreflyClient>,
                 pyrefly_rx: &mut Option<Receiver<PyreflyEvent>>,
                 pyrefly_active_exe: &mut Option<PathBuf>,
                 pyrefly_owned_docs: &mut HashSet<u64>,
                 pyrefly_pending_comp: &mut HashMap<u64, PendingLspCompletion>,
                 pyrefly_pending_goto: &mut HashMap<u64, PendingLspGoto>,
                 latest_comp: u64,
                 latest_goto: u64,
                 last_status: &mut Option<PyreflyStatus>| {
                    if !pyrefly_enabled {
                        stop_pyrefly(
                            host,
                            pyrefly_client,
                            pyrefly_rx,
                            pyrefly_active_exe,
                            pyrefly_owned_docs,
                            pyrefly_pending_comp,
                            pyrefly_pending_goto,
                            latest_comp,
                            latest_goto,
                        );
                        emit_pyrefly_status(PyreflyStatus::Disabled, last_status);
                        return;
                    }

                    let exe = match discover_pyrefly(
                        pyrefly_custom_path.as_deref(),
                        active_env.as_ref(),
                        host.workspace_root(),
                    ) {
                        PyreflyDiscovery::Found(path) => path,
                        PyreflyDiscovery::CustomPathMissing(missing_path) => {
                            stop_pyrefly(
                                host,
                                pyrefly_client,
                                pyrefly_rx,
                                pyrefly_active_exe,
                                pyrefly_owned_docs,
                                pyrefly_pending_comp,
                                pyrefly_pending_goto,
                                latest_comp,
                                latest_goto,
                            );
                            emit_pyrefly_status(
                                PyreflyStatus::Failed {
                                    path: Some(missing_path),
                                    reason: "Custom path does not exist or contains no pyrefly executable".to_owned(),
                                },
                                last_status,
                            );
                            return;
                        }
                        PyreflyDiscovery::NotFound => {
                            stop_pyrefly(
                                host,
                                pyrefly_client,
                                pyrefly_rx,
                                pyrefly_active_exe,
                                pyrefly_owned_docs,
                                pyrefly_pending_comp,
                                pyrefly_pending_goto,
                                latest_comp,
                                latest_goto,
                            );
                            emit_pyrefly_status(PyreflyStatus::NotFound, last_status);
                            return;
                        }
                    };

                    if !force
                        && pyrefly_client.as_ref().is_some_and(PyreflyClient::is_alive)
                        && pyrefly_active_exe.as_ref() == Some(&exe)
                    {
                        return;
                    }

                    stop_pyrefly(
                        host,
                        pyrefly_client,
                        pyrefly_rx,
                        pyrefly_active_exe,
                        pyrefly_owned_docs,
                        pyrefly_pending_comp,
                        pyrefly_pending_goto,
                        latest_comp,
                        latest_goto,
                    );

                    match PyreflyClient::start(exe.clone(), host.workspace_root()) {
                        Ok((client, rx)) => {
                            *pyrefly_active_exe = Some(exe.clone());
                            *pyrefly_client = Some(client);
                            *pyrefly_rx = Some(rx);
                            emit_pyrefly_status(PyreflyStatus::Starting { path: exe }, last_status);
                        }
                        Err(reason) => {
                            emit_pyrefly_status(
                                PyreflyStatus::Failed {
                                    path: Some(exe),
                                    reason,
                                },
                                last_status,
                            );
                        }
                    }
                };

            loop {
                // Sleep with zero CPU usage when no debounced edits or in-flight LSP requests are queued.
                let wait_opt = pending_edits
                    .values()
                    .map(|e| e.deadline)
                    .chain(pyrefly_pending_comp.values().map(|e| e.deadline))
                    .chain(pyrefly_pending_goto.values().map(|e| e.deadline))
                    .min()
                    .map(|earliest| earliest.saturating_duration_since(Instant::now()));

                let next_event = match (pyrefly_rx.as_ref(), wait_opt) {
                    (Some(lsp_rx), Some(wait)) => crossbeam_channel::select! {
                        recv(cmd_rx) -> msg => match msg {
                            Ok(cmd) => WorkerEvent::Cmd(cmd),
                            Err(_) => WorkerEvent::Closed,
                        },
                        recv(cold_rx) -> msg => match msg {
                            Ok(ev) => WorkerEvent::Cold(ev),
                            Err(_) => WorkerEvent::FlushDue,
                        },
                        recv(lsp_rx) -> msg => match msg {
                            Ok(ev) => WorkerEvent::Pyrefly(ev),
                            Err(_) => WorkerEvent::Pyrefly(PyreflyEvent::Failed(
                                "Pyrefly event channel closed".to_owned(),
                            )),
                        },
                        default(wait) => WorkerEvent::FlushDue,
                    },
                    (Some(lsp_rx), None) => crossbeam_channel::select! {
                        recv(cmd_rx) -> msg => match msg {
                            Ok(cmd) => WorkerEvent::Cmd(cmd),
                            Err(_) => WorkerEvent::Closed,
                        },
                        recv(cold_rx) -> msg => match msg {
                            Ok(ev) => WorkerEvent::Cold(ev),
                            Err(_) => continue,
                        },
                        recv(lsp_rx) -> msg => match msg {
                            Ok(ev) => WorkerEvent::Pyrefly(ev),
                            Err(_) => WorkerEvent::Pyrefly(PyreflyEvent::Failed(
                                "Pyrefly event channel closed".to_owned(),
                            )),
                        },
                    },
                    (None, Some(wait)) => crossbeam_channel::select! {
                        recv(cmd_rx) -> msg => match msg {
                            Ok(cmd) => WorkerEvent::Cmd(cmd),
                            Err(_) => WorkerEvent::Closed,
                        },
                        recv(cold_rx) -> msg => match msg {
                            Ok(ev) => WorkerEvent::Cold(ev),
                            Err(_) => WorkerEvent::FlushDue,
                        },
                        default(wait) => WorkerEvent::FlushDue,
                    },
                    (None, None) => crossbeam_channel::select! {
                        recv(cmd_rx) -> msg => match msg {
                            Ok(cmd) => WorkerEvent::Cmd(cmd),
                            Err(_) => WorkerEvent::Closed,
                        },
                        recv(cold_rx) -> msg => match msg {
                            Ok(ev) => WorkerEvent::Cold(ev),
                            Err(_) => continue,
                        },
                    },
                };

                let mut should_break = false;
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let cmd = match next_event {
                    WorkerEvent::Closed => {
                        stop_pyrefly(
                            &mut host,
                            &mut pyrefly_client,
                            &mut pyrefly_rx,
                            &mut pyrefly_active_exe,
                            &mut pyrefly_owned_docs,
                            &mut pyrefly_pending_comp,
                            &mut pyrefly_pending_goto,
                            pyrefly_latest_comp_req,
                            pyrefly_latest_goto_req,
                        );
                        should_break = true;
                        return;
                    }
                    WorkerEvent::FlushDue => {
                        let now = Instant::now();
                        let due: Vec<u64> = pending_edits
                            .iter()
                            .filter(|(_, e)| e.deadline <= now)
                            .map(|(&id, _)| id)
                            .collect();
                        for doc_id in due {
                            flush_doc(
                                doc_id,
                                &mut pending_edits,
                                &mut host,
                                &mut pyrefly_client,
                                &pyrefly_owned_docs,
                            );
                        }
                        let timed_out_comp: Vec<u64> = pyrefly_pending_comp
                            .iter()
                            .filter(|(_, r)| r.deadline <= now)
                            .map(|(&id, _)| id)
                            .collect();
                        let mut emitted_fallback = false;
                        for lsp_id in timed_out_comp {
                            if let Some(req) = pyrefly_pending_comp.remove(&lsp_id) {
                                if req.request_id == pyrefly_latest_comp_req {
                                    let list = host.completions(
                                        req.doc_id,
                                        req.version,
                                        req.request_id,
                                        req.cursor_byte,
                                        req.manual,
                                    );
                                    let _ = event_tx.send(BackendEvent::CompletionsReady(list));
                                    emitted_fallback = true;
                                }
                            }
                        }
                        let timed_out_goto: Vec<u64> = pyrefly_pending_goto
                            .iter()
                            .filter(|(_, r)| r.deadline <= now)
                            .map(|(&id, _)| id)
                            .collect();
                        for lsp_id in timed_out_goto {
                            if let Some(req) = pyrefly_pending_goto.remove(&lsp_id) {
                                if req.request_id == pyrefly_latest_goto_req {
                                    let location =
                                        host.goto_definition(req.doc_id, req.cursor_byte);
                                    let _ = event_tx.send(BackendEvent::GotoDefinitionResult {
                                        request_id: req.request_id,
                                        location,
                                    });
                                    emitted_fallback = true;
                                }
                            }
                        }
                        if emitted_fallback {
                            egui_ctx.request_repaint();
                        }
                        queue_new_imports(&host, &cold_req_tx, &mut cold_queued_pkgs);
                        return;
                    }
                    WorkerEvent::Pyrefly(ev) => {
                        match ev {
                            PyreflyEvent::Initialized => {
                                if let Some(ref exe) = pyrefly_active_exe {
                                    emit_pyrefly_status(
                                        PyreflyStatus::Active { path: exe.clone() },
                                        &mut last_pyrefly_status,
                                    );
                                }
                                if let Some(client) = pyrefly_client.as_mut() {
                                    let open_py = host.open_python_doc_ids_and_paths();
                                    for (doc_id, path) in open_py {
                                        if let Some(src) = host.open_doc_source(doc_id) {
                                            client.did_open(doc_id, &path, src);
                                        }
                                    }
                                }
                            }
                            PyreflyEvent::Diagnostics { path, raw_params } => {
                                if let Some(doc_id) = host.open_doc_id_for_path(&path) {
                                    let (_, mut diagnostics) = parse_publish_diagnostics(
                                        &raw_params,
                                        host.open_doc_source(doc_id),
                                    );
                                    for d in &mut diagnostics {
                                        d.doc_id = Some(doc_id);
                                        d.path = Some(path.clone());
                                    }
                                    let version = doc_versions.get(&doc_id).copied().unwrap_or(0);
                                    pyrefly_owned_docs.insert(doc_id);
                                    let _ = event_tx.send(BackendEvent::DiagnosticsUpdated {
                                        doc_id,
                                        version,
                                        diagnostics,
                                    });
                                    egui_ctx.request_repaint();
                                }
                            }
                            PyreflyEvent::Completion { lsp_id, result } => {
                                let Some(req) = pyrefly_pending_comp.remove(&lsp_id) else {
                                    return;
                                };
                                if req.request_id != pyrefly_latest_comp_req {
                                    return;
                                }
                                let filtered = match result {
                                    Ok(items) => filter_and_rank_completions(
                                        items,
                                        &req.prefix,
                                        MAX_PYREFLY_COMPLETIONS,
                                    ),
                                    Err(_) => Vec::new(),
                                };
                                let list = if !filtered.is_empty() {
                                    CompletionList {
                                        doc_id: req.doc_id,
                                        version: req.version,
                                        request_id: req.request_id,
                                        replace_start_byte: req.replace_start_byte,
                                        replace_end_byte: req.replace_end_byte,
                                        items: filtered,
                                    }
                                } else {
                                    host.completions(
                                        req.doc_id,
                                        req.version,
                                        req.request_id,
                                        req.cursor_byte,
                                        req.manual,
                                    )
                                };
                                let _ = event_tx.send(BackendEvent::CompletionsReady(list));
                                egui_ctx.request_repaint();
                            }
                            PyreflyEvent::Definition { lsp_id, result } => {
                                let Some(req) = pyrefly_pending_goto.remove(&lsp_id) else {
                                    return;
                                };
                                if req.request_id != pyrefly_latest_goto_req {
                                    return;
                                }
                                let location = match result {
                                    Ok(Some(mut loc)) => {
                                        if let Some(ref target_path) = loc.path {
                                            loc.doc_id = host.open_doc_id_for_path(target_path);
                                            loc.is_external_library =
                                                host.is_external_library_path(target_path);
                                        }
                                        Some(loc)
                                    }
                                    _ => host.goto_definition(req.doc_id, req.cursor_byte),
                                };
                                let _ = event_tx.send(BackendEvent::GotoDefinitionResult {
                                    request_id: req.request_id,
                                    location,
                                });
                                egui_ctx.request_repaint();
                            }
                            PyreflyEvent::Hover { .. } => {}
                            PyreflyEvent::Failed(reason) => {
                                let failed_path = pyrefly_active_exe.clone();
                                stop_pyrefly(
                                    &mut host,
                                    &mut pyrefly_client,
                                    &mut pyrefly_rx,
                                    &mut pyrefly_active_exe,
                                    &mut pyrefly_owned_docs,
                                    &mut pyrefly_pending_comp,
                                    &mut pyrefly_pending_goto,
                                    pyrefly_latest_comp_req,
                                    pyrefly_latest_goto_req,
                                );
                                emit_pyrefly_status(
                                    PyreflyStatus::Failed {
                                        path: failed_path,
                                        reason,
                                    },
                                    &mut last_pyrefly_status,
                                );
                            }
                        }
                        return;
                    }
                    WorkerEvent::Cold(msg) => {
                        let cur_gen = cold_gen.load(Ordering::Acquire);
                        match msg {
                            ColdWorkerMsg::ShardReady {
                                generation,
                                key,
                                shard,
                            } if generation == cur_gen => {
                                let is_stdlib = matches!(key, PackageKey::Stdlib);
                                host.install_cold_shard(key, shard);
                                if is_stdlib {
                                    for (doc_id, version, diagnostics) in
                                        host.recompute_all_diagnostics()
                                    {
                                        if !pyrefly_owned_docs.contains(&doc_id) {
                                            let _ =
                                                event_tx.send(BackendEvent::DiagnosticsUpdated {
                                                    doc_id,
                                                    version,
                                                    diagnostics,
                                                });
                                        }
                                    }
                                }
                                egui_ctx.request_repaint();
                            }
                            ColdWorkerMsg::Progress {
                                generation,
                                done,
                                total,
                                current_pkg,
                            } if generation == cur_gen => {
                                let _ = event_tx.send(BackendEvent::ColdIndexingProgress {
                                    done,
                                    total,
                                    current_pkg,
                                });
                                egui_ctx.request_repaint();
                            }
                            ColdWorkerMsg::Finished {
                                generation,
                                count,
                                is_venv,
                            } if generation == cur_gen => {
                                for (doc_id, version, diagnostics) in
                                    host.recompute_all_diagnostics()
                                {
                                    if !pyrefly_owned_docs.contains(&doc_id) {
                                        let _ = event_tx.send(BackendEvent::DiagnosticsUpdated {
                                            doc_id,
                                            version,
                                            diagnostics,
                                        });
                                    }
                                }
                                let _ = event_tx.send(BackendEvent::ColdIndexingProgress {
                                    done: count,
                                    total: count,
                                    current_pkg: String::new(),
                                });
                                let mode = if is_venv { ".venv" } else { "imported" };
                                let _ = event_tx.send(BackendEvent::StatusMessage(format!(
                                    "Indexed {count} packages ({mode})"
                                )));
                                egui_ctx.request_repaint();
                            }
                            _ => {}
                        }
                        return;
                    }
                    WorkerEvent::Cmd(cmd) => cmd,
                };

                match cmd {
                    BackendCommand::OpenWorkspace(path) => {
                        let tx_prog = event_tx.clone();
                        let ctx_prog = egui_ctx.clone();
                        let res = host.open_workspace(path.clone(), move |done, total| {
                            if total > 0 {
                                let _ =
                                    tx_prog.send(BackendEvent::IndexingProgress { done, total });
                                ctx_prog.request_repaint();
                            }
                        });
                        match res {
                            Ok((files, syms, from_cache)) => {
                                let mode = if from_cache { "cached" } else { "indexed" };
                                let _ = event_tx.send(BackendEvent::StatusMessage(format!(
                                    "Workspace {mode}: {files} Python files, {syms} symbols"
                                )));
                            }
                            Err(err) => {
                                let _ = event_tx.send(BackendEvent::StatusMessage(format!(
                                    "Indexing error ({}): {err}",
                                    path.display()
                                )));
                            }
                        }
                        if let Some(env) = active_env.clone() {
                            restart_cold_indexer(
                                env,
                                &mut host,
                                &cold_gen,
                                &mut cold_cancel,
                                &mut cold_req_tx,
                                &mut cold_queued_pkgs,
                            );
                        }
                        if pyrefly_configured {
                            restart_pyrefly_if_needed(
                                true,
                                &mut host,
                                &active_env,
                                pyrefly_enabled,
                                &pyrefly_custom_path,
                                &mut pyrefly_client,
                                &mut pyrefly_rx,
                                &mut pyrefly_active_exe,
                                &mut pyrefly_owned_docs,
                                &mut pyrefly_pending_comp,
                                &mut pyrefly_pending_goto,
                                pyrefly_latest_comp_req,
                                pyrefly_latest_goto_req,
                                &mut last_pyrefly_status,
                            );
                        }
                        egui_ctx.request_repaint();
                    }
                    BackendCommand::SetInterpreter(env) => {
                        active_env = Some(env.clone());
                        restart_cold_indexer(
                            env,
                            &mut host,
                            &cold_gen,
                            &mut cold_cancel,
                            &mut cold_req_tx,
                            &mut cold_queued_pkgs,
                        );
                        if pyrefly_configured {
                            restart_pyrefly_if_needed(
                                false,
                                &mut host,
                                &active_env,
                                pyrefly_enabled,
                                &pyrefly_custom_path,
                                &mut pyrefly_client,
                                &mut pyrefly_rx,
                                &mut pyrefly_active_exe,
                                &mut pyrefly_owned_docs,
                                &mut pyrefly_pending_comp,
                                &mut pyrefly_pending_goto,
                                pyrefly_latest_comp_req,
                                pyrefly_latest_goto_req,
                                &mut last_pyrefly_status,
                            );
                        }
                        egui_ctx.request_repaint();
                    }
                    BackendCommand::ConfigurePyrefly {
                        enabled,
                        custom_path,
                    } => {
                        let force = pyrefly_enabled != enabled || pyrefly_custom_path != custom_path;
                        pyrefly_enabled = enabled;
                        pyrefly_custom_path = custom_path;
                        pyrefly_configured = true;
                        restart_pyrefly_if_needed(
                            force,
                            &mut host,
                            &active_env,
                            pyrefly_enabled,
                            &pyrefly_custom_path,
                            &mut pyrefly_client,
                            &mut pyrefly_rx,
                            &mut pyrefly_active_exe,
                            &mut pyrefly_owned_docs,
                            &mut pyrefly_pending_comp,
                            &mut pyrefly_pending_goto,
                            pyrefly_latest_comp_req,
                            pyrefly_latest_goto_req,
                            &mut last_pyrefly_status,
                        );
                    }
                    BackendCommand::OpenDocument {
                        doc_id,
                        path,
                        version,
                        content,
                    } => {
                        pending_edits.remove(&doc_id);
                        doc_versions.insert(doc_id, version);
                        let path_for_lsp = path.clone();
                        let text_for_lsp = Arc::clone(&content);
                        let diagnostics = host.update_document(doc_id, path, version, content);
                        if let Some(client) = pyrefly_client.as_mut() {
                            if client.is_initialized() {
                                if let Some(ref p) = path_for_lsp {
                                    client.did_open(doc_id, p, text_for_lsp.as_ref());
                                }
                            }
                        }
                        if !pyrefly_owned_docs.contains(&doc_id) {
                            let _ = event_tx.send(BackendEvent::DiagnosticsUpdated {
                                doc_id,
                                version,
                                diagnostics,
                            });
                        }
                        queue_new_imports(&host, &cold_req_tx, &mut cold_queued_pkgs);
                        egui_ctx.request_repaint();
                    }
                    BackendCommand::DocumentChanged {
                        doc_id,
                        path,
                        version,
                        content,
                    } => {
                        doc_versions.insert(doc_id, version);
                        pending_edits.insert(
                            doc_id,
                            PendingEdit {
                                path,
                                version,
                                content,
                                deadline: Instant::now() + debounce,
                            },
                        );
                    }
                    BackendCommand::DocumentSaved {
                        doc_id,
                        path,
                        version,
                        content,
                    } => {
                        pending_edits.remove(&doc_id);
                        doc_versions.insert(doc_id, version);
                        let text_for_lsp = Arc::clone(&content);
                        let diagnostics =
                            host.save_document(doc_id, path.clone(), version, content);
                        if let Some(client) = pyrefly_client.as_mut() {
                            if client.is_initialized() {
                                // Always push the latest content before `didSave` so edits made
                                // within the debounce window are never lost before saving.
                                client.did_change(doc_id, &path, text_for_lsp.as_ref());
                                client.did_save(doc_id, &path, text_for_lsp.as_ref());
                            }
                        }
                        if !pyrefly_owned_docs.contains(&doc_id) {
                            let _ = event_tx.send(BackendEvent::DiagnosticsUpdated {
                                doc_id,
                                version,
                                diagnostics,
                            });
                        }
                        let _ = event_tx.send(BackendEvent::StatusMessage(format!(
                            "Synced on disk: {}",
                            path.display()
                        )));
                        queue_new_imports(&host, &cold_req_tx, &mut cold_queued_pkgs);
                        egui_ctx.request_repaint();
                    }
                    BackendCommand::DocumentClosed { doc_id } => {
                        pending_edits.remove(&doc_id);
                        doc_versions.remove(&doc_id);
                        pyrefly_owned_docs.remove(&doc_id);
                        if let Some(client) = pyrefly_client.as_mut() {
                            client.did_close(doc_id);
                        }
                        host.close_document(doc_id);
                    }
                    BackendCommand::RequestCompletions {
                        doc_id,
                        version,
                        request_id,
                        cursor_byte,
                        manual,
                    } => {
                        pyrefly_latest_comp_req = request_id;
                        flush_doc(
                            doc_id,
                            &mut pending_edits,
                            &mut host,
                            &mut pyrefly_client,
                            &pyrefly_owned_docs,
                        );
                        queue_new_imports(&host, &cold_req_tx, &mut cold_queued_pkgs);
                        let dispatched = pyrefly_client.as_ref().and_then(|client| {
                            if !client.is_initialized() || !client.has_synced_doc(doc_id) {
                                return None;
                            }
                            let (line, utf16_col, replace_start, replace_end) =
                                host.lsp_cursor_context(doc_id, cursor_byte)?;
                            let lsp_id = client.request_completion(doc_id, line, utf16_col, manual)?;
                            Some((lsp_id, replace_start, replace_end))
                        });
                        if let Some((lsp_id, replace_start_byte, replace_end_byte)) = dispatched {
                            let prefix = host.completion_prefix(doc_id, cursor_byte);
                            pyrefly_pending_comp.insert(
                                lsp_id,
                                PendingLspCompletion {
                                    doc_id,
                                    version,
                                    request_id,
                                    replace_start_byte,
                                    replace_end_byte,
                                    cursor_byte,
                                    prefix,
                                    manual,
                                    deadline: Instant::now() + PYREFLY_COMPLETION_TIMEOUT,
                                },
                            );
                        } else {
                            let list =
                                host.completions(doc_id, version, request_id, cursor_byte, manual);
                            let _ = event_tx.send(BackendEvent::CompletionsReady(list));
                            egui_ctx.request_repaint();
                        }
                    }
                    BackendCommand::RequestGotoDefinition {
                        doc_id,
                        version: _,
                        request_id,
                        cursor_byte,
                    } => {
                        pyrefly_latest_goto_req = request_id;
                        flush_doc(
                            doc_id,
                            &mut pending_edits,
                            &mut host,
                            &mut pyrefly_client,
                            &pyrefly_owned_docs,
                        );
                        let dispatched = pyrefly_client.as_ref().and_then(|client| {
                            if !client.is_initialized() || !client.has_synced_doc(doc_id) {
                                return None;
                            }
                            let (line, utf16_col, _, _) =
                                host.lsp_cursor_context(doc_id, cursor_byte)?;
                            client.request_definition(doc_id, line, utf16_col)
                        });
                        if let Some(lsp_id) = dispatched {
                            pyrefly_pending_goto.insert(
                                lsp_id,
                                PendingLspGoto {
                                    doc_id,
                                    request_id,
                                    cursor_byte,
                                    deadline: Instant::now() + PYREFLY_GOTO_TIMEOUT,
                                },
                            );
                        } else {
                            let location = host.goto_definition(doc_id, cursor_byte);
                            let _ = event_tx.send(BackendEvent::GotoDefinitionResult {
                                request_id,
                                location,
                            });
                            egui_ctx.request_repaint();
                        }
                    }
                    BackendCommand::QuickOpenQuery {
                        request_id,
                        mode,
                        query,
                        active_doc_id,
                        recent_files,
                    } => {
                        if matches!(
                            mode,
                            QuickOpenMode::WorkspaceSymbols | QuickOpenMode::DocumentSymbols
                        ) {
                            let due_ids: Vec<u64> = pending_edits.keys().copied().collect();
                            for doc_id in due_ids {
                                flush_doc(
                                    doc_id,
                                    &mut pending_edits,
                                    &mut host,
                                    &mut pyrefly_client,
                                    &pyrefly_owned_docs,
                                );
                            }
                        }
                        let items = match mode {
                            QuickOpenMode::Files => host.search_files(&query, &recent_files),
                            QuickOpenMode::WorkspaceSymbols => {
                                host.search_workspace_symbols(&query)
                            }
                            QuickOpenMode::DocumentSymbols => active_doc_id
                                .map(|doc_id| host.document_symbols(doc_id, &query))
                                .unwrap_or_default(),
                        };
                        let _ = event_tx.send(BackendEvent::QuickOpenResults {
                            request_id,
                            items,
                        });
                        egui_ctx.request_repaint();
                    }
                    BackendCommand::Shutdown => {
                        cold_cancel.store(true, Ordering::Release);
                        cold_req_tx = None;
                        stop_pyrefly(
                            &mut host,
                            &mut pyrefly_client,
                            &mut pyrefly_rx,
                            &mut pyrefly_active_exe,
                            &mut pyrefly_owned_docs,
                            &mut pyrefly_pending_comp,
                            &mut pyrefly_pending_goto,
                            pyrefly_latest_comp_req,
                            pyrefly_latest_goto_req,
                        );
                        should_break = true;
                        return;
                    }
                }
                }));
                if let Err(panic_payload) = outcome {
                    let msg = format_panic_payload(panic_payload);
                    eprintln!("ide-backend recovered from panic: {msg}");
                    let _ = event_tx.send(BackendEvent::StatusMessage(format!(
                        "Analyzer recovered from internal error: {msg}"
                    )));
                    egui_ctx.request_repaint();
                }
                if should_break {
                    break;
                }
            }
        })
        .ok()
}

fn format_panic_payload(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_owned()
    }
}

fn push_bounded_line<T>(buf: &mut VecDeque<T>, item: T, max_len: usize) {
    if buf.len() >= max_len {
        buf.pop_front();
    }
    buf.push_back(item);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_lines_cap_evicts_oldest_in_order() {
        let mut buf: VecDeque<TerminalEntry> = VecDeque::new();
        for i in 0..(MAX_TERMINAL_LINES + 120) {
            push_bounded_line(
                &mut buf,
                TerminalEntry {
                    kind: TerminalLineKind::Stdout,
                    text: format!("out {i}"),
                },
                MAX_TERMINAL_LINES,
            );
        }
        assert_eq!(buf.len(), MAX_TERMINAL_LINES);
        assert_eq!(buf.front().unwrap().text, "out 120");
        assert_eq!(
            buf.back().unwrap().text,
            format!("out {}", MAX_TERMINAL_LINES + 119)
        );
    }

    #[test]
    fn backend_worker_falls_back_to_builtin_completions_when_pyrefly_missing_and_reloads_live() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "pyrust_backend_pyrefly_{}_{nonce}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file_path = dir.join("demo.py");
        let src = "def helper_alpha():\n    return 1\n\nhe\n";
        std::fs::write(&file_path, src).unwrap();

        let (cmd_tx, cmd_rx) = crossbeam_channel::unbounded::<BackendCommand>();
        let (event_tx, event_rx) = crossbeam_channel::unbounded::<BackendEvent>();
        let ctx = egui::Context::default();
        let handle = spawn_backend_worker(cmd_rx, event_tx, ctx).expect("spawn worker");

        // Configure invalid custom path with enable_pyrefly = true.
        let missing = dir.join("nonexistent_pyrefly.exe");
        cmd_tx
            .send(BackendCommand::ConfigurePyrefly {
                enabled: true,
                custom_path: Some(missing.to_string_lossy().into_owned()),
            })
            .unwrap();
        cmd_tx
            .send(BackendCommand::OpenDocument {
                doc_id: 1,
                path: Some(file_path.clone()),
                version: 1,
                content: Arc::from(src),
            })
            .unwrap();
        let cursor = src.rfind("he").unwrap() + 2;
        cmd_tx
            .send(BackendCommand::RequestCompletions {
                doc_id: 1,
                version: 1,
                request_id: 42,
                cursor_byte: cursor,
                manual: true,
            })
            .unwrap();

        let mut saw_failed_custom = false;
        let mut saw_builtin_completion = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && (!saw_failed_custom || !saw_builtin_completion) {
            if let Ok(ev) = event_rx.recv_timeout(Duration::from_millis(200)) {
                match ev {
                    BackendEvent::PyreflyStatusChanged(PyreflyStatus::Failed { path, .. })
                        if path.as_deref() == Some(missing.as_path()) =>
                    {
                        saw_failed_custom = true;
                    }
                    BackendEvent::CompletionsReady(list) if list.request_id == 42 => {
                        assert!(
                            list.items.iter().any(|i| i.label == "helper_alpha"),
                            "expected built-in helper_alpha completion, got: {:?}",
                            list.items
                        );
                        saw_builtin_completion = true;
                    }
                    _ => {}
                }
            }
        }
        assert!(saw_failed_custom, "expected Failed status for missing custom path");
        assert!(saw_builtin_completion, "expected built-in completions fallback");

        // Live toggle off -> status updates to Disabled without restarting the worker.
        cmd_tx
            .send(BackendCommand::ConfigurePyrefly {
                enabled: false,
                custom_path: None,
            })
            .unwrap();
        let mut saw_disabled = false;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && !saw_disabled {
            if let Ok(BackendEvent::PyreflyStatusChanged(PyreflyStatus::Disabled)) =
                event_rx.recv_timeout(Duration::from_millis(100))
            {
                saw_disabled = true;
            }
        }
        assert!(saw_disabled, "expected live transition to Disabled");

        // Built-in completions continue working while disabled on standalone file.
        cmd_tx
            .send(BackendCommand::RequestCompletions {
                doc_id: 1,
                version: 1,
                request_id: 43,
                cursor_byte: cursor,
                manual: false,
            })
            .unwrap();
        let mut saw_second_comp = false;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && !saw_second_comp {
            if let Ok(BackendEvent::CompletionsReady(list)) =
                event_rx.recv_timeout(Duration::from_millis(100))
            {
                if list.request_id == 43 {
                    assert!(list.items.iter().any(|i| i.label == "helper_alpha"));
                    saw_second_comp = true;
                }
            }
        }
        assert!(saw_second_comp, "expected built-in completions when disabled");

        cmd_tx.send(BackendCommand::Shutdown).unwrap();
        handle.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backend_worker_persian_file_clears_diagnostics_and_completes() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "pyrust_backend_persian_{}_{nonce}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file_path = dir.join("persian_demo.py");
        let broken_src = "# سلام کتابخانه\r\nی\r\ndef greet_persian():\r\n    msg = \"سلام 🚀\\ی\"\r\n    return msg\r\n";
        let fixed_clean = "# سلام کتابخانه\r\ndef greet_persian():\r\n    msg = \"سلام 🚀\\ی\"\r\n    return msg\r\n";
        let comp_src = "# سلام کتابخانه\r\ndef greet_persian():\r\n    msg = \"سلام 🚀\\ی\"\r\n    return msg\r\n\r\ngre\r\n";
        std::fs::write(&file_path, broken_src).unwrap();

        let (cmd_tx, cmd_rx) = crossbeam_channel::unbounded::<BackendCommand>();
        let (event_tx, event_rx) = crossbeam_channel::unbounded::<BackendEvent>();
        let ctx = egui::Context::default();
        let handle = spawn_backend_worker(cmd_rx, event_tx, ctx).expect("spawn worker");

        cmd_tx
            .send(BackendCommand::ConfigurePyrefly {
                enabled: false,
                custom_path: None,
            })
            .unwrap();
        cmd_tx
            .send(BackendCommand::OpenDocument {
                doc_id: 7,
                path: Some(file_path.clone()),
                version: 1,
                content: Arc::from(broken_src),
            })
            .unwrap();

        let mut saw_initial_diag = false;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && !saw_initial_diag {
            if let Ok(BackendEvent::DiagnosticsUpdated {
                doc_id: 7,
                version: 1,
                diagnostics,
            }) = event_rx.recv_timeout(Duration::from_millis(100))
            {
                assert!(!diagnostics.is_empty(), "expected error for undefined `ی`");
                saw_initial_diag = true;
            }
        }
        assert!(saw_initial_diag, "expected initial diagnostics without panic");

        // Fix the error and confirm diagnostics clear completely to empty (`[]`).
        cmd_tx
            .send(BackendCommand::DocumentChanged {
                doc_id: 7,
                path: Some(file_path.clone()),
                version: 2,
                content: Arc::from(fixed_clean),
            })
            .unwrap();
        let mut saw_cleared = false;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && !saw_cleared {
            if let Ok(BackendEvent::DiagnosticsUpdated {
                doc_id: 7,
                version: 2,
                diagnostics,
            }) = event_rx.recv_timeout(Duration::from_millis(100))
            {
                assert!(
                    diagnostics.is_empty(),
                    "expected diagnostics cleared after fix, got: {diagnostics:?}"
                );
                saw_cleared = true;
            }
        }
        assert!(saw_cleared, "expected cleared diagnostics after fix");

        // Confirm completions still work on the Persian file after clearing diagnostics.
        cmd_tx
            .send(BackendCommand::DocumentChanged {
                doc_id: 7,
                path: Some(file_path.clone()),
                version: 3,
                content: Arc::from(comp_src),
            })
            .unwrap();
        let cursor = comp_src.rfind("gre").unwrap() + 3;
        cmd_tx
            .send(BackendCommand::RequestCompletions {
                doc_id: 7,
                version: 3,
                request_id: 99,
                cursor_byte: cursor,
                manual: true,
            })
            .unwrap();

        let mut saw_comp = false;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && !saw_comp {
            if let Ok(BackendEvent::CompletionsReady(list)) =
                event_rx.recv_timeout(Duration::from_millis(100))
            {
                if list.request_id == 99 {
                    assert!(list.items.iter().any(|i| i.label == "greet_persian"));
                    saw_comp = true;
                }
            }
        }
        assert!(saw_comp, "expected completions on Persian file");

        cmd_tx.send(BackendCommand::Shutdown).unwrap();
        handle.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
