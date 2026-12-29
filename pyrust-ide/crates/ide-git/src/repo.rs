use crate::diff::{is_binary_bytes, MAX_DIFF_BYTES};
use gix::bstr::{BString, ByteSlice};
use gix::status::index_worktree::Item as IwItem;
use gix::status::{Item as StatusItem, UntrackedFiles};
use ide_core::{GitChangeKind, GitCommitEntry, GitFileStatus, GitRepoSummary, GitSnapshot};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub fn normalize_path(path: &Path) -> PathBuf {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = resolved.to_string_lossy();
    let stripped = if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        text.into_owned()
    };
    PathBuf::from(stripped)
}

pub fn discover_repo(workspace: &Path) -> Option<PathBuf> {
    let repo = gix::discover(workspace).ok()?;
    let workdir = repo.workdir()?;
    Some(normalize_path(workdir))
}

pub fn rel_path_in_repo(repo_root: &Path, abs_path: &Path) -> Option<String> {
    let norm_root = normalize_path(repo_root);
    let norm_file = normalize_path(abs_path);
    let rel = if let Ok(stripped) = norm_file.strip_prefix(&norm_root) {
        stripped.to_path_buf()
    } else {
        // Handle Windows drive-letter casing differences cleanly.
        let r_str = norm_root.to_string_lossy().replace('\\', "/");
        let f_str = norm_file.to_string_lossy().replace('\\', "/");
        let r_trim = r_str.trim_end_matches('/');
        if cfg!(windows) {
            if f_str.len() > r_trim.len()
                && f_str[..r_trim.len()].eq_ignore_ascii_case(r_trim)
                && f_str.as_bytes().get(r_trim.len()) == Some(&b'/')
            {
                return Some(f_str[r_trim.len() + 1..].to_owned());
            }
            return None;
        }
        return None;
    };

    let rel_str = rel.to_string_lossy().replace('\\', "/");
    (!rel_str.is_empty()).then_some(rel_str)
}

pub fn load_snapshot(repo_root: &Path, commit_limit: usize) -> Option<GitSnapshot> {
    let repo = gix::discover(repo_root).ok()?;
    let workdir = normalize_path(repo.workdir()?);

    let head_id_obj = repo.head_id().ok();
    let head_short_id = head_id_obj
        .as_ref()
        .map(|id| shorten_hex(&id.to_hex().to_string()));

    let (branch_name, is_detached) = match repo.head_name().ok().flatten() {
        Some(name) => (Some(name.shorten().to_string()), false),
        None => match head_short_id.as_deref() {
            Some(sha) => (Some(format!("HEAD @ {sha}")), true),
            None => (None, false),
        },
    };

    let mut local_branches = Vec::new();
    if let Ok(refs) = repo.references() {
        if let Ok(branches) = refs.local_branches() {
            for r in branches.flatten() {
                local_branches.push(r.name().shorten().to_string());
            }
        }
    }
    local_branches.sort();

    let mut map: BTreeMap<String, GitFileStatus> = BTreeMap::new();
    if let Ok(platform) = repo.status(gix::progress::Discard) {
        if let Ok(iter) = platform
            .untracked_files(UntrackedFiles::Files)
            .into_iter(Vec::<BString>::new())
        {
            for item in iter.flatten() {
                match item {
                    StatusItem::TreeIndex(change) => {
                        let rel = normalize_bstr_path(change.location().to_str_lossy().as_ref());
                        let kind = match change {
                            gix::diff::index::Change::Addition { .. } => GitChangeKind::Added,
                            gix::diff::index::Change::Deletion { .. } => GitChangeKind::Deleted,
                            gix::diff::index::Change::Modification { .. } => {
                                GitChangeKind::Modified
                            }
                            gix::diff::index::Change::Rewrite { .. } => GitChangeKind::Renamed,
                        };
                        let entry = map.entry(rel.clone()).or_insert_with(|| GitFileStatus {
                            abs_path: workdir.join(Path::new(&rel)),
                            rel_path: rel,
                            staged: None,
                            unstaged: None,
                        });
                        entry.staged = Some(kind);
                    }
                    StatusItem::IndexWorktree(iw_item) => {
                        let Some(summary) = iw_item.summary() else {
                            continue;
                        };
                        use gix::status::plumbing::index_as_worktree_with_renames::Summary;
                        let kind = match summary {
                            Summary::Added => GitChangeKind::Untracked,
                            Summary::Removed => GitChangeKind::Deleted,
                            Summary::Modified
                            | Summary::TypeChange
                            | Summary::Conflict
                            | Summary::IntentToAdd => GitChangeKind::Modified,
                            Summary::Renamed | Summary::Copied => GitChangeKind::Renamed,
                        };
                        let rel = match &iw_item {
                            IwItem::DirectoryContents { entry, .. } => {
                                normalize_bstr_path(entry.rela_path.to_str_lossy().as_ref())
                            }
                            _ => normalize_bstr_path(iw_item.rela_path().to_str_lossy().as_ref()),
                        };
                        let entry = map.entry(rel.clone()).or_insert_with(|| GitFileStatus {
                            abs_path: workdir.join(Path::new(&rel)),
                            rel_path: rel,
                            staged: None,
                            unstaged: None,
                        });
                        entry.unstaged = Some(kind);
                    }
                }
            }
        }
    }

    let recent_commits = load_recent_commits_from_repo(&repo, commit_limit);
    Some(GitSnapshot {
        summary: GitRepoSummary {
            repo_root: workdir,
            branch_name,
            head_short_id,
            is_detached,
            local_branches,
        },
        statuses: map.into_values().collect(),
        recent_commits,
    })
}

pub enum BlobRead {
    Text(String),
    Missing,
    Binary,
    TooLarge,
}

pub fn head_blob_text(repo_root: &Path, abs_path: &Path) -> Option<String> {
    let rel = rel_path_in_repo(repo_root, abs_path)?;
    match head_blob_read(repo_root, &rel) {
        BlobRead::Text(text) => Some(text),
        _ => None,
    }
}

pub fn head_blob_read(repo_root: &Path, rel_path: &str) -> BlobRead {
    let Ok(repo) = gix::discover(repo_root) else {
        return BlobRead::Missing;
    };
    let Ok(head_commit) = repo.head_commit() else {
        return BlobRead::Missing;
    };
    let Ok(tree) = head_commit.tree() else {
        return BlobRead::Missing;
    };
    let Ok(Some(entry)) = tree.lookup_entry_by_path(Path::new(rel_path)) else {
        return BlobRead::Missing;
    };
    if !entry.mode().is_blob() {
        return BlobRead::Missing;
    }
    let Ok(obj) = entry.object() else {
        return BlobRead::Missing;
    };
    bytes_to_blob_read(&obj.data)
}

pub fn index_blob_read(repo_root: &Path, rel_path: &str) -> BlobRead {
    let Ok(repo) = gix::discover(repo_root) else {
        return BlobRead::Missing;
    };
    let Ok(index) = repo.index() else {
        return BlobRead::Missing;
    };
    let target = normalize_bstr_path(rel_path);
    let Some(entry) = index.entry_by_path(target.as_bytes().as_bstr()) else {
        return BlobRead::Missing;
    };
    let Ok(obj) = repo.find_object(entry.id) else {
        return BlobRead::Missing;
    };
    bytes_to_blob_read(&obj.data)
}

pub fn worktree_blob_read(repo_root: &Path, rel_path: &str) -> BlobRead {
    let full = repo_root.join(Path::new(rel_path));
    let Ok(meta) = std::fs::metadata(&full) else {
        return BlobRead::Missing;
    };
    if !meta.is_file() {
        return BlobRead::Missing;
    }
    if meta.len() as usize > MAX_DIFF_BYTES {
        return BlobRead::TooLarge;
    }
    let Ok(bytes) = std::fs::read(&full) else {
        return BlobRead::Missing;
    };
    bytes_to_blob_read(&bytes)
}

pub fn recent_commits(repo_root: &Path, limit: usize) -> Vec<GitCommitEntry> {
    let Ok(repo) = gix::discover(repo_root) else {
        return Vec::new();
    };
    load_recent_commits_from_repo(&repo, limit)
}

fn load_recent_commits_from_repo(repo: &gix::Repository, limit: usize) -> Vec<GitCommitEntry> {
    let Ok(head_id) = repo.head_id() else {
        return Vec::new();
    };
    let Ok(walk) = repo.rev_walk([head_id.detach()]).all() else {
        return Vec::new();
    };

    let mut entries = Vec::new();
    for info_res in walk.take(limit) {
        let Ok(info) = info_res else {
            continue;
        };
        let Ok(commit) = info.object() else {
            continue;
        };
        let short_id = shorten_hex(&info.id.to_hex().to_string());
        let summary = commit
            .message_raw_sloppy()
            .lines()
            .next()
            .map(|l| l.to_str_lossy().trim().to_owned())
            .unwrap_or_default();
        let (author, timestamp_str) = match commit.author() {
            Ok(sig) => {
                let ts = sig
                    .time()
                    .map(|t| format_unix_utc(t.seconds))
                    .unwrap_or_default();
                (sig.name.to_str_lossy().into_owned(), ts)
            }
            Err(_) => (String::new(), String::new()),
        };
        entries.push(GitCommitEntry {
            short_id,
            summary,
            author,
            timestamp_str,
        });
    }
    entries
}

fn bytes_to_blob_read(data: &[u8]) -> BlobRead {
    if data.len() > MAX_DIFF_BYTES {
        return BlobRead::TooLarge;
    }
    if is_binary_bytes(data) {
        return BlobRead::Binary;
    }
    BlobRead::Text(String::from_utf8_lossy(data).into_owned())
}

fn shorten_hex(hex: &str) -> String {
    hex.chars().take(7).collect()
}

fn normalize_bstr_path(raw: &str) -> String {
    raw.replace('\\', "/")
}

/// Howard Hinnant civil-from-days UTC formatter (`YYYY-MM-DD HH:MM`), zero extra crates.
fn format_unix_utc(unix_seconds: i64) -> String {
    let days = unix_seconds.div_euclid(86_400);
    let secs_of_day = unix_seconds.rem_euclid(86_400);
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);

    format!("{year:04}-{m:02}-{d:02} {hour:02}:{minute:02}")
}
