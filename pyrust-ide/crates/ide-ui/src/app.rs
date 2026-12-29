use crate::debug_view::{DebugPanelState, DebugViewAction};
use crate::dock::{
    create_default_layout, insert_editor_tab, DockActions, IdeTab, IdeTabViewer, TerminalEntry,
};
use crate::editor_view::{
    AutocompleteAction, AutocompletePopupState, FindBarState, DEFAULT_EDITOR_FONT_SIZE,
    MAX_EDITOR_FONT_SIZE, MIN_EDITOR_FONT_SIZE,
};
use crate::git_publish::{show_git_publish_modal, GitPublishAction, GitPublishState, GitPublishTab};
use crate::git_view::{GitPanelState, GitViewAction};
use crate::new_project::{show_new_project_modal, EnvMode, NewProjectAction, NewProjectState};
use crate::notebook_view::NotebookAction;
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
use crate::terminal_view::TerminalManager;
use crate::tree_dialog::{show_tree_dialog, TreeDialogAction, TreeDialogState};
use crossbeam_channel::{Receiver, Sender};
use egui::{Color32, RichText};
use egui_dock::{DockArea, DockState, Style};
use ide_core::{
    copy_entry, create_file, create_folder, delete_entry, is_same_or_descendant, move_entry,
    rename_entry, reveal_in_file_manager, BackendCommand, BackendEvent, DefinitionLocation,
    Diagnostic, GitChangeKind, GitCommand, GitEvent, GitSnapshot, GutterDiffMark, InterpreterEnv,
    QuickOpenMode,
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
use ide_python::{extract_cold_file_symbols, scan_workspace_imported_packages, AnalysisHost};
use ide_runtime::{
    base_interpreters, check_outdated_packages_async, create_project_async, create_venv_async,
    detect_run_configs, detect_uv_executable, discover_interpreters_async, inspect_interpreter,
    list_installed_packages_async, parse_package_specs, probe_interpreter_env_async,
    InterpreterKind, KernelOutput, NotebookKernel, PackageActionKind, PackageManager,
    ProjectTemplate, PythonInterpreter, RepaintFn, RunConfig, RuntimeEvent, ScriptRunner,
    ScriptTarget, TerminalLineKind,
};
use ide_search::{
    replace_in_text, replace_single_range, SearchCommand, SearchEvent, SearchOptions, SearchWorker,
};
use ide_terminal::{TerminalEnvConfig, VenvTarget};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const MAX_TERMINAL_LINES: usize = 5_000;
const MAX_RECENT_FILES: usize = 32;
const MAX_VENV_TIER2_PACKAGES: usize = 150;
const EDIT_DEBOUNCE_MS: u64 = 180;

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
    recent_files: Vec<PathBuf>,
    editor_font_size: f32,
    next_request_id: u64,
    latest_completion_req: u64,
    latest_goto_req: u64,
    latest_quick_open_req: u64,
    pending_focus_scroll: Option<u64>,
    pending_focus_doc: Option<u64>,

    // وضعیت مفسر، اجرای اسکریپت و کرنل نوت‌بوک‌ها
    interpreters: Vec<PythonInterpreter>,
    selected_interpreter: Option<usize>,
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
    terminal_lines: Vec<TerminalEntry>,
    terminal_manager: TerminalManager,
    cmd_tx: Sender<BackendCommand>,
    event_rx: Receiver<BackendEvent>,
    runtime_tx: Sender<RuntimeEvent>,
    runtime_rx: Receiver<RuntimeEvent>,
    repaint: RepaintFn,
}

impl PyRustApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_ide_theme_and_fonts(&cc.egui_ctx);

        let (cmd_tx, cmd_rx) = crossbeam_channel::unbounded::<BackendCommand>();
        let (event_tx, event_rx) = crossbeam_channel::unbounded::<BackendEvent>();
        let (runtime_tx, runtime_rx) = crossbeam_channel::unbounded::<RuntimeEvent>();

        let egui_ctx = cc.egui_ctx.clone();
        let repaint: RepaintFn = Arc::new(move || egui_ctx.request_repaint());
        spawn_backend_worker(cmd_rx, event_tx, cc.egui_ctx.clone());

        let initial_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let initial_run_configs = detect_run_configs(&initial_dir);
        let uv_path = detect_uv_executable();
        let uv_available = uv_path.is_some();
        discover_interpreters_async(
            initial_dir.clone(),
            runtime_tx.clone(),
            Arc::clone(&repaint),
        );

        let mut documents = HashMap::new();
        let welcome_code = "import sys\n\ndef greet(name: str) -> str:\n    return f\"Hello from PyRust, {name}!\"\n\nprint(greet(\"Python\"))\nprint(\"Executable:\", sys.executable)\n";
        let welcome_doc = OpenDocument::from_text("scratch.py", welcome_code);
        documents.insert(1, welcome_doc);

        let _ = cmd_tx.send(BackendCommand::OpenDocument {
            doc_id: 1,
            path: None,
            version: 0,
            content: Arc::from(welcome_code),
        });
        let _ = cmd_tx.send(BackendCommand::OpenWorkspace(initial_dir.clone()));

        let git_worker = GitWorker::spawn(Arc::clone(&repaint));
        git_worker.send(GitCommand::SetWorkspace(initial_dir.clone()));
        let search_worker = SearchWorker::spawn(Arc::clone(&repaint));
        let debug_session = DebugSession::spawn(Arc::clone(&repaint));

        Self {
            dock_state: create_default_layout(Some(1)),
            workspace_root: initial_dir.clone(),
            project_tree: ProjectTree::new(initial_dir),
            documents,
            next_doc_id: 2,
            active_doc_id: Some(1),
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
            recent_files: Vec::new(),
            editor_font_size: DEFAULT_EDITOR_FONT_SIZE,
            next_request_id: 1,
            latest_completion_req: 0,
            latest_goto_req: 0,
            latest_quick_open_req: 0,
            pending_focus_scroll: None,
            pending_focus_doc: None,
            interpreters: Vec::new(),
            selected_interpreter: None,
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
            terminal_lines: vec![TerminalEntry {
                kind: TerminalLineKind::System,
                text: "PyRust IDE ready. Press F5 to run the active file or cell.".to_owned(),
            }],
            terminal_manager: TerminalManager::default(),
            cmd_tx,
            event_rx,
            runtime_tx,
            runtime_rx,
            repaint,
        }
    }

    fn current_interpreter(&self) -> Option<&PythonInterpreter> {
        self.selected_interpreter
            .and_then(|idx| self.interpreters.get(idx))
    }

    fn push_terminal(&mut self, kind: TerminalLineKind, text: impl Into<String>) {
        if self.terminal_lines.len() >= MAX_TERMINAL_LINES {
            self.terminal_lines.drain(0..500);
        }
        self.terminal_lines.push(TerminalEntry {
            kind,
            text: text.into(),
        });
    }

    fn focus_terminal_tab(&mut self) {
        if let Some(loc) = self.dock_state.find_tab(&IdeTab::Run) {
            self.dock_state.set_active_tab(loc);
        }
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
        if let Some(loc) = self.dock_state.find_tab(&IdeTab::Terminal) {
            self.dock_state.set_active_tab(loc);
        }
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
        if let Some(loc) = self.dock_state.find_tab(&IdeTab::Git) {
            self.dock_state.set_active_tab(loc);
        }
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
            .workspace_root
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.workspace_root.clone());
        self.new_project = Some(NewProjectState::new(default_parent, self.uv_available));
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
            self.workspace_root = norm_folder.clone();
            self.project_tree.set_root(norm_folder.clone());
            self.close_quick_open(true);
            self.git_publish = None;
            self.tree_dialog = None;
            self.replace_confirm = None;
            self.packages_confirm = None;
            self.debug_session.send(DebugCommand::Stop);
            self.search_worker.send(SearchCommand::Cancel);
            self.search_state.reset_for_workspace();
            self.dismiss_autocomplete(None);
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
            self.status_text = format!("Opened workspace: {}", norm_folder.display());
            self.git_panel_state.reset_for_workspace();
            self.git_worker.send(GitCommand::SetWorkspace(norm_folder.clone()));
            self.queue_gutter_diff_for_all_open();
            let _ = self
                .cmd_tx
                .send(BackendCommand::OpenWorkspace(norm_folder.clone()));
            discover_interpreters_async(
                norm_folder,
                self.runtime_tx.clone(),
                Arc::clone(&self.repaint),
            );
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
                if let Some(existing) = self.interpreters.iter().position(|i| i.path == info.path) {
                    self.selected_interpreter = Some(existing);
                } else {
                    self.interpreters.push(info.clone());
                    self.selected_interpreter = Some(self.interpreters.len() - 1);
                }
                self.status_text = format!("Selected interpreter: {}", info.short_label());
                self.trigger_probe_current_interpreter();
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
        self.status_text = if self.uv_available {
            "Creating .venv virtual environment (uv)...".to_owned()
        } else {
            "Creating .venv virtual environment...".to_owned()
        };
        self.focus_terminal_tab();
        create_venv_async(
            base_python,
            self.workspace_root.clone(),
            self.uv_available,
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

    fn trigger_probe_current_interpreter(&mut self) {
        if let Some(interp) = self.current_interpreter().cloned() {
            let already_probed = self
                .active_env
                .as_ref()
                .is_some_and(|env| normalize_path(&env.python_path) == normalize_path(&interp.path));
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
            self.latest_completion_req += 1;
        }
    }

    fn accept_autocomplete(&mut self, doc_id: u64, item_index: usize) {
        let Some(ac) = self.autocomplete.take() else {
            return;
        };
        self.latest_completion_req += 1;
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
            text_doc.replace_byte_range(ac.replace_start_byte, ac.replace_end_byte, &item.label);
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
                doc.save()
            } else if let Some(target_path) = rfd::FileDialog::new()
                .set_file_name(&default_name)
                .save_file()
            {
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
        while let Ok(event) = self.event_rx.try_recv() {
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
                RuntimeEvent::InterpretersDiscovered(list) => {
                    let prev_path = self.current_interpreter().map(|i| i.path.clone());
                    self.interpreters = list;
                    // اولویت با .venv پروژه جدید؛ وگرنه حفظ انتخاب قبلی یا اولین مفسر
                    if let Some(venv_idx) = self
                        .interpreters
                        .iter()
                        .position(|i| i.kind == InterpreterKind::WorkspaceVenv)
                    {
                        self.selected_interpreter = Some(venv_idx);
                    } else if let Some(prev) = prev_path {
                        self.selected_interpreter = self
                            .interpreters
                            .iter()
                            .position(|i| i.path == prev)
                            .or_else(|| (!self.interpreters.is_empty()).then_some(0));
                    } else {
                        self.selected_interpreter = (!self.interpreters.is_empty()).then_some(0);
                    }

                    self.status_text = match self.current_interpreter() {
                        Some(py) => format!("Interpreter: {}", py.short_label()),
                        None => "No Python interpreter found".to_owned(),
                    };
                    self.trigger_probe_current_interpreter();
                }
                RuntimeEvent::InterpreterEnvReady(env_opt) => {
                    if let Some(env) = env_opt {
                        self.active_env = Some(env.clone());
                        let _ = self.cmd_tx.send(BackendCommand::SetInterpreter(env));
                    }
                }
                RuntimeEvent::VenvCreated(res) => {
                    self.creating_venv = false;
                    match res {
                        Ok(info) => {
                            self.interpreters.retain(|i| i.path != info.path);
                            self.interpreters.insert(0, info.clone());
                            self.selected_interpreter = Some(0);
                            self.project_tree.refresh();
                            self.status_text = format!("Active: {}", info.short_label());
                            self.active_env = None;
                            self.trigger_probe_current_interpreter();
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
                        self.dock_state = create_default_layout(None);

                        let norm_root = normalize_path(&created.project_dir);
                        self.workspace_root = norm_root.clone();
                        self.project_tree.set_root(norm_root.clone());
                        self.refresh_run_configs(Some(created.template));
                        self.git_worker.send(GitCommand::SetWorkspace(norm_root.clone()));
                        let _ = self
                            .cmd_tx
                            .send(BackendCommand::OpenWorkspace(norm_root.clone()));

                        if let Some(interp) = created.interpreter {
                            self.interpreters.retain(|i| i.path != interp.path);
                            self.interpreters.insert(0, interp);
                            self.selected_interpreter = Some(0);
                            self.active_env = None;
                            self.trigger_probe_current_interpreter();
                        }
                        discover_interpreters_async(
                            norm_root.clone(),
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
                RuntimeEvent::PackageLogLine { kind, text } => {
                    self.packages_state.push_log(kind, text);
                }
                RuntimeEvent::PackageOperationFinished(res) => {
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
    }
}

impl eframe::App for PyRustApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_events();

        // میانبر New Project (`Ctrl+Alt+N`)
        if self.new_project.is_none()
            && self.git_publish.is_none()
            && self.tree_dialog.is_none()
            && self.replace_confirm.is_none()
            && self.packages_confirm.is_none()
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
            || self.packages_confirm.is_some();

        // میانبرهای سراسری
        if !modal_open {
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
                self.editor_font_size = DEFAULT_EDITOR_FONT_SIZE;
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
                self.editor_font_size = (self.editor_font_size + 1.0_f32)
                    .clamp(MIN_EDITOR_FONT_SIZE, MAX_EDITOR_FONT_SIZE);
            } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Minus)) {
                self.editor_font_size = (self.editor_font_size - 1.0_f32)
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
            let np_action =
                show_new_project_modal(ctx, &mut np_state, &self.interpreters, self.uv_available);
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
            let gp_action = show_git_publish_modal(ctx, &mut gp_state, has_commits);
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
            let td_action = show_tree_dialog(ctx, &mut td_state);
            match td_action {
                TreeDialogAction::None => {
                    self.tree_dialog = Some(td_state);
                }
                TreeDialogAction::Cancel => {
                    ctx.request_repaint();
                }
                TreeDialogAction::ConfirmCreateFile { parent_dir, name } => {
                    match create_file(&parent_dir, &name) {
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
            match show_replace_all_confirm_modal(ctx, &mut rc_state) {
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
            match show_packages_confirm_modal(ctx, &mut pc_state) {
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

        let script_running = self.script_runner.is_running();

        // ۱. نوار منو و نوار ابزار اجرا (شبیه PyCharm)
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                ui.menu_button("File", |ui| {
                    if ui.button("New Project... (Ctrl+Alt+N)").clicked() {
                        ui.close_menu();
                        self.open_new_project_modal();
                    }
                    if ui.button("Open Folder...").clicked() {
                        ui.close_menu();
                        self.open_folder_dialog();
                    }
                    if ui.button("Save (Ctrl+S)").clicked() {
                        ui.close_menu();
                        self.save_active_document();
                    }
                    ui.separator();
                    if ui.button("Quit").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });

                ui.menu_button("Run", |ui| {
                    if ui.button("Run Active File / Cell (F5)").clicked() {
                        ui.close_menu();
                        self.run_active();
                    }
                    if ui.button("Debug Active Target (Shift+F9)").clicked() {
                        ui.close_menu();
                        self.debug_active();
                    }
                    if ui
                        .add_enabled(script_running, egui::Button::new("Stop Script"))
                        .clicked()
                    {
                        ui.close_menu();
                        self.script_runner.stop();
                    }
                    ui.separator();
                    if ui
                        .add_enabled(
                            !self.creating_venv,
                            egui::Button::new("Create .venv in Workspace"),
                        )
                        .clicked()
                    {
                        ui.close_menu();
                        self.trigger_create_venv();
                    }
                    if ui.button("Browse Python Interpreter...").clicked() {
                        ui.close_menu();
                        self.browse_custom_interpreter();
                    }
                    if ui.button("Open Terminal (Alt+F12)").clicked() {
                        ui.close_menu();
                        self.open_interactive_terminal();
                    }
                    if ui.button("Rescan Interpreters").clicked() {
                        ui.close_menu();
                        discover_interpreters_async(
                            self.workspace_root.clone(),
                            self.runtime_tx.clone(),
                            Arc::clone(&self.repaint),
                        );
                    }
                });

                ui.menu_button("Navigate", |ui| {
                    if ui.button("Go to File... (Ctrl+P / Ctrl+Shift+N)").clicked() {
                        ui.close_menu();
                        self.open_quick_open(PaletteMode::Files);
                    }
                    if ui.button("Go to Symbol... (Ctrl+Shift+O)").clicked() {
                        ui.close_menu();
                        self.open_quick_open(PaletteMode::WorkspaceSymbols);
                    }
                    if ui.button("File Structure... (Ctrl+F12)").clicked() {
                        ui.close_menu();
                        self.open_quick_open(PaletteMode::DocumentSymbols);
                    }
                    ui.separator();
                    if ui.button("Find in Files... (Ctrl+Shift+F)").clicked() {
                        ui.close_menu();
                        self.open_search_panel(false);
                    }
                    if ui.button("Replace in Files... (Ctrl+Shift+R)").clicked() {
                        ui.close_menu();
                        self.open_search_panel(true);
                    }
                    ui.separator();
                    if ui.button("Go to Line... (Ctrl+G)").clicked() {
                        ui.close_menu();
                        self.open_quick_open(PaletteMode::GoToLine);
                    }
                });

                // سمت راست نوار بالا: انتخاب سریع مفسر + ساخت .venv + دکمه Run/Stop
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if script_running {
                        if ui
                            .button(RichText::new("■ Stop").color(Color32::from_rgb(240, 110, 105)))
                            .clicked()
                        {
                            self.script_runner.stop();
                        }
                    } else if ui
                        .button(RichText::new("▶ Run").color(Color32::from_rgb(106, 200, 120)))
                        .on_hover_text("Run selected configuration (F5)")
                        .clicked()
                    {
                        self.run_active();
                    }
                    if ui
                        .button(RichText::new("DBG").color(Color32::from_rgb(236, 194, 106)))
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

                    let has_workspace_venv = self
                        .interpreters
                        .iter()
                        .any(|i| i.kind == InterpreterKind::WorkspaceVenv);

                    if !has_workspace_venv {
                        let btn_text = if self.creating_venv {
                            "Creating .venv..."
                        } else {
                            "+ .venv"
                        };
                        if ui
                            .add_enabled(!self.creating_venv, egui::Button::new(btn_text).small())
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
                        self.trigger_probe_current_interpreter();
                    }

                    if browse_clicked {
                        self.browse_custom_interpreter();
                    }
                    if rescan_clicked {
                        discover_interpreters_async(
                            self.workspace_root.clone(),
                            self.runtime_tx.clone(),
                            Arc::clone(&self.repaint),
                        );
                    }
                });
            });
        });

        // ۲. نوار وضعیت پایین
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
                            parts.push(format!("↑{}", snap.summary.ahead));
                        }
                        if snap.summary.behind > 0 {
                            parts.push(format!("↓{}", snap.summary.behind));
                        }
                        format!(" {}", parts.join(" "))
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
                    let interp_text = self
                        .current_interpreter()
                        .map(|i| i.short_label())
                        .unwrap_or_else(|| "No Python".to_owned());

                    if let Some(doc) = self.active_doc_id.and_then(|id| self.documents.get(&id)) {
                        let cursor_info = doc.status_cursor_info();
                        let lang = doc.language_label();
                        let dirty = if doc.is_dirty() { " [Modified]" } else { "" };
                        let ro = if doc.is_read_only() {
                            " [Library · Read-Only]"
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

        egui::CentralPanel::default()
            .frame(egui::Frame::none())
            .show(ctx, |ui| {
                let terminal_env = self.current_terminal_env();
                let active_venv = self.current_active_venv();
                let active_interp_clone = self.current_interpreter().cloned();
                let has_ws_venv = self
                    .interpreters
                    .iter()
                    .any(|i| i.kind == InterpreterKind::WorkspaceVenv);
                let packages_running = self.package_manager.is_running();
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
                    editor_font_size: self.editor_font_size,
                    modal_open,
                    pending_focus_scroll,
                    pending_focus_doc,
                    script_running,
                    active_kernels: &active_kernels,
                    actions: &mut actions,
                };
                DockArea::new(&mut self.dock_state)
                    .style(Style::from_egui(ctx.style().as_ref()))
                    .show_inside(ui, &mut viewer);
            });

        // آزادسازی فوری اسناد و بستن کرنلِ نوت‌بوک‌هایی که تبشان بسته شده است
        let open_ids: HashSet<u64> = self
            .documents
            .keys()
            .copied()
            .filter(|id| self.dock_state.find_tab(&IdeTab::Editor(*id)).is_some())
            .collect();
        let closed_ids: Vec<u64> = self
            .documents
            .keys()
            .copied()
            .filter(|id| !open_ids.contains(id))
            .collect();
        self.documents.retain(|id, _| open_ids.contains(id));
        self.kernels.retain(|id, _| open_ids.contains(id));
        for closed_id in closed_ids {
            self.diagnostics_by_doc.remove(&closed_id);
            self.gutter_marks_by_doc.remove(&closed_id);
            self.unsaved_breakpoints.remove(&closed_id);
            self.debug_temp_map.retain(|_, &mut id| id != closed_id);
            self.dismiss_autocomplete(Some(closed_id));
            let _ = self
                .cmd_tx
                .send(BackendCommand::DocumentClosed { doc_id: closed_id });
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

        for update in actions.doc_updates {
            let _ = self.cmd_tx.send(BackendCommand::DocumentChanged {
                doc_id: update.doc_id,
                path: update.path,
                version: update.version,
                content: update.content,
            });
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
            self.editor_font_size = new_size.clamp(MIN_EDITOR_FONT_SIZE, MAX_EDITOR_FONT_SIZE);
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
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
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
            ProjectTreeAction::RequestNewPythonFile(parent_dir) => {
                self.tree_dialog = Some(TreeDialogState::new_python_file(parent_dir));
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
        if let Some(loc) = self.dock_state.find_tab(&IdeTab::Search) {
            self.dock_state.set_active_tab(loc);
        }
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
        let key = breakpoint_path_key(&path);
        if let Some(&scratch_id) = self.debug_temp_map.get(&key) {
            if self.documents.contains_key(&scratch_id) {
                if let Some(tab_loc) = self.dock_state.find_tab(&IdeTab::Editor(scratch_id)) {
                    self.dock_state.set_active_tab(tab_loc);
                }
                self.active_doc_id = Some(scratch_id);
                if let Some(OpenDocument::Text(text_doc)) = self.documents.get_mut(&scratch_id) {
                    text_doc.set_cursor_line_col(line_1_based.saturating_sub(1), 0, false);
                    self.pending_focus_scroll = Some(scratch_id);
                }
                return;
            }
        }
        if let Some(doc_id) = self.open_file(path) {
            if let Some(OpenDocument::Text(text_doc)) = self.documents.get_mut(&doc_id) {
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
        if let Some(loc) = self.dock_state.find_tab(&IdeTab::Debug) {
            self.dock_state.set_active_tab(loc);
        }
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
            just_my_code: true,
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
                    if let Some(loc) = self.dock_state.find_tab(&IdeTab::Packages) {
                        self.dock_state.set_active_tab(loc);
                    }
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

fn configure_ide_theme_and_fonts(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = Color32::from_rgb(43, 45, 48);
    visuals.window_fill = Color32::from_rgb(43, 45, 48);
    visuals.extreme_bg_color = Color32::from_rgb(30, 31, 34);
    visuals.faint_bg_color = Color32::from_rgb(38, 40, 46);
    visuals.selection.bg_fill = Color32::from_rgb(46, 67, 110);
    visuals.selection.stroke = egui::Stroke::new(1.0_f32, Color32::from_rgb(86, 168, 245));
    visuals.widgets.noninteractive.bg_stroke =
        egui::Stroke::new(1.0_f32, Color32::from_rgb(57, 59, 64));
    ctx.set_visuals(visuals);
    // Reserve Ctrl+= / Ctrl++ / Ctrl+- / Ctrl+0 for editor font zoom instead of scaling all chrome.
    ctx.options_mut(|o| o.zoom_with_keyboard = false);

    if let Some((font_name, bytes)) = load_system_coding_font() {
        let mut fonts = egui::FontDefinitions::default();
        fonts
            .font_data
            .insert(font_name.clone(), egui::FontData::from_owned(bytes));
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .insert(0, font_name);
        ctx.set_fonts(fonts);
    }
}

fn load_system_coding_font() -> Option<(String, Vec<u8>)> {
    const FONT_CANDIDATES: &[&str] = &[
        "JetBrainsMono-Regular.ttf",
        "CascadiaMono.ttf",
        "CascadiaCode.ttf",
        "consola.ttf",
        "FiraCode-Regular.ttf",
        "DejaVuSansMono.ttf",
    ];
    const MAX_FONT_BYTES: u64 = 20 * 1024 * 1024;

    let mut search_dirs: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        search_dirs.push(PathBuf::from(r"C:\Windows\Fonts"));
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
            search_dirs.push(
                PathBuf::from(local_app_data)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Fonts"),
            );
        }
    }
    #[cfg(target_os = "macos")]
    {
        search_dirs.push(PathBuf::from("/System/Library/Fonts"));
        search_dirs.push(PathBuf::from("/Library/Fonts"));
        if let Some(home) = std::env::var_os("HOME") {
            search_dirs.push(PathBuf::from(home).join("Library").join("Fonts"));
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        search_dirs.push(PathBuf::from("/usr/share/fonts"));
        search_dirs.push(PathBuf::from("/usr/local/share/fonts"));
        if let Some(home) = std::env::var_os("HOME") {
            let home_path = PathBuf::from(home);
            search_dirs.push(home_path.join(".local").join("share").join("fonts"));
            search_dirs.push(home_path.join(".fonts"));
        }
    }

    for candidate in FONT_CANDIDATES {
        for dir in &search_dirs {
            if let Some(path) = find_font_file(dir, candidate, 4) {
                let Ok(meta) = std::fs::metadata(&path) else {
                    continue;
                };
                if meta.len() == 0 || meta.len() > MAX_FONT_BYTES {
                    continue;
                }
                if let Ok(bytes) = std::fs::read(&path) {
                    return Some(("system_coding_mono".to_owned(), bytes));
                }
            }
        }
    }
    None
}

fn find_font_file(dir: &Path, target_name: &str, max_depth: usize) -> Option<PathBuf> {
    let direct = dir.join(target_name);
    if direct.is_file() {
        return Some(direct);
    }
    if max_depth == 0 {
        return None;
    }
    let entries = std::fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_file() {
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(target_name))
            {
                return Some(path);
            }
        } else if file_type.is_dir() {
            subdirs.push(path);
        }
    }
    for subdir in subdirs {
        if let Some(found) = find_font_file(&subdir, target_name, max_depth - 1) {
            return Some(found);
        }
    }
    None
}

fn normalize_path(path: &Path) -> PathBuf {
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

enum WorkerEvent {
    Cmd(BackendCommand),
    Cold(ColdWorkerMsg),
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
) {
    thread::Builder::new()
        .name("ide-backend".into())
        .spawn(move || {
            let mut host = AnalysisHost::new();
            let mut pending_edits: HashMap<u64, PendingEdit> = HashMap::new();
            let debounce = Duration::from_millis(EDIT_DEBOUNCE_MS);

            let (cold_tx, cold_rx) = crossbeam_channel::unbounded::<ColdWorkerMsg>();
            let cold_gen = Arc::new(AtomicU64::new(0));
            let mut cold_cancel = Arc::new(AtomicBool::new(false));
            let mut cold_req_tx: Option<Sender<ColdRequest>> = None;
            let mut cold_queued_pkgs: HashSet<String> = HashSet::new();
            let mut active_env: Option<InterpreterEnv> = None;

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
                |doc_id: u64, pending: &mut HashMap<u64, PendingEdit>, host: &mut AnalysisHost| {
                    if let Some(edit) = pending.remove(&doc_id) {
                        let diagnostics =
                            host.update_document(doc_id, edit.path, edit.version, edit.content);
                        let _ = event_tx.send(BackendEvent::DiagnosticsUpdated {
                            doc_id,
                            version: edit.version,
                            diagnostics,
                        });
                        egui_ctx.request_repaint();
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

            loop {
                // Sleep with zero CPU usage when no debounced edits are queued.
                let next_event = if let Some(earliest) =
                    pending_edits.values().map(|e| e.deadline).min()
                {
                    let wait = earliest.saturating_duration_since(Instant::now());
                    crossbeam_channel::select! {
                        recv(cmd_rx) -> msg => match msg {
                            Ok(cmd) => WorkerEvent::Cmd(cmd),
                            Err(_) => WorkerEvent::Closed,
                        },
                        recv(cold_rx) -> msg => match msg {
                            Ok(ev) => WorkerEvent::Cold(ev),
                            Err(_) => WorkerEvent::FlushDue,
                        },
                        default(wait) => WorkerEvent::FlushDue,
                    }
                } else {
                    crossbeam_channel::select! {
                        recv(cmd_rx) -> msg => match msg {
                            Ok(cmd) => WorkerEvent::Cmd(cmd),
                            Err(_) => WorkerEvent::Closed,
                        },
                        recv(cold_rx) -> msg => match msg {
                            Ok(ev) => WorkerEvent::Cold(ev),
                            Err(_) => continue,
                        },
                    }
                };

                let cmd = match next_event {
                    WorkerEvent::Closed => break,
                    WorkerEvent::FlushDue => {
                        let now = Instant::now();
                        let due: Vec<u64> = pending_edits
                            .iter()
                            .filter(|(_, e)| e.deadline <= now)
                            .map(|(&id, _)| id)
                            .collect();
                        for doc_id in due {
                            flush_doc(doc_id, &mut pending_edits, &mut host);
                        }
                        queue_new_imports(&host, &cold_req_tx, &mut cold_queued_pkgs);
                        continue;
                    }
                    WorkerEvent::Cold(msg) => {
                        let cur_gen = cold_gen.load(Ordering::Acquire);
                        match msg {
                            ColdWorkerMsg::ShardReady {
                                generation,
                                key,
                                shard,
                            } if generation == cur_gen => {
                                host.install_cold_shard(key, shard);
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
                        continue;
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
                        egui_ctx.request_repaint();
                    }
                    BackendCommand::OpenDocument {
                        doc_id,
                        path,
                        version,
                        content,
                    } => {
                        pending_edits.remove(&doc_id);
                        let diagnostics = host.update_document(doc_id, path, version, content);
                        let _ = event_tx.send(BackendEvent::DiagnosticsUpdated {
                            doc_id,
                            version,
                            diagnostics,
                        });
                        queue_new_imports(&host, &cold_req_tx, &mut cold_queued_pkgs);
                        egui_ctx.request_repaint();
                    }
                    BackendCommand::DocumentChanged {
                        doc_id,
                        path,
                        version,
                        content,
                    } => {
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
                        let diagnostics =
                            host.save_document(doc_id, path.clone(), version, content);
                        let _ = event_tx.send(BackendEvent::DiagnosticsUpdated {
                            doc_id,
                            version,
                            diagnostics,
                        });
                        let _ = event_tx.send(BackendEvent::StatusMessage(format!(
                            "Synced on disk: {}",
                            path.display()
                        )));
                        queue_new_imports(&host, &cold_req_tx, &mut cold_queued_pkgs);
                        egui_ctx.request_repaint();
                    }
                    BackendCommand::DocumentClosed { doc_id } => {
                        pending_edits.remove(&doc_id);
                        host.close_document(doc_id);
                    }
                    BackendCommand::RequestCompletions {
                        doc_id,
                        version,
                        request_id,
                        cursor_byte,
                        manual,
                    } => {
                        flush_doc(doc_id, &mut pending_edits, &mut host);
                        queue_new_imports(&host, &cold_req_tx, &mut cold_queued_pkgs);
                        let list =
                            host.completions(doc_id, version, request_id, cursor_byte, manual);
                        let _ = event_tx.send(BackendEvent::CompletionsReady(list));
                        egui_ctx.request_repaint();
                    }
                    BackendCommand::RequestGotoDefinition {
                        doc_id,
                        version: _,
                        request_id,
                        cursor_byte,
                    } => {
                        flush_doc(doc_id, &mut pending_edits, &mut host);
                        let location = host.goto_definition(doc_id, cursor_byte);
                        let _ = event_tx.send(BackendEvent::GotoDefinitionResult {
                            request_id,
                            location,
                        });
                        egui_ctx.request_repaint();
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
                                flush_doc(doc_id, &mut pending_edits, &mut host);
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
                        drop(cold_req_tx);
                        break;
                    }
                }
            }
        })
        .expect("failed to spawn backend worker thread");
}
