use crate::types::{FileSearchResults, SearchMatch, SearchOptions, SearchSummary};
use grep_matcher::Matcher;
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{BinaryDetection, Searcher, SearcherBuilder, Sink, SinkMatch};
use ignore::overrides::OverrideBuilder;
use ignore::{WalkBuilder, WalkState};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const MAX_MATCHES: usize = 5_000;
pub const MAX_FILES: usize = 500;
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_LINE_PREVIEW_CHARS: usize = 300;

const IGNORED_DIRS: &[&str] = &[
    ".git",
    "__pycache__",
    ".venv",
    "venv",
    "env",
    "target",
    ".idea",
    ".vscode",
    "node_modules",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
    ".eggs",
];

const BINARY_EXTENSIONS: &[&str] = &[
    "pt",
    "pth",
    "onnx",
    "safetensors",
    "ckpt",
    "bin",
    "pkl",
    "pickle",
    "npy",
    "npz",
    "zip",
    "rar",
    "7z",
    "tar",
    "gz",
    "xz",
    "pdf",
    "docx",
    "doc",
    "xlsx",
    "xls",
    "pptx",
    "ppt",
    "png",
    "jpg",
    "jpeg",
    "gif",
    "webp",
    "bmp",
    "ico",
    "mp4",
    "mp3",
    "wav",
    "exe",
    "dll",
    "so",
    "dylib",
    "pyc",
    "pyo",
    "pyd",
    "db",
    "sqlite",
    "sqlite3",
];

pub(crate) fn build_matcher(opts: &SearchOptions) -> Result<RegexMatcher, String> {
    RegexMatcherBuilder::new()
        .case_insensitive(!opts.case_sensitive)
        .word(opts.whole_word)
        .fixed_strings(!opts.use_regex)
        .build(&opts.query)
        .map_err(|e| format!("Invalid search pattern: {e}"))
}

pub(crate) fn is_binary_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| BINARY_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

pub(crate) fn normalize_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy();
        let stripped = s.strip_prefix(r"\\?\").unwrap_or(&s);
        return PathBuf::from(stripped);
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

pub(crate) fn path_lookup_key(path: &Path) -> String {
    let norm = normalize_path(path);
    let s = norm.to_string_lossy().replace('\\', "/");
    #[cfg(windows)]
    {
        s.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        s
    }
}

fn rel_display_path(workspace: &Path, path: &Path) -> String {
    let norm_ws = normalize_path(workspace);
    let norm_p = normalize_path(path);
    norm_p
        .strip_prefix(&norm_ws)
        .map(|r| r.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| norm_p.to_string_lossy().replace('\\', "/"))
}

fn should_skip_dir(name: &str, path: &Path) -> bool {
    IGNORED_DIRS.contains(&name)
        || name.ends_with(".egg-info")
        || path.join("pyvenv.cfg").is_file()
}

fn build_overrides(
    workspace: &Path,
    opts: &SearchOptions,
) -> Result<Option<ignore::overrides::Override>, String> {
    let includes: Vec<&str> = opts
        .include_glob
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let excludes: Vec<&str> = opts
        .exclude_glob
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();

    if includes.is_empty() && excludes.is_empty() {
        return Ok(None);
    }

    let mut builder = OverrideBuilder::new(workspace);
    for pat in includes {
        builder
            .add(pat)
            .map_err(|e| format!("Invalid include glob '{pat}': {e}"))?;
    }
    for pat in excludes {
        let stripped = pat.strip_prefix('!').unwrap_or(pat);
        let neg = format!("!{stripped}");
        builder
            .add(&neg)
            .map_err(|e| format!("Invalid exclude glob '{pat}': {e}"))?;
    }
    let ov = builder
        .build()
        .map_err(|e| format!("Invalid glob filters: {e}"))?;
    Ok(Some(ov))
}

fn make_searcher() -> Searcher {
    SearcherBuilder::new()
        .binary_detection(BinaryDetection::quit(b'\x00'))
        .line_number(true)
        .build()
}

/// Runs a parallel pure-Rust `ripgrep` search across `workspace`, overlaying any unsaved `open_buffers`.
pub fn search_workspace(
    request_id: u64,
    workspace: &Path,
    opts: &SearchOptions,
    open_buffers: &HashMap<PathBuf, String>,
    latest_request_id: Arc<AtomicU64>,
) -> SearchSummary {
    let started = Instant::now();
    if opts.query.is_empty() {
        return SearchSummary::empty(request_id);
    }

    let matcher = match build_matcher(opts) {
        Ok(m) => m,
        Err(err) => return SearchSummary::with_error(request_id, err),
    };

    let overrides = match build_overrides(workspace, opts) {
        Ok(ov) => ov,
        Err(err) => return SearchSummary::with_error(request_id, err),
    };

    let overlay_by_key: HashMap<String, &str> = open_buffers
        .iter()
        .map(|(p, text)| (path_lookup_key(p), text.as_str()))
        .collect();

    let mut walker = WalkBuilder::new(workspace);
    walker
        .hidden(false)
        .git_ignore(opts.respect_gitignore)
        .git_global(opts.respect_gitignore)
        .git_exclude(opts.respect_gitignore)
        .ignore(opts.respect_gitignore)
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            let is_dir = entry.file_type().is_some_and(|ft| ft.is_dir());
            if is_dir {
                let name = entry.file_name().to_string_lossy();
                if should_skip_dir(&name, entry.path()) {
                    return false;
                }
            }
            true
        });

    if let Some(ov) = overrides {
        walker.overrides(ov);
    }

    let results = Arc::new(Mutex::new(Vec::<FileSearchResults>::new()));
    let total_matches = Arc::new(AtomicUsize::new(0));
    let total_files = Arc::new(AtomicUsize::new(0));
    let truncated = Arc::new(AtomicBool::new(false));
    let ws_root = normalize_path(workspace);

    walker.build_parallel().run(|| {
        let matcher = matcher.clone();
        let mut searcher = make_searcher();
        let overlay = &overlay_by_key;
        let results = Arc::clone(&results);
        let total_matches = Arc::clone(&total_matches);
        let total_files = Arc::clone(&total_files);
        let truncated = Arc::clone(&truncated);
        let latest = Arc::clone(&latest_request_id);
        let ws_root = ws_root.clone();

        Box::new(move |entry_res| {
            if latest.load(Ordering::Acquire) != request_id {
                return WalkState::Quit;
            }
            if total_matches.load(Ordering::Relaxed) >= MAX_MATCHES
                || total_files.load(Ordering::Relaxed) >= MAX_FILES
            {
                truncated.store(true, Ordering::Relaxed);
                return WalkState::Quit;
            }

            let Ok(entry) = entry_res else {
                return WalkState::Continue;
            };
            if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                return WalkState::Continue;
            }

            let path = normalize_path(entry.path());
            if is_binary_extension(&path) {
                return WalkState::Continue;
            }

            let key = path_lookup_key(&path);
            let overlay_text = overlay.get(&key).copied();
            if overlay_text.is_none() {
                if let Ok(meta) = entry.metadata() {
                    if meta.len() > MAX_FILE_BYTES {
                        return WalkState::Continue;
                    }
                }
            }

            let remaining_budget = MAX_MATCHES.saturating_sub(total_matches.load(Ordering::Relaxed));
            if remaining_budget == 0 {
                truncated.store(true, Ordering::Relaxed);
                return WalkState::Quit;
            }

            let mut sink = FileMatchSink {
                matcher: &matcher,
                matches: Vec::new(),
                remaining_budget,
                hit_limit: false,
            };

            let search_res = match overlay_text {
                Some(text) => searcher.search_slice(&matcher, text.as_bytes(), &mut sink),
                None => searcher.search_path(&matcher, &path, &mut sink),
            };
            if search_res.is_err() || sink.matches.is_empty() {
                return WalkState::Continue;
            }

            if sink.hit_limit {
                truncated.store(true, Ordering::Relaxed);
            }

            if latest.load(Ordering::Acquire) != request_id {
                return WalkState::Quit;
            }

            let mut accepted = sink.matches;
            let mut guard = match results.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            if guard.len() >= MAX_FILES {
                truncated.store(true, Ordering::Relaxed);
                return WalkState::Quit;
            }
            let current_total = total_matches.load(Ordering::Relaxed);
            if current_total >= MAX_MATCHES {
                truncated.store(true, Ordering::Relaxed);
                return WalkState::Quit;
            }
            let room = MAX_MATCHES - current_total;
            if accepted.len() > room {
                accepted.truncate(room);
                truncated.store(true, Ordering::Relaxed);
            }
            let added = accepted.len();
            total_matches.fetch_add(added, Ordering::Relaxed);
            total_files.fetch_add(1, Ordering::Relaxed);

            let rel_path = rel_display_path(&ws_root, &path);
            guard.push(FileSearchResults {
                path,
                rel_path,
                matches: accepted,
            });
            WalkState::Continue
        })
    });

    let mut files = match Arc::try_unwrap(results) {
        Ok(mutex) => mutex.into_inner().unwrap_or_default(),
        Err(arc) => arc
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|p| p.into_inner().clone()),
    };
    files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    for f in &mut files {
        f.matches
            .sort_by_key(|m| (m.line, m.col_byte, m.file_byte_range.0));
    }

    let final_matches: usize = files.iter().map(|f| f.matches.len()).sum();
    let final_files = files.len();

    SearchSummary {
        request_id,
        files,
        total_matches: final_matches,
        total_files: final_files,
        truncated: truncated.load(Ordering::Relaxed),
        elapsed_ms: started.elapsed().as_millis() as u64,
        error: None,
    }
}

struct FileMatchSink<'a> {
    matcher: &'a RegexMatcher,
    matches: Vec<SearchMatch>,
    remaining_budget: usize,
    hit_limit: bool,
}

impl Sink for FileMatchSink<'_> {
    type Error = io::Error;

    fn matched(&mut self, _searcher: &Searcher, mat: &SinkMatch<'_>) -> Result<bool, Self::Error> {
        let line_idx = mat.line_number().unwrap_or(1).saturating_sub(1) as usize;
        let line_abs_byte = mat.absolute_byte_offset() as usize;
        let raw_bytes = strip_line_ending(mat.bytes());
        let line_cow = String::from_utf8_lossy(raw_bytes);
        let line_str = line_cow.as_ref();

        let mut keep_going = true;
        let _ = self.matcher.find_iter(raw_bytes, |m| {
            if self.matches.len() >= self.remaining_budget {
                self.hit_limit = true;
                keep_going = false;
                return false;
            }
            let start = m.start().min(line_str.len());
            let end = m.end().min(line_str.len()).max(start);
            let safe_start = floor_char_boundary(line_str, start);
            let safe_end = ceil_char_boundary(line_str, end);
            let col_char = line_str[..safe_start].chars().count();
            let match_len_chars = line_str[safe_start..safe_end].chars().count();
            let (preview, rel_start, rel_end) = format_line_preview(line_str, safe_start, safe_end);

            self.matches.push(SearchMatch {
                line: line_idx,
                col_byte: m.start(),
                col_char,
                match_len_chars,
                match_start_byte: rel_start,
                match_end_byte: rel_end,
                line_text: preview,
                file_byte_range: (line_abs_byte + m.start(), line_abs_byte + m.end()),
            });
            true
        });

        Ok(keep_going)
    }
}

fn strip_line_ending(bytes: &[u8]) -> &[u8] {
    let mut end = bytes.len();
    if end > 0 && bytes[end - 1] == b'\n' {
        end -= 1;
    }
    if end > 0 && bytes[end - 1] == b'\r' {
        end -= 1;
    }
    &bytes[..end]
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn ceil_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

/// Formats a line preview capped to `MAX_LINE_PREVIEW_CHARS` around `[match_start, match_end]`.
fn format_line_preview(line: &str, match_start: usize, match_end: usize) -> (String, usize, usize) {
    let trimmed_start_len = line
        .char_indices()
        .find(|(_, ch)| !ch.is_whitespace())
        .map_or(line.len(), |(idx, _)| idx);

    // Only strip leading indentation when the match itself lies at or after it.
    let (base, m_start, m_end) = if trimmed_start_len <= match_start {
        (
            &line[trimmed_start_len..],
            match_start - trimmed_start_len,
            match_end - trimmed_start_len,
        )
    } else {
        (line, match_start, match_end)
    };

    let total_chars = base.chars().count();
    if total_chars <= MAX_LINE_PREVIEW_CHARS {
        return (base.to_owned(), m_start, m_end);
    }

    let match_start_char = base[..m_start].chars().count();
    let match_end_char = base[..m_end].chars().count();
    let match_chars = match_end_char.saturating_sub(match_start_char);
    let context_budget = MAX_LINE_PREVIEW_CHARS.saturating_sub(match_chars).max(40);
    let before_budget = context_budget / 3;
    let mut win_start_char = match_start_char.saturating_sub(before_budget);
    let win_end_char = (win_start_char + MAX_LINE_PREVIEW_CHARS).min(total_chars);
    if win_end_char == total_chars {
        win_start_char = total_chars.saturating_sub(MAX_LINE_PREVIEW_CHARS);
    }

    let char_to_byte = |cidx: usize| -> usize {
        base.char_indices()
            .nth(cidx)
            .map_or(base.len(), |(b, _)| b)
    };
    let slice_start = char_to_byte(win_start_char);
    let slice_end = char_to_byte(win_end_char);
    let has_left = win_start_char > 0;
    let has_right = win_end_char < total_chars;

    let mut out = String::with_capacity((slice_end - slice_start) + 6);
    if has_left {
        out.push_str("...");
    }
    let prefix_len = out.len();
    out.push_str(&base[slice_start..slice_end]);
    if has_right {
        out.push_str("...");
    }

    let out_start = m_start
        .saturating_sub(slice_start)
        .min(slice_end - slice_start)
        + prefix_len;
    let out_end = m_end
        .saturating_sub(slice_start)
        .min(slice_end - slice_start)
        + prefix_len;
    (out, out_start, out_end)
}
