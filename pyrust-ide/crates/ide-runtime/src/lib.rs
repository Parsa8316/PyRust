mod env;
mod kernel;
mod run_config;
mod runner;
mod scaffold;

pub use env::{
    base_interpreters, create_venv_async, detect_uv_executable, discover_interpreters,
    discover_interpreters_async, discover_workspace_venvs, inspect_interpreter,
    inspect_interpreter_named, is_pyvenv_dir, probe_interpreter_env, probe_interpreter_env_async,
    venv_python_path, InterpreterKind, PythonInterpreter,
};
pub use kernel::NotebookKernel;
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
    InterpretersDiscovered(Vec<PythonInterpreter>),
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
}
