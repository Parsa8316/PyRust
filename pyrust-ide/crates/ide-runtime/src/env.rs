use crate::{RepaintFn, RuntimeEvent};
use crossbeam_channel::Sender;
use ide_core::InterpreterEnv;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum InterpreterKind {
    WorkspaceVenv,
    CondaEnv,
    ExternalVenv,
    System,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonInterpreter {
    pub path: PathBuf,
    pub version: String,
    pub kind: InterpreterKind,
    pub env_name: Option<String>,
}

impl PythonInterpreter {
    pub fn is_virtual_env(&self) -> bool {
        matches!(
            self.kind,
            InterpreterKind::WorkspaceVenv
                | InterpreterKind::CondaEnv
                | InterpreterKind::ExternalVenv
        )
    }

    pub fn short_label(&self) -> String {
        let tag = match (&self.env_name, self.kind) {
            (Some(name), _) => name.as_str(),
            (None, InterpreterKind::WorkspaceVenv) => ".venv",
            (None, InterpreterKind::CondaEnv) => "conda",
            (None, InterpreterKind::ExternalVenv) => "venv",
            (None, InterpreterKind::System) => "System",
            (None, InterpreterKind::Custom) => "Custom",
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
    inspect_interpreter_named(path, kind, None)
}

pub fn inspect_interpreter_named(
    path: PathBuf,
    kind: InterpreterKind,
    env_name: Option<String>,
) -> Option<PythonInterpreter> {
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
        env_name,
    })
}

/// Returns `true` if `dir` is a PEP 405 virtual environment root containing `pyvenv.cfg`.
pub fn is_pyvenv_dir(dir: &Path) -> bool {
    dir.join("pyvenv.cfg").is_file()
}

/// Detects the `uv` executable on `PATH` without flashing a console window on Windows.
pub fn detect_uv_executable() -> Option<PathBuf> {
    #[cfg(windows)]
    let out = hidden_command("where").arg("uv").output().ok()?;
    #[cfg(not(windows))]
    let out = hidden_command("which").arg("uv").output().ok()?;

    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(PathBuf::from)
        .find(|p| p.is_file())
}

/// Filters interpreters suitable as base Python executables for creating new `.venv`s.
pub fn base_interpreters(interpreters: &[PythonInterpreter]) -> Vec<PythonInterpreter> {
    let mut bases: Vec<PythonInterpreter> = interpreters
        .iter()
        .filter(|i| matches!(i.kind, InterpreterKind::System | InterpreterKind::Custom))
        .cloned()
        .collect();
    if bases.is_empty() {
        bases = interpreters
            .iter()
            .filter(|i| i.kind == InterpreterKind::CondaEnv)
            .cloned()
            .collect();
    }
    if bases.is_empty() {
        bases = interpreters.to_vec();
    }
    bases
}

fn canonical_dedup_key(path: &Path) -> String {
    let canon = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = canon.to_string_lossy().replace('\\', "/");
    #[cfg(windows)]
    let text = text.to_ascii_lowercase();
    text
}

pub(crate) fn discover_venv_python_in_dir(dir: &Path) -> Option<PathBuf> {
    let p = venv_python_path(dir);
    if p.is_file() {
        return Some(p);
    }
    // Conda base / env roots on Windows store `python.exe` directly at the root.
    #[cfg(windows)]
    {
        let root_py = dir.join("python.exe");
        if root_py.is_file() {
            return Some(root_py);
        }
    }
    None
}

fn should_skip_venv_scan_dir(name: &str) -> bool {
    matches!(
        name,
        ".git" | "node_modules" | "target" | "__pycache__" | ".idea" | ".vscode"
    )
}

/// Scans `workspace` for PEP 405 virtual environments (`pyvenv.cfg`) at depth 1 and
/// depth 2 inside common subfolders (`backend`, `src`, `app`, `server`, `api`, `web`).
pub fn discover_workspace_venvs(workspace: &Path) -> Vec<(PathBuf, String)> {
    const DEPTH2_PARENTS: &[&str] = &["backend", "src", "app", "server", "api", "web"];
    let mut found = Vec::new();
    let mut seen_dirs = HashSet::new();

    let mut check_dir = |dir: PathBuf, label: String, require_cfg: bool| {
        if require_cfg && !is_pyvenv_dir(&dir) {
            return;
        }
        let py = venv_python_path(&dir);
        if !py.is_file() {
            return;
        }
        if seen_dirs.insert(canonical_dedup_key(&dir)) {
            found.push((py, label));
        }
    };

    for dir_name in [".venv", "venv", "env", ".env"] {
        let candidate = workspace.join(dir_name);
        if candidate.is_dir() {
            check_dir(candidate, dir_name.to_owned(), false);
        }
    }

    if let Ok(entries) = fs::read_dir(workspace) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if !ft.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if should_skip_venv_scan_dir(&name) {
                continue;
            }
            if is_pyvenv_dir(&path) {
                check_dir(path, name, true);
                continue;
            }
            if DEPTH2_PARENTS.contains(&name.to_ascii_lowercase().as_str()) {
                if let Ok(sub_entries) = fs::read_dir(&path) {
                    for sub in sub_entries.flatten() {
                        let sub_path = sub.path();
                        let Ok(sub_ft) = sub.file_type() else {
                            continue;
                        };
                        if !sub_ft.is_dir() {
                            continue;
                        }
                        let sub_name = sub.file_name().to_string_lossy().into_owned();
                        if !should_skip_venv_scan_dir(&sub_name) && is_pyvenv_dir(&sub_path) {
                            check_dir(sub_path, format!("{name}/{sub_name}"), true);
                        }
                    }
                }
            }
        }
    }

    found
}

fn discover_conda_envs() -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let mut seen_roots = HashSet::new();

    let mut push_env = |dir: PathBuf, label: String| {
        if !dir.is_dir() {
            return;
        }
        let key = canonical_dedup_key(&dir);
        if !seen_roots.insert(key) {
            return;
        }
        if let Some(py) = discover_venv_python_in_dir(&dir) {
            found.push((py, label));
        }
    };

    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);

    // 1. `~/.conda/environments.txt`
    if let Some(ref h) = home {
        let env_txt = h.join(".conda").join("environments.txt");
        if let Ok(content) = fs::read_to_string(&env_txt) {
            for line in content.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let env_dir = PathBuf::from(trimmed);
                let label = conda_label_for_path(&env_dir);
                push_env(env_dir, label);
            }
        }
    }

    // 2. Standard Conda / Miniconda / Miniforge filesystem roots (no slow subprocess call).
    let mut roots: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        if let Some(ref h) = home {
            for name in ["miniconda3", "anaconda3", "miniforge3"] {
                roots.push(h.join(name));
            }
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            for name in ["miniconda3", "anaconda3", "miniforge3"] {
                roots.push(local.join(name));
            }
        }
        if let Some(prog) = std::env::var_os("PROGRAMDATA").map(PathBuf::from) {
            for name in ["miniconda3", "anaconda3"] {
                roots.push(prog.join(name));
            }
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(ref h) = home {
            for name in ["miniconda3", "anaconda3", "miniforge3", "mambaforge"] {
                roots.push(h.join(name));
            }
        }
        roots.push(PathBuf::from("/opt/conda"));
    }

    for root in roots {
        if !root.is_dir() {
            continue;
        }
        push_env(root.clone(), "conda:base".to_owned());
        let envs_dir = root.join("envs");
        if let Ok(entries) = fs::read_dir(&envs_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    push_env(path, format!("conda:{name}"));
                }
            }
        }
    }

    found
}

fn conda_label_for_path(dir: &Path) -> String {
    let dir_name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "env".to_owned());
    let parent_name = dir
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().to_ascii_lowercase());
    if parent_name.as_deref() == Some("envs") {
        format!("conda:{dir_name}")
    } else if matches!(
        dir_name.to_ascii_lowercase().as_str(),
        "miniconda3" | "anaconda3" | "miniforge3" | "mambaforge" | "conda"
    ) {
        "conda:base".to_owned()
    } else {
        format!("conda:{dir_name}")
    }
}

fn discover_poetry_envs() -> Vec<(PathBuf, String)> {
    let mut roots = Vec::new();
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        roots.push(local.join("pypoetry").join("Cache").join("virtualenvs"));
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        roots.push(
            home.join("Library")
                .join("Caches")
                .join("pypoetry")
                .join("virtualenvs"),
        );
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        roots.push(home.join(".cache").join("pypoetry").join("virtualenvs"));
    }

    let mut found = Vec::new();
    for root in roots {
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let py = venv_python_path(&path);
            if py.is_file() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let short_name = name.split('-').next().unwrap_or(&name);
                found.push((py, format!("poetry:{short_name}")));
            }
        }
    }
    found
}

pub fn discover_interpreters(workspace: &Path) -> Vec<PythonInterpreter> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let ws_canon = canonical_dedup_key(workspace);

    let mut try_push = |path: PathBuf, kind: InterpreterKind, env_name: Option<String>| {
        let key = canonical_dedup_key(&path);
        if !seen.insert(key) {
            return;
        }
        if let Some(info) = inspect_interpreter_named(path, kind, env_name) {
            found.push(info);
        }
    };

    // ۱. محیط‌های مجازی داخل پروژه (نام‌های مرسوم + هر پوشه دارای pyvenv.cfg)
    for (py, label) in discover_workspace_venvs(workspace) {
        try_push(py, InterpreterKind::WorkspaceVenv, Some(label));
    }

    // ۲. متغیرهای محیطی فعال (VIRTUAL_ENV و CONDA_PREFIX)
    if let Some(venv_env) = std::env::var_os("VIRTUAL_ENV").map(PathBuf::from) {
        if let Some(py) = discover_venv_python_in_dir(&venv_env) {
            let name = venv_env
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "venv".to_owned());
            let kind = if canonical_dedup_key(&venv_env).starts_with(&ws_canon) {
                InterpreterKind::WorkspaceVenv
            } else {
                InterpreterKind::ExternalVenv
            };
            try_push(py, kind, Some(name));
        }
    }
    if let Some(conda_env) = std::env::var_os("CONDA_PREFIX").map(PathBuf::from) {
        if let Some(py) = discover_venv_python_in_dir(&conda_env) {
            let label = conda_label_for_path(&conda_env);
            try_push(py, InterpreterKind::CondaEnv, Some(label));
        }
    }

    // ۳. محیط‌های Conda / Miniconda / Miniforge (بدون اجرای کند conda info)
    for (py, label) in discover_conda_envs() {
        try_push(py, InterpreterKind::CondaEnv, Some(label));
    }

    // ۴. محیط‌های مجازی Poetry
    for (py, label) in discover_poetry_envs() {
        try_push(py, InterpreterKind::ExternalVenv, Some(label));
    }

    // ۵. مفسرهای نصب‌شده روی سیستم
    #[cfg(windows)]
    {
        if let Ok(out) = hidden_command("py").arg("-0p").output() {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines() {
                    if let Some(path) = extract_windows_path(line) {
                        try_push(path, InterpreterKind::System, None);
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
                            try_push(PathBuf::from(trimmed), InterpreterKind::System, None);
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
                            try_push(PathBuf::from(trimmed), InterpreterKind::System, None);
                        }
                    }
                }
            }
        }
    }

    found.sort_by(|a, b| {
        a.kind
            .cmp(&b.kind)
            .then_with(|| a.env_name.cmp(&b.env_name))
            .then_with(|| a.path.cmp(&b.path))
    });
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
        || interp.is_virtual_env();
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
    use_uv_if_available: bool,
    tx: Sender<RuntimeEvent>,
    repaint: RepaintFn,
) {
    thread::Builder::new()
        .name("ide-create-venv".into())
        .spawn(move || {
            let venv_dir = workspace.join(".venv");
            let uv_path = if use_uv_if_available {
                detect_uv_executable()
            } else {
                None
            };

            let result = if let Some(uv) = uv_path {
                let _ = tx.send(RuntimeEvent::TerminalLine {
                    kind: crate::TerminalLineKind::System,
                    text: format!(
                        "$ \"{}\" venv \"{}\" --python \"{}\"",
                        uv.display(),
                        venv_dir.display(),
                        base_python.display()
                    ),
                });
                repaint();
                let uv_res = hidden_command(&uv)
                    .arg("venv")
                    .arg(&venv_dir)
                    .arg("--python")
                    .arg(&base_python)
                    .env("PYTHONUTF8", "1")
                    .env("PYTHONUNBUFFERED", "1")
                    .output();
                match uv_res {
                    Ok(out) if out.status.success() => Ok(out),
                    _ => {
                        let _ = tx.send(RuntimeEvent::TerminalLine {
                            kind: crate::TerminalLineKind::System,
                            text: "uv venv failed; falling back to python -m venv...".to_owned(),
                        });
                        repaint();
                        hidden_command(&base_python)
                            .args(["-m", "venv"])
                            .arg(&venv_dir)
                            .env("PYTHONUTF8", "1")
                            .env("PYTHONUNBUFFERED", "1")
                            .output()
                    }
                }
            } else {
                let _ = tx.send(RuntimeEvent::TerminalLine {
                    kind: crate::TerminalLineKind::System,
                    text: format!(
                        "$ \"{}\" -m venv \"{}\"",
                        base_python.display(),
                        venv_dir.display()
                    ),
                });
                repaint();
                hidden_command(&base_python)
                    .args(["-m", "venv"])
                    .arg(&venv_dir)
                    .env("PYTHONUTF8", "1")
                    .env("PYTHONUNBUFFERED", "1")
                    .output()
            };

            match result {
                Ok(out) if out.status.success() => {
                    let py_path = venv_python_path(&venv_dir);
                    if let Some(info) = inspect_interpreter_named(
                        py_path,
                        InterpreterKind::WorkspaceVenv,
                        Some(".venv".to_owned()),
                    ) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("pyrust_env_test_{label}_{nanos}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_fake_venv(dir: &Path) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("pyvenv.cfg"), "home = C:\\Python312\nversion = 3.12.0\n").unwrap();
        let py = venv_python_path(dir);
        if let Some(parent) = py.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&py, b"").unwrap();
        py
    }

    #[test]
    fn discovers_custom_named_pep405_venvs_at_depth1_and_backend_depth2() {
        let ws = make_temp_dir("pep405");
        let custom_py = write_fake_venv(&ws.join("my_custom_env"));
        let backend_py = write_fake_venv(&ws.join("backend/.venv"));
        let _ignored_py = write_fake_venv(&ws.join("node_modules/ignored_venv"));

        let found = discover_workspace_venvs(&ws);
        let labels: Vec<&str> = found.iter().map(|(_, l)| l.as_str()).collect();
        let paths: Vec<PathBuf> = found.iter().map(|(p, _)| p.clone()).collect();

        assert!(labels.contains(&"my_custom_env"));
        assert!(labels.contains(&"backend/.venv"));
        assert!(!labels.iter().any(|l| l.contains("ignored_venv")));
        assert!(paths.contains(&custom_py));
        assert!(paths.contains(&backend_py));

        let _ = fs::remove_dir_all(&ws);
    }
}
