use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GitChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Untracked,
}

impl GitChangeKind {
    pub fn badge(self) -> &'static str {
        match self {
            Self::Added => "A",
            Self::Modified => "M",
            Self::Deleted => "D",
            Self::Renamed => "R",
            Self::Untracked => "U",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitFileStatus {
    /// Normalized forward-slash path relative to `repo_root`.
    pub rel_path: String,
    pub abs_path: PathBuf,
    pub staged: Option<GitChangeKind>,
    pub unstaged: Option<GitChangeKind>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitRepoSummary {
    pub repo_root: PathBuf,
    /// Active branch name (or detached `HEAD @ <short_id>`).
    pub branch_name: Option<String>,
    pub head_short_id: Option<String>,
    pub is_detached: bool,
    pub local_branches: Vec<String>,
    pub remote_name: Option<String>,
    pub remote_url: Option<String>,
    pub github_web_url: Option<String>,
    pub upstream_branch: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub has_commits: bool,
    pub stash_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GhAuthStatus {
    Authenticated { username: Option<String> },
    NotLoggedIn(String),
    NotInstalled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCommitEntry {
    pub short_id: String,
    pub summary: String,
    pub author: String,
    pub timestamp_str: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitSnapshot {
    pub summary: GitRepoSummary,
    pub statuses: Vec<GitFileStatus>,
    pub recent_commits: Vec<GitCommitEntry>,
}

impl GitSnapshot {
    pub fn total_changes(&self) -> usize {
        self.statuses.len()
    }

    pub fn is_dirty(&self) -> bool {
        !self.statuses.is_empty()
    }

    pub fn has_staged_changes(&self) -> bool {
        self.statuses.iter().any(|s| s.staged.is_some())
    }

    pub fn has_unstaged_changes(&self) -> bool {
        self.statuses.iter().any(|s| s.unstaged.is_some())
    }
}

/// Compact 0-based line diff mark for rendering on the editor gutter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GutterDiffMark {
    /// Newly inserted lines in `[start_line, end_line)`.
    Added { start_line: usize, end_line: usize },
    /// Modified lines in `[start_line, end_line)`.
    Modified { start_line: usize, end_line: usize },
    /// Lines deleted immediately after `line` (or before line 0 if `before_first`).
    DeletedAfter { line: usize, before_first: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Context,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    /// 1-based line number in the old side.
    pub old_line: Option<u32>,
    /// 1-based line number in the new side.
    pub new_line: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffHunk {
    pub header: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiff {
    pub rel_path: String,
    pub staged: bool,
    pub is_binary: bool,
    pub too_large: bool,
    pub truncated: bool,
    pub hunks: Vec<DiffHunk>,
}

/// Commands sent from UI thread to the background `GitWorker`.
#[derive(Debug)]
pub enum GitCommand {
    SetWorkspace(PathBuf),
    Refresh,
    ComputeGutterDiff {
        doc_id: u64,
        version: u64,
        path: PathBuf,
        content: String,
    },
    LoadFileDiff {
        rel_path: String,
        staged: bool,
    },
    Stage(Vec<String>),
    StageAll,
    Unstage(Vec<String>),
    UnstageAll,
    Discard {
        rel_path: String,
        is_untracked: bool,
    },
    Commit {
        message: String,
        amend: bool,
        stage_all: bool,
    },
    CommitAndPush {
        message: String,
        amend: bool,
        stage_all: bool,
    },
    Fetch,
    Pull,
    Push,
    Sync,
    StashPush(Option<String>),
    StashPop,
    AddRemote {
        name: String,
        url: String,
    },
    CheckGhStatus,
    PublishToGitHub {
        repo_name: String,
        description: String,
        is_private: bool,
        initial_commit_if_empty: bool,
    },
    SwitchBranch(String),
    CreateBranch(String),
    InitRepo,
    Shutdown,
}

/// Events sent from the background `GitWorker` back to UI.
#[derive(Debug)]
pub enum GitEvent {
    SnapshotUpdated(Option<GitSnapshot>),
    GutterDiffUpdated {
        doc_id: u64,
        version: u64,
        marks: Vec<GutterDiffMark>,
    },
    FileDiffLoaded {
        rel_path: String,
        staged: bool,
        diff: FileDiff,
    },
    ActionStarted(String),
    GhStatusChecked(GhAuthStatus),
    ActionResult {
        ok: bool,
        message: String,
        detail: Option<String>,
        discarded_path: Option<PathBuf>,
        working_tree_changed: bool,
    },
}
