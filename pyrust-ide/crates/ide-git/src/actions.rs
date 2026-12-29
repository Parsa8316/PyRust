use std::ffi::OsStr;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

pub(crate) fn hidden_command(program: impl AsRef<OsStr>) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn run_git<I, S>(cwd: &Path, args: I) -> Result<String, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut cmd = hidden_command("git");
    cmd.current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .arg("-c")
        .arg("core.quotepath=false")
        .args(args);

    let output = cmd.output().map_err(|err| {
        if err.kind() == io::ErrorKind::NotFound {
            "Git CLI ('git') is not installed or not found on PATH.".to_owned()
        } else {
            format!("Failed to run git: {err}")
        }
    })?;

    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        let detail = if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else {
            format!("git exited with status {}", output.status)
        };
        Err(detail)
    }
}

fn validate_rel_path(rel_path: &str) -> Result<PathBuf, String> {
    if rel_path.is_empty() {
        return Err("Empty repository path.".to_owned());
    }
    if rel_path.starts_with('/') || rel_path.starts_with('\\') {
        return Err(format!("Absolute path rejected: {rel_path}"));
    }
    let path = Path::new(rel_path);
    for comp in path.components() {
        match comp {
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("Unsafe repository path rejected: {rel_path}"));
            }
            _ => {}
        }
    }
    Ok(path.to_path_buf())
}

fn resolve_repo_file(repo_root: &Path, rel_path: &str) -> Result<PathBuf, String> {
    let rel = validate_rel_path(rel_path)?;
    let full = repo_root.join(rel);
    let root_canon = std::fs::canonicalize(repo_root).unwrap_or_else(|_| repo_root.to_path_buf());
    if let Ok(full_canon) = std::fs::canonicalize(&full) {
        if !full_canon.starts_with(&root_canon) {
            return Err(format!("Path escapes repository root: {rel_path}"));
        }
    }
    Ok(full)
}

pub fn git_init(workspace: &Path) -> Result<String, String> {
    run_git(workspace, ["init"])?;
    Ok("Initialized Git repository.".to_owned())
}

pub fn git_stage(repo_root: &Path, rel_paths: &[String]) -> Result<String, String> {
    if rel_paths.is_empty() {
        return Ok("Nothing to stage.".to_owned());
    }
    let mut args: Vec<&OsStr> = vec![OsStr::new("add"), OsStr::new("--")];
    let mut validated = Vec::with_capacity(rel_paths.len());
    for rel in rel_paths {
        validate_rel_path(rel)?;
        validated.push(rel.as_str());
    }
    for rel in &validated {
        args.push(OsStr::new(*rel));
    }
    run_git(repo_root, args)?;
    let count = rel_paths.len();
    Ok(if count == 1 {
        format!("Staged {}", rel_paths[0])
    } else {
        format!("Staged {count} files")
    })
}

pub fn git_stage_all(repo_root: &Path) -> Result<String, String> {
    run_git(repo_root, ["add", "-A"])?;
    Ok("Staged all changes.".to_owned())
}

pub fn git_unstage(repo_root: &Path, rel_paths: &[String]) -> Result<String, String> {
    if rel_paths.is_empty() {
        return Ok("Nothing to unstage.".to_owned());
    }
    for rel in rel_paths {
        validate_rel_path(rel)?;
    }

    let mut restore_args: Vec<&OsStr> = vec![
        OsStr::new("restore"),
        OsStr::new("--staged"),
        OsStr::new("--"),
    ];
    for rel in rel_paths {
        restore_args.push(OsStr::new(rel.as_str()));
    }
    if run_git(repo_root, restore_args).is_err() {
        let mut reset_args: Vec<&OsStr> = vec![
            OsStr::new("reset"),
            OsStr::new("HEAD"),
            OsStr::new("--"),
        ];
        for rel in rel_paths {
            reset_args.push(OsStr::new(rel.as_str()));
        }
        if run_git(repo_root, reset_args).is_err() {
            // Unborn HEAD (no commits yet): remove from index only.
            let mut rm_args: Vec<&OsStr> = vec![
                OsStr::new("rm"),
                OsStr::new("--cached"),
                OsStr::new("-q"),
                OsStr::new("--"),
            ];
            for rel in rel_paths {
                rm_args.push(OsStr::new(rel.as_str()));
            }
            run_git(repo_root, rm_args)?;
        }
    }

    let count = rel_paths.len();
    Ok(if count == 1 {
        format!("Unstaged {}", rel_paths[0])
    } else {
        format!("Unstaged {count} files")
    })
}

pub fn git_unstage_all(repo_root: &Path) -> Result<String, String> {
    if run_git(repo_root, ["restore", "--staged", "."]).is_err()
        && run_git(repo_root, ["reset", "HEAD"]).is_err()
    {
        run_git(repo_root, ["rm", "-r", "--cached", "-q", "."])?;
    }
    Ok("Unstaged all changes.".to_owned())
}

pub fn git_discard_file(
    repo_root: &Path,
    rel_path: &str,
    is_untracked: bool,
) -> Result<PathBuf, String> {
    let full = resolve_repo_file(repo_root, rel_path)?;
    if is_untracked {
        if full.is_file() {
            std::fs::remove_file(&full)
                .map_err(|err| format!("Failed to remove untracked file {rel_path}: {err}"))?;
        }
        return Ok(full);
    }
    run_git(repo_root, ["checkout", "--", rel_path])?;
    Ok(full)
}

pub fn git_commit(repo_root: &Path, message: &str) -> Result<String, String> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return Err("Commit message cannot be empty.".to_owned());
    }
    run_git(repo_root, ["commit", "-m", trimmed])?;
    Ok("Commit created.".to_owned())
}

pub fn git_switch_branch(repo_root: &Path, branch: &str) -> Result<String, String> {
    let trimmed = branch.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') {
        return Err(format!("Invalid branch name: {branch}"));
    }
    if run_git(repo_root, ["switch", trimmed]).is_err() {
        run_git(repo_root, ["checkout", trimmed])?;
    }
    Ok(format!("Switched to branch '{trimmed}'."))
}

pub fn git_create_branch(repo_root: &Path, new_branch: &str) -> Result<String, String> {
    let trimmed = new_branch.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.chars().any(char::is_whitespace)
    {
        return Err(format!("Invalid branch name: {new_branch}"));
    }
    if run_git(repo_root, ["switch", "-c", trimmed]).is_err() {
        run_git(repo_root, ["checkout", "-b", trimmed])?;
    }
    Ok(format!("Created and switched to branch '{trimmed}'."))
}
