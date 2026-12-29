mod adapter;
mod protocol;
mod session;

pub use adapter::{probe_debugpy, select_engine};
pub use protocol::{
    encode_dap_message, DapDecoder, DebugCommand, DebugEngine, DebugEvent, DebugState,
    OutputCategory, ScopeItem, StackFrameItem, VariableItem,
};
pub use session::{breakpoint_path_key, DebugSession, RepaintFn};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::hidden_command;
    use serde_json::json;
    use std::collections::HashMap;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    #[test]
    fn dap_decoder_handles_fragmented_chunks_and_utf8_multibyte() {
        let msg1 = json!({ "seq": 1, "type": "event", "event": "output", "body": { "output": "héllo 🚀" } });
        let msg2 = json!({ "seq": 2, "type": "event", "event": "initialized" });
        let mut wire = encode_dap_message(&msg1);
        wire.extend_from_slice(&encode_dap_message(&msg2));

        let mut decoder = DapDecoder::new();
        let mut decoded = Vec::new();
        for chunk in wire.chunks(7) {
            decoder.push(chunk);
            while let Some(m) = decoder.next_message().expect("valid DAP frame") {
                decoded.push(m);
            }
        }
        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded[0]["body"]["output"], "héllo 🚀");
        assert_eq!(decoded[1]["event"], "initialized");
    }

    fn find_python() -> Option<PathBuf> {
        for cand in ["python", "python3"] {
            if let Ok(out) = hidden_command(cand).arg("--version").output() {
                if out.status.success() {
                    return Some(PathBuf::from(cand));
                }
            }
        }
        None
    }

    #[test]
    fn windows_path_key_normalizes_drive_case_and_slashes() {
        let a = breakpoint_path_key(Path::new(r"C:\Foo\Bar.py"));
        let b = breakpoint_path_key(Path::new("c:/foo/bar.py"));
        #[cfg(windows)]
        assert_eq!(a, b);
        #[cfg(not(windows))]
        assert_ne!(a, b);
        assert!(!breakpoint_path_key(Path::new(r"\\?\C:\Foo\Bar.py")).starts_with(r"\\?\"));
    }

    #[test]
    fn missing_python_emits_error_and_terminates_cleanly() {
        let repaint: RepaintFn = Arc::new(|| {});
        let session = DebugSession::spawn(repaint);
        session.send(DebugCommand::Start {
            python_path: PathBuf::from("pyrust_nonexistent_python_binary_xyz"),
            program: PathBuf::from("missing.py"),
            args: Vec::new(),
            cwd: std::env::temp_dir(),
            breakpoints: HashMap::new(),
            just_my_code: true,
        });

        let mut saw_error = false;
        let mut saw_terminated = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && (!saw_error || !saw_terminated) {
            match session.try_recv() {
                Ok(DebugEvent::Error(_)) => saw_error = true,
                Ok(DebugEvent::StateChanged(DebugState::Terminated)) => saw_terminated = true,
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        assert!(saw_error, "expected DebugEvent::Error for invalid Python executable");
        assert!(saw_terminated, "expected DebugState::Terminated after startup error");
        session.shutdown();
    }

    #[test]
    fn live_end_to_end_debug_session_hits_bp_steps_evals_and_finishes() {
        let Some(py) = find_python() else {
            return;
        };
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("pyrust_dbg_{}_{nonce}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let script = dir.join("sample.py");
        fs::write(&script, "x = 10\ny = x * 2\nprint(y)\n").unwrap();

        let repaint: RepaintFn = Arc::new(|| {});
        let session = DebugSession::spawn(repaint);
        let mut breakpoints = HashMap::new();
        breakpoints.insert(script.clone(), vec![2]);

        session.send(DebugCommand::Start {
            python_path: py,
            program: script.clone(),
            args: Vec::new(),
            cwd: dir.clone(),
            breakpoints,
            just_my_code: true,
        });

        let wait_event = |pred: &dyn Fn(&DebugEvent) -> bool, timeout: Duration| -> Option<DebugEvent> {
            let deadline = Instant::now() + timeout;
            while Instant::now() < deadline {
                match session.try_recv() {
                    Ok(ev) if pred(&ev) => return Some(ev),
                    Ok(_) => continue,
                    Err(_) => std::thread::sleep(Duration::from_millis(20)),
                }
            }
            None
        };

        // 1. Wait until paused at line 2.
        let paused_line2 = wait_event(
            &|ev| matches!(ev, DebugEvent::StateChanged(DebugState::Paused { line: Some(2), .. })),
            Duration::from_secs(10),
        );
        assert!(paused_line2.is_some(), "expected debugger to pause at line 2");

        // 2. Verify Locals contains `x == "10"`.
        let vars_x = wait_event(
            &|ev| match ev {
                DebugEvent::VariablesLoaded { variables, .. } => {
                    variables.iter().any(|v| v.name == "x" && v.value == "10")
                }
                _ => false,
            },
            Duration::from_secs(5),
        );
        assert!(vars_x.is_some(), "expected Locals to contain x = 10");

        // 3. StepOver -> paused at line 3 with `y == "20"`.
        session.send(DebugCommand::StepOver);
        let paused_line3 = wait_event(
            &|ev| matches!(ev, DebugEvent::StateChanged(DebugState::Paused { line: Some(3), .. })),
            Duration::from_secs(5),
        );
        assert!(paused_line3.is_some(), "expected StepOver to pause at line 3");

        let vars_y = wait_event(
            &|ev| match ev {
                DebugEvent::VariablesLoaded { variables, .. } => {
                    variables.iter().any(|v| v.name == "y" && v.value == "20")
                }
                _ => false,
            },
            Duration::from_secs(5),
        );
        assert!(vars_y.is_some(), "expected Locals to contain y = 20");

        // 4. Evaluate `x + y` -> `"30"`.
        session.send(DebugCommand::Evaluate {
            expression: "x + y".to_owned(),
            frame_id: None,
        });
        let eval_ev = wait_event(
            &|ev| matches!(ev, DebugEvent::EvalResult { expression, result: Ok(val) } if expression == "x + y" && val == "30"),
            Duration::from_secs(5),
        );
        assert!(eval_ev.is_some(), "expected eval(x + y) == 30");

        // 5. Continue -> stdout contains "20" and session terminates.
        session.send(DebugCommand::Continue);
        let mut saw_20 = false;
        let mut saw_terminated = false;
        let deadline = Instant::now() + Duration::from_secs(6);
        while Instant::now() < deadline && (!saw_20 || !saw_terminated) {
            match session.try_recv() {
                Ok(DebugEvent::Output { text, .. }) if text.contains("20") => saw_20 = true,
                Ok(DebugEvent::StateChanged(DebugState::Terminated)) => saw_terminated = true,
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        assert!(saw_20, "expected stdout output to contain '20'");
        assert!(saw_terminated, "expected session to terminate cleanly");

        session.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }
}
