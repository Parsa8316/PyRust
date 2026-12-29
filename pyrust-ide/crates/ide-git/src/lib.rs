mod actions;
mod diff;
mod repo;
mod worker;

pub use actions::{
    git_add_remote, git_commit, git_commit_and_push, git_commit_ext, git_create_branch,
    git_discard_file, git_fetch, git_init, git_pull, git_push, git_stage, git_stage_all,
    git_stash_pop, git_stash_push, git_switch_branch, git_sync, git_unstage, git_unstage_all,
    open_url_in_browser, parse_gh_username, probe_gh_status, publish_to_github,
    sanitize_repo_name, validate_repo_name,
};
pub use diff::{compute_file_diff, compute_gutter_marks, normalize_newlines};
pub use ide_core::{
    DiffHunk, DiffLine, DiffLineKind, FileDiff, GhAuthStatus, GitChangeKind, GitCommand,
    GitCommitEntry, GitEvent, GitFileStatus, GitRepoSummary, GitSnapshot, GutterDiffMark,
};
pub use repo::{
    discover_repo, head_blob_text, load_snapshot, normalize_path, parse_github_web_url,
    recent_commits, rel_path_in_repo,
};
pub use worker::{GitWorker, RepaintFn};

#[cfg(test)]
mod tests {
    use super::actions::{
        git_add_remote, git_commit, git_commit_and_push, git_init, git_pull, git_push, git_stage,
        git_stash_pop, git_stash_push, git_sync, hidden_command, parse_gh_username,
        sanitize_repo_name, validate_repo_name,
    };
    use super::diff::{compute_file_diff, compute_gutter_marks};
    use super::repo::{
        discover_repo, head_blob_text, load_snapshot, parse_github_web_url, recent_commits,
    };
    use ide_core::{DiffLineKind, GitChangeKind, GutterDiffMark};
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_repo_dir(label: &str) -> PathBuf {
        let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "pyrust_ide_git_test_{}_{}_{}",
            std::process::id(),
            id,
            label
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp repo dir");
        dir
    }

    fn git_config_identity(dir: &PathBuf) {
        let _ = hidden_command("git")
            .current_dir(dir)
            .args(["config", "user.name", "PyRust Test"])
            .output();
        let _ = hidden_command("git")
            .current_dir(dir)
            .args(["config", "user.email", "test@pyrust.local"])
            .output();
    }

    #[test]
    fn parses_github_urls_and_validates_repo_names() {
        assert_eq!(
            parse_github_web_url("https://github.com/octocat/hello-world.git"),
            Some("https://github.com/octocat/hello-world".to_owned())
        );
        assert_eq!(
            parse_github_web_url("https://github.com/octocat/hello-world/"),
            Some("https://github.com/octocat/hello-world".to_owned())
        );
        assert_eq!(
            parse_github_web_url("git@github.com:octocat/hello-world.git"),
            Some("https://github.com/octocat/hello-world".to_owned())
        );
        assert_eq!(
            parse_github_web_url("ssh://git@github.com/octocat/hello-world.git"),
            Some("https://github.com/octocat/hello-world".to_owned())
        );
        assert_eq!(
            parse_github_web_url("ssh://git@github.com:22/octocat/hello-world.git"),
            Some("https://github.com/octocat/hello-world".to_owned())
        );
        assert_eq!(
            parse_github_web_url("https://gitlab.com/octocat/hello-world.git"),
            None
        );
        assert_eq!(parse_github_web_url("C:\\local\\repo.git"), None);

        assert_eq!(sanitize_repo_name(" My Cool App/1 "), "My-Cool-App-1");
        assert!(validate_repo_name("pyrust-ide_0.1").is_ok());
        assert!(validate_repo_name("").is_err());
        assert!(validate_repo_name("-bad").is_err());
        assert!(validate_repo_name("has space").is_err());
        assert!(validate_repo_name("bad/slash").is_err());
        assert!(validate_repo_name("..").is_err());

        assert_eq!(
            parse_gh_username("  ✓ Logged in to github.com account alice (keyring)"),
            Some("alice".to_owned())
        );
        assert_eq!(
            parse_gh_username("Logged in to github.com as bob (oauth_token)"),
            Some("bob".to_owned())
        );
    }

    #[test]
    fn gutter_marks_and_unified_diff_cover_added_modified_deleted() {
        let old = "a\nb\nc\nd\ne\n";
        let new = "a\nB\nc\ne\nf\ng\n";

        let marks = compute_gutter_marks(old, new);
        assert!(marks.iter().any(|m| matches!(
            m,
            GutterDiffMark::Modified {
                start_line: 1,
                end_line: 2
            }
        )));
        assert!(marks.iter().any(|m| matches!(
            m,
            GutterDiffMark::DeletedAfter {
                line: 2,
                before_first: false
            }
        )));
        assert!(marks.iter().any(|m| matches!(
            m,
            GutterDiffMark::Added {
                start_line: 4,
                end_line: 6
            }
        )));

        let diff = compute_file_diff("sample.py", false, old, new);
        assert!(!diff.is_binary && !diff.too_large);
        assert!(!diff.hunks.is_empty());
        let lines: Vec<_> = diff.hunks.iter().flat_map(|h| h.lines.iter()).collect();
        assert!(lines
            .iter()
            .any(|l| l.kind == DiffLineKind::Removed && l.text == "b"));
        assert!(lines
            .iter()
            .any(|l| l.kind == DiffLineKind::Added && l.text == "B"));
        assert!(lines
            .iter()
            .any(|l| l.kind == DiffLineKind::Removed && l.text == "d"));
        assert!(lines
            .iter()
            .any(|l| l.kind == DiffLineKind::Added && l.text == "f"));

        let del_top = compute_gutter_marks("first\nsecond\n", "second\n");
        assert_eq!(
            del_top,
            vec![GutterDiffMark::DeletedAfter {
                line: 0,
                before_first: true
            }]
        );
    }

    #[test]
    fn discovers_repo_tracks_staged_modified_untracked_head_blob_and_log() {
        let dir = temp_repo_dir("full_cycle");
        let init_res = git_init(&dir);
        if let Err(msg) = &init_res {
            if msg.contains("not installed") {
                let _ = fs::remove_dir_all(&dir);
                return;
            }
        }
        init_res.expect("git init");
        git_config_identity(&dir);

        let unborn = load_snapshot(&dir, 50).expect("unborn snapshot");
        assert!(!unborn.summary.has_commits);

        let app_py = dir.join("app.py");
        fs::write(&app_py, "line1\nline2\nline3\n").unwrap();
        git_stage(&dir, &["app.py".to_owned()]).expect("stage app.py");
        git_commit(&dir, "Initial commit").expect("initial commit");

        let nested = dir.join("sub");
        fs::create_dir_all(&nested).unwrap();
        let discovered = discover_repo(&nested).expect("should discover repo root");
        assert_eq!(discovered.file_name(), dir.file_name());

        fs::write(&app_py, "line1\nCHANGED\nline3\nadded\n").unwrap();
        let staged_py = dir.join("staged.py");
        fs::write(&staged_py, "print('staged')\n").unwrap();
        git_stage(&dir, &["staged.py".to_owned()]).expect("stage staged.py");
        let untracked_py = dir.join("scratch.py");
        fs::write(&untracked_py, "print('new')\n").unwrap();

        let snap = load_snapshot(&dir, 50).expect("load snapshot");
        assert!(snap.summary.has_commits);
        assert!(snap.summary.branch_name.is_some());
        assert!(snap.summary.head_short_id.is_some());

        let app_st = snap
            .statuses
            .iter()
            .find(|s| s.rel_path == "app.py")
            .expect("app.py should be modified");
        assert_eq!(app_st.unstaged, Some(GitChangeKind::Modified));

        let staged_st = snap
            .statuses
            .iter()
            .find(|s| s.rel_path == "staged.py")
            .expect("staged.py should be staged added");
        assert_eq!(staged_st.staged, Some(GitChangeKind::Added));

        let untracked_st = snap
            .statuses
            .iter()
            .find(|s| s.rel_path == "scratch.py")
            .expect("scratch.py should be untracked");
        assert_eq!(untracked_st.unstaged, Some(GitChangeKind::Untracked));

        let head_txt = head_blob_text(&dir, &app_py).expect("read HEAD blob");
        assert_eq!(head_txt, "line1\nline2\nline3\n");
        let marks = compute_gutter_marks(&head_txt, &fs::read_to_string(&app_py).unwrap());
        assert!(marks.iter().any(|m| matches!(
            m,
            GutterDiffMark::Modified {
                start_line: 1,
                end_line: 2
            }
        )));
        assert!(marks.iter().any(|m| matches!(
            m,
            GutterDiffMark::Added {
                start_line: 3,
                end_line: 4
            }
        )));

        let log = recent_commits(&dir, 50);
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].summary, "Initial commit");
        assert_eq!(log[0].author, "PyRust Test");
        assert!(!log[0].short_id.is_empty());
        assert!(!log[0].timestamp_str.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_bare_remote_push_ahead_behind_pull_sync_stash_and_commit_push() {
        let base = temp_repo_dir("remote_workflow");
        let bare = base.join("origin.git");
        let work_a = base.join("work_a");
        let work_b = base.join("work_b");
        fs::create_dir_all(&bare).unwrap();
        fs::create_dir_all(&work_a).unwrap();

        let bare_init = hidden_command("git")
            .current_dir(&bare)
            .args(["init", "--bare"])
            .output();
        match bare_init {
            Ok(out) if out.status.success() => {}
            _ => {
                let _ = fs::remove_dir_all(&base);
                return;
            }
        }

        git_init(&work_a).expect("init work_a");
        git_config_identity(&work_a);
        fs::write(work_a.join("main.py"), "print('v1')\n").unwrap();
        git_stage(&work_a, &["main.py".to_owned()]).unwrap();
        git_commit(&work_a, "v1").unwrap();

        let bare_str = bare.to_string_lossy().into_owned();
        git_add_remote(&work_a, "origin", &bare_str).expect("add origin");
        let snap0 = load_snapshot(&work_a, 10).unwrap();
        let branch = snap0.summary.branch_name.clone().expect("branch name");
        assert_eq!(snap0.summary.remote_name.as_deref(), Some("origin"));
        assert!(snap0.summary.upstream_branch.is_none());

        git_push(&work_a, Some(&branch), Some("origin"), false).expect("first push");
        let snap1 = load_snapshot(&work_a, 10).unwrap();
        assert_eq!(
            snap1.summary.upstream_branch.as_deref(),
            Some(format!("origin/{branch}").as_str())
        );
        assert_eq!(snap1.summary.ahead, 0);
        assert_eq!(snap1.summary.behind, 0);

        // Local commit -> ahead == 1
        fs::write(work_a.join("main.py"), "print('v2')\n").unwrap();
        git_stage(&work_a, &["main.py".to_owned()]).unwrap();
        git_commit(&work_a, "v2").unwrap();
        let snap2 = load_snapshot(&work_a, 10).unwrap();
        assert_eq!(snap2.summary.ahead, 1);
        assert_eq!(snap2.summary.behind, 0);

        git_push(&work_a, Some(&branch), Some("origin"), true).expect("push v2");
        let snap3 = load_snapshot(&work_a, 10).unwrap();
        assert_eq!(snap3.summary.ahead, 0);

        // Clone into work_b, push v3 from work_b, pull in work_a
        let clone_out = hidden_command("git")
            .current_dir(&base)
            .args(["clone", &bare_str, "work_b"])
            .output()
            .expect("clone");
        assert!(clone_out.status.success());
        git_config_identity(&work_b);
        fs::write(work_b.join("main.py"), "print('v3')\n").unwrap();
        git_commit_and_push(
            &work_b,
            "v3",
            false,
            true,
            Some(&branch),
            Some("origin"),
            true,
        )
        .expect("commit and push v3");

        git_pull(&work_a).expect("pull v3");
        assert_eq!(fs::read_to_string(work_a.join("main.py")).unwrap(), "print('v3')\n");

        // Stash push/pop + count
        fs::write(work_a.join("temp.txt"), "wip").unwrap();
        git_stash_push(&work_a, Some("wip")).expect("stash push");
        assert!(!work_a.join("temp.txt").exists());
        let snap_stashed = load_snapshot(&work_a, 10).unwrap();
        assert_eq!(snap_stashed.summary.stash_count, 1);
        git_stash_pop(&work_a).expect("stash pop");
        assert!(work_a.join("temp.txt").exists());
        let _ = fs::remove_file(work_a.join("temp.txt"));

        // Push v4 via sync from work_b and sync work_a
        fs::write(work_b.join("main.py"), "print('v4')\n").unwrap();
        git_commit_and_push(
            &work_b,
            "v4",
            false,
            true,
            Some(&branch),
            Some("origin"),
            true,
        )
        .expect("v4");
        git_sync(&work_a, Some(&branch), Some("origin"), true).expect("sync work_a");
        assert_eq!(fs::read_to_string(work_a.join("main.py")).unwrap(), "print('v4')\n");

        let _ = fs::remove_dir_all(&base);
    }
}
