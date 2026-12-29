use crate::actions::{
    git_commit, git_create_branch, git_discard_file, git_init, git_stage, git_stage_all,
    git_switch_branch, git_unstage, git_unstage_all,
};
use crate::diff::{
    binary_file_diff, compute_file_diff, compute_gutter_marks, too_large_file_diff,
};
use crate::repo::{
    discover_repo, head_blob_read, head_blob_text, index_blob_read, load_snapshot, normalize_path,
    rel_path_in_repo, worktree_blob_read, BlobRead,
};
use crossbeam_channel::{Receiver, Sender};
use ide_core::{GitChangeKind, GitCommand, GitEvent};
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

fn run_worker(cmd_rx: Receiver<GitCommand>, event_tx: Sender<GitEvent>, repaint: RepaintFn) {
    let mut workspace_root: Option<PathBuf> = None;
    let mut repo_root: Option<PathBuf> = None;
    let mut cached_head_id: Option<String> = None;
    let mut head_blob_cache: HashMap<PathBuf, Option<String>> = HashMap::new();
    let mut staged_added: HashSet<PathBuf> = HashSet::new();
    let mut untracked: HashSet<PathBuf> = HashSet::new();
    let mut pending_gutter: HashMap<u64, PendingGutter> = HashMap::new();
    let debounce = Duration::from_millis(GUTTER_DEBOUNCE_MS);

    let emit = |event: GitEvent| {
        let _ = event_tx.send(event);
        repaint();
    };

    let refresh_snapshot = |workspace_root: &Option<PathBuf>,
                            repo_root: &mut Option<PathBuf>,
                            cached_head_id: &mut Option<String>,
                            head_blob_cache: &mut HashMap<PathBuf, Option<String>>,
                            staged_added: &mut HashSet<PathBuf>,
                            untracked: &mut HashSet<PathBuf>| {
        let Some(ws) = workspace_root.as_deref() else {
            *repo_root = None;
            *cached_head_id = None;
            head_blob_cache.clear();
            staged_added.clear();
            untracked.clear();
            emit(GitEvent::SnapshotUpdated(None));
            return;
        };

        let discovered = discover_repo(ws);
        let snap = discovered
            .as_deref()
            .and_then(|root| load_snapshot(root, RECENT_COMMIT_LIMIT));

        match snap {
            Some(s) => {
                let new_head = s.summary.head_short_id.clone();
                if *repo_root != Some(s.summary.repo_root.clone()) || *cached_head_id != new_head {
                    head_blob_cache.clear();
                }
                *repo_root = Some(s.summary.repo_root.clone());
                *cached_head_id = new_head;
                staged_added.clear();
                untracked.clear();
                for st in &s.statuses {
                    let norm = normalize_path(&st.abs_path);
                    if st.staged == Some(GitChangeKind::Added) {
                        staged_added.insert(norm.clone());
                    }
                    if st.unstaged == Some(GitChangeKind::Untracked) {
                        untracked.insert(norm);
                    }
                }
                emit(GitEvent::SnapshotUpdated(Some(s)));
            }
            None => {
                *repo_root = None;
                *cached_head_id = None;
                head_blob_cache.clear();
                staged_added.clear();
                untracked.clear();
                emit(GitEvent::SnapshotUpdated(None));
            }
        }
    };

    let flush_gutter = |doc_id: u64,
                        item: PendingGutter,
                        repo_root: &Option<PathBuf>,
                        head_blob_cache: &mut HashMap<PathBuf, Option<String>>,
                        staged_added: &HashSet<PathBuf>,
                        untracked: &HashSet<PathBuf>| {
        let Some(root) = repo_root.as_deref() else {
            emit(GitEvent::GutterDiffUpdated {
                doc_id,
                version: item.version,
                marks: Vec::new(),
            });
            return;
        };
        let norm = normalize_path(&item.path);
        if rel_path_in_repo(root, &norm).is_none() || untracked.contains(&norm) {
            emit(GitEvent::GutterDiffUpdated {
                doc_id,
                version: item.version,
                marks: Vec::new(),
            });
            return;
        }
        let marks = if staged_added.contains(&norm) {
            compute_gutter_marks("", &item.content)
        } else {
            let base = head_blob_cache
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
                        flush_gutter(
                            doc_id,
                            item,
                            &repo_root,
                            &mut head_blob_cache,
                            &staged_added,
                            &untracked,
                        );
                    }
                }
                continue;
            }
            WorkerTick::Cmd(cmd) => cmd,
        };

        match cmd {
            GitCommand::SetWorkspace(path) => {
                workspace_root = Some(normalize_path(&path));
                pending_gutter.clear();
                head_blob_cache.clear();
                refresh_snapshot(
                    &workspace_root,
                    &mut repo_root,
                    &mut cached_head_id,
                    &mut head_blob_cache,
                    &mut staged_added,
                    &mut untracked,
                );
            }
            GitCommand::Refresh => {
                head_blob_cache.clear();
                refresh_snapshot(
                    &workspace_root,
                    &mut repo_root,
                    &mut cached_head_id,
                    &mut head_blob_cache,
                    &mut staged_added,
                    &mut untracked,
                );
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
                let Some(root) = repo_root.as_deref() else {
                    continue;
                };
                let diff = load_file_diff(root, &rel_path, staged, &untracked);
                emit(GitEvent::FileDiffLoaded {
                    rel_path,
                    staged,
                    diff,
                });
            }
            GitCommand::InitRepo => {
                let Some(ws) = workspace_root.as_deref() else {
                    continue;
                };
                match git_init(ws) {
                    Ok(message) => {
                        emit(GitEvent::ActionResult {
                            ok: true,
                            message,
                            discarded_path: None,
                        });
                    }
                    Err(message) => emit(GitEvent::ActionResult {
                        ok: false,
                        message,
                        discarded_path: None,
                    }),
                }
                refresh_snapshot(
                    &workspace_root,
                    &mut repo_root,
                    &mut cached_head_id,
                    &mut head_blob_cache,
                    &mut staged_added,
                    &mut untracked,
                );
            }
            GitCommand::Stage(paths) => {
                if let Some(root) = repo_root.as_deref() {
                    send_action_res(&emit, git_stage(root, &paths));
                    refresh_snapshot(
                        &workspace_root,
                        &mut repo_root,
                        &mut cached_head_id,
                        &mut head_blob_cache,
                        &mut staged_added,
                        &mut untracked,
                    );
                }
            }
            GitCommand::StageAll => {
                if let Some(root) = repo_root.as_deref() {
                    send_action_res(&emit, git_stage_all(root));
                    refresh_snapshot(
                        &workspace_root,
                        &mut repo_root,
                        &mut cached_head_id,
                        &mut head_blob_cache,
                        &mut staged_added,
                        &mut untracked,
                    );
                }
            }
            GitCommand::Unstage(paths) => {
                if let Some(root) = repo_root.as_deref() {
                    send_action_res(&emit, git_unstage(root, &paths));
                    refresh_snapshot(
                        &workspace_root,
                        &mut repo_root,
                        &mut cached_head_id,
                        &mut head_blob_cache,
                        &mut staged_added,
                        &mut untracked,
                    );
                }
            }
            GitCommand::UnstageAll => {
                if let Some(root) = repo_root.as_deref() {
                    send_action_res(&emit, git_unstage_all(root));
                    refresh_snapshot(
                        &workspace_root,
                        &mut repo_root,
                        &mut cached_head_id,
                        &mut head_blob_cache,
                        &mut staged_added,
                        &mut untracked,
                    );
                }
            }
            GitCommand::Discard {
                rel_path,
                is_untracked,
            } => {
                if let Some(root) = repo_root.as_deref() {
                    match git_discard_file(root, &rel_path, is_untracked) {
                        Ok(full_path) => {
                            emit(GitEvent::ActionResult {
                                ok: true,
                                message: format!("Discarded changes in {rel_path}"),
                                discarded_path: Some(full_path),
                            });
                        }
                        Err(message) => {
                            emit(GitEvent::ActionResult {
                                ok: false,
                                message,
                                discarded_path: None,
                            });
                        }
                    }
                    head_blob_cache.clear();
                    refresh_snapshot(
                        &workspace_root,
                        &mut repo_root,
                        &mut cached_head_id,
                        &mut head_blob_cache,
                        &mut staged_added,
                        &mut untracked,
                    );
                }
            }
            GitCommand::Commit(msg) => {
                if let Some(root) = repo_root.as_deref() {
                    send_action_res(&emit, git_commit(root, &msg));
                    head_blob_cache.clear();
                    refresh_snapshot(
                        &workspace_root,
                        &mut repo_root,
                        &mut cached_head_id,
                        &mut head_blob_cache,
                        &mut staged_added,
                        &mut untracked,
                    );
                }
            }
            GitCommand::SwitchBranch(branch) => {
                if let Some(root) = repo_root.as_deref() {
                    send_action_res(&emit, git_switch_branch(root, &branch));
                    head_blob_cache.clear();
                    refresh_snapshot(
                        &workspace_root,
                        &mut repo_root,
                        &mut cached_head_id,
                        &mut head_blob_cache,
                        &mut staged_added,
                        &mut untracked,
                    );
                }
            }
            GitCommand::CreateBranch(branch) => {
                if let Some(root) = repo_root.as_deref() {
                    send_action_res(&emit, git_create_branch(root, &branch));
                    head_blob_cache.clear();
                    refresh_snapshot(
                        &workspace_root,
                        &mut repo_root,
                        &mut cached_head_id,
                        &mut head_blob_cache,
                        &mut staged_added,
                        &mut untracked,
                    );
                }
            }
            GitCommand::Shutdown => break,
        }
    }
}

fn send_action_res(emit: &impl Fn(GitEvent), result: Result<String, String>) {
    match result {
        Ok(message) => emit(GitEvent::ActionResult {
            ok: true,
            message,
            discarded_path: None,
        }),
        Err(message) => emit(GitEvent::ActionResult {
            ok: false,
            message,
            discarded_path: None,
        }),
    }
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
