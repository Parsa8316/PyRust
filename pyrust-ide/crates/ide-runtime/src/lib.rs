mod env;
mod kernel;
mod runner;

pub use env::{
    create_venv_async, discover_interpreters, discover_interpreters_async, inspect_interpreter,
    probe_interpreter_env, probe_interpreter_env_async, venv_python_path, InterpreterKind,
    PythonInterpreter,
};
pub use kernel::NotebookKernel;
pub use runner::{ScriptRunner, ScriptTarget};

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
