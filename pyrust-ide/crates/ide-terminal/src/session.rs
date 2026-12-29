use crate::keys::{encode_key, normalize_paste_bytes, TerminalKey};
use crate::shell::{ShellKind, ShellProfile};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

pub const DEFAULT_SCROLLBACK_LINES: usize = 2_000;
const MIN_COLS: u16 = 10;
const MIN_ROWS: u16 = 2;

pub type RepaintFn = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone)]
pub struct TerminalEnvConfig {
    pub cwd: PathBuf,
    pub python_env_root: Option<PathBuf>,
    pub is_conda: bool,
    pub env_label: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermColor {
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

impl From<vt100::Color> for TermColor {
    fn from(value: vt100::Color) -> Self {
        match value {
            vt100::Color::Default => Self::Default,
            vt100::Color::Idx(i) => Self::Indexed(i),
            vt100::Color::Rgb(r, g, b) => Self::Rgb(r, g, b),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalCellStyle {
    pub fg: TermColor,
    pub bg: TermColor,
    pub bold: bool,
    pub underline: bool,
    pub inverse: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSpan {
    pub text: String,
    pub style: TerminalCellStyle,
}

#[derive(Debug, Clone)]
pub struct TerminalSnapshot {
    pub rows: u16,
    pub cols: u16,
    pub lines: Vec<Vec<TerminalSpan>>,
    pub plain_lines: Vec<String>,
    /// Visible cursor `(row, col)` when visible and live (at scrollback offset 0).
    pub cursor: Option<(u16, u16)>,
    pub scrollback_offset: usize,
    pub app_cursor_mode: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandLineStatus {
    Empty,
    NotEmpty(String),
    BusyOrRepl(String),
}

/// Pure helper producing clean environment overrides for spawning a PTY without
/// silently pre-baking `VIRTUAL_ENV` or mutating `PATH` before explicit activation.
pub fn build_env_overrides(
    _base_path: Option<&OsStr>,
    _env: &TerminalEnvConfig,
) -> Vec<(OsString, OsString)> {
    vec![
        (OsString::from("PYTHONUTF8"), OsString::from("1")),
        (OsString::from("PYTHONIOENCODING"), OsString::from("utf-8")),
        (OsString::from("TERM"), OsString::from("xterm-256color")),
        (OsString::from("COLORTERM"), OsString::from("truecolor")),
    ]
}

/// Classifies the live cursor line in the terminal to decide whether sending an
/// activation or deactivation command is safe.
pub fn classify_command_line(
    shell: ShellKind,
    line_text: &str,
    unsubmitted_input: bool,
) -> CommandLineStatus {
    let trimmed_end = line_text.trim_end();
    let trimmed = trimmed_end.trim_start();

    if trimmed.is_empty() {
        return if unsubmitted_input {
            CommandLineStatus::NotEmpty(String::new())
        } else {
            CommandLineStatus::Empty
        };
    }

    // Detect interactive REPL / multiline continuation prompts first.
    if trimmed == ">>>"
        || trimmed.starts_with(">>> ")
        || trimmed == "..."
        || trimmed.starts_with("... ")
    {
        return CommandLineStatus::BusyOrRepl("Python REPL is active".to_owned());
    }
    if trimmed == ">>" || trimmed.starts_with(">> ") {
        return CommandLineStatus::BusyOrRepl("Multiline shell prompt is active".to_owned());
    }
    if trimmed.starts_with("More?") {
        return CommandLineStatus::BusyOrRepl("CMD continuation prompt is active".to_owned());
    }

    match shell {
        ShellKind::WindowsPowerShell | ShellKind::PowerShell7 | ShellKind::Cmd => {
            if let Some(gt_idx) = trimmed_end.rfind('>') {
                let prefix = &trimmed_end[..gt_idx];
                let after = trimmed_end[gt_idx + 1..].trim();
                let looks_like_prompt = prefix.contains("PS ")
                    || prefix.contains(":\\")
                    || prefix.contains(":/")
                    || prefix.starts_with('(');
                if looks_like_prompt {
                    if after.is_empty() {
                        return CommandLineStatus::Empty;
                    }
                    return CommandLineStatus::NotEmpty(after.to_owned());
                }
            }
            CommandLineStatus::BusyOrRepl("Shell prompt not ready".to_owned())
        }
        ShellKind::Bash | ShellKind::Zsh | ShellKind::Sh => {
            for marker in ["$ ", "# ", "% "] {
                if let Some(idx) = trimmed_end.rfind(marker) {
                    let after = trimmed_end[idx + marker.len()..].trim();
                    return if after.is_empty() {
                        CommandLineStatus::Empty
                    } else {
                        CommandLineStatus::NotEmpty(after.to_owned())
                    };
                }
            }
            if trimmed_end.ends_with('$') || trimmed_end.ends_with('#') || trimmed_end.ends_with('%') {
                return CommandLineStatus::Empty;
            }
            if unsubmitted_input {
                CommandLineStatus::NotEmpty(trimmed.to_owned())
            } else {
                CommandLineStatus::BusyOrRepl("Shell prompt not ready".to_owned())
            }
        }
    }
}

pub struct TerminalSession {
    profile: ShellProfile,
    cwd: PathBuf,
    env_label: Option<String>,
    pub venv_active: bool,
    pub active_venv_root: Option<PathBuf>,
    unsubmitted_input: bool,
    size: (u16, u16),
    scrollback_offset: usize,
    master: Box<dyn MasterPty + Send>,
    writer_tx: Sender<Vec<u8>>,
    last_write_error: Arc<Mutex<Option<String>>>,
    child: Box<dyn Child + Send + Sync>,
    parser: Arc<Mutex<vt100::Parser>>,
    alive: Arc<AtomicBool>,
}

impl TerminalSession {
    pub fn spawn(
        profile: &ShellProfile,
        env: &TerminalEnvConfig,
        rows: u16,
        cols: u16,
        repaint: RepaintFn,
    ) -> Result<Self, String> {
        let rows = rows.max(MIN_ROWS);
        let cols = cols.max(MIN_COLS);

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|err| format!("Failed to allocate PTY: {err}"))?;

        let mut cmd = CommandBuilder::new(&profile.program);
        for arg in &profile.args {
            cmd.arg(arg);
        }
        if env.cwd.is_dir() {
            cmd.cwd(&env.cwd);
        }
        for (key, val) in build_env_overrides(std::env::var_os("PATH").as_deref(), env) {
            cmd.env(key, val);
        }

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|err| format!("Failed to spawn '{}': {err}", profile.label))?;
        // Drop slave end in parent so EOF propagates cleanly when the shell exits.
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|err| format!("Failed to clone PTY reader: {err}"))?;
        let mut writer = pair
            .master
            .take_writer()
            .map_err(|err| format!("Failed to take PTY writer: {err}"))?;

        // Dedicated non-blocking writer thread serializes user input and ConPTY DSR replies
        // so the UI thread never blocks even if the PTY pipe buffer temporarily fills.
        let (writer_tx, writer_rx) = mpsc::channel::<Vec<u8>>();
        let last_write_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let write_err_bg = Arc::clone(&last_write_error);
        let alive = Arc::new(AtomicBool::new(true));
        let alive_writer = Arc::clone(&alive);
        let repaint_writer = Arc::clone(&repaint);
        thread::Builder::new()
            .name("ide-pty-writer".into())
            .spawn(move || {
                while let Ok(bytes) = writer_rx.recv() {
                    if let Err(err) = writer.write_all(&bytes).and_then(|()| writer.flush()) {
                        if let Ok(mut slot) = write_err_bg.lock() {
                            *slot = Some(format!("Terminal write error: {err}"));
                        }
                        alive_writer.store(false, Ordering::Release);
                        repaint_writer();
                        break;
                    }
                }
            })
            .map_err(|err| format!("Failed to spawn PTY writer thread: {err}"))?;

        let parser = Arc::new(Mutex::new(vt100::Parser::new(
            rows,
            cols,
            DEFAULT_SCROLLBACK_LINES,
        )));

        let parser_bg = Arc::clone(&parser);
        let writer_tx_bg = writer_tx.clone();
        let alive_bg = Arc::clone(&alive);
        let repaint_reader = Arc::clone(&repaint);
        thread::Builder::new()
            .name("ide-pty-reader".into())
            .spawn(move || {
                let mut buf = [0u8; 8192];
                let mut carry = Vec::<u8>::new();
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let chunk = &buf[..n];
                            let (reply_dsr, reply_ok) = detect_terminal_queries(&mut carry, chunk);
                            let cursor_pos = if let Ok(mut p) = parser_bg.lock() {
                                p.process(chunk);
                                reply_dsr.then(|| p.screen().cursor_position())
                            } else {
                                None
                            };
                            // Reply to Windows ConPTY `PSUEDOCONSOLE_INHERIT_CURSOR` DSR (`\x1b[6n`)
                            // so conhost does not block waiting for a cursor position report.
                            if let Some((row, col)) = cursor_pos {
                                let resp = format!("\x1b[{};{}R", row + 1, col + 1);
                                let _ = writer_tx_bg.send(resp.into_bytes());
                            }
                            if reply_ok {
                                let _ = writer_tx_bg.send(b"\x1b[0n".to_vec());
                            }
                            repaint_reader();
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                alive_bg.store(false, Ordering::Release);
                repaint_reader();
            })
            .map_err(|err| format!("Failed to spawn PTY reader thread: {err}"))?;

        Ok(Self {
            profile: profile.clone(),
            cwd: env.cwd.clone(),
            env_label: env.env_label.clone(),
            venv_active: false,
            active_venv_root: None,
            unsubmitted_input: false,
            size: (rows, cols),
            scrollback_offset: 0,
            master: pair.master,
            writer_tx,
            last_write_error,
            child,
            parser,
            alive,
        })
    }

    pub fn profile(&self) -> &ShellProfile {
        &self.profile
    }

    pub fn cwd(&self) -> &PathBuf {
        &self.cwd
    }

    pub fn env_label(&self) -> Option<&str> {
        self.env_label.as_deref()
    }

    pub fn command_line_status(&mut self) -> CommandLineStatus {
        let line_text = self
            .parser
            .lock()
            .map(|p| {
                let screen = p.screen();
                let (row, _col) = screen.cursor_position();
                let (_, cols) = screen.size();
                let mut line = String::with_capacity(cols as usize);
                for c in 0..cols {
                    if let Some(cell) = screen.cell(row, c) {
                        if !cell.is_wide_continuation() {
                            if cell.has_contents() {
                                line.push_str(&cell.contents());
                            } else {
                                line.push(' ');
                            }
                        }
                    }
                }
                line
            })
            .unwrap_or_default();
        let status = classify_command_line(self.profile.kind, &line_text, self.unsubmitted_input);
        if matches!(status, CommandLineStatus::Empty) {
            self.unsubmitted_input = false;
        }
        status
    }

    pub fn set_venv_state(&mut self, active: bool, root: Option<PathBuf>, label: Option<String>) {
        self.venv_active = active;
        self.active_venv_root = root;
        self.env_label = label;
    }

    pub fn send_command_line(&mut self, cmd: &str) {
        let mut bytes = cmd.as_bytes().to_vec();
        bytes.push(b'\r');
        self.unsubmitted_input = false;
        self.write_bytes(&bytes);
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    pub fn take_write_error(&self) -> Option<String> {
        self.last_write_error
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
    }

    pub fn write_bytes(&mut self, data: &[u8]) {
        if data.is_empty() || !self.is_alive() {
            return;
        }
        if data.iter().any(|&b| b == b'\r' || b == b'\n' || b == 0x03 || b == 0x15) {
            self.unsubmitted_input = false;
        } else if data.iter().any(|&b| b >= 0x20 && b != 0x7f) {
            self.unsubmitted_input = true;
        }
        if self.scrollback_offset != 0 {
            self.scroll_to_bottom();
        }
        if self.writer_tx.send(data.to_vec()).is_err() {
            if let Ok(mut slot) = self.last_write_error.lock() {
                *slot = Some("Terminal input channel is closed.".to_owned());
            }
            self.alive.store(false, Ordering::Release);
        }
    }

    pub fn send_key(&mut self, key: TerminalKey) {
        match key {
            TerminalKey::Enter | TerminalKey::CtrlChar(b'c') | TerminalKey::CtrlChar(b'u') => {
                self.unsubmitted_input = false;
            }
            TerminalKey::ArrowUp | TerminalKey::ArrowDown => {
                self.unsubmitted_input = true;
            }
            _ => {}
        }
        let app_cursor = self
            .parser
            .lock()
            .map(|p| p.screen().application_cursor())
            .unwrap_or(false);
        self.write_bytes(encode_key(key, app_cursor));
    }

    pub fn send_paste(&mut self, text: &str) {
        let normalized = normalize_paste_bytes(text);
        self.write_bytes(&normalized);
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        let rows = rows.max(MIN_ROWS);
        let cols = cols.max(MIN_COLS);
        if self.size == (rows, cols) {
            return;
        }
        self.size = (rows, cols);
        let _ = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
        if let Ok(mut p) = self.parser.lock() {
            p.set_size(rows, cols);
        }
    }

    pub fn scroll_by(&mut self, delta_lines: isize) {
        if let Ok(mut p) = self.parser.lock() {
            let cur = p.screen().scrollback() as isize;
            let next = (cur + delta_lines).max(0) as usize;
            p.set_scrollback(next);
            self.scrollback_offset = p.screen().scrollback();
        }
    }

    pub fn scroll_to_bottom(&mut self) {
        if let Ok(mut p) = self.parser.lock() {
            p.set_scrollback(0);
            self.scrollback_offset = 0;
        }
    }

    pub fn clear_scrollback(&mut self) {
        let (rows, cols) = self.size;
        if let Ok(mut p) = self.parser.lock() {
            *p = vt100::Parser::new(rows, cols, DEFAULT_SCROLLBACK_LINES);
        }
        self.scrollback_offset = 0;
        // Send Ctrl+L on shells that handle it cleanly (PSReadLine / bash / zsh).
        // Avoid sending raw `\x0c` to cmd.exe where it can echo as `^L`.
        if self.is_alive() && self.profile.kind != crate::shell::ShellKind::Cmd {
            let _ = self.writer_tx.send(b"\x0c".to_vec());
        }
    }

    pub fn contents_text(&self) -> String {
        self.parser
            .lock()
            .map(|p| p.screen().contents())
            .unwrap_or_default()
    }

    pub fn snapshot(&self) -> TerminalSnapshot {
        let Ok(p) = self.parser.lock() else {
            return TerminalSnapshot {
                rows: self.size.0,
                cols: self.size.1,
                lines: Vec::new(),
                plain_lines: Vec::new(),
                cursor: None,
                scrollback_offset: 0,
                app_cursor_mode: false,
            };
        };
        let screen = p.screen();
        let (rows, cols) = screen.size();
        let scrollback_offset = screen.scrollback();
        let app_cursor_mode = screen.application_cursor();

        let mut lines = Vec::with_capacity(rows as usize);
        let mut plain_lines = Vec::with_capacity(rows as usize);

        for r in 0..rows {
            let mut spans: Vec<TerminalSpan> = Vec::new();
            let mut plain = String::with_capacity(cols as usize);

            for c in 0..cols {
                let Some(cell) = screen.cell(r, c) else {
                    plain.push(' ');
                    let style = TerminalCellStyle {
                        fg: TermColor::Default,
                        bg: TermColor::Default,
                        bold: false,
                        underline: false,
                        inverse: false,
                    };
                    push_cell(&mut spans, " ", style);
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let style = TerminalCellStyle {
                    fg: cell.fgcolor().into(),
                    bg: cell.bgcolor().into(),
                    bold: cell.bold(),
                    underline: cell.underline(),
                    inverse: cell.inverse(),
                };
                if cell.has_contents() {
                    let ch = cell.contents();
                    plain.push_str(&ch);
                    push_cell(&mut spans, &ch, style);
                } else {
                    plain.push(' ');
                    push_cell(&mut spans, " ", style);
                }
            }

            lines.push(spans);
            plain_lines.push(plain.trim_end().to_owned());
        }

        let cursor = if scrollback_offset == 0 && !screen.hide_cursor() {
            Some(screen.cursor_position())
        } else {
            None
        };

        TerminalSnapshot {
            rows,
            cols,
            lines,
            plain_lines,
            cursor,
            scrollback_offset,
            app_cursor_mode,
        }
    }

    pub fn kill(&mut self) {
        self.alive.store(false, Ordering::Release);
        let _ = self.child.kill();
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        self.kill();
    }
}

fn push_cell(spans: &mut Vec<TerminalSpan>, text: &str, style: TerminalCellStyle) {
    if let Some(last) = spans.last_mut() {
        if last.style == style {
            last.text.push_str(text);
            return;
        }
    }
    spans.push(TerminalSpan {
        text: text.to_owned(),
        style,
    });
}

fn detect_terminal_queries(carry: &mut Vec<u8>, chunk: &[u8]) -> (bool, bool) {
    const DSR_CURSOR: &[u8] = b"\x1b[6n";
    const DSR_STATUS: &[u8] = b"\x1b[5n";

    let mut window = Vec::with_capacity(carry.len() + chunk.len());
    window.extend_from_slice(carry);
    window.extend_from_slice(chunk);

    let dsr_cursor = window.windows(DSR_CURSOR.len()).any(|w| w == DSR_CURSOR);
    let dsr_status = window.windows(DSR_STATUS.len()).any(|w| w == DSR_STATUS);

    carry.clear();
    let keep = window.len().min(3);
    carry.extend_from_slice(&window[window.len() - keep..]);
    (dsr_cursor, dsr_status)
}
