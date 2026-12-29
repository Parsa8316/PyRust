mod keys;
mod session;
mod shell;
mod venv_cmd;

pub use keys::{encode_key, normalize_paste_bytes, TerminalKey};
pub use session::{
    build_env_overrides, classify_command_line, CommandLineStatus, RepaintFn, TermColor,
    TerminalCellStyle, TerminalEnvConfig, TerminalSession, TerminalSnapshot, TerminalSpan,
    DEFAULT_SCROLLBACK_LINES,
};
pub use shell::{detect_available_shells, ShellKind, ShellProfile};
pub use venv_cmd::{build_activate_command, build_deactivate_command, VenvTarget};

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
    fn build_env_overrides_keeps_shell_clean_until_explicit_activation() {
        let venv = PathBuf::from(if cfg!(windows) {
            r"C:\proj\.venv"
        } else {
            "/proj/.venv"
        });
        let base_path = std::ffi::OsString::from("/usr/bin:/bin");
        let env = TerminalEnvConfig {
            cwd: PathBuf::from("."),
            python_env_root: Some(venv),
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

        assert_eq!(get("VIRTUAL_ENV"), None);
        assert_eq!(get("CONDA_PREFIX"), None);
        assert_eq!(get("PATH"), None);
        assert_eq!(get("PYTHONUTF8").as_deref(), Some(std::ffi::OsStr::new("1")));
        assert_eq!(
            get("TERM").as_deref(),
            Some(std::ffi::OsStr::new("xterm-256color"))
        );
    }

    #[test]
    fn builds_shell_specific_activate_and_deactivate_commands() {
        use venv_cmd::build_activate_command_unchecked;

        let win_venv = VenvTarget::StandardVenv(PathBuf::from(r"C:\My Proj's\.venv"));
        let ps = build_activate_command_unchecked(ShellKind::WindowsPowerShell, &win_venv).unwrap();
        assert!(ps.contains("Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass -Force"));
        assert!(ps.contains("My Proj''s"));
        assert!(ps.ends_with("Activate.ps1'"));

        let ps7 = build_activate_command_unchecked(ShellKind::PowerShell7, &win_venv).unwrap();
        assert_eq!(ps, ps7);

        let cmd = build_activate_command_unchecked(ShellKind::Cmd, &win_venv).unwrap();
        assert!(cmd.starts_with("call \""));
        assert!(cmd.ends_with("activate.bat\""));

        let nix_venv = VenvTarget::StandardVenv(PathBuf::from("/home/a b'c/.venv"));
        let bash = build_activate_command_unchecked(ShellKind::Bash, &nix_venv).unwrap();
        assert_eq!(bash, r"source '/home/a b'\''c/.venv/bin/activate'");
        let sh = build_activate_command_unchecked(ShellKind::Sh, &nix_venv).unwrap();
        assert_eq!(sh, r". '/home/a b'\''c/.venv/bin/activate'");

        let conda = VenvTarget::CondaEnv {
            root: PathBuf::from(r"C:\conda\envs\ml"),
            name: Some("conda:ml".to_owned()),
        };
        assert_eq!(
            build_activate_command_unchecked(ShellKind::WindowsPowerShell, &conda).unwrap(),
            "conda activate 'ml'"
        );
        assert_eq!(
            build_activate_command_unchecked(ShellKind::Cmd, &conda).unwrap(),
            "conda activate \"ml\""
        );
        assert_eq!(build_deactivate_command(ShellKind::WindowsPowerShell, false), "deactivate");
        assert_eq!(build_deactivate_command(ShellKind::Cmd, true), "conda deactivate");
    }

    #[test]
    fn classifies_shell_command_line_prompts_accurately() {
        assert_eq!(
            classify_command_line(ShellKind::WindowsPowerShell, r"PS C:\foo> ", false),
            CommandLineStatus::Empty
        );
        assert_eq!(
            classify_command_line(ShellKind::WindowsPowerShell, r"(.venv) PS C:\foo> ", false),
            CommandLineStatus::Empty
        );
        assert_eq!(
            classify_command_line(
                ShellKind::WindowsPowerShell,
                r"PS C:\foo> python main.py",
                true
            ),
            CommandLineStatus::NotEmpty("python main.py".to_owned())
        );
        assert_eq!(
            classify_command_line(ShellKind::Cmd, r"C:\foo>", false),
            CommandLineStatus::Empty
        );
        assert_eq!(
            classify_command_line(ShellKind::Cmd, r"C:\foo> dir", false),
            CommandLineStatus::NotEmpty("dir".to_owned())
        );
        assert!(matches!(
            classify_command_line(ShellKind::WindowsPowerShell, ">>> ", false),
            CommandLineStatus::BusyOrRepl(_)
        ));
        assert!(matches!(
            classify_command_line(ShellKind::Cmd, "More? ", false),
            CommandLineStatus::BusyOrRepl(_)
        ));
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

    fn wait_for_text(session: &TerminalSession, needle: &str, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if session.contents_text().contains(needle) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        false
    }

    fn verify_shell_roundtrip(profile: &ShellProfile) {
        let env = TerminalEnvConfig {
            cwd: std::env::temp_dir(),
            python_env_root: None,
            is_conda: false,
            env_label: None,
        };
        let repaint: RepaintFn = Arc::new(|| {});
        let mut session =
            TerminalSession::spawn(profile, &env, 24, 80, repaint).expect("spawn live pty");

        // Wait briefly for the shell prompt before sending interactive input.
        let _ = wait_for_text(&session, ">", Duration::from_secs(5));

        session.write_bytes(b"echo PYRUST_INPUT_OK\r");
        let saw_echo = wait_for_text(&session, "PYRUST_INPUT_OK", Duration::from_secs(8));
        let alive_before_bs = session.is_alive();
        let captured_echo = session.contents_text();
        assert!(
            saw_echo,
            "expected PTY output to contain PYRUST_INPUT_OK (alive={alive_before_bs}, shell={:?}, contents={captured_echo:?})",
            profile.program
        );

        // Verify Backspace editing (`echo AB` + Backspace + `C\r` -> outputs `AC`, not `ABC`).
        session.write_bytes(b"echo PYR_AB");
        std::thread::sleep(Duration::from_millis(120));
        session.send_key(TerminalKey::Backspace);
        std::thread::sleep(Duration::from_millis(80));
        session.write_bytes(b"C\r");
        let saw_bs = wait_for_text(&session, "PYR_AC", Duration::from_secs(8));
        let captured_bs = session.contents_text();
        session.kill();
        assert!(
            saw_bs,
            "expected Backspace edit to yield PYR_AC (shell={:?}, contents={captured_bs:?})",
            profile.program
        );
    }

    #[test]
    fn live_pty_spawns_echoes_and_kills_cleanly() {
        let shells = detect_available_shells();
        let profile = shells
            .iter()
            .find(|s| s.kind == ShellKind::Cmd)
            .unwrap_or(&shells[0]);
        verify_shell_roundtrip(profile);
    }

    #[cfg(windows)]
    #[test]
    fn live_pty_powershell_accepts_input_and_backspace() {
        let shells = detect_available_shells();
        if let Some(ps) = shells
            .iter()
            .find(|s| matches!(s.kind, ShellKind::PowerShell7 | ShellKind::WindowsPowerShell))
        {
            verify_shell_roundtrip(ps);
        }
    }
}
