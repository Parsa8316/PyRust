use ide_core::GhAuthStatus;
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

struct CmdOutput {
    ok: bool,
    stdout: String,
    stderr: String,
}

impl CmdOutput {
    fn combined_detail(&self) -> String {
        match (self.stdout.trim(), self.stderr.trim()) {
            ("", "") => String::new(),
            (out, "") => out.to_owned(),
            ("", err) => err.to_owned(),
            (out, err) => format!("{out}\n{err}"),
        }
    }

    fn primary_error(&self, fallback: &str) -> String {
        let err = self.stderr.trim();
        let out = self.stdout.trim();
        if !err.is_empty() {
            err.to_owned()
        } else if !out.is_empty() {
            out.to_owned()
        } else {
            fallback.to_owned()
        }
    }
}

fn run_program<I, S>(program: &str, cwd: &Path, args: I) -> Result<CmdOutput, io::Error>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut cmd = hidden_command(program);
    cmd.current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("PYTHONUTF8", "1")
        .args(args);
    let output = cmd.output()?;
    Ok(CmdOutput {
        ok: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
    })
}

fn run_git_raw<I, S>(cwd: &Path, args: I) -> Result<CmdOutput, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut full_args: Vec<std::ffi::OsString> = vec![
        std::ffi::OsString::from("-c"),
        std::ffi::OsString::from("core.quotepath=false"),
    ];
    for a in args {
        full_args.push(a.as_ref().to_os_string());
    }
    run_program("git", cwd, full_args).map_err(|err| {
        if err.kind() == io::ErrorKind::NotFound {
            "Git CLI ('git') is not installed or not found on PATH.".to_owned()
        } else {
            format!("Failed to run git: {err}")
        }
    })
}

fn run_git<I, S>(cwd: &Path, args: I) -> Result<String, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let out = run_git_raw(cwd, args)?;
    if out.ok {
        Ok(out.stdout)
    } else {
        Err(out.primary_error("git command failed"))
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

pub fn sanitize_repo_name(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
            out.push(ch);
        } else if ch.is_whitespace() || ch == '/' || ch == '\\' {
            if !out.ends_with('-') && !out.is_empty() {
                out.push('-');
            }
        }
    }
    out.trim_matches(|c| c == '.' || c == '-').to_owned()
}

pub fn validate_repo_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Repository name cannot be empty.".to_owned());
    }
    if trimmed == "." || trimmed == ".." {
        return Err("Repository name cannot be '.' or '..'.".to_owned());
    }
    if trimmed.starts_with('.') || trimmed.ends_with('.') || trimmed.starts_with('-') {
        return Err("Repository name cannot start/end with '.' or start with '-'.".to_owned());
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(
            "Repository name may only contain letters, digits, '.', '_', and '-'.".to_owned(),
        );
    }
    Ok(trimmed.to_owned())
}

pub fn probe_gh_status() -> GhAuthStatus {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let out = match run_program("gh", &cwd, ["auth", "status"]) {
        Ok(o) => o,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return GhAuthStatus::NotInstalled,
        Err(err) => return GhAuthStatus::NotLoggedIn(format!("Failed to invoke gh: {err}")),
    };
    let combined = out.combined_detail();
    if out.ok {
        let username = parse_gh_username(&combined);
        GhAuthStatus::Authenticated { username }
    } else {
        let msg = if combined.is_empty() {
            "Not logged in to GitHub CLI. Run 'gh auth login'.".to_owned()
        } else {
            combined
        };
        GhAuthStatus::NotLoggedIn(msg)
    }
}

pub fn parse_gh_username(text: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        for marker in ["Logged in to github.com account ", "Logged in to github.com as "] {
            if let Some(rest) = trimmed.strip_prefix(marker) {
                let user = rest
                    .split(|c: char| c.is_whitespace() || c == '(' || c == ')')
                    .next()
                    .filter(|s| !s.is_empty());
                if let Some(u) = user {
                    return Some(u.to_owned());
                }
            }
        }
        // Fallback when output has `✓ Logged in to ...` prefix.
        if let Some(idx) = trimmed
            .find("account ")
            .map(|i| i + "account ".len())
            .or_else(|| trimmed.find(" as ").map(|i| i + " as ".len()))
        {
            if trimmed.contains("github.com") {
                let user = trimmed[idx..]
                    .split(|c: char| c.is_whitespace() || c == '(' || c == ')')
                    .next()
                    .filter(|s| !s.is_empty());
                if let Some(u) = user {
                    return Some(u.to_owned());
                }
            }
        }
    }
    None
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
    git_commit_ext(repo_root, message, false, false)
}

pub fn git_commit_ext(
    repo_root: &Path,
    message: &str,
    amend: bool,
    auto_stage_if_empty: bool,
) -> Result<String, String> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return Err("Commit message cannot be empty.".to_owned());
    }
    if auto_stage_if_empty {
        let staged_clean = run_git_raw(repo_root, ["diff", "--cached", "--quiet"])
            .map(|o| o.ok)
            .unwrap_or(false);
        if staged_clean {
            run_git(repo_root, ["add", "-A"])?;
        }
    }
    let mut args = vec!["commit"];
    if amend {
        args.push("--amend");
    }
    args.push("-m");
    args.push(trimmed);
    run_git(repo_root, args)?;
    Ok(if amend {
        "Commit amended.".to_owned()
    } else {
        "Commit created.".to_owned()
    })
}

pub fn git_fetch(repo_root: &Path) -> Result<String, String> {
    let out = run_git_raw(repo_root, ["fetch", "--prune"])?;
    if out.ok {
        Ok("Fetched from remote.".to_owned())
    } else {
        Err(out.primary_error("git fetch failed"))
    }
}

pub fn git_pull(repo_root: &Path) -> Result<String, String> {
    let out = run_git_raw(repo_root, ["pull", "--ff-only"])?;
    if out.ok {
        let summary = if out.stdout.is_empty() {
            "Pulled latest changes.".to_owned()
        } else {
            out.stdout
                .lines()
                .next()
                .unwrap_or("Pulled latest changes.")
                .to_owned()
        };
        Ok(summary)
    } else {
        Err(out.primary_error("git pull --ff-only failed (diverged history or local changes)."))
    }
}

pub fn git_push(
    repo_root: &Path,
    branch: Option<&str>,
    remote_name: Option<&str>,
    has_upstream: bool,
) -> Result<String, String> {
    let out = if has_upstream {
        run_git_raw(repo_root, ["push"])?
    } else {
        let remote = remote_name.unwrap_or("origin");
        let branch = branch.ok_or_else(|| {
            "Cannot push detached HEAD without an upstream branch.".to_owned()
        })?;
        run_git_raw(repo_root, ["push", "-u", remote, branch])?
    };
    if out.ok {
        Ok(match branch {
            Some(b) if !has_upstream => {
                format!("Pushed and set upstream for '{b}'.")
            }
            _ => "Pushed to remote.".to_owned(),
        })
    } else {
        Err(out.primary_error("git push failed"))
    }
}

pub fn git_commit_and_push(
    repo_root: &Path,
    message: &str,
    amend: bool,
    auto_stage_if_empty: bool,
    branch: Option<&str>,
    remote_name: Option<&str>,
    has_upstream: bool,
) -> Result<String, String> {
    let commit_msg = git_commit_ext(repo_root, message, amend, auto_stage_if_empty)?;
    if remote_name.is_none() {
        return Ok(format!("{commit_msg} (No remote configured to push.)"));
    }
    match git_push(repo_root, branch, remote_name, has_upstream) {
        Ok(push_msg) => Ok(format!("{commit_msg} {push_msg}")),
        Err(err) => Err(format!("{commit_msg} Push failed: {err}")),
    }
}

pub fn git_sync(
    repo_root: &Path,
    branch: Option<&str>,
    remote_name: Option<&str>,
    has_upstream: bool,
) -> Result<String, String> {
    git_fetch(repo_root)?;
    if has_upstream {
        let pull_out = run_git_raw(repo_root, ["pull", "--rebase", "--autostash"])?;
        if !pull_out.ok {
            return Err(format!(
                "Sync stopped during pull --rebase: {}",
                pull_out.primary_error("rebase failed")
            ));
        }
    }
    let push_msg = git_push(repo_root, branch, remote_name, has_upstream)?;
    Ok(format!("Synced. {push_msg}"))
}

pub fn git_stash_push(repo_root: &Path, message: Option<&str>) -> Result<String, String> {
    let mut args = vec!["stash", "push", "-u"];
    let trimmed = message.map(str::trim).filter(|s| !s.is_empty());
    if let Some(m) = trimmed {
        args.push("-m");
        args.push(m);
    }
    let out = run_git_raw(repo_root, args)?;
    if out.ok {
        let msg = if out.stdout.is_empty() {
            "Changes stashed.".to_owned()
        } else {
            out.stdout
                .lines()
                .next()
                .unwrap_or("Changes stashed.")
                .to_owned()
        };
        Ok(msg)
    } else {
        Err(out.primary_error("git stash failed"))
    }
}

pub fn git_stash_pop(repo_root: &Path) -> Result<String, String> {
    let out = run_git_raw(repo_root, ["stash", "pop"])?;
    if out.ok {
        Ok("Applied and dropped latest stash.".to_owned())
    } else {
        Err(out.primary_error("git stash pop failed"))
    }
}

pub fn git_add_remote(repo_root: &Path, name: &str, url: &str) -> Result<String, String> {
    let rname = name.trim();
    let rurl = url.trim();
    if rname.is_empty() || rname.starts_with('-') || rname.chars().any(char::is_whitespace) {
        return Err(format!("Invalid remote name: '{name}'"));
    }
    if rurl.is_empty() || rurl.starts_with('-') || rurl.chars().any(char::is_whitespace) {
        return Err(format!("Invalid remote URL: '{url}'"));
    }
    let add_out = run_git_raw(repo_root, ["remote", "add", rname, rurl])?;
    if add_out.ok {
        return Ok(format!("Added remote '{rname}'."));
    }
    let err_txt = add_out.primary_error("git remote add failed");
    if err_txt.contains("already exists") {
        run_git(repo_root, ["remote", "set-url", rname, rurl])?;
        Ok(format!("Updated remote '{rname}'."))
    } else {
        Err(err_txt)
    }
}

pub fn publish_to_github(
    repo_root: &Path,
    repo_name: &str,
    description: &str,
    is_private: bool,
    initial_commit_if_empty: bool,
    has_commits: bool,
) -> Result<String, String> {
    let valid_name = validate_repo_name(repo_name)?;
    let mut now_has_commits = has_commits;

    if !now_has_commits && initial_commit_if_empty {
        let porcelain = run_git(repo_root, ["status", "--porcelain"]).unwrap_or_default();
        if !porcelain.trim().is_empty() {
            run_git(repo_root, ["add", "-A"])?;
            run_git(repo_root, ["commit", "-m", "Initial commit"])?;
            now_has_commits = true;
        }
    }

    let visibility = if is_private { "--private" } else { "--public" };
    let mut args = vec![
        "repo",
        "create",
        valid_name.as_str(),
        visibility,
        "--source",
        ".",
        "--remote",
        "origin",
    ];
    let desc_trimmed = description.trim();
    if !desc_trimmed.is_empty() {
        args.push("--description");
        args.push(desc_trimmed);
    }
    if now_has_commits {
        args.push("--push");
    }

    let out = run_program("gh", repo_root, args).map_err(|err| {
        if err.kind() == io::ErrorKind::NotFound {
            "GitHub CLI ('gh') is not installed or not found on PATH.".to_owned()
        } else {
            format!("Failed to run gh: {err}")
        }
    })?;

    if out.ok {
        let detail = out.combined_detail();
        if let Some(url) = detail
            .lines()
            .find(|l| l.trim().starts_with("https://github.com/"))
        {
            Ok(format!("Published to {}", url.trim()))
        } else {
            Ok(format!("Published repository '{valid_name}' to GitHub."))
        }
    } else {
        Err(out.primary_error("gh repo create failed"))
    }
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

pub fn open_url_in_browser(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(format!("Refusing to open non-HTTPS or invalid URL: {url}"));
    }
    #[cfg(windows)]
    {
        hidden_command("cmd")
            .args(["/C", "start", "", trimmed])
            .spawn()
            .map_err(|err| format!("Failed to open browser: {err}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        hidden_command("open")
            .arg(trimmed)
            .spawn()
            .map_err(|err| format!("Failed to open browser: {err}"))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        hidden_command("xdg-open")
            .arg(trimmed)
            .spawn()
            .map_err(|err| format!("Failed to open browser: {err}"))?;
    }
    Ok(())
}
