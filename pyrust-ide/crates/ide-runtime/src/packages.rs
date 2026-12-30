use crate::env::{detect_uv_executable, hidden_command};
use crate::{RepaintFn, RuntimeEvent, TerminalLineKind};
use crossbeam_channel::Sender;
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use serde_json::Value;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const PTY_COLS: u16 = 110;
const PTY_ROWS: u16 = 30;
const REPLACE_THROTTLE: Duration = Duration::from_millis(40);

const LIST_PACKAGES_SCRIPT: &str = r#"
import importlib.metadata as md, json
items = []
for d in md.distributions():
    name = (d.metadata.get("Name") or "").strip()
    if not name:
        continue
    version = (d.version or "").strip()
    summary = (d.metadata.get("Summary") or "").strip()
    editable = False
    try:
        raw = d.read_text("direct_url.json")
        if raw:
            info = json.loads(raw)
            editable = bool(info.get("dir_info", {}).get("editable", False))
    except Exception:
        pass
    items.append({"name": name, "version": version, "summary": summary, "editable": editable})
print(json.dumps(items))
"#;

#[derive(Debug, Clone, PartialEq)]
pub struct PackageProgress {
    pub label: String,
    pub fraction: Option<f32>,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamLineEvent {
    pub text: String,
    pub replace_last: bool,
    pub finalized: bool,
}

/// Strips ANSI CSI (`\x1b[...X`), OSC (`\x1b]...\x07` or `\x1b]...\x1b\\`),
/// and short escape sequences while preserving normal UTF-8 text and `\r` / `\n`.
pub fn strip_ansi_sequences(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\x1b' {
            out.push(ch);
            continue;
        }
        match chars.peek().copied() {
            Some('[') => {
                chars.next();
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                chars.next();
                let mut prev_esc = false;
                for c in chars.by_ref() {
                    if c == '\x07' || (prev_esc && c == '\\') {
                        break;
                    }
                    prev_esc = c == '\x1b';
                }
            }
            Some('(' | ')' | '*' | '+') => {
                chars.next();
                let _ = chars.next();
            }
            Some(_) => {
                let _ = chars.next();
            }
            None => break,
        }
    }
    out
}

/// Incremental chunked parser handling split UTF-8, split ANSI escapes, `\r` in-place
/// updates, `\r\n` CRLF, and `\n` finalization for PTY and pipe streams.
#[derive(Default)]
pub struct StreamLineParser {
    pending_utf8: Vec<u8>,
    pending_escape: String,
    current: String,
    replace_next: bool,
    last_was_cr: bool,
}

impl StreamLineParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_bytes(&mut self, bytes: &[u8]) -> Vec<StreamLineEvent> {
        self.pending_utf8.extend_from_slice(bytes);
        let mut text = String::new();
        loop {
            match std::str::from_utf8(&self.pending_utf8) {
                Ok(valid) => {
                    text.push_str(valid);
                    self.pending_utf8.clear();
                    break;
                }
                Err(err) => {
                    let valid_up_to = err.valid_up_to();
                    if valid_up_to > 0 {
                        if let Ok(prefix) = std::str::from_utf8(&self.pending_utf8[..valid_up_to]) {
                            text.push_str(prefix);
                        }
                        self.pending_utf8.drain(..valid_up_to);
                    }
                    if let Some(error_len) = err.error_len() {
                        text.push('\u{fffd}');
                        self.pending_utf8.drain(..error_len);
                    } else {
                        // Incomplete trailing UTF-8 sequence; wait for the next chunk.
                        break;
                    }
                }
            }
        }
        self.push_str(&text)
    }

    pub fn push_str(&mut self, chunk: &str) -> Vec<StreamLineEvent> {
        let mut events = Vec::new();
        let combined = if self.pending_escape.is_empty() {
            chunk.to_owned()
        } else {
            let mut s = std::mem::take(&mut self.pending_escape);
            s.push_str(chunk);
            s
        };
        let (complete, trailing_esc) = split_trailing_incomplete_escape(&combined);
        if !trailing_esc.is_empty() {
            self.pending_escape.push_str(trailing_esc);
        }
        let cleaned = strip_ansi_sequences(complete);

        for ch in cleaned.chars() {
            match ch {
                '\r' => {
                    if !self.current.is_empty() {
                        let line = std::mem::take(&mut self.current);
                        events.push(StreamLineEvent {
                            text: line,
                            replace_last: self.replace_next,
                            finalized: false,
                        });
                        self.replace_next = true;
                    }
                    self.last_was_cr = true;
                }
                '\n' => {
                    if self.last_was_cr && self.current.is_empty() {
                        // Finalizes the preceding `\r`-terminated line cleanly without a blank row.
                        self.last_was_cr = false;
                        self.replace_next = false;
                    } else {
                        let line = std::mem::take(&mut self.current);
                        events.push(StreamLineEvent {
                            text: line,
                            replace_last: self.replace_next,
                            finalized: true,
                        });
                        self.last_was_cr = false;
                        self.replace_next = false;
                    }
                }
                '\x08' => {
                    self.current.pop();
                    self.last_was_cr = false;
                }
                c if c.is_control() && c != '\t' => {}
                c => {
                    self.current.push(c);
                    self.last_was_cr = false;
                }
            }
        }
        events
    }

    pub fn finish(&mut self) -> Vec<StreamLineEvent> {
        let mut events = Vec::new();
        if !self.pending_utf8.is_empty() {
            let leftover = String::from_utf8_lossy(&self.pending_utf8).into_owned();
            self.pending_utf8.clear();
            events.extend(self.push_str(&leftover));
        }
        if !self.pending_escape.is_empty() {
            self.pending_escape.clear();
        }
        if !self.current.is_empty() {
            events.push(StreamLineEvent {
                text: std::mem::take(&mut self.current),
                replace_last: self.replace_next,
                finalized: true,
            });
            self.replace_next = false;
        }
        events
    }
}

fn split_trailing_incomplete_escape(s: &str) -> (&str, &str) {
    let bytes = s.as_bytes();
    let Some(esc_pos) = bytes.iter().rposition(|&b| b == 0x1b) else {
        return (s, "");
    };
    let tail = &s[esc_pos..];
    let tail_bytes = tail.as_bytes();
    if tail_bytes.len() == 1 {
        return (&s[..esc_pos], tail);
    }
    match tail_bytes[1] {
        b'[' => {
            if tail_bytes[2..].iter().any(|&b| (0x40..=0x7e).contains(&b)) {
                (s, "")
            } else {
                (&s[..esc_pos], tail)
            }
        }
        b']' => {
            let has_bel = tail_bytes[2..].contains(&0x07);
            let has_st = tail_bytes[2..].windows(2).any(|w| w == b"\x1b\\");
            if has_bel || has_st {
                (s, "")
            } else {
                (&s[..esc_pos], tail)
            }
        }
        b'(' | b')' | b'*' | b'+' if tail_bytes.len() < 3 => (&s[..esc_pos], tail),
        _ => (s, ""),
    }
}

/// Extracts compact download/install progress information from `pip` and `uv` output lines.
pub fn parse_package_progress(line: &str) -> Option<PackageProgress> {
    let cleaned = strip_ansi_sequences(line);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }

    let pct = extract_percentage(trimmed);
    let ratio = extract_byte_ratio(trimmed);
    let computed_fraction = pct
        .map(|p| (p / 100.0_f32).clamp(0.0_f32, 1.0_f32))
        .or_else(|| ratio.as_ref().map(|r| r.fraction));

    let format_detail = |frac: Option<f32>| -> String {
        match (frac, ratio.as_ref()) {
            (Some(f), Some(r)) => format!("{}% ({})", (f * 100.0_f32).round() as u32, r.display),
            (Some(f), None) => format!("{}%", (f * 100.0_f32).round() as u32),
            (None, Some(r)) => r.display.clone(),
            (None, None) => String::new(),
        }
    };

    if let Some(rest) = trimmed.strip_prefix("Downloading ") {
        let pkg_token = rest
            .split_whitespace()
            .next()
            .unwrap_or("package")
            .trim_end_matches(':');
        let detail = format_detail(computed_fraction);
        return Some(PackageProgress {
            label: format!("Downloading {pkg_token}"),
            fraction: computed_fraction,
            detail,
        });
    }

    if trimmed.starts_with("Resolved ") && trimmed.contains("package") {
        return Some(PackageProgress {
            label: truncate_label(trimmed, 68),
            fraction: computed_fraction,
            detail: format_detail(computed_fraction),
        });
    }
    if trimmed.starts_with("Prepared ") && trimmed.contains("package") {
        return Some(PackageProgress {
            label: truncate_label(trimmed, 68),
            fraction: computed_fraction,
            detail: format_detail(computed_fraction),
        });
    }
    if trimmed.starts_with("Installed ") && trimmed.contains("package") {
        return Some(PackageProgress {
            label: truncate_label(trimmed, 68),
            fraction: Some(1.0_f32),
            detail: "100%".to_owned(),
        });
    }
    if trimmed.starts_with("Installing collected packages") {
        return Some(PackageProgress {
            label: "Installing collected packages...".to_owned(),
            fraction: None,
            detail: String::new(),
        });
    }
    if trimmed.starts_with("Successfully installed") {
        return Some(PackageProgress {
            label: "Installed successfully".to_owned(),
            fraction: Some(1.0_f32),
            detail: "100%".to_owned(),
        });
    }
    if trimmed.starts_with("Collecting ") || trimmed.starts_with("Building wheel") {
        return Some(PackageProgress {
            label: truncate_label(trimmed, 72),
            fraction: None,
            detail: String::new(),
        });
    }
    if trimmed.starts_with("Uninstalling ") {
        return Some(PackageProgress {
            label: truncate_label(trimmed, 72),
            fraction: None,
            detail: String::new(),
        });
    }
    if trimmed.starts_with("Successfully uninstalled") {
        return Some(PackageProgress {
            label: truncate_label(trimmed, 72),
            fraction: Some(1.0_f32),
            detail: "100%".to_owned(),
        });
    }

    // Standalone progress bar line (e.g. pip's `   ━━━━ 185.2/440.1 MB 12.4 MB/s eta 0:00:21` or `42%`).
    let has_bar_hint = trimmed.contains('\u{2501}')
        || trimmed.contains('\u{2588}')
        || trimmed.contains('\u{2500}')
        || trimmed.contains("/s")
        || trimmed.contains("eta ")
        || trimmed.contains("ETA ");
    if computed_fraction.is_some() && (has_bar_hint || ratio.is_some() || pct.is_some()) {
        // Also support `uv` package lines like `torch  ---  42% 18.2/43.1 MiB`.
        let label = extract_uv_bar_label(trimmed).unwrap_or_else(|| "Downloading...".to_owned());
        return Some(PackageProgress {
            label,
            fraction: computed_fraction,
            detail: format_detail(computed_fraction),
        });
    }

    None
}

struct ParsedByteRatio {
    fraction: f32,
    display: String,
}

fn extract_percentage(s: &str) -> Option<f32> {
    let bytes = s.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if b != b'%' {
            continue;
        }
        let mut start = idx;
        while start > 0 && (bytes[start - 1].is_ascii_digit() || bytes[start - 1] == b'.') {
            start -= 1;
        }
        if start < idx {
            if let Ok(val) = s[start..idx].parse::<f32>() {
                if (0.0_f32..=100.0_f32).contains(&val) {
                    return Some(val);
                }
            }
        }
    }
    None
}

fn extract_byte_ratio(s: &str) -> Option<ParsedByteRatio> {
    const UNITS: &[(&str, f32)] = &[
        ("GiB", 1024.0 * 1024.0 * 1024.0),
        ("MiB", 1024.0 * 1024.0),
        ("KiB", 1024.0),
        ("GB", 1e9),
        ("MB", 1e6),
        ("kB", 1e3),
        ("KB", 1e3),
        ("B", 1.0),
    ];

    let tokens: Vec<&str> = s.split_whitespace().collect();
    for i in 0..tokens.len() {
        let tok = tokens[i].trim_matches(|c: char| matches!(c, '(' | ')' | ',' | ';'));
        // Pattern 1: `12.4/45.2` followed by `MB`
        if let Some((a_str, b_str)) = tok.split_once('/') {
            if let (Ok(a), Ok(b)) = (a_str.parse::<f32>(), b_str.parse::<f32>()) {
                if b > 0.0_f32 && a >= 0.0_f32 && a <= b * 1.05_f32 {
                    if let Some(&next) = tokens.get(i + 1) {
                        let unit = next.trim_matches(|c: char| matches!(c, '(' | ')' | ',' | ';'));
                        if UNITS.iter().any(|(u, _)| u.eq_ignore_ascii_case(unit)) {
                            return Some(ParsedByteRatio {
                                fraction: (a / b).clamp(0.0_f32, 1.0_f32),
                                display: format!("{a_str} / {b_str} {unit}"),
                            });
                        }
                    }
                }
            }
            // Pattern 2: `12.4MB/45.2MB`
            if let (Some((av, au)), Some((bv, bu))) = (parse_value_unit(a_str, UNITS), parse_value_unit(b_str, UNITS)) {
                let total = bv * bu.1;
                if total > 0.0_f32 && av >= 0.0_f32 {
                    let frac = ((av * au.1) / total).clamp(0.0_f32, 1.0_f32);
                    return Some(ParsedByteRatio {
                        fraction: frac,
                        display: format!("{av:.1} {} / {bv:.1} {}", au.0, bu.0),
                    });
                }
            }
        }

        // Pattern 3: `185.2 MiB / 440.1 MiB`
        if tok == "/" && i >= 2 && i + 2 < tokens.len() {
            let a_str = tokens[i - 2];
            let a_unit = tokens[i - 1];
            let b_str = tokens[i + 1];
            let b_unit = tokens[i + 2].trim_matches(|c: char| matches!(c, '(' | ')' | ',' | ';'));
            if let (Ok(av), Ok(bv), Some(am), Some(bm)) = (
                a_str.parse::<f32>(),
                b_str.parse::<f32>(),
                UNITS.iter().find(|(u, _)| u.eq_ignore_ascii_case(a_unit)),
                UNITS.iter().find(|(u, _)| u.eq_ignore_ascii_case(b_unit)),
            ) {
                let total = bv * bm.1;
                if total > 0.0_f32 && av >= 0.0_f32 {
                    let frac = ((av * am.1) / total).clamp(0.0_f32, 1.0_f32);
                    return Some(ParsedByteRatio {
                        fraction: frac,
                        display: format!("{a_str} {} / {b_str} {}", am.0, bm.0),
                    });
                }
            }
        }
    }
    None
}

fn parse_value_unit<'a>(
    token: &str,
    units: &'a [(&'static str, f32)],
) -> Option<(f32, &'a (&'static str, f32))> {
    for unit in units {
        if let Some(num) = token.strip_suffix(unit.0) {
            if let Ok(val) = num.parse::<f32>() {
                return Some((val, unit));
            }
        }
    }
    None
}

fn extract_uv_bar_label(trimmed: &str) -> Option<String> {
    let first = trimmed.split_whitespace().next()?;
    let is_name = first
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && !first.ends_with('%')
        && !first.eq_ignore_ascii_case("eta")
        && !first.contains('/')
        && !first.contains('\u{2501}')
        && !first.contains('\u{2588}')
        && !first.contains('\u{2500}');
    is_name.then(|| format!("Downloading {first}"))
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_owned()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(3)).collect();
        out.push_str("...");
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledPackage {
    pub name: String,
    pub version: String,
    pub summary: String,
    pub latest_version: Option<String>,
    pub is_editable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageActionKind {
    Install,
    Upgrade,
    Uninstall,
    InstallRequirements,
    FreezeRequirements,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageOperationResult {
    pub action: PackageActionKind,
    pub ok: bool,
    pub summary: String,
    pub mutates_env: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageCommandSpec {
    Install { specs: Vec<String>, upgrade: bool },
    Uninstall { packages: Vec<String> },
    InstallRequirements { req_file: PathBuf },
    FreezeRequirements,
    Outdated,
}

/// Normalizes a Python distribution name for deduplication and outdated lookups (PEP 503-style).
pub fn normalize_package_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut prev_dash = false;
    for ch in name.trim().chars() {
        if matches!(ch, '-' | '_' | '.') {
            if !prev_dash && !out.is_empty() {
                out.push('-');
                prev_dash = true;
            }
        } else {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Parses comma- or whitespace-separated pip package specs and rejects flag injection / control chars.
pub fn parse_package_specs(raw: &str) -> Result<Vec<String>, String> {
    if raw.chars().any(char::is_control) {
        return Err("Package specification contains invalid control characters.".to_owned());
    }
    let specs: Vec<String> = raw
        .split(|ch: char| ch == ',' || ch.is_whitespace())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if specs.is_empty() {
        return Err("Enter at least one package name.".to_owned());
    }
    for spec in &specs {
        if spec.starts_with('-') {
            return Err(format!(
                "Invalid package spec '{spec}': flags starting with '-' are not allowed."
            ));
        }
    }
    Ok(specs)
}

/// Parses JSON output produced by `LIST_PACKAGES_SCRIPT` (`importlib.metadata.distributions()`).
pub fn parse_installed_packages_json(raw: &str) -> Result<Vec<InstalledPackage>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let value: Value = serde_json::from_str(trimmed)
        .map_err(|e| format!("Failed to parse installed packages JSON: {e}"))?;
    let arr = value
        .as_array()
        .ok_or_else(|| "Installed packages JSON must be an array.".to_owned())?;

    let mut dedup: HashMap<String, InstalledPackage> = HashMap::new();
    for item in arr {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if name.is_empty() {
            continue;
        }
        let version = item
            .get("version")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_owned();
        let summary = item
            .get("summary")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_owned();
        let is_editable = item
            .get("editable")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let key = normalize_package_name(name);
        dedup.entry(key).or_insert_with(|| InstalledPackage {
            name: name.to_owned(),
            version,
            summary,
            latest_version: None,
            is_editable,
        });
    }

    let mut list: Vec<InstalledPackage> = dedup.into_values().collect();
    list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(list)
}

/// Parses JSON output from `pip list --outdated --format=json` or `uv pip list --outdated --format=json`.
pub fn parse_outdated_packages_json(raw: &str) -> Result<HashMap<String, String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(HashMap::new());
    }
    let value: Value = serde_json::from_str(trimmed)
        .map_err(|e| format!("Failed to parse outdated packages JSON: {e}"))?;
    let arr = value
        .as_array()
        .ok_or_else(|| "Outdated packages JSON must be an array.".to_owned())?;

    let mut map = HashMap::new();
    for item in arr {
        let Some(name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        let Some(latest) = item.get("latest_version").and_then(Value::as_str) else {
            continue;
        };
        if !name.trim().is_empty() && !latest.trim().is_empty() {
            map.insert(normalize_package_name(name), latest.trim().to_owned());
        }
    }
    Ok(map)
}

/// Builds `(program, args)` preferring `uv pip` when `uv_path` is provided, falling back to `python -m pip`.
pub fn build_package_command_spec(
    python_path: &Path,
    spec: &PackageCommandSpec,
    uv_path: Option<&Path>,
) -> (PathBuf, Vec<OsString>) {
    let mut args = Vec::new();
    if let Some(uv) = uv_path {
        args.push(OsString::from("pip"));
        match spec {
            PackageCommandSpec::Install { specs, upgrade } => {
                args.push(OsString::from("install"));
                args.push(OsString::from("--python"));
                args.push(python_path.as_os_str().to_os_string());
                if *upgrade {
                    args.push(OsString::from("--upgrade"));
                }
                for s in specs {
                    args.push(OsString::from(s));
                }
            }
            PackageCommandSpec::Uninstall { packages } => {
                args.push(OsString::from("uninstall"));
                args.push(OsString::from("--python"));
                args.push(python_path.as_os_str().to_os_string());
                for p in packages {
                    args.push(OsString::from(p));
                }
            }
            PackageCommandSpec::InstallRequirements { req_file } => {
                args.push(OsString::from("install"));
                args.push(OsString::from("--python"));
                args.push(python_path.as_os_str().to_os_string());
                args.push(OsString::from("-r"));
                args.push(req_file.as_os_str().to_os_string());
            }
            PackageCommandSpec::FreezeRequirements => {
                args.push(OsString::from("freeze"));
                args.push(OsString::from("--python"));
                args.push(python_path.as_os_str().to_os_string());
            }
            PackageCommandSpec::Outdated => {
                args.push(OsString::from("list"));
                args.push(OsString::from("--outdated"));
                args.push(OsString::from("--format=json"));
                args.push(OsString::from("--python"));
                args.push(python_path.as_os_str().to_os_string());
            }
        }
        return (uv.to_path_buf(), args);
    }

    args.push(OsString::from("-m"));
    args.push(OsString::from("pip"));
    match spec {
        PackageCommandSpec::Install { specs, upgrade } => {
            args.push(OsString::from("install"));
            if *upgrade {
                args.push(OsString::from("--upgrade"));
            }
            for s in specs {
                args.push(OsString::from(s));
            }
        }
        PackageCommandSpec::Uninstall { packages } => {
            args.push(OsString::from("uninstall"));
            args.push(OsString::from("-y"));
            for p in packages {
                args.push(OsString::from(p));
            }
        }
        PackageCommandSpec::InstallRequirements { req_file } => {
            args.push(OsString::from("install"));
            args.push(OsString::from("-r"));
            args.push(req_file.as_os_str().to_os_string());
        }
        PackageCommandSpec::FreezeRequirements => {
            args.push(OsString::from("freeze"));
        }
        PackageCommandSpec::Outdated => {
            args.push(OsString::from("list"));
            args.push(OsString::from("--outdated"));
            args.push(OsString::from("--format=json"));
        }
    }
    (python_path.to_path_buf(), args)
}

/// Lists installed packages rapidly via stdlib `importlib.metadata.distributions()`.
pub fn list_installed_packages(python_path: &Path) -> Result<Vec<InstalledPackage>, String> {
    let output = hidden_command(python_path)
        .args(["-c", LIST_PACKAGES_SCRIPT])
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .env("PYTHONUNBUFFERED", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Failed to launch Python for package listing: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(if stderr.is_empty() {
            format!("Package listing exited with {}", output.status)
        } else {
            stderr
        });
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_installed_packages_json(&stdout)
}

pub fn list_installed_packages_async(
    python_path: PathBuf,
    tx: Sender<RuntimeEvent>,
    repaint: RepaintFn,
) {
    let _ = thread::Builder::new()
        .name("ide-pkg-list".to_owned())
        .spawn(move || {
            let result = list_installed_packages(&python_path);
            let _ = tx.send(RuntimeEvent::PackagesListed {
                python_path,
                result,
            });
            repaint();
        });
}

/// Explicit on-demand outdated package check (never triggered automatically).
pub fn check_outdated_packages_async(
    python_path: PathBuf,
    use_uv: bool,
    tx: Sender<RuntimeEvent>,
    repaint: RepaintFn,
) {
    let _ = thread::Builder::new()
        .name("ide-pkg-outdated".to_owned())
        .spawn(move || {
            let uv_path = if use_uv {
                detect_uv_executable()
            } else {
                None
            };
            let (program, args) =
                build_package_command_spec(&python_path, &PackageCommandSpec::Outdated, uv_path.as_deref());
            let mut cmd = hidden_command(&program);
            cmd.args(&args)
                .env("PYTHONUTF8", "1")
                .env("PYTHONIOENCODING", "utf-8")
                .env("PYTHONUNBUFFERED", "1")
                .env("PIP_DISABLE_PIP_VERSION_CHECK", "1")
                .env("UV_NO_PROGRESS", "1")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());

            let result = match cmd.output() {
                Ok(out) if out.status.success() => {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    parse_outdated_packages_json(&stdout)
                }
                Ok(out) => {
                    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                    Err(if stderr.is_empty() {
                        format!("Outdated check exited with {}", out.status)
                    } else {
                        stderr
                    })
                }
                Err(e) => Err(format!("Failed to run outdated check: {e}")),
            };
            let _ = tx.send(RuntimeEvent::OutdatedPackagesChecked {
                python_path,
                result,
            });
            repaint();
        });
}

enum ActiveProcess {
    Pty {
        pid: Option<u32>,
        killer: Box<dyn ChildKiller + Send + Sync>,
        master: Option<Box<dyn MasterPty + Send>>,
    },
    Piped {
        child: Child,
    },
}

/// Streaming cancellable runner for `uv pip` / `python -m pip` operations.
///
/// Uses a hidden native PTY (Windows ConPTY) for interactive operations so `pip` and `uv`
/// emit live progress bars, falling back automatically to piped `hidden_command`.
pub struct PackageManager {
    active_proc: Arc<Mutex<Option<ActiveProcess>>>,
}

impl Default for PackageManager {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for PackageManager {
    fn drop(&mut self) {
        self.stop();
    }
}

impl PackageManager {
    pub fn new() -> Self {
        Self {
            active_proc: Arc::new(Mutex::new(None)),
        }
    }

    pub fn is_running(&self) -> bool {
        self.active_proc
            .lock()
            .map(|guard| guard.is_some())
            .unwrap_or(false)
    }

    pub fn stop(&self) {
        if let Ok(mut guard) = self.active_proc.lock() {
            if let Some(proc_handle) = guard.as_mut() {
                match proc_handle {
                    ActiveProcess::Pty {
                        pid,
                        killer,
                        master,
                    } => {
                        #[cfg(windows)]
                        if let Some(p) = *pid {
                            let _ = hidden_command("taskkill")
                                .args(["/PID", &p.to_string(), "/T", "/F"])
                                .stdin(Stdio::null())
                                .stdout(Stdio::null())
                                .stderr(Stdio::null())
                                .status();
                        }
                        #[cfg(not(windows))]
                        let _ = pid;
                        let _ = killer.kill();
                        // Dropping the master PTY closes ConPTY pipes so the reader thread exits cleanly.
                        let _ = master.take();
                    }
                    ActiveProcess::Piped { child } => {
                        #[cfg(windows)]
                        {
                            let pid = child.id();
                            let _ = hidden_command("taskkill")
                                .args(["/PID", &pid.to_string(), "/T", "/F"])
                                .stdin(Stdio::null())
                                .stdout(Stdio::null())
                                .stderr(Stdio::null())
                                .status();
                        }
                        let _ = child.kill();
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn install(
        &self,
        python_path: PathBuf,
        specs: Vec<String>,
        upgrade: bool,
        use_uv: bool,
        cwd: PathBuf,
        tx: Sender<RuntimeEvent>,
        repaint: RepaintFn,
    ) {
        let action = if upgrade {
            PackageActionKind::Upgrade
        } else {
            PackageActionKind::Install
        };
        let label = if upgrade {
            format!("Upgraded {}", specs.join(", "))
        } else {
            format!("Installed {}", specs.join(", "))
        };
        self.spawn_streaming(
            python_path,
            PackageCommandSpec::Install { specs, upgrade },
            action,
            label,
            true,
            use_uv,
            cwd,
            None,
            tx,
            repaint,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn uninstall(
        &self,
        python_path: PathBuf,
        packages: Vec<String>,
        use_uv: bool,
        cwd: PathBuf,
        tx: Sender<RuntimeEvent>,
        repaint: RepaintFn,
    ) {
        let label = format!("Uninstalled {}", packages.join(", "));
        self.spawn_streaming(
            python_path,
            PackageCommandSpec::Uninstall { packages },
            PackageActionKind::Uninstall,
            label,
            true,
            use_uv,
            cwd,
            None,
            tx,
            repaint,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn install_requirements(
        &self,
        python_path: PathBuf,
        req_file: PathBuf,
        use_uv: bool,
        cwd: PathBuf,
        tx: Sender<RuntimeEvent>,
        repaint: RepaintFn,
    ) {
        let label = format!("Installed from {}", req_file.display());
        self.spawn_streaming(
            python_path,
            PackageCommandSpec::InstallRequirements { req_file },
            PackageActionKind::InstallRequirements,
            label,
            true,
            use_uv,
            cwd,
            None,
            tx,
            repaint,
        );
    }

    pub fn freeze_requirements(
        &self,
        python_path: PathBuf,
        output_path: PathBuf,
        use_uv: bool,
        cwd: PathBuf,
        tx: Sender<RuntimeEvent>,
        repaint: RepaintFn,
    ) {
        let label = format!("Exported {}", output_path.display());
        self.spawn_streaming(
            python_path,
            PackageCommandSpec::FreezeRequirements,
            PackageActionKind::FreezeRequirements,
            label,
            false,
            use_uv,
            cwd,
            Some(output_path),
            tx,
            repaint,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_streaming(
        &self,
        python_path: PathBuf,
        spec: PackageCommandSpec,
        action: PackageActionKind,
        success_summary: String,
        mutates_env: bool,
        use_uv: bool,
        cwd: PathBuf,
        capture_stdout_to_file: Option<PathBuf>,
        tx: Sender<RuntimeEvent>,
        repaint: RepaintFn,
    ) {
        self.stop();

        let uv_path = if use_uv {
            detect_uv_executable()
        } else {
            None
        };
        let (program, args) =
            build_package_command_spec(&python_path, &spec, uv_path.as_deref());
        let header = format!(
            "> {} {}",
            program.display(),
            args.iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(" ")
        );
        let _ = tx.send(RuntimeEvent::PackageLogLine {
            kind: TerminalLineKind::System,
            text: header,
            replace_last: false,
        });
        let _ = tx.send(RuntimeEvent::PackageProgress(Some(PackageProgress {
            label: "Starting package command...".to_owned(),
            fraction: None,
            detail: String::new(),
        })));
        repaint();

        if capture_stdout_to_file.is_none()
            && self.try_spawn_pty(
                &program,
                &args,
                action,
                success_summary.clone(),
                mutates_env,
                &cwd,
                tx.clone(),
                Arc::clone(&repaint),
            )
        {
            return;
        }

        self.spawn_piped(
            &program,
            &args,
            action,
            success_summary,
            mutates_env,
            &cwd,
            capture_stdout_to_file,
            tx,
            repaint,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn try_spawn_pty(
        &self,
        program: &Path,
        args: &[OsString],
        action: PackageActionKind,
        success_summary: String,
        mutates_env: bool,
        cwd: &Path,
        tx: Sender<RuntimeEvent>,
        repaint: RepaintFn,
    ) -> bool {
        let pty_system = native_pty_system();
        let pair = match pty_system.openpty(PtySize {
            rows: PTY_ROWS,
            cols: PTY_COLS,
            pixel_width: 0,
            pixel_height: 0,
        }) {
            Ok(p) => p,
            Err(_) => return false,
        };

        let mut cmd = CommandBuilder::new(program);
        for arg in args {
            cmd.arg(arg);
        }
        cmd.cwd(cwd);
        cmd.env("PYTHONUTF8", "1");
        cmd.env("PYTHONUNBUFFERED", "1");
        cmd.env("PYTHONIOENCODING", "utf-8");
        cmd.env("PIP_DISABLE_PIP_VERSION_CHECK", "1");
        cmd.env("TERM", "xterm-256color");

        let mut child = match pair.slave.spawn_command(cmd) {
            Ok(c) => c,
            Err(_) => return false,
        };
        drop(pair.slave);

        let reader = match pair.master.try_clone_reader() {
            Ok(r) => r,
            Err(_) => {
                let _ = child.kill();
                drop(pair.master);
                return false;
            }
        };

        let pid = child.process_id();
        let killer = child.clone_killer();
        if let Ok(mut guard) = self.active_proc.lock() {
            *guard = Some(ActiveProcess::Pty {
                pid,
                killer,
                master: Some(pair.master),
            });
        }

        let active_slot = Arc::clone(&self.active_proc);
        let _ = thread::Builder::new()
            .name("ide-pkg-pty".to_owned())
            .spawn(move || {
                let pending_replace: Arc<Mutex<Option<(String, Option<PackageProgress>)>>> =
                    Arc::new(Mutex::new(None));
                let last_replace_emit = Arc::new(Mutex::new(
                    Instant::now()
                        .checked_sub(REPLACE_THROTTLE)
                        .unwrap_or_else(Instant::now),
                ));

                let reader_tx = tx.clone();
                let reader_repaint = Arc::clone(&repaint);
                let reader_pending = Arc::clone(&pending_replace);
                let reader_last_emit = Arc::clone(&last_replace_emit);

                let reader_handle = thread::Builder::new()
                    .name("ide-pkg-pty-read".to_owned())
                    .spawn(move || {
                        let mut reader = reader;
                        let mut buf = [0u8; 4096];
                        let mut parser = StreamLineParser::new();
                        let mut last_download_label: Option<String> = None;

                        let emit_event = |ev: StreamLineEvent,
                                          last_dl: &mut Option<String>| {
                            let mut progress = parse_package_progress(&ev.text);
                            if let Some(ref mut prog) = progress {
                                if prog.label.starts_with("Downloading ")
                                    && prog.label != "Downloading..."
                                {
                                    *last_dl = Some(prog.label.clone());
                                } else if prog.label == "Downloading..." {
                                    if let Some(ref dl) = last_dl {
                                        prog.label = dl.clone();
                                    }
                                }
                            }

                            if ev.replace_last && !ev.finalized {
                                let should_emit = reader_last_emit
                                    .lock()
                                    .map(|last| last.elapsed() >= REPLACE_THROTTLE)
                                    .unwrap_or(true);
                                if should_emit {
                                    if let Ok(mut pend) = reader_pending.lock() {
                                        *pend = None;
                                    }
                                    if let Ok(mut last) = reader_last_emit.lock() {
                                        *last = Instant::now();
                                    }
                                    let _ = reader_tx.send(RuntimeEvent::PackageLogLine {
                                        kind: TerminalLineKind::Stdout,
                                        text: ev.text,
                                        replace_last: true,
                                    });
                                    if let Some(p) = progress {
                                        let _ = reader_tx.send(RuntimeEvent::PackageProgress(Some(p)));
                                    }
                                    reader_repaint();
                                } else if let Ok(mut pend) = reader_pending.lock() {
                                    *pend = Some((ev.text, progress));
                                }
                            } else {
                                // Clear any throttled stale intermediate `\r` before pushing the final line.
                                if let Ok(mut pend) = reader_pending.lock() {
                                    *pend = None;
                                }
                                if let Ok(mut last) = reader_last_emit.lock() {
                                    *last = Instant::now();
                                }
                                let _ = reader_tx.send(RuntimeEvent::PackageLogLine {
                                    kind: TerminalLineKind::Stdout,
                                    text: ev.text,
                                    replace_last: ev.replace_last,
                                });
                                if let Some(p) = progress {
                                    let _ = reader_tx.send(RuntimeEvent::PackageProgress(Some(p)));
                                }
                                reader_repaint();
                            }
                        };

                        loop {
                            match reader.read(&mut buf) {
                                Ok(0) => break,
                                Ok(n) => {
                                    for ev in parser.push_bytes(&buf[..n]) {
                                        emit_event(ev, &mut last_download_label);
                                    }
                                }
                                Err(_) => break,
                            }
                        }

                        for ev in parser.finish() {
                            emit_event(ev, &mut last_download_label);
                        }
                        if let Some((text, progress)) =
                            reader_pending.lock().ok().and_then(|mut p| p.take())
                        {
                            let _ = reader_tx.send(RuntimeEvent::PackageLogLine {
                                kind: TerminalLineKind::Stdout,
                                text,
                                replace_last: true,
                            });
                            if let Some(p) = progress {
                                let _ = reader_tx.send(RuntimeEvent::PackageProgress(Some(p)));
                            }
                            reader_repaint();
                        }
                    })
                    .ok();

                let exit_status = loop {
                    match child.try_wait() {
                        Ok(Some(st)) => break Some(st),
                        Ok(None) => {
                            // Periodically flush the latest throttled `\r` progress frame.
                            let flush = last_replace_emit
                                .lock()
                                .map(|last| last.elapsed() >= REPLACE_THROTTLE)
                                .unwrap_or(false);
                            if flush {
                                if let Some((text, progress)) =
                                    pending_replace.lock().ok().and_then(|mut p| p.take())
                                {
                                    if let Ok(mut last) = last_replace_emit.lock() {
                                        *last = Instant::now();
                                    }
                                    let _ = tx.send(RuntimeEvent::PackageLogLine {
                                        kind: TerminalLineKind::Stdout,
                                        text,
                                        replace_last: true,
                                    });
                                    if let Some(p) = progress {
                                        let _ = tx.send(RuntimeEvent::PackageProgress(Some(p)));
                                    }
                                    repaint();
                                }
                            }
                            thread::sleep(REPLACE_THROTTLE);
                        }
                        Err(_) => break None,
                    }
                };

                // Release the master PTY handle so ConPTY EOF unblocks the reader thread cleanly.
                if let Ok(mut guard) = active_slot.lock() {
                    *guard = None;
                }
                if let Some(h) = reader_handle {
                    let _ = h.join();
                }

                let ok = exit_status.as_ref().is_some_and(|st| st.success());
                let summary = if ok {
                    success_summary
                } else {
                    match exit_status.as_ref().map(|s| s.exit_code()) {
                        Some(code) => format!("Package operation failed (exit code {code})."),
                        None => "Package operation stopped.".to_owned(),
                    }
                };

                let _ = tx.send(RuntimeEvent::PackageProgress(None));
                let _ = tx.send(RuntimeEvent::PackageOperationFinished(
                    PackageOperationResult {
                        action,
                        ok,
                        summary,
                        mutates_env: ok && mutates_env,
                    },
                ));
                repaint();
            });
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_piped(
        &self,
        program: &Path,
        args: &[OsString],
        action: PackageActionKind,
        success_summary: String,
        mutates_env: bool,
        cwd: &Path,
        capture_stdout_to_file: Option<PathBuf>,
        tx: Sender<RuntimeEvent>,
        repaint: RepaintFn,
    ) {
        let mut cmd = hidden_command(program);
        cmd.args(args)
            .current_dir(cwd)
            .env("PYTHONUTF8", "1")
            .env("PYTHONUNBUFFERED", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .env("PIP_DISABLE_PIP_VERSION_CHECK", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let err_msg = format!("Failed to start package command: {e}");
                let _ = tx.send(RuntimeEvent::PackageLogLine {
                    kind: TerminalLineKind::Stderr,
                    text: err_msg.clone(),
                    replace_last: false,
                });
                let _ = tx.send(RuntimeEvent::PackageProgress(None));
                let _ = tx.send(RuntimeEvent::PackageOperationFinished(
                    PackageOperationResult {
                        action,
                        ok: false,
                        summary: err_msg,
                        mutates_env: false,
                    },
                ));
                repaint();
                return;
            }
        };

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        if let Ok(mut guard) = self.active_proc.lock() {
            *guard = Some(ActiveProcess::Piped { child });
        }

        let active_slot = Arc::clone(&self.active_proc);
        let _ = thread::Builder::new()
            .name("ide-pkg-runner".to_owned())
            .spawn(move || {
                let capture_mode = capture_stdout_to_file.is_some();
                let captured_lines = Arc::new(Mutex::new(Vec::<String>::new()));

                let out_handle = stdout.map(|mut pipe| {
                    let tx = tx.clone();
                    let repaint = Arc::clone(&repaint);
                    let captured = Arc::clone(&captured_lines);
                    thread::spawn(move || {
                        let mut buf = [0u8; 4096];
                        let mut parser = StreamLineParser::new();
                        let emit = |ev: StreamLineEvent| {
                            if capture_mode {
                                if !ev.replace_last || ev.finalized {
                                    if let Ok(mut lines) = captured.lock() {
                                        lines.push(ev.text);
                                    }
                                }
                            } else {
                                let progress = parse_package_progress(&ev.text);
                                let _ = tx.send(RuntimeEvent::PackageLogLine {
                                    kind: TerminalLineKind::Stdout,
                                    text: ev.text,
                                    replace_last: ev.replace_last,
                                });
                                if let Some(p) = progress {
                                    let _ = tx.send(RuntimeEvent::PackageProgress(Some(p)));
                                }
                                repaint();
                            }
                        };
                        loop {
                            match pipe.read(&mut buf) {
                                Ok(0) => break,
                                Ok(n) => {
                                    for ev in parser.push_bytes(&buf[..n]) {
                                        emit(ev);
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                        for ev in parser.finish() {
                            emit(ev);
                        }
                    })
                });

                let err_handle = stderr.map(|mut pipe| {
                    let tx = tx.clone();
                    let repaint = Arc::clone(&repaint);
                    thread::spawn(move || {
                        let mut buf = [0u8; 4096];
                        let mut parser = StreamLineParser::new();
                        loop {
                            match pipe.read(&mut buf) {
                                Ok(0) => break,
                                Ok(n) => {
                                    for ev in parser.push_bytes(&buf[..n]) {
                                        let _ = tx.send(RuntimeEvent::PackageLogLine {
                                            kind: TerminalLineKind::Stderr,
                                            text: ev.text,
                                            replace_last: ev.replace_last,
                                        });
                                        repaint();
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                        for ev in parser.finish() {
                            let _ = tx.send(RuntimeEvent::PackageLogLine {
                                kind: TerminalLineKind::Stderr,
                                text: ev.text,
                                replace_last: ev.replace_last,
                            });
                            repaint();
                        }
                    })
                });

                let status = loop {
                    let done = {
                        let mut guard = match active_slot.lock() {
                            Ok(g) => g,
                            Err(poisoned) => poisoned.into_inner(),
                        };
                        match guard.as_mut() {
                            Some(ActiveProcess::Piped { child }) => match child.try_wait() {
                                Ok(Some(st)) => {
                                    *guard = None;
                                    Some(Some(st))
                                }
                                Ok(None) => None,
                                Err(_) => {
                                    *guard = None;
                                    Some(None)
                                }
                            },
                            _ => Some(None),
                        }
                    };
                    if let Some(res) = done {
                        break res;
                    }
                    thread::sleep(REPLACE_THROTTLE);
                };

                if let Some(h) = out_handle {
                    let _ = h.join();
                }
                if let Some(h) = err_handle {
                    let _ = h.join();
                }

                let mut ok = status.is_some_and(|st| st.success());
                let mut summary = if ok {
                    success_summary
                } else {
                    match status.and_then(|s| s.code()) {
                        Some(code) => format!("Package operation failed (exit code {code})."),
                        None => "Package operation stopped.".to_owned(),
                    }
                };

                if ok {
                    if let Some(out_path) = capture_stdout_to_file {
                        let content = captured_lines
                            .lock()
                            .map(|lines| {
                                if lines.is_empty() {
                                    String::new()
                                } else {
                                    let mut s = lines.join("\n");
                                    s.push('\n');
                                    s
                                }
                            })
                            .unwrap_or_default();
                        if let Err(err) = write_text_atomic(&out_path, &content) {
                            ok = false;
                            summary = format!("Failed to write '{}': {err}", out_path.display());
                        } else {
                            let _ = tx.send(RuntimeEvent::PackageLogLine {
                                kind: TerminalLineKind::System,
                                text: format!("Wrote {}", out_path.display()),
                                replace_last: false,
                            });
                        }
                    }
                }

                let _ = tx.send(RuntimeEvent::PackageProgress(None));
                let _ = tx.send(RuntimeEvent::PackageOperationFinished(
                    PackageOperationResult {
                        action,
                        ok,
                        summary,
                        mutates_env: ok && mutates_env,
                    },
                ));
                repaint();
            });
    }
}

fn write_text_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("requirements.txt");
    let tmp_path = parent.join(format!(".{file_name}.{}.tmp", std::process::id()));
    fs::write(&tmp_path, content.as_bytes())?;
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::discover_interpreters;

    #[test]
    fn parses_package_specs_and_rejects_flag_injection() {
        assert_eq!(parse_package_specs("requests").unwrap(), vec!["requests"]);
        assert_eq!(
            parse_package_specs("requests, django>=5.0  uvicorn[standard]>=0.30").unwrap(),
            vec!["requests", "django>=5.0", "uvicorn[standard]>=0.30"]
        );
        assert!(parse_package_specs("").is_err());
        assert!(parse_package_specs("  ,  ").is_err());
        assert!(parse_package_specs("-r requirements.txt").is_err());
        assert!(parse_package_specs("requests --index-url http://bad").is_err());
        assert!(parse_package_specs("requests\n--bad").is_err());
    }

    #[test]
    fn parses_installed_and_outdated_json_cleanly() {
        let installed_json = r#"[
            {"name": "Requests", "version": "2.32.3", "summary": "Python HTTP", "editable": false},
            {"name": "my_pkg", "version": "0.1.0", "summary": "Local", "editable": true},
            {"name": "my-pkg", "version": "0.1.0", "summary": "Dup", "editable": false}
        ]"#;
        let pkgs = parse_installed_packages_json(installed_json).unwrap();
        assert_eq!(pkgs.len(), 2);
        assert_eq!(pkgs[0].name, "my_pkg");
        assert!(pkgs[0].is_editable);
        assert_eq!(pkgs[1].name, "Requests");
        assert_eq!(pkgs[1].version, "2.32.3");

        let outdated_json = r#"[
            {"name": "requests", "version": "2.32.3", "latest_version": "2.33.0"},
            {"name": "my_pkg", "version": "0.1.0", "latest_version": "0.2.0"}
        ]"#;
        let map = parse_outdated_packages_json(outdated_json).unwrap();
        assert_eq!(map.get("requests").map(String::as_str), Some("2.33.0"));
        assert_eq!(map.get("my-pkg").map(String::as_str), Some("0.2.0"));
    }

    #[test]
    fn builds_uv_and_pip_commands_for_all_operations() {
        let py = Path::new("/ws/.venv/bin/python");
        let uv = Path::new("/usr/bin/uv");

        let (prog, args) = build_package_command_spec(
            py,
            &PackageCommandSpec::Install {
                specs: vec!["django>=5.0".to_owned()],
                upgrade: true,
            },
            Some(uv),
        );
        assert_eq!(prog, PathBuf::from(uv));
        assert_eq!(
            args,
            vec!["pip", "install", "--python", "/ws/.venv/bin/python", "--upgrade", "django>=5.0"]
                .into_iter()
                .map(OsString::from)
                .collect::<Vec<_>>()
        );

        let (prog, args) = build_package_command_spec(
            py,
            &PackageCommandSpec::Uninstall {
                packages: vec!["requests".to_owned()],
            },
            None,
        );
        assert_eq!(prog, PathBuf::from(py));
        assert_eq!(
            args,
            vec!["-m", "pip", "uninstall", "-y", "requests"]
                .into_iter()
                .map(OsString::from)
                .collect::<Vec<_>>()
        );

        let (_, req_args) = build_package_command_spec(
            py,
            &PackageCommandSpec::InstallRequirements {
                req_file: PathBuf::from("/ws/requirements.txt"),
            },
            Some(uv),
        );
        assert_eq!(
            req_args,
            vec!["pip", "install", "--python", "/ws/.venv/bin/python", "-r", "/ws/requirements.txt"]
                .into_iter()
                .map(OsString::from)
                .collect::<Vec<_>>()
        );

        let (_, freeze_args) =
            build_package_command_spec(py, &PackageCommandSpec::FreezeRequirements, None);
        assert_eq!(
            freeze_args,
            vec!["-m", "pip", "freeze"]
                .into_iter()
                .map(OsString::from)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn live_smoke_lists_installed_packages_when_python_exists() {
        let interpreters = discover_interpreters(Path::new("."));
        let Some(py) = interpreters.first() else {
            return;
        };
        let pkgs = list_installed_packages(&py.path).expect("list installed packages via stdlib");
        // Any real Python installation reports a valid list without panicking.
        assert!(pkgs.iter().all(|p| !p.name.is_empty()));
    }

    #[test]
    fn strips_ansi_csi_osc_and_charset_sequences() {
        assert_eq!(
            strip_ansi_sequences("\x1b[32mDownloading\x1b[0m torch"),
            "Downloading torch"
        );
        assert_eq!(
            strip_ansi_sequences("\x1b[?25l\x1b[2K\x1b[1G42%\x1b[?25h"),
            "42%"
        );
        assert_eq!(
            strip_ansi_sequences("\x1b]0;pip install\x07Ready"),
            "Ready"
        );
        assert_eq!(
            strip_ansi_sequences("\x1b]0;uv\x1b\\Done\x1b(B!"),
            "Done!"
        );
        assert_eq!(
            strip_ansi_sequences("   \u{2501}\u{2501}\u{2501} \x1b[1;36m12.4/45.2 MB\x1b[0m"),
            "   \u{2501}\u{2501}\u{2501} 12.4/45.2 MB"
        );
    }

    #[test]
    fn stream_line_parser_replaces_carriage_return_lines_in_place() {
        let mut parser = StreamLineParser::new();
        let mut events = parser.push_bytes(b"Downloading torch\r\n   10% 1.0/10.0 MB\r");
        events.extend(parser.push_bytes(b"   55% 5.5/10.0 MB\r"));
        events.extend(parser.push_bytes(b"\x1b[32m   100% 10.0/10.0 MB\x1b[0m\r\n"));
        events.extend(parser.push_bytes(b"Installing collected packages: torch\r\n"));
        events.extend(parser.finish());

        assert_eq!(
            events,
            vec![
                StreamLineEvent {
                    text: "Downloading torch".to_owned(),
                    replace_last: false,
                    finalized: false,
                },
                StreamLineEvent {
                    text: "   10% 1.0/10.0 MB".to_owned(),
                    replace_last: false,
                    finalized: false,
                },
                StreamLineEvent {
                    text: "   55% 5.5/10.0 MB".to_owned(),
                    replace_last: true,
                    finalized: false,
                },
                StreamLineEvent {
                    text: "   100% 10.0/10.0 MB".to_owned(),
                    replace_last: true,
                    finalized: false,
                },
                StreamLineEvent {
                    text: "Installing collected packages: torch".to_owned(),
                    replace_last: false,
                    finalized: false,
                },
            ]
        );

        // Split UTF-8 box-drawing char and split ANSI escape across chunk boundaries.
        let mut split_parser = StreamLineParser::new();
        let mut out = split_parser.push_bytes(b"bar \xe2\x94");
        out.extend(split_parser.push_bytes(b"\x81 \x1b[3"));
        out.extend(split_parser.push_bytes(b"2mok\x1b[0m\n"));
        assert_eq!(
            out,
            vec![StreamLineEvent {
                text: "bar \u{2501} ok".to_owned(),
                replace_last: false,
                finalized: true,
            }]
        );
    }

    #[test]
    fn parses_pip_and_uv_package_progress_lines() {
        let pip_dl = parse_package_progress("Downloading torch-2.6.0-cp312-win_amd64.whl (440.1 MB)").unwrap();
        assert_eq!(pip_dl.label, "Downloading torch-2.6.0-cp312-win_amd64.whl");
        assert!(pip_dl.fraction.is_none());

        let pip_bar = parse_package_progress("   \u{2501}\u{2501}\u{2501} 185.2/440.1 MB 12.4 MB/s eta 0:00:21").unwrap();
        assert_eq!(pip_bar.label, "Downloading...");
        let frac = pip_bar.fraction.unwrap();
        assert!((frac - (185.2 / 440.1)).abs() < 0.01);
        assert_eq!(pip_bar.detail, "42% (185.2 / 440.1 MB)");

        let uv_resolved = parse_package_progress("Resolved 12 packages in 412ms").unwrap();
        assert_eq!(uv_resolved.label, "Resolved 12 packages in 412ms");
        assert!(uv_resolved.fraction.is_none());

        let uv_prepared = parse_package_progress("Prepared 4 packages in 1.2s").unwrap();
        assert_eq!(uv_prepared.label, "Prepared 4 packages in 1.2s");

        let uv_bar = parse_package_progress("numpy  ---  34% 12.4/36.5 MiB").unwrap();
        assert_eq!(uv_bar.label, "Downloading numpy");
        assert!((uv_bar.fraction.unwrap() - 0.34).abs() < 0.01);
        assert_eq!(uv_bar.detail, "34% (12.4 / 36.5 MiB)");

        let uv_installed = parse_package_progress("Installed 12 packages in 85ms").unwrap();
        assert_eq!(uv_installed.fraction, Some(1.0));
        assert_eq!(uv_installed.detail, "100%");

        let pip_inst = parse_package_progress("Installing collected packages: numpy, torch").unwrap();
        assert_eq!(pip_inst.label, "Installing collected packages...");
        assert!(pip_inst.fraction.is_none());

        assert!(parse_package_progress("   ").is_none());
    }
}
