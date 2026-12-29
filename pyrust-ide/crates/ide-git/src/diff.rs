use gix::diff::blob::{diff_with_slider_heuristics, Algorithm, Hunk, InternedInput};
use ide_core::{DiffHunk, DiffLine, DiffLineKind, FileDiff, GutterDiffMark};

pub const MAX_DIFF_BYTES: usize = 4 * 1024 * 1024;
const CONTEXT_LINES: usize = 3;
const MAX_DIFF_LINES: usize = 5_000;

pub fn is_binary_bytes(bytes: &[u8]) -> bool {
    let check_len = bytes.len().min(4096);
    bytes[..check_len].contains(&0)
}

pub fn normalize_newlines(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(ch);
        }
    }
    out
}

pub fn compute_gutter_marks(old_text: &str, new_text: &str) -> Vec<GutterDiffMark> {
    if old_text.len() > MAX_DIFF_BYTES || new_text.len() > MAX_DIFF_BYTES {
        return Vec::new();
    }
    let old_norm = normalize_newlines(old_text);
    let new_norm = normalize_newlines(new_text);
    if old_norm == new_norm {
        return Vec::new();
    }

    let input = InternedInput::new(old_norm.as_str(), new_norm.as_str());
    let diff = diff_with_slider_heuristics(Algorithm::Histogram, &input);

    let mut marks = Vec::new();
    for hunk in diff.hunks() {
        if hunk.is_pure_insertion() {
            marks.push(GutterDiffMark::Added {
                start_line: hunk.after.start as usize,
                end_line: hunk.after.end as usize,
            });
        } else if hunk.is_pure_removal() {
            if hunk.after.start == 0 {
                marks.push(GutterDiffMark::DeletedAfter {
                    line: 0,
                    before_first: true,
                });
            } else {
                marks.push(GutterDiffMark::DeletedAfter {
                    line: (hunk.after.start - 1) as usize,
                    before_first: false,
                });
            }
        } else {
            marks.push(GutterDiffMark::Modified {
                start_line: hunk.after.start as usize,
                end_line: hunk.after.end as usize,
            });
        }
    }
    marks
}

pub fn compute_file_diff(
    rel_path: &str,
    staged: bool,
    old_text: &str,
    new_text: &str,
) -> FileDiff {
    if old_text.len() > MAX_DIFF_BYTES || new_text.len() > MAX_DIFF_BYTES {
        return FileDiff {
            rel_path: rel_path.to_owned(),
            staged,
            is_binary: false,
            too_large: true,
            truncated: false,
            hunks: Vec::new(),
        };
    }

    let old_norm = normalize_newlines(old_text);
    let new_norm = normalize_newlines(new_text);
    if old_norm == new_norm {
        return FileDiff {
            rel_path: rel_path.to_owned(),
            staged,
            is_binary: false,
            too_large: false,
            truncated: false,
            hunks: Vec::new(),
        };
    }

    let old_lines: Vec<&str> = old_norm.lines().collect();
    let new_lines: Vec<&str> = new_norm.lines().collect();
    let input = InternedInput::new(old_norm.as_str(), new_norm.as_str());
    let diff = diff_with_slider_heuristics(Algorithm::Histogram, &input);
    let raw_hunks: Vec<Hunk> = diff.hunks().collect();

    if raw_hunks.is_empty() {
        return FileDiff {
            rel_path: rel_path.to_owned(),
            staged,
            is_binary: false,
            too_large: false,
            truncated: false,
            hunks: Vec::new(),
        };
    }

    let mut groups: Vec<Vec<Hunk>> = Vec::new();
    for hunk in raw_hunks {
        if let Some(last_group) = groups.last_mut() {
            let prev = last_group.last().unwrap();
            let gap_before = hunk.before.start.saturating_sub(prev.before.end) as usize;
            let gap_after = hunk.after.start.saturating_sub(prev.after.end) as usize;
            if gap_before <= CONTEXT_LINES * 2 && gap_after <= CONTEXT_LINES * 2 {
                last_group.push(hunk);
                continue;
            }
        }
        groups.push(vec![hunk]);
    }

    let mut hunks = Vec::with_capacity(groups.len());
    let mut emitted_lines = 0usize;
    let mut truncated = false;

    for group in groups {
        if emitted_lines >= MAX_DIFF_LINES {
            truncated = true;
            break;
        }
        let first = &group[0];
        let last = group.last().unwrap();

        let old_ctx_start = (first.before.start as usize).saturating_sub(CONTEXT_LINES);
        let old_ctx_end = ((last.before.end as usize) + CONTEXT_LINES).min(old_lines.len());
        let new_ctx_start = (first.after.start as usize).saturating_sub(CONTEXT_LINES);
        let new_ctx_end = ((last.after.end as usize) + CONTEXT_LINES).min(new_lines.len());

        let old_len = old_ctx_end.saturating_sub(old_ctx_start);
        let new_len = new_ctx_end.saturating_sub(new_ctx_start);
        let old_header_start = if old_len == 0 {
            old_ctx_start
        } else {
            old_ctx_start + 1
        };
        let new_header_start = if new_len == 0 {
            new_ctx_start
        } else {
            new_ctx_start + 1
        };
        let header = format!("@@ -{old_header_start},{old_len} +{new_header_start},{new_len} @@");

        let mut lines = Vec::new();
        let mut cur_old = old_ctx_start;
        let mut cur_new = new_ctx_start;

        for hunk in &group {
            let h_old_start = (hunk.before.start as usize).min(old_lines.len());
            let h_old_end = (hunk.before.end as usize).min(old_lines.len());
            let h_new_start = (hunk.after.start as usize).min(new_lines.len());
            let h_new_end = (hunk.after.end as usize).min(new_lines.len());

            while cur_old < h_old_start && cur_new < h_new_start {
                if emitted_lines >= MAX_DIFF_LINES {
                    truncated = true;
                    break;
                }
                lines.push(DiffLine {
                    kind: DiffLineKind::Context,
                    old_line: Some((cur_old + 1) as u32),
                    new_line: Some((cur_new + 1) as u32),
                    text: old_lines[cur_old].to_owned(),
                });
                cur_old += 1;
                cur_new += 1;
                emitted_lines += 1;
            }
            for idx in cur_old..h_old_end {
                if emitted_lines >= MAX_DIFF_LINES {
                    truncated = true;
                    break;
                }
                lines.push(DiffLine {
                    kind: DiffLineKind::Removed,
                    old_line: Some((idx + 1) as u32),
                    new_line: None,
                    text: old_lines[idx].to_owned(),
                });
                emitted_lines += 1;
            }
            for idx in cur_new..h_new_end {
                if emitted_lines >= MAX_DIFF_LINES {
                    truncated = true;
                    break;
                }
                lines.push(DiffLine {
                    kind: DiffLineKind::Added,
                    old_line: None,
                    new_line: Some((idx + 1) as u32),
                    text: new_lines[idx].to_owned(),
                });
                emitted_lines += 1;
            }
            cur_old = h_old_end;
            cur_new = h_new_end;
        }

        while cur_old < old_ctx_end && cur_new < new_ctx_end {
            if emitted_lines >= MAX_DIFF_LINES {
                truncated = true;
                break;
            }
            lines.push(DiffLine {
                kind: DiffLineKind::Context,
                old_line: Some((cur_old + 1) as u32),
                new_line: Some((cur_new + 1) as u32),
                text: old_lines[cur_old].to_owned(),
            });
            cur_old += 1;
            cur_new += 1;
            emitted_lines += 1;
        }

        hunks.push(DiffHunk { header, lines });
    }

    FileDiff {
        rel_path: rel_path.to_owned(),
        staged,
        is_binary: false,
        too_large: false,
        truncated,
        hunks,
    }
}

pub fn binary_file_diff(rel_path: &str, staged: bool) -> FileDiff {
    FileDiff {
        rel_path: rel_path.to_owned(),
        staged,
        is_binary: true,
        too_large: false,
        truncated: false,
        hunks: Vec::new(),
    }
}

pub fn too_large_file_diff(rel_path: &str, staged: bool) -> FileDiff {
    FileDiff {
        rel_path: rel_path.to_owned(),
        staged,
        is_binary: false,
        too_large: true,
        truncated: false,
        hunks: Vec::new(),
    }
}
