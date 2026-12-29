use crate::protocol::DebugEngine;
use std::path::Path;
use std::process::{Child, Command, Stdio};

const EMBEDDED_BDB_ADAPTER: &str = include_str!("bdb_adapter.py");

pub(crate) fn hidden_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Checks quickly whether `debugpy` can be imported by `python_path` without flashing a console.
pub fn probe_debugpy(python_path: &Path) -> bool {
    let Ok(out) = hidden_command(python_path)
        .args(["-c", "import debugpy"])
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return false;
    };
    out.status.success()
}

pub fn select_engine(python_path: &Path) -> DebugEngine {
    if probe_debugpy(python_path) {
        DebugEngine::Debugpy
    } else {
        DebugEngine::BuiltinBdb
    }
}

pub(crate) fn spawn_adapter(python_path: &Path, engine: DebugEngine, cwd: &Path) -> Result<Child, String> {
    let mut cmd = hidden_command(python_path);
    match engine {
        DebugEngine::Debugpy => {
            cmd.args(["-u", "-m", "debugpy.adapter"]);
        }
        DebugEngine::BuiltinBdb => {
            cmd.args(["-u", "-c", EMBEDDED_BDB_ADAPTER]);
        }
    }
    if cwd.is_dir() {
        cmd.current_dir(cwd);
    }
    cmd.env("PYTHONUTF8", "1")
        .env("PYTHONUNBUFFERED", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to spawn {} adapter: {e}", engine.label()))
}

pub(crate) fn kill_child_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        let pid = child.id();
        let _ = hidden_command("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}
