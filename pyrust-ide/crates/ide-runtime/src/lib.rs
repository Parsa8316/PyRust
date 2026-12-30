mod env;
mod kernel;
mod packages;
mod run_config;
mod runner;
mod scaffold;

pub use env::{
    base_interpreters, create_venv_async, detect_uv_executable, discover_interpreters,
    discover_interpreters_async, discover_workspace_venvs, inspect_interpreter,
    inspect_interpreter_named, is_pyvenv_dir, lexical_dedup_key, parse_pyvenv_cfg_version,
    probe_interpreter_env, probe_interpreter_env_async, select_best_workspace_venv_index,
    venv_python_path, workspace_venv_priority, InterpreterKind, PythonInterpreter,
};
pub use kernel::NotebookKernel;
pub use packages::{
    build_package_command_spec, check_outdated_packages_async, list_installed_packages,
    list_installed_packages_async, normalize_package_name, parse_installed_packages_json,
    parse_outdated_packages_json, parse_package_progress, parse_package_specs,
    strip_ansi_sequences, InstalledPackage, PackageActionKind, PackageCommandSpec,
    PackageManager, PackageOperationResult, PackageProgress, StreamLineEvent, StreamLineParser,
};
pub use run_config::{detect_run_configs, RunConfig};
pub use runner::{ScriptRunner, ScriptTarget};
pub use scaffold::{
    add_drf_to_django_settings, create_project_async, sanitize_django_package_name,
    scaffold_project_files, validate_project_config, CreatedProject, NewProjectConfig,
    ProjectEnvSetup, ProjectTemplate,
};

use std::sync::Arc;

pub type RepaintFn = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalLineKind {
    System,
    Stdout,
    Stderr,
}

#[derive(Debug, Clone)]
pub enum KernelOutput {
    Stream {
        is_stderr: bool,
        text: String,
    },
    PlainText(String),
    Error {
        ename: String,
        evalue: String,
        traceback: String,
    },
}

#[derive(Debug)]
pub enum RuntimeEvent {
    InterpretersDiscovered {
        workspace_gen: u64,
        interpreters: Vec<PythonInterpreter>,
    },
    InterpreterEnvReady(Option<ide_core::InterpreterEnv>),
    VenvCreated(Result<PythonInterpreter, String>),
    ProjectCreationStep(String),
    ProjectCreated(Result<CreatedProject, String>),
    TerminalLine {
        kind: TerminalLineKind,
        text: String,
    },
    ScriptFinished {
        exit_code: Option<i32>,
    },
    CellFinished {
        doc_id: u64,
        cell_idx: usize,
        execution_count: u64,
        outputs: Vec<KernelOutput>,
    },
    KernelStopped {
        doc_id: u64,
    },
    PackagesListed {
        python_path: std::path::PathBuf,
        result: Result<Vec<InstalledPackage>, String>,
    },
    OutdatedPackagesChecked {
        python_path: std::path::PathBuf,
        result: Result<std::collections::HashMap<String, String>, String>,
    },
    PackageLogLine {
        kind: TerminalLineKind,
        text: String,
        replace_last: bool,
    },
    PackageProgress(Option<PackageProgress>),
    PackageOperationFinished(PackageOperationResult),
}
