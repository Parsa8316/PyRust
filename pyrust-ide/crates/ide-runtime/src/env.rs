use crate::{RepaintFn, RuntimeEvent};
use crossbeam_channel::Sender;
use ide_core::InterpreterEnv;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterpreterKind {
    WorkspaceVenv,
    System,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonInterpreter {
    pub path: PathBuf,
    pub version: String,
    pub kind: InterpreterKind,
}

impl PythonInterpreter {
    pub fn short_label(&self) -> String {
        let tag = match self.kind {
            InterpreterKind::WorkspaceVenv => ".venv",
            InterpreterKind::System => "System",
            InterpreterKind::Custom => "Custom",
        };
        format!("[{tag}] {}", self.version)
    }

    pub fn full_label(&self) -> String {
        format!("{}  ({})", self.short_label(), self.path.display())
    }
}

pub fn venv_python_path(venv_dir: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        venv_dir.join("Scripts").join("python.exe")
    }
    #[cfg(not(windows))]
    {
        let p = venv_dir.join("bin").join("python");
        if p.exists() {
            p
        } else {
            venv_dir.join("bin").join("python3")
        }
    }
}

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

pub fn inspect_interpreter(path: PathBuf, kind: InterpreterKind) -> Option<PythonInterpreter> {
    if !path.is_file() {
        return None;
    }

    // نادیده گرفتن شورتکات جعلی Microsoft Store در ویندوز
    let lower = path.to_string_lossy().to_ascii_lowercase();
    if lower.contains("\\windowsapps\\python") {
        return None;
    }

    let output = hidden_command(&path)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let raw = if !output.stdout.is_empty() {
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    } else {
        String::from_utf8_lossy(&output.stderr).trim().to_owned()
    };

    if !raw.starts_with("Python ") {
        return None;
    }

    Some(PythonInterpreter {
        path,
        version: raw,
        kind,
    })
}

pub fn discover_interpreters(workspace: &Path) -> Vec<PythonInterpreter> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();

    let mut try_push = |path: PathBuf, kind: InterpreterKind| {
        let key = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if !seen.insert(key) {
            return;
        }
        if let Some(info) = inspect_interpreter(path, kind) {
            found.push(info);
        }
    };

    // ۱. اولویت اول: محیط مجازی داخل پوشه پروژه
    for dir_name in [".venv", "venv", "env"] {
        let candidate = venv_python_path(&workspace.join(dir_name));
        if candidate.is_file() {
            try_push(candidate, InterpreterKind::WorkspaceVenv);
        }
    }

    // ۲. مفسرهای نصب‌شده روی سیستم
    #[cfg(windows)]
    {
        if let Ok(out) = hidden_command("py").arg("-0p").output() {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines() {
                    if let Some(path) = extract_windows_path(line) {
                        try_push(path, InterpreterKind::System);
                    }
                }
            }
        }
        for name in ["python", "python3"] {
            if let Ok(out) = hidden_command("where").arg(name).output() {
                if out.status.success() {
                    for line in String::from_utf8_lossy(&out.stdout).lines() {
                        let trimmed = line.trim();
                        if !trimmed.is_empty() {
                            try_push(PathBuf::from(trimmed), InterpreterKind::System);
                        }
                    }
                }
            }
        }
    }

    #[cfg(not(windows))]
    {
        for name in ["python3", "python"] {
            if let Ok(out) = hidden_command("which").args(["-a", name]).output() {
                if out.status.success() {
                    for line in String::from_utf8_lossy(&out.stdout).lines() {
                        let trimmed = line.trim();
                        if !trimmed.is_empty() {
                            try_push(PathBuf::from(trimmed), InterpreterKind::System);
                        }
                    }
                }
            }
        }
    }

    found
}

#[cfg(windows)]
fn extract_windows_path(line: &str) -> Option<PathBuf> {
    let bytes = line.as_bytes();
    for i in 0..bytes.len().saturating_sub(2) {
        if bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && (bytes[i + 2] == b'\\' || bytes[i + 2] == b'/')
        {
            let slice = line[i..].trim();
            if !slice.is_empty() {
                return Some(PathBuf::from(slice));
            }
        }
    }
    None
}

pub fn discover_interpreters_async(
    workspace: PathBuf,
    tx: Sender<RuntimeEvent>,
    repaint: RepaintFn,
) {
    thread::Builder::new()
        .name("ide-env-scan".into())
        .spawn(move || {
            let interpreters = discover_interpreters(&workspace);
            let _ = tx.send(RuntimeEvent::InterpretersDiscovered(interpreters));
            repaint();
        })
        .ok();
}

/// Probes an interpreter's Python version, stdlib directory, and site-packages directories
/// without hardcoding OS-specific paths.
pub fn probe_interpreter_env(interp: &PythonInterpreter) -> Option<InterpreterEnv> {
    const PROBE_SCRIPT: &str = concat!(
        "import json, os, site, sys, sysconfig\n",
        "ver = f'{sys.version_info[0]}.{sys.version_info[1]}'\n",
        "stdlib = sysconfig.get_path('stdlib') or ''\n",
        "dirs = []\n",
        "def add(p):\n",
        "    if p and os.path.isdir(p) and p not in dirs:\n",
        "        dirs.append(p)\n",
        "try:\n",
        "    for p in site.getsitepackages():\n",
        "        add(p)\n",
        "except Exception:\n",
        "    pass\n",
        "for key in ('purelib', 'platlib'):\n",
        "    try:\n",
        "        add(sysconfig.get_path(key))\n",
        "    except Exception:\n",
        "        pass\n",
        "in_venv = (sys.prefix != sys.base_prefix)\n",
        "if not in_venv:\n",
        "    try:\n",
        "        add(site.getusersitepackages())\n",
        "    except Exception:\n",
        "        pass\n",
        "print(json.dumps({'version': ver, 'is_venv': in_venv, ",
        "'stdlib': stdlib if stdlib and os.path.isdir(stdlib) else None, ",
        "'site_packages': dirs}))\n",
    );

    let output = hidden_command(&interp.path)
        .args(["-c", PROBE_SCRIPT])
        .env("PYTHONUNBUFFERED", "1")
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let text = String::from_utf8(output.stdout).ok()?;
    let json_line = text.lines().rev().find(|l| !l.trim().is_empty())?;
    let val: serde_json::Value = serde_json::from_str(json_line).ok()?;

    let version = val.get("version")?.as_str()?.to_owned();
    let in_venv = val.get("is_venv").and_then(|v| v.as_bool()).unwrap_or(false)
        || interp.kind == InterpreterKind::WorkspaceVenv;
    let stdlib_dir = val
        .get("stdlib")
        .and_then(|v| v.as_str())
        .map(PathBuf::from)
        .filter(|p| p.is_dir());

    let mut seen_dirs = HashSet::new();
    let mut site_packages_dirs = Vec::new();
    if let Some(arr) = val.get("site_packages").and_then(|v| v.as_array()) {
        for item in arr {
            let Some(raw) = item.as_str() else {
                continue;
            };
            let path = PathBuf::from(raw);
            if !path.is_dir() {
                continue;
            }
            let norm = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            let key = norm.to_string_lossy().replace('\\', "/");
            #[cfg(windows)]
            let key = key.to_ascii_lowercase();
            if seen_dirs.insert(key) {
                site_packages_dirs.push(path);
            }
        }
    }

    Some(InterpreterEnv {
        python_path: interp.path.clone(),
        version,
        is_venv: in_venv,
        stdlib_dir,
        site_packages_dirs,
    })
}

pub fn probe_interpreter_env_async(
    interp: PythonInterpreter,
    tx: Sender<RuntimeEvent>,
    repaint: RepaintFn,
) {
    thread::Builder::new()
        .name("ide-env-probe".into())
        .spawn(move || {
            let env = probe_interpreter_env(&interp);
            let _ = tx.send(RuntimeEvent::InterpreterEnvReady(env));
            repaint();
        })
        .ok();
}

pub fn create_venv_async(
    base_python: PathBuf,
    workspace: PathBuf,
    tx: Sender<RuntimeEvent>,
    repaint: RepaintFn,
) {
    thread::Builder::new()
        .name("ide-create-venv".into())
        .spawn(move || {
            let venv_dir = workspace.join(".venv");
            let _ = tx.send(RuntimeEvent::TerminalLine {
                kind: crate::TerminalLineKind::System,
                text: format!(
                    "$ \"{}\" -m venv \"{}\"",
                    base_python.display(),
                    venv_dir.display()
                ),
            });
            repaint();

            let result = hidden_command(&base_python)
                .args(["-m", "venv"])
                .arg(&venv_dir)
                .env("PYTHONUTF8", "1")
                .output();

            match result {
                Ok(out) if out.status.success() => {
                    let py_path = venv_python_path(&venv_dir);
                    if let Some(info) = inspect_interpreter(py_path, InterpreterKind::WorkspaceVenv)
                    {
                        let _ = tx.send(RuntimeEvent::TerminalLine {
                            kind: crate::TerminalLineKind::System,
                            text: format!("Created virtual environment: {}", info.full_label()),
                        });
                        let _ = tx.send(RuntimeEvent::VenvCreated(Ok(info)));
                    } else {
                        let _ = tx.send(RuntimeEvent::VenvCreated(Err(
                            "Created .venv folder, but python executable was not found.".into(),
                        )));
                    }
                }
                Ok(out) => {
                    let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                    let msg = if err.is_empty() {
                        format!("venv creation exited with {}", out.status)
                    } else {
                        err
                    };
                    let _ = tx.send(RuntimeEvent::TerminalLine {
                        kind: crate::TerminalLineKind::Stderr,
                        text: msg.clone(),
                    });
                    let _ = tx.send(RuntimeEvent::VenvCreated(Err(msg)));
                }
                Err(e) => {
                    let msg = format!("Failed to launch Python: {e}");
                    let _ = tx.send(RuntimeEvent::TerminalLine {
                        kind: crate::TerminalLineKind::Stderr,
                        text: msg.clone(),
                    });
                    let _ = tx.send(RuntimeEvent::VenvCreated(Err(msg)));
                }
            }
            repaint();
        })
        .ok();
}
