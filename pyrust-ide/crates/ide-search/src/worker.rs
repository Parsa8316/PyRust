use crate::engine::search_workspace;
use crate::replace::replace_files_on_disk;
use crate::types::{SearchOptions, SearchSummary};
use crossbeam_channel::{unbounded, Receiver, RecvTimeoutError, Sender};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const SEARCH_DEBOUNCE: Duration = Duration::from_millis(140);

pub type RepaintFn = Arc<dyn Fn() + Send + Sync>;

pub enum SearchCommand {
    Search {
        request_id: u64,
        workspace: PathBuf,
        options: SearchOptions,
        open_buffers: HashMap<PathBuf, String>,
    },
    ReplaceOnDisk {
        workspace: PathBuf,
        target_files: Vec<PathBuf>,
        options: SearchOptions,
        replacement: String,
        skip_open_paths: HashSet<PathBuf>,
    },
    Cancel,
    Shutdown,
}

pub enum SearchEvent {
    Searching {
        request_id: u64,
    },
    Results(SearchSummary),
    ReplaceFinished {
        files_changed: usize,
        replacements: usize,
        errors: Vec<String>,
    },
}

struct PendingSearch {
    request_id: u64,
    workspace: PathBuf,
    options: SearchOptions,
    open_buffers: HashMap<PathBuf, String>,
    deadline: Instant,
}

/// Event-driven background worker for project-wide search and disk replacement.
/// Blocks on channel receive when idle (0% CPU).
pub struct SearchWorker {
    cmd_tx: Sender<SearchCommand>,
    event_rx: Receiver<SearchEvent>,
    latest_request_id: Arc<AtomicU64>,
}

impl SearchWorker {
    pub fn spawn(repaint: RepaintFn) -> Self {
        let (cmd_tx, cmd_rx) = unbounded::<SearchCommand>();
        let (event_tx, event_rx) = unbounded::<SearchEvent>();
        let latest_request_id = Arc::new(AtomicU64::new(0));
        let latest_worker = Arc::clone(&latest_request_id);

        let _ = thread::Builder::new()
            .name("ide-search-worker".to_owned())
            .spawn(move || {
                let mut pending: Option<PendingSearch> = None;

                loop {
                    let next_cmd = if let Some(ref pend) = pending {
                        let wait = pend.deadline.saturating_duration_since(Instant::now());
                        match cmd_rx.recv_timeout(wait) {
                            Ok(cmd) => Some(cmd),
                            Err(RecvTimeoutError::Timeout) => None,
                            Err(RecvTimeoutError::Disconnected) => break,
                        }
                    } else {
                        match cmd_rx.recv() {
                            Ok(cmd) => Some(cmd),
                            Err(_) => break,
                        }
                    };

                    if let Some(cmd) = next_cmd {
                        match cmd {
                            SearchCommand::Search {
                                request_id,
                                workspace,
                                options,
                                open_buffers,
                            } => {
                                pending = Some(PendingSearch {
                                    request_id,
                                    workspace,
                                    options,
                                    open_buffers,
                                    deadline: Instant::now() + SEARCH_DEBOUNCE,
                                });
                            }
                            SearchCommand::ReplaceOnDisk {
                                workspace: _,
                                target_files,
                                options,
                                replacement,
                                skip_open_paths,
                            } => {
                                let report = replace_files_on_disk(
                                    &target_files,
                                    &options,
                                    &replacement,
                                    &skip_open_paths,
                                );
                                let _ = event_tx.send(SearchEvent::ReplaceFinished {
                                    files_changed: report.files_changed,
                                    replacements: report.replacements,
                                    errors: report.errors,
                                });
                                repaint();
                            }
                            SearchCommand::Cancel => {
                                pending = None;
                            }
                            SearchCommand::Shutdown => break,
                        }
                        continue;
                    }

                    // Debounce deadline elapsed; execute the latest pending search.
                    if let Some(job) = pending.take() {
                        if latest_worker.load(Ordering::Acquire) != job.request_id {
                            continue;
                        }
                        let _ = event_tx.send(SearchEvent::Searching {
                            request_id: job.request_id,
                        });
                        repaint();
                        let summary = search_workspace(
                            job.request_id,
                            &job.workspace,
                            &job.options,
                            &job.open_buffers,
                            Arc::clone(&latest_worker),
                        );
                        if latest_worker.load(Ordering::Acquire) == job.request_id {
                            let _ = event_tx.send(SearchEvent::Results(summary));
                            repaint();
                        }
                    }
                }
            });

        Self {
            cmd_tx,
            event_rx,
            latest_request_id,
        }
    }

    pub fn send(&self, cmd: SearchCommand) {
        match &cmd {
            SearchCommand::Search { request_id, .. } => {
                self.latest_request_id.store(*request_id, Ordering::Release);
            }
            SearchCommand::Cancel | SearchCommand::Shutdown => {
                self.latest_request_id.fetch_add(1, Ordering::Release);
            }
            SearchCommand::ReplaceOnDisk { .. } => {}
        }
        let _ = self.cmd_tx.send(cmd);
    }

    pub fn try_recv(&self) -> Result<SearchEvent, crossbeam_channel::TryRecvError> {
        self.event_rx.try_recv()
    }
}
