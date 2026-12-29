#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalKey {
    Enter,
    Backspace,
    Tab,
    ShiftTab,
    Escape,
    ArrowUp,
    ArrowDown,
    ArrowRight,
    ArrowLeft,
    Home,
    End,
    Insert,
    Delete,
    PageUp,
    PageDown,
    /// ASCII letter `a`..=`z` / `A`..=`Z` sent with Ctrl (maps to 0x01..=0x1a).
    CtrlChar(u8),
}

pub fn encode_key(key: TerminalKey, app_cursor_mode: bool) -> &'static [u8] {
    match key {
        TerminalKey::Enter => b"\r",
        TerminalKey::Backspace => b"\x7f",
        TerminalKey::Tab => b"\t",
        TerminalKey::ShiftTab => b"\x1b[Z",
        TerminalKey::Escape => b"\x1b",
        TerminalKey::ArrowUp => {
            if app_cursor_mode {
                b"\x1bOA"
            } else {
                b"\x1b[A"
            }
        }
        TerminalKey::ArrowDown => {
            if app_cursor_mode {
                b"\x1bOB"
            } else {
                b"\x1b[B"
            }
        }
        TerminalKey::ArrowRight => {
            if app_cursor_mode {
                b"\x1bOC"
            } else {
                b"\x1b[C"
            }
        }
        TerminalKey::ArrowLeft => {
            if app_cursor_mode {
                b"\x1bOD"
            } else {
                b"\x1b[D"
            }
        }
        TerminalKey::Home => {
            if app_cursor_mode {
                b"\x1bOH"
            } else {
                b"\x1b[H"
            }
        }
        TerminalKey::End => {
            if app_cursor_mode {
                b"\x1bOF"
            } else {
                b"\x1b[F"
            }
        }
        TerminalKey::Insert => b"\x1b[2~",
        TerminalKey::Delete => b"\x1b[3~",
        TerminalKey::PageUp => b"\x1b[5~",
        TerminalKey::PageDown => b"\x1b[6~",
        TerminalKey::CtrlChar(ch) => ctrl_byte(ch),
    }
}

fn ctrl_byte(ch: u8) -> &'static [u8] {
    match ch.to_ascii_lowercase() {
        b'a' => b"\x01",
        b'b' => b"\x02",
        b'c' => b"\x03",
        b'd' => b"\x04",
        b'e' => b"\x05",
        b'f' => b"\x06",
        b'g' => b"\x07",
        b'h' => b"\x08",
        b'i' => b"\x09",
        b'j' => b"\x0a",
        b'k' => b"\x0b",
        b'l' => b"\x0c",
        b'm' => b"\x0d",
        b'n' => b"\x0e",
        b'o' => b"\x0f",
        b'p' => b"\x10",
        b'q' => b"\x11",
        b'r' => b"\x12",
        b's' => b"\x13",
        b't' => b"\x14",
        b'u' => b"\x15",
        b'v' => b"\x16",
        b'w' => b"\x17",
        b'x' => b"\x18",
        b'y' => b"\x19",
        b'z' => b"\x1a",
        _ => b"",
    }
}

/// Normalize line endings inside pasted text for PTY consumption (`\r\n` / `\n` -> `\r`).
pub fn normalize_paste_bytes(text: &str) -> Vec<u8> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\r');
        } else if ch == '\n' {
            out.push('\r');
        } else {
            out.push(ch);
        }
    }
    out.into_bytes()
}
