use crate::shell::ShellKind;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VenvTarget {
    StandardVenv(PathBuf),
    CondaEnv { root: PathBuf, name: Option<String> },
}

impl VenvTarget {
    pub fn root(&self) -> &Path {
        match self {
            Self::StandardVenv(root) => root.as_path(),
            Self::CondaEnv { root, .. } => root.as_path(),
        }
    }

    pub fn is_conda(&self) -> bool {
        matches!(self, Self::CondaEnv { .. })
    }

    pub fn label(&self) -> String {
        match self {
            Self::StandardVenv(root) => root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| ".venv".to_owned()),
            Self::CondaEnv { root, name } => {
                if let Some(n) = name {
                    n.clone()
                } else {
                    root.file_name()
                        .map(|n| format!("conda:{}", n.to_string_lossy()))
                        .unwrap_or_else(|| "conda".to_owned())
                }
            }
        }
    }
}

/// Builds a shell-specific command to activate `target`, verifying that the activation
/// script exists on disk for standard virtual environments.
pub fn build_activate_command(shell: ShellKind, target: &VenvTarget) -> Result<String, String> {
    build_activate_command_inner(shell, target, true)
}

#[cfg(test)]
pub(crate) fn build_activate_command_unchecked(
    shell: ShellKind,
    target: &VenvTarget,
) -> Result<String, String> {
    build_activate_command_inner(shell, target, false)
}

fn build_activate_command_inner(
    shell: ShellKind,
    target: &VenvTarget,
    verify_exists: bool,
) -> Result<String, String> {
    match target {
        VenvTarget::StandardVenv(root) => match shell {
            ShellKind::WindowsPowerShell | ShellKind::PowerShell7 => {
                let script = root.join("Scripts").join("Activate.ps1");
                if verify_exists && !script.is_file() {
                    return Err(format!(
                        "Activation script not found: {}",
                        script.display()
                    ));
                }
                let escaped = escape_ps_single_quote(&script.to_string_lossy());
                Ok(format!(
                    "Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass -Force; & '{escaped}'"
                ))
            }
            ShellKind::Cmd => {
                let script = root.join("Scripts").join("activate.bat");
                if verify_exists && !script.is_file() {
                    return Err(format!(
                        "Activation script not found: {}",
                        script.display()
                    ));
                }
                Ok(format!("call \"{}\"", script.display()))
            }
            ShellKind::Bash | ShellKind::Zsh => {
                let script = root.join("bin").join("activate");
                if verify_exists && !script.is_file() {
                    return Err(format!(
                        "Activation script not found: {}",
                        script.display()
                    ));
                }
                let posix_path = script.to_string_lossy().replace('\\', "/");
                let escaped = escape_posix_single_quote(&posix_path);
                Ok(format!("source '{escaped}'"))
            }
            ShellKind::Sh => {
                let script = root.join("bin").join("activate");
                if verify_exists && !script.is_file() {
                    return Err(format!(
                        "Activation script not found: {}",
                        script.display()
                    ));
                }
                let posix_path = script.to_string_lossy().replace('\\', "/");
                let escaped = escape_posix_single_quote(&posix_path);
                Ok(format!(". '{escaped}'"))
            }
        },
        VenvTarget::CondaEnv { root, name } => {
            let selector = name
                .as_deref()
                .map(|n| n.strip_prefix("conda:").unwrap_or(n))
                .filter(|n| !n.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| root.display().to_string());
            match shell {
                ShellKind::WindowsPowerShell | ShellKind::PowerShell7 => Ok(format!(
                    "conda activate '{}'",
                    escape_ps_single_quote(&selector)
                )),
                ShellKind::Cmd => Ok(format!("conda activate \"{selector}\"")),
                ShellKind::Bash | ShellKind::Zsh | ShellKind::Sh => Ok(format!(
                    "conda activate '{}'",
                    escape_posix_single_quote(&selector)
                )),
            }
        }
    }
}

/// Returns the shell-specific deactivation command.
pub fn build_deactivate_command(_shell: ShellKind, is_conda: bool) -> &'static str {
    if is_conda {
        "conda deactivate"
    } else {
        "deactivate"
    }
}

fn escape_ps_single_quote(s: &str) -> String {
    s.replace('\'', "''")
}

fn escape_posix_single_quote(s: &str) -> String {
    s.replace('\'', "'\\''")
}
