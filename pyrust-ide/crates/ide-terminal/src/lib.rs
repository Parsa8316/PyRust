mod keys;
mod session;
mod shell;

pub use keys::{encode_key, normalize_paste_bytes, TerminalKey};
pub use session::{
    build_env_overrides, RepaintFn, TermColor, TerminalCellStyle, TerminalEnvConfig,
    TerminalSession, TerminalSnapshot, TerminalSpan, DEFAULT_SCROLLBACK_LINES,
};
pub use shell::{detect_available_shells, ShellKind, ShellProfile};

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    #[test]
    fn detects_at_least_one_shell_on_current_os() {
        let shells = detect_available_shells();
        assert!(!shells.is_empty(), "expected at least one shell profile");
        for s in &shells {
            assert!(s.program.is_file(), "shell path should exist: {:?}", s.program);
        }
    }

    #[test]
    fn build_env_overrides_prepends_venv_and_preserves_existing_path() {
        let venv = PathBuf::from(if cfg!(windows) {
            r"C:\proj\.venv"
        } else {
            "/proj/.venv"
        });
        let base_path = if cfg!(windows) {
            std::ffi::OsString::from(r"C:\Windows\System32;C:\Python")
        } else {
            std::ffi::OsString::from("/usr/bin:/bin")
        };
        let env = TerminalEnvConfig {
            cwd: PathBuf::from("."),
            python_env_root: Some(venv.clone()),
            is_conda: false,
            env_label: Some(".venv".to_owned()),
        };

        let overrides = build_env_overrides(Some(&base_path), &env);
        let get = |key: &str| {
            overrides
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
        };

        assert_eq!(get("VIRTUAL_ENV").as_deref(), Some(venv.as_os_str()));
        assert_eq!(get("PYTHONUTF8").as_deref(), Some(std::ffi::OsStr::new("1")));
        assert_eq!(
            get("TERM").as_deref(),
            Some(std::ffi::OsStr::new("xterm-256color"))
        );

        let path_val = get("PATH").expect("PATH override should be set");
        let entries: Vec<PathBuf> = std::env::split_paths(&path_val).collect();
        let expected_first = if cfg!(windows) {
            venv.join("Scripts")
        } else {
            venv.join("bin")
        };
        assert_eq!(entries.first(), Some(&expected_first));
        assert!(entries.len() >= 3, "existing PATH entries must be preserved");
    }

    #[test]
    fn encodes_vt100_keys_and_normalizes_paste() {
        assert_eq!(encode_key(TerminalKey::Enter, false), b"\r");
        assert_eq!(encode_key(TerminalKey::CtrlChar(b'c'), false), b"\x03");
        assert_eq!(encode_key(TerminalKey::CtrlChar(b'd'), false), b"\x04");
        assert_eq!(encode_key(TerminalKey::ArrowUp, false), b"\x1b[A");
        assert_eq!(encode_key(TerminalKey::ArrowUp, true), b"\x1bOA");
        assert_eq!(encode_key(TerminalKey::ArrowDown, false), b"\x1b[B");
        assert_eq!(encode_key(TerminalKey::Delete, false), b"\x1b[3~");
        assert_eq!(encode_key(TerminalKey::Home, false), b"\x1b[H");
        assert_eq!(encode_key(TerminalKey::End, false), b"\x1b[F");
        assert_eq!(normalize_paste_bytes("a\r\nb\nc"), b"a\rb\rc");
    }

    #[test]
    fn live_pty_spawns_echoes_and_kills_cleanly() {
        let shells = detect_available_shells();
        let profile = shells
            .iter()
            .find(|s| s.kind == ShellKind::Cmd)
            .unwrap_or(&shells[0]);

        let env = TerminalEnvConfig {
            cwd: std::env::temp_dir(),
            python_env_root: None,
            is_conda: false,
            env_label: None,
        };
        let repaint: RepaintFn = Arc::new(|| {});
        let mut session =
            TerminalSession::spawn(profile, &env, 24, 80, repaint).expect("spawn live pty");

        session.write_bytes(b"echo PYRUST_PTY_OK\r");
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut saw_marker = false;
        while Instant::now() < deadline {
            if session.contents_text().contains("PYRUST_PTY_OK") {
                saw_marker = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }

        let alive_before_kill = session.is_alive();
        let captured = session.contents_text();
        session.kill();
        assert!(
            saw_marker,
            "expected PTY output to contain PYRUST_PTY_OK (alive={alive_before_kill}, shell={:?}, contents={captured:?})",
            profile.program
        );
    }
}
