use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShellKind {
    PowerShell7,
    WindowsPowerShell,
    Cmd,
    Bash,
    Zsh,
    Sh,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellProfile {
    pub kind: ShellKind,
    pub label: String,
    pub program: PathBuf,
    pub args: Vec<String>,
}

pub fn detect_available_shells() -> Vec<ShellProfile> {
    let mut shells = Vec::new();

    #[cfg(windows)]
    {
        if let Some(pwsh) = find_on_path_or_dirs(
            "pwsh.exe",
            &[
                r"C:\Program Files\PowerShell\7",
                r"C:\Program Files\PowerShell\7-preview",
            ],
        ) {
            shells.push(ShellProfile {
                kind: ShellKind::PowerShell7,
                label: "PowerShell 7".to_owned(),
                program: pwsh,
                args: vec!["-NoLogo".to_owned()],
            });
        }

        if let Some(ps) = find_on_path_or_dirs(
            "powershell.exe",
            &[r"C:\Windows\System32\WindowsPowerShell\v1.0"],
        ) {
            shells.push(ShellProfile {
                kind: ShellKind::WindowsPowerShell,
                label: "PowerShell".to_owned(),
                program: ps,
                args: vec!["-NoLogo".to_owned()],
            });
        }

        let cmd_path = std::env::var_os("COMSPEC")
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .or_else(|| find_on_path_or_dirs("cmd.exe", &[r"C:\Windows\System32"]));
        if let Some(cmd) = cmd_path {
            shells.push(ShellProfile {
                kind: ShellKind::Cmd,
                label: "CMD".to_owned(),
                program: cmd,
                args: Vec::new(),
            });
        }
    }

    #[cfg(not(windows))]
    {
        use std::collections::HashSet;
        let mut seen = HashSet::new();
        let mut push_unix = |path: PathBuf| {
            if !path.is_file() {
                return;
            }
            let canon = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if !seen.insert(canon) {
                return;
            }
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("sh")
                .to_ascii_lowercase();
            let (kind, label) = if name.contains("zsh") {
                (ShellKind::Zsh, "zsh")
            } else if name.contains("bash") {
                (ShellKind::Bash, "bash")
            } else {
                (ShellKind::Sh, "sh")
            };
            shells.push(ShellProfile {
                kind,
                label: label.to_owned(),
                program: path,
                args: Vec::new(),
            });
        };

        if let Some(shell_env) = std::env::var_os("SHELL") {
            push_unix(PathBuf::from(shell_env));
        }
        for candidate in [
            "/bin/zsh",
            "/usr/bin/zsh",
            "/bin/bash",
            "/usr/bin/bash",
            "/bin/sh",
            "/usr/bin/sh",
        ] {
            push_unix(PathBuf::from(candidate));
        }
    }

    shells
}

#[cfg(windows)]
fn find_on_path_or_dirs(exe_name: &str, extra_dirs: &[&str]) -> Option<PathBuf> {
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(exe_name);
            if is_usable_executable(&candidate) {
                return Some(candidate);
            }
        }
    }
    for dir in extra_dirs {
        let candidate = Path::new(dir).join(exe_name);
        if is_usable_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

#[cfg(windows)]
fn is_usable_executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    // Skip Windows Store app execution alias shims if a real binary exists elsewhere.
    let lower = path.to_string_lossy().to_ascii_lowercase();
    !lower.contains(r"\windowsapps\")
}
