use crate::engine::{build_matcher, is_binary_extension, path_lookup_key, MAX_FILE_BYTES};
use crate::types::{ReplaceReport, SearchOptions};
use grep_matcher::{Captures, Matcher};
use grep_regex::RegexMatcher;
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

/// Replaces all matches in `source`, returning `(updated_text, replacement_count)`.
///
/// When `opts.use_regex` is `false`, `replacement` is always inserted literally (`$1` is untouched).
/// When `opts.use_regex` is `true`, `$0`, `$1`, `${1}`, `${name}`, and `$$` capture syntax is expanded.
pub fn replace_in_text(
    source: &str,
    opts: &SearchOptions,
    replacement: &str,
) -> Result<(String, usize), String> {
    if opts.query.is_empty() {
        return Ok((source.to_owned(), 0));
    }
    let matcher = build_matcher(opts)?;
    let bytes = source.as_bytes();
    let mut caps = matcher.new_captures().map_err(|e| format!("{e}"))?;
    let mut out = Vec::with_capacity(bytes.len());
    let mut last_end = 0usize;
    let mut search_at = 0usize;
    let mut count = 0usize;

    while search_at <= bytes.len() {
        let found = matcher
            .captures_at(bytes, search_at, &mut caps)
            .map_err(|e| format!("Search error: {e}"))?;
        if !found {
            break;
        }
        let Some(m) = caps.get(0) else {
            break;
        };
        let start = m.start();
        let end = m.end();
        if start < last_end {
            search_at = search_at.saturating_add(1);
            continue;
        }
        out.extend_from_slice(&bytes[last_end..start]);
        if opts.use_regex {
            expand_captures(&matcher, &caps, bytes, replacement, &mut out);
        } else {
            out.extend_from_slice(replacement.as_bytes());
        }
        last_end = end;
        count += 1;

        if start == end {
            // Advance past zero-width matches cleanly without looping forever.
            if end >= bytes.len() {
                break;
            }
            let next_char_len = source[end..]
                .chars()
                .next()
                .map_or(1, char::len_utf8);
            search_at = end + next_char_len;
        } else {
            search_at = end;
        }
    }

    if count == 0 {
        return Ok((source.to_owned(), 0));
    }
    out.extend_from_slice(&bytes[last_end..]);
    let updated =
        String::from_utf8(out).map_err(|e| format!("Replacement produced invalid UTF-8: {e}"))?;
    Ok((updated, count))
}

/// Replaces a single `(start_byte, end_byte)` match range inside `source`.
pub fn replace_single_range(
    source: &str,
    byte_range: (usize, usize),
    opts: &SearchOptions,
    replacement: &str,
) -> Result<String, String> {
    let (start, end) = byte_range;
    if start > end || end > source.len() {
        return Err("Match range is out of bounds.".to_owned());
    }
    if !source.is_char_boundary(start) || !source.is_char_boundary(end) {
        return Err("Match range does not align with UTF-8 boundaries.".to_owned());
    }

    let rendered = if opts.use_regex {
        let matcher = build_matcher(opts)?;
        let bytes = source.as_bytes();
        let mut caps = matcher.new_captures().map_err(|e| format!("{e}"))?;
        let matched = matcher
            .captures_at(bytes, start, &mut caps)
            .map_err(|e| format!("Search error: {e}"))?;
        if !matched {
            return Err("Match no longer exists at this range.".to_owned());
        }
        let Some(m) = caps.get(0) else {
            return Err("Match no longer exists at this range.".to_owned());
        };
        if m.start() != start || m.end() != end {
            return Err("Match changed since the last search; re-run search first.".to_owned());
        }
        let mut buf = Vec::with_capacity(replacement.len() + 16);
        expand_captures(&matcher, &caps, bytes, replacement, &mut buf);
        String::from_utf8(buf).map_err(|e| format!("Replacement produced invalid UTF-8: {e}"))?
    } else {
        replacement.to_owned()
    };

    let mut out = String::with_capacity(source.len().saturating_sub(end - start) + rendered.len());
    out.push_str(&source[..start]);
    out.push_str(&rendered);
    out.push_str(&source[end..]);
    Ok(out)
}

/// Replaces matches across closed files on disk, skipping binaries, large files, and `skip_paths`.
pub fn replace_files_on_disk(
    paths: &[PathBuf],
    opts: &SearchOptions,
    replacement: &str,
    skip_paths: &HashSet<PathBuf>,
) -> ReplaceReport {
    let mut report = ReplaceReport::default();
    if opts.query.is_empty() {
        return report;
    }
    if let Err(err) = build_matcher(opts) {
        report.errors.push(err);
        return report;
    }

    let skip_keys: HashSet<String> = skip_paths.iter().map(|p| path_lookup_key(p)).collect();
    let mut seen_keys = HashSet::new();

    for path in paths {
        let key = path_lookup_key(path);
        if !seen_keys.insert(key.clone()) || skip_keys.contains(&key) {
            continue;
        }
        if is_binary_extension(path) {
            continue;
        }
        let meta = match fs::metadata(path) {
            Ok(m) => m,
            Err(e) => {
                report
                    .errors
                    .push(format!("Cannot inspect '{}': {e}", path.display()));
                continue;
            }
        };
        if !meta.is_file() || meta.len() > MAX_FILE_BYTES || meta.permissions().readonly() {
            continue;
        }
        let bytes = match fs::read(path) {
            Ok(b) => b,
            Err(e) => {
                report
                    .errors
                    .push(format!("Cannot read '{}': {e}", path.display()));
                continue;
            }
        };
        if bytes.contains(&0) {
            continue;
        }
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        match replace_in_text(&text, opts, replacement) {
            Ok((updated, count)) if count > 0 => {
                if let Err(e) = fs::write(path, updated.as_bytes()) {
                    report
                        .errors
                        .push(format!("Cannot write '{}': {e}", path.display()));
                } else {
                    report.files_changed += 1;
                    report.replacements += count;
                }
            }
            Ok(_) => {}
            Err(err) => {
                report
                    .errors
                    .push(format!("Replace failed in '{}': {err}", path.display()));
            }
        }
    }

    report
}

fn expand_captures(
    matcher: &RegexMatcher,
    caps: &impl Captures,
    haystack: &[u8],
    replacement: &str,
    dst: &mut Vec<u8>,
) {
    let bytes = replacement.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'$' {
            dst.push(bytes[i]);
            i += 1;
            continue;
        }
        if i + 1 >= bytes.len() {
            dst.push(b'$');
            i += 1;
            continue;
        }
        let next = bytes[i + 1];
        if next == b'$' {
            dst.push(b'$');
            i += 2;
        } else if next == b'{' {
            if let Some(close_rel) = bytes[i + 2..].iter().position(|&b| b == b'}') {
                let name = &replacement[i + 2..i + 2 + close_rel];
                if let Ok(idx) = name.parse::<usize>() {
                    push_group(caps, haystack, idx, dst);
                } else if let Some(idx) = matcher.capture_index(name) {
                    push_group(caps, haystack, idx, dst);
                } else {
                    dst.extend_from_slice(&bytes[i..i + 3 + close_rel]);
                }
                i += 3 + close_rel;
            } else {
                dst.push(b'$');
                i += 1;
            }
        } else if next.is_ascii_digit() {
            let mut end = i + 2;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if let Ok(idx) = replacement[i + 1..end].parse::<usize>() {
                push_group(caps, haystack, idx, dst);
            }
            i = end;
        } else if next.is_ascii_alphabetic() || next == b'_' {
            let mut end = i + 2;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            let name = &replacement[i + 1..end];
            if let Some(idx) = matcher.capture_index(name) {
                push_group(caps, haystack, idx, dst);
            } else {
                dst.extend_from_slice(&bytes[i..end]);
            }
            i = end;
        } else {
            dst.push(b'$');
            i += 1;
        }
    }
}

fn push_group(caps: &impl Captures, haystack: &[u8], idx: usize, dst: &mut Vec<u8>) {
    if let Some(m) = caps.get(idx) {
        dst.extend_from_slice(&haystack[m.start()..m.end()]);
    }
}
