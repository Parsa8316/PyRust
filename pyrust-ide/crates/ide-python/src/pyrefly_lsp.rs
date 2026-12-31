//! Lightweight, non-blocking JSON-RPC 2.0 / LSP client for Pyrefly (`https://pyrefly.org/`).
//!
//! Pyrefly is an optional external Python type checker and language server developed by
//! Meta Platforms, Inc. and affiliates under the MIT License (`https://github.com/facebook/pyrefly`).
//! When Pyrefly is disabled, unavailable, or fails mid-session, callers transparently fall back
//! to PyRust's built-in `ide-python` engine.

use crossbeam_channel::{bounded, unbounded, Receiver, Sender};
use ide_core::{
    CompletionItem, CompletionKind, DefinitionLocation, Diagnostic, DiagnosticSeverity,
    InterpreterEnv,
};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const MAX_LSP_MESSAGE_BYTES: usize = 64 * 1024 * 1024;
const MAX_STDERR_LINES: usize = 8;
const SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(350);
const EXIT_WAIT_TIMEOUT: Duration = Duration::from_millis(350);

/// Returns `true` if `path` is a Python source or stub file suitable for Pyrefly LSP sync.
pub fn is_python_lsp_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("py")
                || ext.eq_ignore_ascii_case("pyi")
                || ext.eq_ignore_ascii_case("pyw")
        })
}

/// Result of resolving the `pyrefly` executable path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PyreflyDiscovery {
    Found(PathBuf),
    /// The user supplied a custom path that does not exist or contains no `pyrefly` executable
    /// (and no fallback binary was found in venv, app bin, or PATH).
    CustomPathMissing(PathBuf),
    NotFound,
}

/// Normalizes a user-supplied executable/folder path string:
/// trims whitespace, strips matching surrounding `'...'` or `"..."` quotes,
/// expands leading `~`, and converts `/` to `\` on Windows.
pub fn normalize_pyrefly_user_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let unquoted = strip_surrounding_quotes(trimmed).trim();
    if unquoted.is_empty() {
        return None;
    }
    let expanded = expand_tilde(unquoted);
    #[cfg(windows)]
    let normalized = PathBuf::from(expanded.replace('/', "\\"));
    #[cfg(not(windows))]
    let normalized = PathBuf::from(expanded);
    Some(normalized)
}

fn strip_surrounding_quotes(s: &str) -> &str {
    if s.len() >= 2 {
        let bytes = s.as_bytes();
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'"' && last == b'"') || (first == b'\'' && last == b'\'') {
            return &s[1..s.len() - 1];
        }
    }
    s
}

fn expand_tilde(s: &str) -> String {
    if s == "~" || s.starts_with("~/") || s.starts_with("~\\") {
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from);
        if let Some(home_dir) = home {
            if s == "~" {
                return home_dir.to_string_lossy().into_owned();
            }
            let rest = &s[2..];
            return home_dir.join(rest).to_string_lossy().into_owned();
        }
    }
    s.to_owned()
}

/// If `candidate` is a file, returns it directly; if it is a directory, probes standard
/// `pyrefly` executable locations inside it (`pyrefly(.exe)`, `bin/`, `Scripts/`).
fn resolve_exe_candidate(candidate: &Path) -> Option<PathBuf> {
    if candidate.is_file() {
        return Some(candidate.to_path_buf());
    }
    if candidate.is_dir() {
        if let Some(found) = find_exe_in_dir(candidate) {
            return Some(found);
        }
        #[cfg(windows)]
        let subdirs: &[&str] = &["Scripts", "bin"];
        #[cfg(not(windows))]
        let subdirs: &[&str] = &["bin", "Scripts"];
        for sub in subdirs {
            if let Some(found) = find_exe_in_dir(&candidate.join(sub)) {
                return Some(found);
            }
        }
    }
    None
}

/// Discovers the `pyrefly` executable while distinguishing an invalid custom path from `NotFound`.
pub fn discover_pyrefly(
    custom_path: Option<&str>,
    active_env: Option<&InterpreterEnv>,
    workspace_root: Option<&Path>,
) -> PyreflyDiscovery {
    let app_exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let path_var = std::env::var_os("PATH");
    discover_pyrefly_with(
        custom_path,
        active_env,
        workspace_root,
        app_exe_dir.as_deref(),
        path_var.as_deref(),
    )
}

/// Discovers the `pyrefly` executable in strict priority order:
/// 1. User-configured custom executable or folder path (if set and exists).
/// 2. Active project Python virtual environment (`Scripts/pyrefly.exe` or `bin/pyrefly`).
/// 3. Bundled/app-local tools directory (`bin/pyrefly(.exe)` or sibling of current executable).
/// 4. System `PATH`.
pub fn discover_pyrefly_executable(
    custom_path: Option<&str>,
    active_env: Option<&InterpreterEnv>,
    workspace_root: Option<&Path>,
) -> Option<PathBuf> {
    match discover_pyrefly(custom_path, active_env, workspace_root) {
        PyreflyDiscovery::Found(path) => Some(path),
        PyreflyDiscovery::CustomPathMissing(_) | PyreflyDiscovery::NotFound => None,
    }
}

fn discover_pyrefly_with(
    custom_path: Option<&str>,
    active_env: Option<&InterpreterEnv>,
    workspace_root: Option<&Path>,
    app_exe_dir: Option<&Path>,
    path_var: Option<&std::ffi::OsStr>,
) -> PyreflyDiscovery {
    let mut missing_custom: Option<PathBuf> = None;

    // 1. Custom executable or directory path from settings.
    if let Some(candidate) = custom_path.and_then(normalize_pyrefly_user_path) {
        if let Some(resolved) = resolve_exe_candidate(&candidate) {
            return PyreflyDiscovery::Found(resolved);
        }
        missing_custom = Some(candidate);
    }

    // 2. Active project Python virtual environment.
    if let Some(env) = active_env.filter(|e| e.is_venv) {
        if let Some(bin_dir) = env.python_path.parent() {
            if let Some(found) = find_exe_in_dir(bin_dir) {
                return PyreflyDiscovery::Found(found);
            }
        }
    }
    if let Some(ws) = workspace_root {
        for venv_name in [".venv", "venv", "env", ".env"] {
            let bin_dir = venv_bin_dir(&ws.join(venv_name));
            if let Some(found) = find_exe_in_dir(&bin_dir) {
                return PyreflyDiscovery::Found(found);
            }
        }
    }

    // 3. Bundled / app-local tools directory next to the IDE executable.
    if let Some(exe_dir) = app_exe_dir {
        if let Some(found) = find_exe_in_dir(&exe_dir.join("bin")) {
            return PyreflyDiscovery::Found(found);
        }
        if let Some(found) = find_exe_in_dir(exe_dir) {
            return PyreflyDiscovery::Found(found);
        }
    }

    // 4. System PATH.
    if let Some(raw_path) = path_var {
        for dir in std::env::split_paths(raw_path) {
            if let Some(found) = find_exe_in_dir(&dir) {
                return PyreflyDiscovery::Found(found);
            }
        }
    }

    match missing_custom {
        Some(path) => PyreflyDiscovery::CustomPathMissing(path),
        None => PyreflyDiscovery::NotFound,
    }
}

fn venv_bin_dir(venv_root: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        venv_root.join("Scripts")
    }
    #[cfg(not(windows))]
    {
        venv_root.join("bin")
    }
}

fn find_exe_in_dir(dir: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    let names: &[&str] = &["pyrefly.exe", "pyrefly"];
    #[cfg(not(windows))]
    let names: &[&str] = &["pyrefly"];

    for name in names {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn hidden_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Encodes a JSON-RPC payload with the standard LSP `Content-Length` framing header.
pub fn encode_lsp_message(payload: &Value) -> Vec<u8> {
    let body = serde_json::to_vec(payload).unwrap_or_else(|_| b"{}".to_vec());
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    let mut out = Vec::with_capacity(header.len() + body.len());
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(&body);
    out
}

/// Streaming decoder for LSP `Content-Length` framed JSON-RPC messages.
#[derive(Debug, Default)]
pub struct LspMessageDecoder {
    buf: Vec<u8>,
}

impl LspMessageDecoder {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// Attempts to decode the next complete JSON-RPC message.
    /// Returns `Ok(None)` if more bytes are needed from the stream.
    pub fn try_decode(&mut self) -> Result<Option<Value>, String> {
        let Some((header_end, delim_len)) = find_header_end(&self.buf) else {
            return Ok(None);
        };
        let header_str = std::str::from_utf8(&self.buf[..header_end])
            .map_err(|e| format!("Invalid LSP header encoding: {e}"))?;
        let content_len = parse_content_length(header_str)?;
        if content_len > MAX_LSP_MESSAGE_BYTES {
            return Err(format!(
                "LSP message too large: {content_len} bytes (max {MAX_LSP_MESSAGE_BYTES})"
            ));
        }

        let body_start = header_end + delim_len;
        let frame_end = body_start
            .checked_add(content_len)
            .ok_or_else(|| "LSP Content-Length overflow".to_owned())?;
        if self.buf.len() < frame_end {
            return Ok(None);
        }

        let body = self.buf[body_start..frame_end].to_vec();
        self.buf.drain(..frame_end);
        let value = serde_json::from_slice::<Value>(&body)
            .map_err(|e| format!("Invalid LSP JSON payload: {e}"))?;
        Ok(Some(value))
    }
}

fn find_header_end(buf: &[u8]) -> Option<(usize, usize)> {
    if buf.len() >= 4 {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            return Some((pos, 4));
        }
    }
    if buf.len() >= 2 {
        if let Some(pos) = buf.windows(2).position(|w| w == b"\n\n") {
            return Some((pos, 2));
        }
    }
    None
}

fn parse_content_length(header: &str) -> Result<usize, String> {
    for line in header.lines() {
        let trimmed = line.trim();
        if let Some((name, val)) = trimmed.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                return val
                    .trim()
                    .parse::<usize>()
                    .map_err(|e| format!("Invalid Content-Length header '{val}': {e}"));
            }
        }
    }
    Err("Missing Content-Length header in LSP frame".to_owned())
}

/// Converts a filesystem path into an RFC 3986 `file://` URI (handling Windows drive letters).
pub fn path_to_file_uri(path: &Path) -> String {
    let raw = strip_windows_verbatim(path);
    let normalized = raw.replace('\\', "/");
    let with_leading_slash = if normalized.starts_with('/') {
        normalized
    } else {
        format!("/{normalized}")
    };
    let mut uri = String::with_capacity(with_leading_slash.len() + 16);
    uri.push_str("file://");
    for byte in with_leading_slash.as_bytes() {
        let b = *byte;
        let is_safe = b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/' | b':');
        if is_safe {
            uri.push(b as char);
        } else {
            uri.push('%');
            uri.push(hex_upper(b >> 4));
            uri.push(hex_upper(b & 0x0F));
        }
    }
    uri
}

/// Converts a `file://` URI back into a local filesystem `PathBuf`.
pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = if let Some(s) = uri.strip_prefix("file://localhost/") {
        format!("/{s}")
    } else if let Some(s) = uri.strip_prefix("file://") {
        s.to_owned()
    } else {
        return None;
    };

    let decoded = percent_decode_utf8(&rest)?;
    let path_str = strip_leading_slash_for_windows_drive(&decoded);
    if path_str.is_empty() {
        return None;
    }
    #[cfg(windows)]
    {
        Some(PathBuf::from(path_str.replace('/', "\\")))
    }
    #[cfg(not(windows))]
    {
        Some(PathBuf::from(path_str))
    }
}

fn strip_leading_slash_for_windows_drive(path: &str) -> &str {
    let bytes = path.as_bytes();
    if bytes.len() >= 3
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && bytes[2] == b':'
    {
        &path[1..]
    } else {
        path
    }
}

fn strip_windows_verbatim(path: &Path) -> String {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        s.into_owned()
    }
}

fn hex_upper(nibble: u8) -> char {
    match nibble {
        0..=9 => (b'0' + nibble) as char,
        10..=15 => (b'A' + (nibble - 10)) as char,
        _ => '0',
    }
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode_utf8(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// Converts a 0-based UTF-8 byte offset inside `source` into an LSP `(line, utf16_col)`.
pub fn byte_offset_to_lsp_position(source: &str, byte_offset: usize) -> (u32, u32) {
    let mut pos = byte_offset.min(source.len());
    while pos > 0 && !source.is_char_boundary(pos) {
        pos -= 1;
    }
    let prefix = &source[..pos];
    let line = prefix.bytes().filter(|&b| b == b'\n').count() as u32;
    let line_start = prefix.rfind('\n').map_or(0, |i| i + 1);
    let utf16_col: usize = source[line_start..pos]
        .chars()
        .map(char::len_utf16)
        .sum();
    (line, utf16_col as u32)
}

/// Converts a 0-based LSP `(line, utf16_col)` position to `(char_col, byte_offset)` within `source`.
pub fn lsp_position_to_char_and_byte(source: &str, line: u32, utf16_col: u32) -> (u32, usize) {
    let mut line_start = 0_usize;
    let mut current_line = 0_u32;
    if line > 0 {
        for (idx, b) in source.bytes().enumerate() {
            if b == b'\n' {
                current_line += 1;
                line_start = idx + 1;
                if current_line == line {
                    break;
                }
            }
        }
        if current_line < line {
            return (0, source.len());
        }
    }

    let line_end = source[line_start..]
        .find('\n')
        .map_or(source.len(), |rel| line_start + rel);
    let line_slice = source[line_start..line_end]
        .strip_suffix('\r')
        .unwrap_or(&source[line_start..line_end]);

    let mut utf16_acc = 0_u32;
    let mut char_col = 0_u32;
    let mut byte_in_line = line_slice.len();
    for (idx, ch) in line_slice.char_indices() {
        if utf16_acc >= utf16_col {
            byte_in_line = idx;
            break;
        }
        let units = ch.len_utf16() as u32;
        if utf16_acc + units > utf16_col {
            byte_in_line = idx;
            break;
        }
        utf16_acc += units;
        char_col += 1;
    }
    (char_col, line_start + byte_in_line)
}

/// Maps an LSP `textDocument/completion` response (`CompletionList` or `CompletionItem[]`)
/// into PyRust's `CompletionItem` vector.
pub fn parse_completion_response(result: &Value) -> Vec<CompletionItem> {
    let items_val = if let Some(arr) = result.as_array() {
        arr
    } else if let Some(arr) = result.get("items").and_then(Value::as_array) {
        arr
    } else {
        return Vec::new();
    };

    let mut out = Vec::with_capacity(items_val.len());
    for entry in items_val {
        let Some(label) = entry.get("label").and_then(Value::as_str) else {
            continue;
        };
        if label.is_empty() {
            continue;
        }
        let kind = map_lsp_completion_kind(entry.get("kind").and_then(Value::as_u64));
        let detail = entry
            .get("detail")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let is_snippet = entry.get("insertTextFormat").and_then(Value::as_u64) == Some(2);
        let insert_text = entry
            .get("insertText")
            .and_then(Value::as_str)
            .map(|raw| {
                if is_snippet {
                    strip_simple_snippet(raw)
                } else {
                    raw.to_owned()
                }
            })
            .filter(|s| !s.is_empty() && s != label);
        let documentation = entry.get("documentation").and_then(extract_markup_text);

        out.push(CompletionItem {
            label: label.to_owned(),
            kind,
            detail,
            insert_text,
            documentation,
        });
    }
    out
}

fn map_lsp_completion_kind(kind: Option<u64>) -> CompletionKind {
    match kind {
        Some(2) => CompletionKind::Method,
        Some(3) | Some(4) => CompletionKind::Function,
        Some(5) | Some(6) | Some(10) | Some(12) | Some(13) | Some(20) | Some(21) => {
            CompletionKind::Variable
        }
        Some(7) | Some(8) | Some(22) | Some(23) => CompletionKind::Class,
        Some(9) => CompletionKind::Module,
        Some(14) => CompletionKind::Keyword,
        Some(25) => CompletionKind::Parameter,
        _ => CompletionKind::Variable,
    }
}

fn strip_simple_snippet(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '$' && i + 1 < chars.len() {
            if chars[i + 1] == '{' {
                if let Some(close_rel) = chars[i + 2..].iter().position(|&c| c == '}') {
                    let inner: String = chars[i + 2..i + 2 + close_rel].iter().collect();
                    if let Some((_, default_val)) = inner.split_once(':') {
                        out.push_str(default_val);
                    }
                    i += 3 + close_rel;
                    continue;
                }
            } else if chars[i + 1].is_ascii_digit() {
                i += 2;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Filters and ranks LSP completion items against the identifier prefix being typed.
/// Servers like Pyrefly return unfiltered scope/module lists with `isIncomplete: false` and
/// rely on the client for prefix filtering and ordering.
pub fn filter_and_rank_completions(
    items: Vec<CompletionItem>,
    prefix: &str,
    max_items: usize,
) -> Vec<CompletionItem> {
    if prefix.is_empty() {
        let mut out = items;
        out.truncate(max_items);
        return out;
    }
    let prefix_lower = prefix.to_ascii_lowercase();
    let mut scored: Vec<(i32, usize, CompletionItem)> = Vec::new();
    for (orig_idx, item) in items.into_iter().enumerate() {
        let label = item.label.as_str();
        let score = if label == prefix {
            400
        } else if label.starts_with(prefix) {
            300
        } else {
            let lower = label.to_ascii_lowercase();
            if lower.starts_with(&prefix_lower) {
                200
            } else if prefix.len() >= 2 && lower.contains(&prefix_lower) {
                100
            } else {
                continue;
            }
        };
        scored.push((score, orig_idx, item));
    }
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.2.label.len().cmp(&b.2.label.len()))
            .then_with(|| a.1.cmp(&b.1))
    });
    scored.truncate(max_items);
    scored.into_iter().map(|(_, _, item)| item).collect()
}

/// Maps an LSP `textDocument/hover` response into plain/markdown text.
pub fn parse_hover_response(result: &Value) -> Option<String> {
    let contents = result.get("contents")?;
    if let Some(text) = extract_markup_text(contents) {
        return Some(text);
    }
    if let Some(arr) = contents.as_array() {
        let parts: Vec<String> = arr.iter().filter_map(extract_markup_text).collect();
        if !parts.is_empty() {
            return Some(parts.join("\n\n"));
        }
    }
    None
}

fn extract_markup_text(value: &Value) -> Option<String> {
    if let Some(s) = value.as_str() {
        let trimmed = s.trim();
        return (!trimmed.is_empty()).then(|| trimmed.to_owned());
    }
    let obj = value.as_object()?;
    let text = obj.get("value")?.as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(lang) = obj.get("language").and_then(Value::as_str) {
        if !lang.is_empty() {
            return Some(format!("```{lang}\n{text}\n```"));
        }
    }
    Some(text.to_owned())
}

/// Maps an LSP `textDocument/definition` response (`Location`, `Location[]`, or `LocationLink[]`)
/// into PyRust's `DefinitionLocation`.
pub fn parse_definition_response(result: &Value) -> Option<DefinitionLocation> {
    let item = if let Some(arr) = result.as_array() {
        arr.first()?
    } else if result.is_object() {
        result
    } else {
        return None;
    };

    let (uri, range) = if let Some(target_uri) = item.get("targetUri").and_then(Value::as_str) {
        let range = item
            .get("targetSelectionRange")
            .or_else(|| item.get("targetRange"))?;
        (target_uri, range)
    } else {
        let uri = item.get("uri")?.as_str()?;
        let range = item.get("range")?;
        (uri, range)
    };

    let path = file_uri_to_path(uri)?;
    let start = range.get("start")?;
    let line = start.get("line").and_then(Value::as_u64).unwrap_or(0) as u32;
    let col = start.get("character").and_then(Value::as_u64).unwrap_or(0) as u32;
    Some(DefinitionLocation {
        doc_id: None,
        path: Some(path),
        line,
        col,
        is_external_library: false,
    })
}

/// Maps an LSP `textDocument/publishDiagnostics` notification params object into
/// `(Option<PathBuf>, Vec<Diagnostic>)`. When `source_text` is provided, UTF-16 positions
/// are mapped cleanly to Unicode char columns and exact byte offsets.
pub fn parse_publish_diagnostics(
    params: &Value,
    source_text: Option<&str>,
) -> (Option<PathBuf>, Vec<Diagnostic>) {
    let path = params
        .get("uri")
        .and_then(Value::as_str)
        .and_then(file_uri_to_path);
    let Some(items) = params.get("diagnostics").and_then(Value::as_array) else {
        return (path, Vec::new());
    };

    let mut out = Vec::with_capacity(items.len());
    for entry in items {
        let Some(message) = entry.get("message").and_then(Value::as_str) else {
            continue;
        };
        let range = entry.get("range");
        let start_line = range
            .and_then(|r| r.get("start"))
            .and_then(|s| s.get("line"))
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32;
        let start_utf16 = range
            .and_then(|r| r.get("start"))
            .and_then(|s| s.get("character"))
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32;
        let end_line = range
            .and_then(|r| r.get("end"))
            .and_then(|s| s.get("line"))
            .and_then(Value::as_u64)
            .unwrap_or(start_line as u64) as u32;
        let end_utf16 = range
            .and_then(|r| r.get("end"))
            .and_then(|s| s.get("character"))
            .and_then(Value::as_u64)
            .unwrap_or(start_utf16 as u64 + 1) as u32;

        let (col, start_byte, end_col, end_byte) = if let Some(text) = source_text {
            let (sc, sb) = lsp_position_to_char_and_byte(text, start_line, start_utf16);
            let (ec, eb) = lsp_position_to_char_and_byte(text, end_line, end_utf16);
            let clamped_ec = if end_line == start_line {
                ec.max(sc + 1)
            } else {
                ec.max(1)
            };
            (sc, sb as u32, clamped_ec, eb.max(sb) as u32)
        } else {
            let clamped_ec = if end_line == start_line {
                end_utf16.max(start_utf16 + 1)
            } else {
                end_utf16.max(1)
            };
            (start_utf16, 0, clamped_ec, 0)
        };

        let severity = match entry.get("severity").and_then(Value::as_u64) {
            Some(1) => DiagnosticSeverity::Error,
            Some(2) => DiagnosticSeverity::Warning,
            Some(3) | Some(4) => DiagnosticSeverity::Info,
            _ => DiagnosticSeverity::Warning,
        };
        let code = entry.get("code").and_then(|c| {
            if let Some(s) = c.as_str() {
                (!s.is_empty()).then(|| s.to_owned())
            } else if let Some(n) = c.as_i64() {
                Some(n.to_string())
            } else {
                None
            }
        });

        out.push(Diagnostic {
            doc_id: None,
            path: path.clone(),
            line: start_line,
            col,
            end_line,
            end_col,
            start_byte,
            end_byte,
            severity,
            code,
            message: message.to_owned(),
        });
    }

    (path, out)
}

/// Events produced asynchronously by the Pyrefly LSP reader thread.
#[derive(Debug)]
pub enum PyreflyEvent {
    Initialized,
    Diagnostics {
        path: PathBuf,
        raw_params: Value,
    },
    Completion {
        lsp_id: u64,
        result: Result<Vec<CompletionItem>, String>,
    },
    Definition {
        lsp_id: u64,
        result: Result<Option<DefinitionLocation>, String>,
    },
    Hover {
        lsp_id: u64,
        result: Result<Option<String>, String>,
    },
    Failed(String),
}

#[derive(Debug, Clone, Copy)]
enum PendingKind {
    Initialize,
    Completion,
    Definition,
    Hover,
    Shutdown,
}

#[derive(Debug, Clone)]
struct SyncedDoc {
    uri: String,
    lsp_version: i64,
}

enum WriterCmd {
    Frame(Vec<u8>),
    /// Explicitly closes stdin immediately even if `reader_thread` still holds a cloned sender.
    Close,
}

/// Background-threaded LSP client wrapping a single `pyrefly lsp` child process.
pub struct PyreflyClient {
    exe_path: PathBuf,
    writer_tx: Option<Sender<WriterCmd>>,
    next_id: AtomicU64,
    pending: Arc<Mutex<HashMap<u64, PendingKind>>>,
    shutdown_ack_rx: Receiver<()>,
    initialized: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    shutting_down: AtomicBool,
    synced_docs: HashMap<u64, SyncedDoc>,
    child: Option<Child>,
    reader_thread: Option<JoinHandle<()>>,
    writer_thread: Option<JoinHandle<()>>,
    stderr_thread: Option<JoinHandle<()>>,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
}

impl PyreflyClient {
    /// Spawns `pyrefly lsp` with hidden console window on Windows and begins the async
    /// `initialize` handshake. Never blocks the UI thread.
    pub fn start(
        exe_path: PathBuf,
        workspace_root: Option<&Path>,
    ) -> Result<(Self, Receiver<PyreflyEvent>), String> {
        Self::start_with_args(exe_path, &["lsp"], workspace_root)
    }

    fn start_with_args(
        exe_path: PathBuf,
        args: &[&str],
        workspace_root: Option<&Path>,
    ) -> Result<(Self, Receiver<PyreflyEvent>), String> {
        let mut cmd = hidden_command(&exe_path);
        cmd.args(args)
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(root) = workspace_root.filter(|p| p.is_dir()) {
            cmd.current_dir(root);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to start {} lsp: {e}", exe_path.display()))?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| "Failed to open stdin pipe for Pyrefly".to_owned())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Failed to open stdout pipe for Pyrefly".to_owned())?;
        let stderr = child.stderr.take();

        let (event_tx, event_rx) = unbounded::<PyreflyEvent>();
        let (writer_tx, writer_rx) = unbounded::<WriterCmd>();
        let (shutdown_ack_tx, shutdown_ack_rx) = bounded::<()>(1);
        let pending = Arc::new(Mutex::new(HashMap::new()));
        let initialized = Arc::new(AtomicBool::new(false));
        let alive = Arc::new(AtomicBool::new(true));
        let stderr_tail = Arc::new(Mutex::new(VecDeque::with_capacity(MAX_STDERR_LINES)));

        // Writer thread: serializes outgoing JSON-RPC messages and drops stdin cleanly on `Close`.
        let alive_w = Arc::clone(&alive);
        let writer_thread = thread::Builder::new()
            .name("ide-pyrefly-write".to_owned())
            .spawn(move || {
                while let Ok(cmd) = writer_rx.recv() {
                    match cmd {
                        WriterCmd::Frame(frame) => {
                            if stdin.write_all(&frame).is_err() || stdin.flush().is_err() {
                                alive_w.store(false, Ordering::Release);
                                break;
                            }
                        }
                        WriterCmd::Close => {
                            drop(stdin);
                            break;
                        }
                    }
                }
            })
            .map_err(|e| format!("Failed to spawn Pyrefly writer thread: {e}"))?;

        // Stderr drainer thread: prevents full stderr pipe deadlocks and captures last lines.
        let stderr_thread = stderr.and_then(|mut err_pipe| {
            let tail = Arc::clone(&stderr_tail);
            thread::Builder::new()
                .name("ide-pyrefly-err".to_owned())
                .spawn(move || {
                    let mut raw = Vec::new();
                    let mut chunk = [0_u8; 4096];
                    while let Ok(n) = err_pipe.read(&mut chunk) {
                        if n == 0 {
                            break;
                        }
                        raw.extend_from_slice(&chunk[..n]);
                        while let Some(pos) = raw.iter().position(|&b| b == b'\n') {
                            let line_bytes: Vec<u8> = raw.drain(..=pos).collect();
                            let line = String::from_utf8_lossy(&line_bytes).trim().to_owned();
                            if !line.is_empty() {
                                if let Ok(mut buf) = tail.lock() {
                                    if buf.len() >= MAX_STDERR_LINES {
                                        buf.pop_front();
                                    }
                                    buf.push_back(line);
                                }
                            }
                        }
                        if raw.len() > 8192 {
                            raw.clear();
                        }
                    }
                })
                .ok()
        });

        // Reader thread: decodes framed JSON-RPC responses, notifications, and server requests.
        let pending_r = Arc::clone(&pending);
        let init_r = Arc::clone(&initialized);
        let alive_r = Arc::clone(&alive);
        let reply_tx = writer_tx.clone();
        let tail_r = Arc::clone(&stderr_tail);
        let reader_thread = thread::Builder::new()
            .name("ide-pyrefly-read".to_owned())
            .spawn(move || {
                let mut stdout = stdout;
                let mut decoder = LspMessageDecoder::new();
                let mut chunk = [0_u8; 16 * 1024];
                let failure_reason = loop {
                    match stdout.read(&mut chunk) {
                        Ok(0) => break Some(format_exit_reason("Pyrefly exited unexpectedly", &tail_r)),
                        Ok(n) => {
                            decoder.push(&chunk[..n]);
                            loop {
                                match decoder.try_decode() {
                                    Ok(Some(msg)) => {
                                        handle_incoming_message(
                                            msg,
                                            &pending_r,
                                            &init_r,
                                            &reply_tx,
                                            &event_tx,
                                            &shutdown_ack_tx,
                                        );
                                    }
                                    Ok(None) => break,
                                    Err(err) => {
                                        let _ = event_tx.send(PyreflyEvent::Failed(err));
                                        break;
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            break Some(format_exit_reason(
                                &format!("Pyrefly stdout read error: {e}"),
                                &tail_r,
                            ));
                        }
                    }
                };
                alive_r.store(false, Ordering::Release);
                if let Some(reason) = failure_reason {
                    let _ = event_tx.send(PyreflyEvent::Failed(reason));
                }
            })
            .map_err(|e| format!("Failed to spawn Pyrefly reader thread: {e}"))?;

        let client = Self {
            exe_path,
            writer_tx: Some(writer_tx),
            next_id: AtomicU64::new(1),
            pending,
            shutdown_ack_rx,
            initialized,
            alive,
            shutting_down: AtomicBool::new(false),
            synced_docs: HashMap::new(),
            child: Some(child),
            reader_thread: Some(reader_thread),
            writer_thread: Some(writer_thread),
            stderr_thread,
            stderr_tail,
        };

        client.send_initialize(workspace_root);
        Ok((client, event_rx))
    }

    pub fn exe_path(&self) -> &Path {
        &self.exe_path
    }

    pub fn is_initialized(&self) -> bool {
        self.initialized.load(Ordering::Acquire)
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    pub fn has_synced_doc(&self, doc_id: u64) -> bool {
        self.synced_docs.contains_key(&doc_id)
    }

    fn send_initialize(&self, workspace_root: Option<&Path>) {
        let root_uri = workspace_root.map(path_to_file_uri);
        let workspace_folders = workspace_root.map(|root| {
            let name = root
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("workspace");
            json!([{ "uri": path_to_file_uri(root), "name": name }])
        });

        let params = json!({
            "processId": std::process::id(),
            "clientInfo": {
                "name": "PyRust IDE",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "rootUri": root_uri,
            "workspaceFolders": workspace_folders,
            "capabilities": {
                "textDocument": {
                    "synchronization": {
                        "dynamicRegistration": false,
                        "didSave": true,
                        "willSave": false,
                    },
                    "completion": {
                        "dynamicRegistration": false,
                        "completionItem": {
                            "snippetSupport": false,
                            "documentationFormat": ["markdown", "plaintext"],
                        }
                    },
                    "hover": {
                        "dynamicRegistration": false,
                        "contentFormat": ["markdown", "plaintext"],
                    },
                    "definition": {
                        "dynamicRegistration": false,
                        "linkSupport": true,
                    },
                    "publishDiagnostics": {
                        "relatedInformation": false,
                        "versionSupport": true,
                    }
                },
                "workspace": {
                    "workspaceFolders": true,
                }
            }
        });
        let _ = self.send_request("initialize", params, PendingKind::Initialize);
    }

    /// Sends the `initialized` notification after receiving the `initialize` response.
    pub fn send_initialized(&self) {
        self.send_notification("initialized", json!({}));
    }

    pub fn did_open(&mut self, doc_id: u64, path: &Path, text: &str) {
        if !self.is_initialized() || !self.is_alive() || !is_python_lsp_path(path) {
            return;
        }
        let uri = path_to_file_uri(path);
        let lsp_version = 1_i64;
        self.synced_docs.insert(
            doc_id,
            SyncedDoc {
                uri: uri.clone(),
                lsp_version,
            },
        );
        self.send_notification(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": "python",
                    "version": lsp_version,
                    "text": text,
                }
            }),
        );
    }

    pub fn did_change(&mut self, doc_id: u64, path: &Path, text: &str) {
        if !self.is_initialized() || !self.is_alive() || !is_python_lsp_path(path) {
            return;
        }
        let Some(entry) = self.synced_docs.get_mut(&doc_id) else {
            self.did_open(doc_id, path, text);
            return;
        };
        entry.lsp_version += 1;
        let uri = entry.uri.clone();
        let ver = entry.lsp_version;
        self.send_notification(
            "textDocument/didChange",
            json!({
                "textDocument": { "uri": uri, "version": ver },
                "contentChanges": [{ "text": text }],
            }),
        );
    }

    pub fn did_save(&mut self, doc_id: u64, path: &Path, text: &str) {
        if !self.is_initialized() || !self.is_alive() || !is_python_lsp_path(path) {
            return;
        }
        let uri = if let Some(entry) = self.synced_docs.get(&doc_id) {
            entry.uri.clone()
        } else {
            self.did_open(doc_id, path, text);
            path_to_file_uri(path)
        };
        self.send_notification(
            "textDocument/didSave",
            json!({
                "textDocument": { "uri": uri },
                "text": text,
            }),
        );
    }

    pub fn did_close(&mut self, doc_id: u64) {
        if let Some(entry) = self.synced_docs.remove(&doc_id) {
            if self.is_initialized() && self.is_alive() {
                self.send_notification(
                    "textDocument/didClose",
                    json!({
                        "textDocument": { "uri": entry.uri },
                    }),
                );
            }
        }
    }

    pub fn request_completion(
        &self,
        doc_id: u64,
        line: u32,
        utf16_col: u32,
        manual: bool,
    ) -> Option<u64> {
        if !self.is_initialized() || !self.is_alive() {
            return None;
        }
        let entry = self.synced_docs.get(&doc_id)?;
        let _ = manual;
        let params = json!({
            "textDocument": { "uri": entry.uri },
            "position": { "line": line, "character": utf16_col },
            "context": { "triggerKind": 1 },
        });
        self.send_request("textDocument/completion", params, PendingKind::Completion)
    }

    pub fn request_definition(&self, doc_id: u64, line: u32, utf16_col: u32) -> Option<u64> {
        if !self.is_initialized() || !self.is_alive() {
            return None;
        }
        let entry = self.synced_docs.get(&doc_id)?;
        let params = json!({
            "textDocument": { "uri": entry.uri },
            "position": { "line": line, "character": utf16_col },
        });
        self.send_request("textDocument/definition", params, PendingKind::Definition)
    }

    pub fn request_hover(&self, doc_id: u64, line: u32, utf16_col: u32) -> Option<u64> {
        if !self.is_initialized() || !self.is_alive() {
            return None;
        }
        let entry = self.synced_docs.get(&doc_id)?;
        let params = json!({
            "textDocument": { "uri": entry.uri },
            "position": { "line": line, "character": utf16_col },
        });
        self.send_request("textDocument/hover", params, PendingKind::Hover)
    }

    fn send_request(&self, method: &str, params: Value, kind: PendingKind) -> Option<u64> {
        let tx = self.writer_tx.as_ref()?;
        let id = self.next_id.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut pending) = self.pending.lock() {
            pending.insert(id, kind);
        }
        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        tx.send(WriterCmd::Frame(encode_lsp_message(&payload))).ok()?;
        Some(id)
    }

    fn send_notification(&self, method: &str, params: Value) {
        let Some(tx) = self.writer_tx.as_ref() else {
            return;
        };
        let payload = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        let _ = tx.send(WriterCmd::Frame(encode_lsp_message(&payload)));
    }

    /// Gracefully sends LSP `shutdown` + `exit`, closes `stdin` immediately via sentinel
    /// (avoiding deadlocks with `reader_thread`'s cloned sender), and force-terminates if
    /// still running so no orphan `pyrefly.exe` process remains.
    pub fn shutdown(&mut self) {
        if self.shutting_down.swap(true, Ordering::AcqRel) {
            return;
        }
        self.synced_docs.clear();

        if self.alive.load(Ordering::Acquire) {
            if self
                .send_request("shutdown", Value::Null, PendingKind::Shutdown)
                .is_some()
            {
                let _ = self.shutdown_ack_rx.recv_timeout(SHUTDOWN_TIMEOUT);
            }
            self.send_notification("exit", Value::Null);
        }

        // Send explicit `Close` sentinel so `writer_thread` drops `stdin` immediately even
        // though `reader_thread` still holds a cloned `reply_tx`.
        if let Some(tx) = self.writer_tx.take() {
            let _ = tx.send(WriterCmd::Close);
            drop(tx);
        }

        if let Some(mut child) = self.child.take() {
            let deadline = Instant::now() + EXIT_WAIT_TIMEOUT;
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(15));
                    }
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                }
            }
        }

        self.alive.store(false, Ordering::Release);
        if let Some(handle) = self.writer_thread.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.reader_thread.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.stderr_thread.take() {
            let _ = handle.join();
        }
        let _ = &self.stderr_tail;
    }
}

impl Drop for PyreflyClient {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn handle_incoming_message(
    msg: Value,
    pending: &Arc<Mutex<HashMap<u64, PendingKind>>>,
    initialized: &Arc<AtomicBool>,
    reply_tx: &Sender<WriterCmd>,
    event_tx: &Sender<PyreflyEvent>,
    shutdown_ack_tx: &Sender<()>,
) {
    let method = msg.get("method").and_then(Value::as_str);
    let id = msg.get("id").and_then(Value::as_u64);

    match (method, id) {
        // Server-initiated request -> reply immediately so Pyrefly never stalls waiting.
        (Some(req_method), Some(req_id)) => {
            let result = if req_method == "workspace/configuration" {
                let count = msg
                    .get("params")
                    .and_then(|p| p.get("items"))
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len);
                Value::Array(vec![Value::Null; count])
            } else {
                Value::Null
            };
            let reply = json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": result,
            });
            let _ = reply_tx.send(WriterCmd::Frame(encode_lsp_message(&reply)));
        }
        // Server notification.
        (Some("textDocument/publishDiagnostics"), None) => {
            if let Some(params) = msg.get("params") {
                if let Some(path) = params
                    .get("uri")
                    .and_then(Value::as_str)
                    .and_then(file_uri_to_path)
                {
                    let _ = event_tx.send(PyreflyEvent::Diagnostics {
                        path,
                        raw_params: params.clone(),
                    });
                }
            }
        }
        (Some(_), None) => {}
        // Response to a client request.
        (None, Some(resp_id)) => {
            let kind = pending.lock().ok().and_then(|mut m| m.remove(&resp_id));
            let Some(kind) = kind else {
                return;
            };
            let err_msg = msg.get("error").map(|e| {
                e.get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("LSP error")
                    .to_owned()
            });
            let result = msg.get("result").unwrap_or(&Value::Null);

            match kind {
                PendingKind::Initialize => {
                    if let Some(err) = err_msg {
                        let _ = event_tx.send(PyreflyEvent::Failed(format!(
                            "Pyrefly initialize failed: {err}"
                        )));
                    } else {
                        initialized.store(true, Ordering::Release);
                        let notif = json!({
                            "jsonrpc": "2.0",
                            "method": "initialized",
                            "params": {},
                        });
                        let _ = reply_tx.send(WriterCmd::Frame(encode_lsp_message(&notif)));
                        let _ = event_tx.send(PyreflyEvent::Initialized);
                    }
                }
                PendingKind::Completion => {
                    let payload = match err_msg {
                        Some(err) => Err(err),
                        None => Ok(parse_completion_response(result)),
                    };
                    let _ = event_tx.send(PyreflyEvent::Completion {
                        lsp_id: resp_id,
                        result: payload,
                    });
                }
                PendingKind::Definition => {
                    let payload = match err_msg {
                        Some(err) => Err(err),
                        None => Ok(parse_definition_response(result)),
                    };
                    let _ = event_tx.send(PyreflyEvent::Definition {
                        lsp_id: resp_id,
                        result: payload,
                    });
                }
                PendingKind::Hover => {
                    let payload = match err_msg {
                        Some(err) => Err(err),
                        None => Ok(parse_hover_response(result)),
                    };
                    let _ = event_tx.send(PyreflyEvent::Hover {
                        lsp_id: resp_id,
                        result: payload,
                    });
                }
                PendingKind::Shutdown => {
                    let _ = shutdown_ack_tx.try_send(());
                }
            }
        }
        (None, None) => {}
    }
}

fn format_exit_reason(prefix: &str, tail: &Arc<Mutex<VecDeque<String>>>) -> String {
    let lines: Vec<String> = tail
        .lock()
        .ok()
        .map(|buf| buf.iter().rev().take(4).rev().cloned().collect())
        .unwrap_or_default();
    if lines.is_empty() {
        prefix.to_owned()
    } else {
        format!("{prefix} — {}", lines.join(" | "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "pyrust_pyrefly_{label}_{}_{nonce}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn lsp_framing_roundtrips_utf8_and_partial_reads() {
        let msg1 = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": {
                "message": "سلام 🚀 café"
            }
        });
        let msg2 = json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": { "diagnostics": [] }
        });

        let mut stream = encode_lsp_message(&msg1);
        let extra = format!(
            "Content-Type: application/vscode-jsonrpc; charset=utf-8\r\nContent-Length: {}\r\n\r\n{}",
            serde_json::to_vec(&msg2).unwrap().len(),
            serde_json::to_string(&msg2).unwrap()
        );
        stream.extend_from_slice(extra.as_bytes());

        // Feed byte-by-byte to stress partial header & partial multi-byte UTF-8 body decoding.
        let mut decoder = LspMessageDecoder::new();
        let mut decoded = Vec::new();
        for b in &stream {
            decoder.push(&[*b]);
            while let Some(v) = decoder.try_decode().expect("valid frame") {
                decoded.push(v);
            }
        }
        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded[0], msg1);
        assert_eq!(decoded[1], msg2);
    }

    #[test]
    fn maps_completions_hover_diagnostics_and_definitions() {
        let comp_json = json!({
            "isIncomplete": false,
            "items": [
                {
                    "label": "read_csv",
                    "kind": 3,
                    "detail": "(path: str) -> DataFrame",
                    "insertText": "read_csv(${1:path})$0",
                    "insertTextFormat": 2,
                    "documentation": { "kind": "markdown", "value": "Load CSV file." }
                },
                {
                    "label": "DataFrame",
                    "kind": 7,
                    "detail": "class",
                    "documentation": "Tabular dataset"
                },
                {
                    "label": "os",
                    "kind": 9
                }
            ]
        });
        let items = parse_completion_response(&comp_json);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].label, "read_csv");
        assert_eq!(items[0].kind, CompletionKind::Function);
        assert_eq!(items[0].detail.as_deref(), Some("(path: str) -> DataFrame"));
        assert_eq!(items[0].insert_text.as_deref(), Some("read_csv(path)"));
        assert_eq!(items[0].documentation.as_deref(), Some("Load CSV file."));
        assert_eq!(items[1].kind, CompletionKind::Class);
        assert_eq!(items[1].documentation.as_deref(), Some("Tabular dataset"));
        assert_eq!(items[2].kind, CompletionKind::Module);
        assert_eq!(items[2].insert_text, None);

        // Hover formats both MarkupContent and MarkedString arrays.
        let hover_md = json!({ "contents": { "kind": "markdown", "value": "**int** — integer" } });
        assert_eq!(
            parse_hover_response(&hover_md).as_deref(),
            Some("**int** — integer")
        );
        let hover_arr = json!({
            "contents": [
                { "language": "python", "value": "def f(x: int) -> str" },
                "Returns string."
            ]
        });
        assert_eq!(
            parse_hover_response(&hover_arr).as_deref(),
            Some("```python\ndef f(x: int) -> str\n```\n\nReturns string.")
        );

        // Diagnostics with UTF-16 position conversion on multi-byte line.
        let src = "x = '🚀' + bad_name\n";
        let uri = path_to_file_uri(Path::new(if cfg!(windows) {
            r"C:\proj\my app\main.py"
        } else {
            "/proj/my app/main.py"
        }));
        let pub_diag = json!({
            "uri": uri,
            "diagnostics": [{
                "range": {
                    "start": { "line": 0, "character": 11 },
                    "end": { "line": 0, "character": 19 }
                },
                "severity": 1,
                "code": "unknown-name",
                "message": "Could not find name `bad_name`"
            }]
        });
        let (path, diags) = parse_publish_diagnostics(&pub_diag, Some(src));
        assert!(path.is_some());
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].severity, DiagnosticSeverity::Error);
        assert_eq!(diags[0].code.as_deref(), Some("unknown-name"));
        assert_eq!(diags[0].line, 0);
        // UTF-16 col 11 (`'🚀'` takes 2 UTF-16 units) maps to Unicode char col 10 (`bad_name`).
        assert_eq!(diags[0].col, 10);
        assert_eq!(diags[0].end_col, 18);

        // Definition supports Location, Location[], and LocationLink[].
        let loc_link = json!([{
            "targetUri": uri,
            "targetRange": { "start": { "line": 10, "character": 0 }, "end": { "line": 12, "character": 0 } },
            "targetSelectionRange": { "start": { "line": 10, "character": 4 }, "end": { "line": 10, "character": 9 } }
        }]);
        let def = parse_definition_response(&loc_link).expect("definition parsed");
        assert_eq!((def.line, def.col), (10, 4));
        assert!(def.path.unwrap().ends_with("main.py"));

        // Verify UTF-8 byte -> LSP UTF-16 position roundtrip.
        let byte_pos = src.find("bad_name").unwrap();
        assert_eq!(byte_offset_to_lsp_position(src, byte_pos), (0, 11));
    }

    #[test]
    fn uri_roundtrip_handles_spaces_and_unicode() {
        let original = if cfg!(windows) {
            PathBuf::from(r"C:\Users\Demo User\پروژه\app.py")
        } else {
            PathBuf::from("/home/demo user/پروژه/app.py")
        };
        let uri = path_to_file_uri(&original);
        assert!(uri.starts_with("file:///"));
        assert!(!uri.contains(' '));
        assert_eq!(file_uri_to_path(&uri), Some(original));
    }

    #[test]
    fn discovery_handles_quotes_dirs_missing_custom_and_priority() {
        let root = temp_dir("discover");
        let empty_ws = root.join("empty_ws");
        let empty_app = root.join("empty_app");
        let empty_path = root.join("empty_path");
        fs::create_dir_all(&empty_ws).unwrap();
        fs::create_dir_all(&empty_app).unwrap();
        fs::create_dir_all(&empty_path).unwrap();

        let missing_custom = root.join("missing_pyrefly.exe");
        let none_found = discover_pyrefly_with(
            Some(missing_custom.to_str().unwrap()),
            None,
            Some(&empty_ws),
            Some(&empty_app),
            Some(empty_path.as_os_str()),
        );
        assert_eq!(
            none_found,
            PyreflyDiscovery::CustomPathMissing(missing_custom)
        );
        assert_eq!(
            discover_pyrefly_with(
                None,
                None,
                Some(&empty_ws),
                Some(&empty_app),
                Some(empty_path.as_os_str()),
            ),
            PyreflyDiscovery::NotFound
        );

        let exe_name = if cfg!(windows) {
            "pyrefly.exe"
        } else {
            "pyrefly"
        };
        let path_bin = empty_path.join(exe_name);
        let app_bin_dir = empty_app.join("bin");
        let venv_dir = venv_bin_dir(&empty_ws.join(".venv"));
        let custom_dir = root.join("custom_dir");
        let custom_nested = custom_dir.join("bin");
        fs::create_dir_all(&app_bin_dir).unwrap();
        fs::create_dir_all(&venv_dir).unwrap();
        fs::create_dir_all(&custom_nested).unwrap();
        let app_bin = app_bin_dir.join(exe_name);
        let venv_bin = venv_dir.join(exe_name);
        let custom_bin = root.join(format!("custom_{exe_name}"));
        let custom_dir_bin = custom_nested.join(exe_name);
        fs::write(&path_bin, b"").unwrap();
        fs::write(&app_bin, b"").unwrap();
        fs::write(&venv_bin, b"").unwrap();
        fs::write(&custom_bin, b"").unwrap();
        fs::write(&custom_dir_bin, b"").unwrap();

        // Priority 1a: exact custom path (including surrounding double/single quotes).
        let quoted_double = format!("  \"{}\"  ", custom_bin.display());
        assert_eq!(
            discover_pyrefly_with(
                Some(&quoted_double),
                None,
                Some(&empty_ws),
                Some(&empty_app),
                Some(empty_path.as_os_str()),
            ),
            PyreflyDiscovery::Found(custom_bin.clone())
        );
        let quoted_single = format!("'{}'", custom_bin.display());
        assert_eq!(
            discover_pyrefly_with(
                Some(&quoted_single),
                None,
                Some(&empty_ws),
                Some(&empty_app),
                Some(empty_path.as_os_str()),
            ),
            PyreflyDiscovery::Found(custom_bin)
        );

        // Priority 1b: directory path resolves nested `bin/pyrefly(.exe)`.
        assert_eq!(
            discover_pyrefly_with(
                custom_dir.to_str(),
                None,
                Some(&empty_ws),
                Some(&empty_app),
                Some(empty_path.as_os_str()),
            ),
            PyreflyDiscovery::Found(custom_dir_bin)
        );

        // Priority 2: active venv / workspace .venv
        assert_eq!(
            discover_pyrefly_with(
                None,
                None,
                Some(&empty_ws),
                Some(&empty_app),
                Some(empty_path.as_os_str()),
            ),
            PyreflyDiscovery::Found(venv_bin)
        );
        // Priority 3: app-local bin/
        assert_eq!(
            discover_pyrefly_with(
                None,
                None,
                None,
                Some(&empty_app),
                Some(empty_path.as_os_str()),
            ),
            PyreflyDiscovery::Found(app_bin)
        );
        // Priority 4: PATH
        assert_eq!(
            discover_pyrefly_with(None, None, None, None, Some(empty_path.as_os_str())),
            PyreflyDiscovery::Found(path_bin)
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn utf16_positions_handle_persian_and_emoji_without_panicking() {
        // 'ی' and 'ک' are 2-byte UTF-8 / 1 UTF-16 unit; '🚀' is 4-byte UTF-8 / 2 UTF-16 units.
        let src = "x = 'یک' + '🚀' + هدف\r\n";
        let target_byte = src.find("هدف").unwrap();
        let (line, utf16_col) = byte_offset_to_lsp_position(src, target_byte);
        assert_eq!(line, 0);
        // Characters before `هدف`: x(1) ' '(1) =(1) ' '(1) '(1) ی(1) ک(1) '(1) ' '(1) +(1) ' '(1) '(1) 🚀(2) '(1) ' '(1) +(1) ' '(1) = 18 UTF-16 units.
        assert_eq!(utf16_col, 18);

        let (char_col, byte_back) = lsp_position_to_char_and_byte(src, 0, utf16_col);
        assert_eq!(char_col, 17);
        assert_eq!(byte_back, target_byte);

        // Passing a byte offset inside multi-byte 'ی' must snap cleanly instead of panicking.
        let inside_yeh = src.find('ی').unwrap() + 1;
        let (snapped_line, snapped_col) = byte_offset_to_lsp_position(src, inside_yeh);
        assert_eq!((snapped_line, snapped_col), (0, 5));

        // Passing a UTF-16 column inside a surrogate pair (`🚀` spans 12..14) must snap cleanly.
        let (surr_char, surr_byte) = lsp_position_to_char_and_byte(src, 0, 13);
        assert_eq!(surr_char, 12);
        assert_eq!(surr_byte, src.find('🚀').unwrap());
    }

    #[test]
    fn filters_and_ranks_unfiltered_lsp_completions() {
        let items = vec![
            CompletionItem::simple("BaseExceptionGroup".to_owned(), CompletionKind::Class, None),
            CompletionItem::simple("BrokenPipeError".to_owned(), CompletionKind::Class, None),
            CompletionItem::simple("repr".to_owned(), CompletionKind::Function, None),
            CompletionItem::simple("property".to_owned(), CompletionKind::Class, None),
            CompletionItem::simple("print".to_owned(), CompletionKind::Function, None),
            CompletionItem::simple("PREFIX".to_owned(), CompletionKind::Variable, None),
        ];
        let filtered = filter_and_rank_completions(items, "pr", 50);
        let labels: Vec<&str> = filtered.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(labels, vec!["print", "property", "PREFIX", "repr"]);
    }

    #[test]
    fn mock_lsp_handshake_did_open_completion_and_clean_shutdown() {
        let Some(python) = find_test_python() else {
            return;
        };
        let root = temp_dir("mock_lsp");
        let script = root.join("mock_lsp.py");
        let sample_py = root.join("sample.py");
        fs::write(&sample_py, "print('hello')\n").unwrap();
        fs::write(
            &script,
            concat!(
                "import json, sys\n",
                "def read_msg():\n",
                "    headers = {}\n",
                "    while True:\n",
                "        line = sys.stdin.buffer.readline()\n",
                "        if not line:\n",
                "            return None\n",
                "        if line in (b'\\r\\n', b'\\n'):\n",
                "            break\n",
                "        k, v = line.decode('ascii').split(':', 1)\n",
                "        headers[k.strip().lower()] = v.strip()\n",
                "    n = int(headers.get('content-length', '0'))\n",
                "    body = sys.stdin.buffer.read(n)\n",
                "    return json.loads(body.decode('utf-8'))\n",
                "def send(obj):\n",
                "    raw = json.dumps(obj).encode('utf-8')\n",
                "    sys.stdout.buffer.write(f'Content-Length: {len(raw)}\\r\\n\\r\\n'.encode('ascii') + raw)\n",
                "    sys.stdout.buffer.flush()\n",
                "opened = False\n",
                "while True:\n",
                "    msg = read_msg()\n",
                "    if msg is None:\n",
                "        break\n",
                "    method = msg.get('method')\n",
                "    mid = msg.get('id')\n",
                "    if method == 'initialize':\n",
                "        send({'jsonrpc': '2.0', 'id': mid, 'result': {'capabilities': {}}})\n",
                "    elif method == 'textDocument/didOpen':\n",
                "        opened = True\n",
                "        send({'jsonrpc': '2.0', 'method': 'textDocument/publishDiagnostics', 'params': {'uri': msg['params']['textDocument']['uri'], 'diagnostics': [{'range': {'start': {'line': 0, 'character': 0}, 'end': {'line': 0, 'character': 1}}, 'severity': 1, 'message': 'err'}]}})\n",
                "    elif method == 'textDocument/didChange':\n",
                "        text = msg['params']['contentChanges'][0]['text']\n",
                "        diags = [] if 'FIXED' in text else [{'range': {'start': {'line': 0, 'character': 0}, 'end': {'line': 0, 'character': 1}}, 'severity': 1, 'message': 'err'}]\n",
                "        send({'jsonrpc': '2.0', 'method': 'textDocument/publishDiagnostics', 'params': {'uri': msg['params']['textDocument']['uri'], 'diagnostics': diags}})\n",
                "    elif method == 'textDocument/completion':\n",
                "        pos = msg.get('params', {}).get('position', {})\n",
                "        if pos.get('line') == 99:\n",
                "            send({'jsonrpc': '2.0', 'id': mid, 'error': {'code': -32603, 'message': 'boom'}})\n",
                "        else:\n",
                "            items = [{'label': 'Alpha', 'kind': 3}, {'label': 'print', 'kind': 3}] if opened else []\n",
                "            send({'jsonrpc': '2.0', 'id': mid, 'result': {'isIncomplete': False, 'items': items}})\n",
                "    elif method == 'shutdown':\n",
                "        send({'jsonrpc': '2.0', 'id': mid, 'result': None})\n",
                "    elif method == 'exit':\n",
                "        break\n",
            ),
        )
        .unwrap();

        let (mut client, rx) =
            PyreflyClient::start_with_args(python, &["-u", script.to_str().unwrap()], Some(&root))
                .expect("spawn mock lsp");
        let init_ev = rx.recv_timeout(Duration::from_secs(5)).expect("init event");
        assert!(matches!(init_ev, PyreflyEvent::Initialized));

        client.did_open(1, &sample_py, "print('hello')\n");
        let open_diag_ev = rx.recv_timeout(Duration::from_secs(5)).expect("open diag event");
        match open_diag_ev {
            PyreflyEvent::Diagnostics { raw_params, .. } => {
                let (_, diags) = parse_publish_diagnostics(&raw_params, Some("print('hello')\n"));
                assert_eq!(diags.len(), 1);
            }
            other => panic!("expected open diagnostics, got {other:?}"),
        }

        // Fix the file via `didChange` and verify Pyrefly clears diagnostics to `[]`.
        let fixed_text = "# FIXED سلام\nprint('hello')\n";
        client.did_change(1, &sample_py, fixed_text);
        let clear_diag_ev = rx.recv_timeout(Duration::from_secs(5)).expect("clear diag event");
        match clear_diag_ev {
            PyreflyEvent::Diagnostics { raw_params, .. } => {
                let (_, diags) = parse_publish_diagnostics(&raw_params, Some(fixed_text));
                assert!(diags.is_empty(), "expected empty diagnostics after fix, got {diags:?}");
            }
            other => panic!("expected cleared diagnostics, got {other:?}"),
        }

        let req_id = client.request_completion(1, 1, 2, true).expect("comp req");
        let comp_ev = rx.recv_timeout(Duration::from_secs(5)).expect("comp event");
        match comp_ev {
            PyreflyEvent::Completion { lsp_id, result } => {
                assert_eq!(lsp_id, req_id);
                let items = result.expect("ok completion");
                let filtered = filter_and_rank_completions(items, "pr", 50);
                assert_eq!(filtered.len(), 1);
                assert_eq!(filtered[0].label, "print");
            }
            other => panic!("expected completion, got {other:?}"),
        }

        // Verify LSP completion error is surfaced cleanly so backend falls back to built-in.
        let err_req_id = client.request_completion(1, 99, 0, true).expect("err comp req");
        let err_ev = rx.recv_timeout(Duration::from_secs(5)).expect("err comp event");
        match err_ev {
            PyreflyEvent::Completion { lsp_id, result } => {
                assert_eq!(lsp_id, err_req_id);
                assert!(result.is_err());
            }
            other => panic!("expected errored completion event, got {other:?}"),
        }

        // Shutdown must complete promptly without deadlocking on cloned `reply_tx`.
        let start = Instant::now();
        client.shutdown();
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "shutdown took too long: {:?}",
            start.elapsed()
        );

        // Regression test: shutting down a server that ignores requests before `stdin` EOF
        // must NOT deadlock `writer_thread.join()` via `reader_thread`'s cloned `reply_tx`.
        let stall_script = root.join("stall_lsp.py");
        fs::write(&stall_script, "import sys\nsys.stdin.buffer.read()\n").unwrap();
        let (mut stall_client, _stall_rx) = PyreflyClient::start_with_args(
            find_test_python().unwrap(),
            &["-u", stall_script.to_str().unwrap()],
            Some(&root),
        )
        .expect("spawn stall lsp");
        let stall_start = Instant::now();
        stall_client.shutdown();
        assert!(
            stall_start.elapsed() < Duration::from_secs(2),
            "early shutdown deadlocked or timed out: {:?}",
            stall_start.elapsed()
        );
        let _ = fs::remove_dir_all(&root);
    }

    fn find_test_python() -> Option<PathBuf> {
        for candidate in ["python", "python3"] {
            if let Ok(out) = hidden_command(candidate).arg("--version").output() {
                if out.status.success() {
                    return Some(PathBuf::from(candidate));
                }
            }
        }
        None
    }
}
