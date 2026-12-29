use crate::actions::{
    git_add_remote, git_commit_and_push, git_commit_ext, git_create_branch, git_discard_file,
    git_fetch, git_init, git_pull, git_push, git_stage, git_stage_all, git_stash_pop,
    git_stash_push, git_switch_branch, git_sync, git_unstage, git_unstage_all, probe_gh_status,
    publish_to_github,
};
use crate::diff::{
    binary_file_diff, compute_file_diff, compute_gutter_marks, too_large_file_diff,
};
use crate::repo::{
    discover_repo, head_blob_read, head_blob_text, index_blob_read, load_snapshot, normalize_path,
    rel_path_in_repo, worktree_blob_read, BlobRead,
};
use crossbeam_channel::{Receiver, Sender};
use ide_core::{GitChangeKind, GitCommand, GitEvent, GitRepoSummary};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

pub type RepaintFn = Arc<dyn Fn() + Send + Sync>;

const GUTTER_DEBOUNCE_MS: u64 = 200;
const RECENT_COMMIT_LIMIT: usize = 50;

pub struct GitWorker {
    cmd_tx: Sender<GitCommand>,
    event_rx: Receiver<GitEvent>,
}

impl GitWorker {
    pub fn spawn(repaint: RepaintFn) -> Self {
        let (cmd_tx, cmd_rx) = crossbeam_channel::unbounded::<GitCommand>();
        let (event_tx, event_rx) = crossbeam_channel::unbounded::<GitEvent>();

        thread::Builder::new()
            .name("ide-git".into())
            .spawn(move || run_worker(cmd_rx, event_tx, repaint))
            .expect("failed to spawn ide-git worker thread");

        Self { cmd_tx, event_rx }
    }

    pub fn send(&self, cmd: GitCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    pub fn try_recv(&self) -> Result<GitEvent, crossbeam_channel::TryRecvError> {
        self.event_rx.try_recv()
    }
}

struct PendingGutter {
    version: u64,
    path: PathBuf,
    content: String,
    deadline: Instant,
}

enum WorkerTick {
    Cmd(GitCommand),
    FlushDue,
    Closed,
}

struct WorkerState {
    workspace_root: Option<PathBuf>,
    repo_root: Option<PathBuf>,
    last_summary: Option<GitRepoSummary>,
    head_blob_cache: HashMap<PathBuf, Option<String>>,
    staged_added: HashSet<PathBuf>,
    untracked: HashSet<PathBuf>,
}

impl WorkerState {
    fn new() -> Self {
        Self {
            workspace_root: None,
            repo_root: None,
            last_summary: None,
            head_blob_cache: HashMap::new(),
            staged_added: HashSet::new(),
            untracked: HashSet::new(),
        }
    }

    fn refresh(&mut self, emit: &impl Fn(GitEvent)) {
        let Some(ws) = self.workspace_root.as_deref() else {
            self.clear();
            emit(GitEvent::SnapshotUpdated(None));
            return;
        };
        let discovered = discover_repo(ws);
        let snap = discovered
            .as_deref()
            .and_then(|root| load_snapshot(root, RECENT_COMMIT_LIMIT));
        match snap {
            Some(s) => {
                let head_changed = self
                    .last_summary
                    .as_ref()
                    .is_none_or(|prev| {
                        prev.repo_root != s.summary.repo_root
                            || prev.head_short_id != s.summary.head_short_id
                    });
                if head_changed {
                    self.head_blob_cache.clear();
                }
                self.repo_root = Some(s.summary.repo_root.clone());
                self.last_summary = Some(s.summary.clone());
                self.staged_added.clear();
                self.untracked.clear();
                for st in &s.statuses {
                    let norm = normalize_path(&st.abs_path);
                    if st.staged == Some(GitChangeKind::Added) {
                        self.staged_added.insert(norm.clone());
                    }
                    if st.unstaged == Some(GitChangeKind::Untracked) {
                        self.untracked.insert(norm);
                    }
                }
                emit(GitEvent::SnapshotUpdated(Some(s)));
            }
            None => {
                self.clear();
                emit(GitEvent::SnapshotUpdated(None));
            }
        }
    }

    fn clear(&mut self) {
        self.repo_root = None;
        self.last_summary = None;
        self.head_blob_cache.clear();
        self.staged_added.clear();
        self.untracked.clear();
    }

    fn branch_remote_ctx(&self) -> (Option<String>, Option<String>, bool, bool) {
        match &self.last_summary {
            Some(s) => (
                (!s.is_detached).then(|| s.branch_name.clone()).flatten(),
                s.remote_name.clone(),
                s.upstream_branch.is_some(),
                s.has_commits,
            ),
            None => (None, None, false, false),
        }
    }
}

fn run_worker(cmd_rx: Receiver<GitCommand>, event_tx: Sender<GitEvent>, repaint: RepaintFn) {
    let mut state = WorkerState::new();
    let mut pending_gutter: HashMap<u64, PendingGutter> = HashMap::new();
    let debounce = Duration::from_millis(GUTTER_DEBOUNCE_MS);

    let emit = |event: GitEvent| {
        let _ = event_tx.send(event);
        repaint();
    };

    let flush_gutter = |doc_id: u64, item: PendingGutter, state: &mut WorkerState| {
        let Some(root) = state.repo_root.as_deref() else {
            emit(GitEvent::GutterDiffUpdated {
                doc_id,
                version: item.version,
                marks: Vec::new(),
            });
            return;
        };
        let norm = normalize_path(&item.path);
        if rel_path_in_repo(root, &norm).is_none() || state.untracked.contains(&norm) {
            emit(GitEvent::GutterDiffUpdated {
                doc_id,
                version: item.version,
                marks: Vec::new(),
            });
            return;
        }
        let marks = if state.staged_added.contains(&norm) {
            compute_gutter_marks("", &item.content)
        } else {
            let base = state
                .head_blob_cache
                .entry(norm.clone())
                .or_insert_with(|| head_blob_text(root, &norm));
            match base.as_deref() {
                Some(old_text) => compute_gutter_marks(old_text, &item.content),
                None => Vec::new(),
            }
        };
        emit(GitEvent::GutterDiffUpdated {
            doc_id,
            version: item.version,
            marks,
        });
    };

    loop {
        let tick = if let Some(earliest) = pending_gutter.values().map(|p| p.deadline).min() {
            let wait = earliest.saturating_duration_since(Instant::now());
            crossbeam_channel::select! {
                recv(cmd_rx) -> msg => match msg {
                    Ok(cmd) => WorkerTick::Cmd(cmd),
                    Err(_) => WorkerTick::Closed,
                },
                default(wait) => WorkerTick::FlushDue,
            }
        } else {
            match cmd_rx.recv() {
                Ok(cmd) => WorkerTick::Cmd(cmd),
                Err(_) => WorkerTick::Closed,
            }
        };

        let cmd = match tick {
            WorkerTick::Closed => break,
            WorkerTick::FlushDue => {
                let now = Instant::now();
                let due_ids: Vec<u64> = pending_gutter
                    .iter()
                    .filter(|(_, p)| p.deadline <= now)
                    .map(|(&id, _)| id)
                    .collect();
                for doc_id in due_ids {
                    if let Some(item) = pending_gutter.remove(&doc_id) {
                        flush_gutter(doc_id, item, &mut state);
                    }
                }
                continue;
            }
            WorkerTick::Cmd(cmd) => cmd,
        };

        match cmd {
            GitCommand::SetWorkspace(path) => {
                state.workspace_root = Some(normalize_path(&path));
                pending_gutter.clear();
                state.head_blob_cache.clear();
                state.refresh(&emit);
            }
            GitCommand::Refresh => {
                state.head_blob_cache.clear();
                state.refresh(&emit);
            }
            GitCommand::ComputeGutterDiff {
                doc_id,
                version,
                path,
                content,
            } => {
                pending_gutter.insert(
                    doc_id,
                    PendingGutter {
                        version,
                        path,
                        content,
                        deadline: Instant::now() + debounce,
                    },
                );
            }
            GitCommand::LoadFileDiff { rel_path, staged } => {
                if let Some(root) = state.repo_root.as_deref() {
                    let diff = load_file_diff(root, &rel_path, staged, &state.untracked);
                    emit(GitEvent::FileDiffLoaded {
                        rel_path,
                        staged,
                        diff,
                    });
                }
            }
            GitCommand::InitRepo => {
                if let Some(ws) = state.workspace_root.as_deref() {
                    emit(GitEvent::ActionStarted("Initializing Git repository...".to_owned()));
                    send_action_res(&emit, git_init(ws), false);
                    state.refresh(&emit);
                }
            }
            GitCommand::Stage(paths) => {
                if let Some(root) = state.repo_root.as_deref() {
                    send_action_res(&emit, git_stage(root, &paths), false);
                    state.refresh(&emit);
                }
            }
            GitCommand::StageAll => {
                if let Some(root) = state.repo_root.as_deref() {
                    send_action_res(&emit, git_stage_all(root), false);
                    state.refresh(&emit);
                }
            }
            GitCommand::Unstage(paths) => {
                if let Some(root) = state.repo_root.as_deref() {
                    send_action_res(&emit, git_unstage(root, &paths), false);
                    state.refresh(&emit);
                }
            }
            GitCommand::UnstageAll => {
                if let Some(root) = state.repo_root.as_deref() {
                    send_action_res(&emit, git_unstage_all(root), false);
                    state.refresh(&emit);
                }
            }
            GitCommand::Discard {
                rel_path,
                is_untracked,
            } => {
                if let Some(root) = state.repo_root.as_deref() {
                    match git_discard_file(root, &rel_path, is_untracked) {
                        Ok(full_path) => emit(GitEvent::ActionResult {
                            ok: true,
                            message: format!("Discarded changes in {rel_path}"),
                            detail: None,
                            discarded_path: Some(full_path),
                            working_tree_changed: false,
                        }),
                        Err(err) => send_err(&emit, err),
                    }
                    state.head_blob_cache.clear();
                    state.refresh(&emit);
                }
            }
            GitCommand::Commit {
                message,
                amend,
                stage_all,
            } => {
                if let Some(root) = state.repo_root.as_deref() {
                    emit(GitEvent::ActionStarted("Committing changes...".to_owned()));
                    send_action_res(
                        &emit,
                        git_commit_ext(root, &message, amend, stage_all),
                        false,
                    );
                    state.head_blob_cache.clear();
                    state.refresh(&emit);
                }
            }
            GitCommand::CommitAndPush {
                message,
                amend,
                stage_all,
            } => {
                if let Some(root) = state.repo_root.as_deref() {
                    let (branch, remote, has_upstream, _) = state.branch_remote_ctx();
                    emit(GitEvent::ActionStarted("Committing & pushing...".to_owned()));
                    let res = git_commit_and_push(
                        root,
                        &message,
                        amend,
                        stage_all,
                        branch.as_deref(),
                        remote.as_deref(),
                        has_upstream,
                    );
                    send_action_res(&emit, res, false);
                    state.head_blob_cache.clear();
                    state.refresh(&emit);
                }
            }
            GitCommand::Fetch => {
                if let Some(root) = state.repo_root.as_deref() {
                    let remote_lbl = state
                        .last_summary
                        .as_ref()
                        .and_then(|s| s.remote_name.as_deref())
                        .unwrap_or("remote");
                    emit(GitEvent::ActionStarted(format!("Fetching from {remote_lbl}...")));
                    send_action_res(&emit, git_fetch(root), false);
                    state.refresh(&emit);
                }
            }
            GitCommand::Pull => {
                if let Some(root) = state.repo_root.as_deref() {
                    emit(GitEvent::ActionStarted("Pulling latest changes...".to_owned()));
                    send_action_res(&emit, git_pull(root), true);
                    state.head_blob_cache.clear();
                    state.refresh(&emit);
                }
            }
            GitCommand::Push => {
                if let Some(root) = state.repo_root.as_deref() {
                    let (branch, remote, has_upstream, _) = state.branch_remote_ctx();
                    let remote_lbl = remote.as_deref().unwrap_or("origin");
                    emit(GitEvent::ActionStarted(format!("Pushing to {remote_lbl}...")));
                    send_action_res(
                        &emit,
                        git_push(root, branch.as_deref(), remote.as_deref(), has_upstream),
                        false,
                    );
                    state.refresh(&emit);
                }
            }
            GitCommand::Sync => {
                if let Some(root) = state.repo_root.as_deref() {
                    let (branch, remote, has_upstream, _) = state.branch_remote_ctx();
                    let remote_lbl = remote.as_deref().unwrap_or("origin");
                    emit(GitEvent::ActionStarted(format!("Syncing with {remote_lbl}...")));
                    send_action_res(
                        &emit,
                        git_sync(root, branch.as_deref(), remote.as_deref(), has_upstream),
                        true,
                    );
                    state.head_blob_cache.clear();
                    state.refresh(&emit);
                }
            }
            GitCommand::StashPush(msg) => {
                if let Some(root) = state.repo_root.as_deref() {
                    emit(GitEvent::ActionStarted("Stashing changes...".to_owned()));
                    send_action_res(&emit, git_stash_push(root, msg.as_deref()), true);
                    state.head_blob_cache.clear();
                    state.refresh(&emit);
                }
            }
            GitCommand::StashPop => {
                if let Some(root) = state.repo_root.as_deref() {
                    emit(GitEvent::ActionStarted("Popping stash...".to_owned()));
                    send_action_res(&emit, git_stash_pop(root), true);
                    state.head_blob_cache.clear();
                    state.refresh(&emit);
                }
            }
            GitCommand::AddRemote { name, url } => {
                if let Some(root) = state.repo_root.as_deref() {
                    emit(GitEvent::ActionStarted(format!("Configuring remote '{name}'...")));
                    send_action_res(&emit, git_add_remote(root, &name, &url), false);
                    state.refresh(&emit);
                }
            }
            GitCommand::CheckGhStatus => {
                emit(GitEvent::GhStatusChecked(probe_gh_status()));
            }
            GitCommand::PublishToGitHub {
                repo_name,
                description,
                is_private,
                initial_commit_if_empty,
            } => {
                if let Some(root) = state.repo_root.as_deref() {
                    let (_, _, _, has_commits) = state.branch_remote_ctx();
                    emit(GitEvent::ActionStarted("Publishing to GitHub...".to_owned()));
                    let res = publish_to_github(
                        root,
                        &repo_name,
                        &description,
                        is_private,
                        initial_commit_if_empty,
                        has_commits,
                    );
                    send_action_res(&emit, res, false);
                    state.head_blob_cache.clear();
                    state.refresh(&emit);
                }
            }
            GitCommand::SwitchBranch(branch) => {
                if let Some(root) = state.repo_root.as_deref() {
                    emit(GitEvent::ActionStarted(format!("Switching to '{branch}'...")));
                    send_action_res(&emit, git_switch_branch(root, &branch), true);
                    state.head_blob_cache.clear();
                    state.refresh(&emit);
                }
            }
            GitCommand::CreateBranch(branch) => {
                if let Some(root) = state.repo_root.as_deref() {
                    emit(GitEvent::ActionStarted(format!("Creating branch '{branch}'...")));
                    send_action_res(&emit, git_create_branch(root, &branch), false);
                    state.head_blob_cache.clear();
                    state.refresh(&emit);
                }
            }
            GitCommand::Shutdown => break,
        }
    }
}

fn send_action_res(
    emit: &impl Fn(GitEvent),
    result: Result<String, String>,
    working_tree_changed: bool,
) {
    match result {
        Ok(message) => emit(GitEvent::ActionResult {
            ok: true,
            message,
            detail: None,
            discarded_path: None,
            working_tree_changed,
        }),
        Err(err) => send_err(emit, err),
    }
}

fn send_err(emit: &impl Fn(GitEvent), err: String) {
    let first_line = err
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("Git operation failed")
        .trim()
        .to_owned();
    let detail = err.contains('\n').then_some(err);
    emit(GitEvent::ActionResult {
        ok: false,
        message: first_line,
        detail,
        discarded_path: None,
        working_tree_changed: false,
    });
}

fn load_file_diff(
    repo_root: &Path,
    rel_path: &str,
    staged: bool,
    untracked: &HashSet<PathBuf>,
) -> ide_core::FileDiff {
    let abs = normalize_path(&repo_root.join(Path::new(rel_path)));
    let (old_blob, new_blob) = if staged {
        (
            head_blob_read(repo_root, rel_path),
            index_blob_read(repo_root, rel_path),
        )
    } else if untracked.contains(&abs) {
        (BlobRead::Missing, worktree_blob_read(repo_root, rel_path))
    } else {
        let base = match index_blob_read(repo_root, rel_path) {
            BlobRead::Missing => head_blob_read(repo_root, rel_path),
            other => other,
        };
        (base, worktree_blob_read(repo_root, rel_path))
    };

    if matches!(old_blob, BlobRead::Binary) || matches!(new_blob, BlobRead::Binary) {
        return binary_file_diff(rel_path, staged);
    }
    if matches!(old_blob, BlobRead::TooLarge) || matches!(new_blob, BlobRead::TooLarge) {
        return too_large_file_diff(rel_path, staged);
    }
    let old_text = match old_blob {
        BlobRead::Text(t) => t,
        _ => String::new(),
    };
    let new_text = match new_blob {
        BlobRead::Text(t) => t,
        _ => String::new(),
    };
    compute_file_diff(rel_path, staged, &old_text, &new_text)
}
