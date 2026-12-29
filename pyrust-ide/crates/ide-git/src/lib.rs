mod actions;
mod diff;
mod repo;
mod worker;

pub use actions::{
    git_commit, git_create_branch, git_discard_file, git_init, git_stage, git_stage_all,
    git_switch_branch, git_unstage, git_unstage_all,
};
pub use diff::{compute_file_diff, compute_gutter_marks, normalize_newlines};
pub use ide_core::{
    DiffHunk, DiffLine, DiffLineKind, FileDiff, GitChangeKind, GitCommand, GitCommitEntry,
    GitEvent, GitFileStatus, GitRepoSummary, GitSnapshot, GutterDiffMark,
};
pub use repo::{
    discover_repo, head_blob_text, load_snapshot, normalize_path, recent_commits, rel_path_in_repo,
};
pub use worker::{GitWorker, RepaintFn};

#[cfg(test)]
mod tests {
    use super::actions::{git_commit, git_init, git_stage, hidden_command};
    use super::diff::{compute_file_diff, compute_gutter_marks};
    use super::repo::{discover_repo, head_blob_text, load_snapshot, recent_commits};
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

        let app_py = dir.join("app.py");
        fs::write(&app_py, "line1\nline2\nline3\n").unwrap();
        git_stage(&dir, &["app.py".to_owned()]).expect("stage app.py");
        git_commit(&dir, "Initial commit").expect("initial commit");

        // Nested workspace discovery
        let nested = dir.join("sub");
        fs::create_dir_all(&nested).unwrap();
        let discovered = discover_repo(&nested).expect("should discover repo root");
        assert_eq!(
            discovered.file_name(),
            dir.file_name(),
            "discovered root should match temp repo"
        );

        // Modify tracked file + stage a new file + add untracked file
        fs::write(&app_py, "line1\nCHANGED\nline3\nadded\n").unwrap();
        let staged_py = dir.join("staged.py");
        fs::write(&staged_py, "print('staged')\n").unwrap();
        git_stage(&dir, &["staged.py".to_owned()]).expect("stage staged.py");
        let untracked_py = dir.join("scratch.py");
        fs::write(&untracked_py, "print('new')\n").unwrap();

        let snap = load_snapshot(&dir, 50).expect("load snapshot");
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

        // HEAD blob lookup & gutter marks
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

        // Commit log walk via gix
        let log = recent_commits(&dir, 50);
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].summary, "Initial commit");
        assert_eq!(log[0].author, "PyRust Test");
        assert!(!log[0].short_id.is_empty());
        assert!(!log[0].timestamp_str.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
