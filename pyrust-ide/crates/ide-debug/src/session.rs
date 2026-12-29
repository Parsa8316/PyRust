use crate::adapter::{kill_child_tree, select_engine, spawn_adapter};
use crate::protocol::{
    encode_dap_message, DapDecoder, DebugCommand, DebugEngine, DebugEvent, DebugState,
    OutputCategory, ScopeItem, StackFrameItem, VariableItem,
};
use crossbeam_channel::{unbounded, Receiver, Sender};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

pub type RepaintFn = Arc<dyn Fn() + Send + Sync>;

enum InternalMsg {
    Cmd(DebugCommand),
    Dap(Value),
    ReaderClosed,
}

#[derive(Clone)]
enum PendingRequest {
    Initialize,
    Launch,
    ConfigurationDone,
    StackTrace { thread_id: i64, reason: String },
    Scopes { frame_id: i64 },
    Variables { variables_reference: i64 },
    Evaluate { expression: String },
    Disconnect,
    Other,
}

struct ActiveAdapter {
    engine: DebugEngine,
    python_path: PathBuf,
    program: PathBuf,
    args: Vec<String>,
    cwd: PathBuf,
    just_my_code: bool,
    child: Arc<Mutex<Option<Child>>>,
    stdin: ChildStdin,
    seq: i64,
    pending: HashMap<i64, PendingRequest>,
    breakpoints: HashMap<PathBuf, Vec<usize>>,
    current_thread_id: i64,
    current_frame_id: Option<i64>,
    configured: bool,
}

impl ActiveAdapter {
    fn send_req(&mut self, command: &str, arguments: Value, kind: PendingRequest) -> Result<(), String> {
        let seq = self.seq;
        self.seq += 1;
        let msg = json!({
            "seq": seq,
            "type": "request",
            "command": command,
            "arguments": arguments,
        });
        let bytes = encode_dap_message(&msg);
        if let Err(err) = self.stdin.write_all(&bytes).and_then(|()| self.stdin.flush()) {
            return Err(format!("Failed to send DAP '{command}': {err}"));
        }
        self.pending.insert(seq, kind);
        Ok(())
    }

    fn send_breakpoints(&mut self, path: &Path, lines: &[usize]) -> Result<(), String> {
        let norm = normalize_path(path);
        let mut sorted = lines.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        let bps: Vec<Value> = sorted.iter().map(|&line| json!({ "line": line })).collect();
        self.send_req(
            "setBreakpoints",
            json!({
                "source": { "path": norm.to_string_lossy() },
                "breakpoints": bps,
            }),
            PendingRequest::Other,
        )
    }

    fn terminate(&mut self) {
        let _ = self.send_req(
            "disconnect",
            json!({ "terminateDebuggee": true }),
            PendingRequest::Disconnect,
        );
        thread::sleep(Duration::from_millis(80));
        if let Ok(mut guard) = self.child.lock() {
            if let Some(mut child) = guard.take() {
                kill_child_tree(&mut child);
            }
        }
    }
}

#[derive(Clone)]
struct LaunchSpec {
    python_path: PathBuf,
    program: PathBuf,
    args: Vec<String>,
    cwd: PathBuf,
    breakpoints: HashMap<PathBuf, Vec<usize>>,
    just_my_code: bool,
}

fn spawn_session_adapter(
    engine: DebugEngine,
    spec: LaunchSpec,
    active_child_bg: &Arc<Mutex<Option<Child>>>,
    loop_tx: &Sender<InternalMsg>,
    event_tx: &Sender<DebugEvent>,
    repaint: &RepaintFn,
) -> Result<ActiveAdapter, String> {
    let mut child = spawn_adapter(&spec.python_path, engine, &spec.cwd)?;
    let Some(stdin) = child.stdin.take() else {
        let _ = child.kill();
        return Err("Adapter stdin unavailable.".to_owned());
    };
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    if let Ok(mut guard) = active_child_bg.lock() {
        *guard = Some(child);
    }

    if let Some(mut out_pipe) = stdout {
        let reader_tx = loop_tx.clone();
        let _ = thread::Builder::new()
            .name("ide-debug-reader".to_owned())
            .spawn(move || {
                let mut decoder = DapDecoder::new();
                let mut buf = [0u8; 8192];
                loop {
                    match out_pipe.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            decoder.push(&buf[..n]);
                            while let Ok(Some(val)) = decoder.next_message() {
                                if reader_tx.send(InternalMsg::Dap(val)).is_err() {
                                    return;
                                }
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                let _ = reader_tx.send(InternalMsg::ReaderClosed);
            });
    }

    if let Some(err_pipe) = stderr {
        let tx_err = event_tx.clone();
        let rep_err = Arc::clone(repaint);
        let _ = thread::Builder::new()
            .name("ide-debug-stderr".to_owned())
            .spawn(move || {
                let reader = BufReader::new(err_pipe);
                for line in reader.lines().map_while(Result::ok) {
                    let _ = tx_err.send(DebugEvent::Output {
                        category: OutputCategory::Stderr,
                        text: format!("{line}\n"),
                    });
                    rep_err();
                }
            });
    }

    let mut active = ActiveAdapter {
        engine,
        python_path: spec.python_path,
        program: normalize_path(&spec.program),
        args: spec.args,
        cwd: normalize_path(&spec.cwd),
        just_my_code: spec.just_my_code,
        child: Arc::clone(active_child_bg),
        stdin,
        seq: 1,
        pending: HashMap::new(),
        breakpoints: spec
            .breakpoints
            .into_iter()
            .map(|(p, l)| (normalize_path(&p), l))
            .collect(),
        current_thread_id: 1,
        current_frame_id: None,
        configured: false,
    };

    let _ = event_tx.send(DebugEvent::Started { engine });
    repaint();
    active.send_req(
        "initialize",
        json!({
            "adapterID": "pyrust",
            "linesStartAt1": true,
            "columnsStartAt1": true,
            "pathFormat": "path",
            "supportsVariableType": true,
        }),
        PendingRequest::Initialize,
    )?;
    Ok(active)
}

/// Non-blocking controller owning the background DAP session coordinator thread.
pub struct DebugSession {
    cmd_tx: Sender<InternalMsg>,
    event_rx: Receiver<DebugEvent>,
    active_child: Arc<Mutex<Option<Child>>>,
}

impl DebugSession {
    pub fn spawn(repaint: RepaintFn) -> Self {
        let (cmd_tx, cmd_rx) = unbounded::<InternalMsg>();
        let (event_tx, event_rx) = unbounded::<DebugEvent>();
        let active_child: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
        let active_child_bg = Arc::clone(&active_child);
        let loop_tx = cmd_tx.clone();

        let _ = thread::Builder::new()
            .name("ide-debug-session".to_owned())
            .spawn(move || {
                let mut adapter: Option<ActiveAdapter> = None;

                let emit = |ev: DebugEvent| {
                    let _ = event_tx.send(ev);
                    repaint();
                };

                while let Ok(msg) = cmd_rx.recv() {
                    match msg {
                        InternalMsg::Cmd(cmd) => match cmd {
                            DebugCommand::Start {
                                python_path,
                                program,
                                args,
                                cwd,
                                breakpoints,
                                just_my_code,
                            } => {
                                if let Some(mut old) = adapter.take() {
                                    old.terminate();
                                }
                                emit(DebugEvent::StateChanged(DebugState::Starting));
                                let spec = LaunchSpec {
                                    python_path: python_path.clone(),
                                    program,
                                    args,
                                    cwd,
                                    breakpoints,
                                    just_my_code,
                                };
                                let engine = select_engine(&python_path);
                                match spawn_session_adapter(
                                    engine,
                                    spec.clone(),
                                    &active_child_bg,
                                    &loop_tx,
                                    &event_tx,
                                    &repaint,
                                ) {
                                    Ok(active) => {
                                        adapter = Some(active);
                                    }
                                    Err(err) => {
                                        if engine == DebugEngine::Debugpy {
                                            emit(DebugEvent::Output {
                                                category: OutputCategory::Console,
                                                text: format!(
                                                    "debugpy failed to start ({err}); falling back to Built-in (bdb).\n"
                                                ),
                                            });
                                            match spawn_session_adapter(
                                                DebugEngine::BuiltinBdb,
                                                spec,
                                                &active_child_bg,
                                                &loop_tx,
                                                &event_tx,
                                                &repaint,
                                            ) {
                                                Ok(active) => adapter = Some(active),
                                                Err(fallback_err) => {
                                                    emit(DebugEvent::Error(fallback_err));
                                                    emit(DebugEvent::StateChanged(
                                                        DebugState::Terminated,
                                                    ));
                                                }
                                            }
                                        } else {
                                            emit(DebugEvent::Error(err));
                                            emit(DebugEvent::StateChanged(DebugState::Terminated));
                                        }
                                    }
                                }
                            }
                            DebugCommand::UpdateBreakpoints { path, lines } => {
                                if let Some(active) = adapter.as_mut() {
                                    let norm = normalize_path(&path);
                                    if lines.is_empty() {
                                        active.breakpoints.remove(&norm);
                                    } else {
                                        active.breakpoints.insert(norm.clone(), lines.clone());
                                    }
                                    if active.configured {
                                        if let Err(err) = active.send_breakpoints(&norm, &lines) {
                                            emit(DebugEvent::Error(err));
                                        }
                                    }
                                }
                            }
                            DebugCommand::Continue => {
                                if let Some(active) = adapter.as_mut() {
                                    if let Err(err) = active.send_req(
                                        "continue",
                                        json!({ "threadId": active.current_thread_id }),
                                        PendingRequest::Other,
                                    ) {
                                        emit(DebugEvent::Error(err));
                                    } else {
                                        emit(DebugEvent::StateChanged(DebugState::Running));
                                    }
                                }
                            }
                            DebugCommand::StepOver => {
                                if let Some(active) = adapter.as_mut() {
                                    if let Err(err) = active.send_req(
                                        "next",
                                        json!({ "threadId": active.current_thread_id }),
                                        PendingRequest::Other,
                                    ) {
                                        emit(DebugEvent::Error(err));
                                    } else {
                                        emit(DebugEvent::StateChanged(DebugState::Running));
                                    }
                                }
                            }
                            DebugCommand::StepInto => {
                                if let Some(active) = adapter.as_mut() {
                                    if let Err(err) = active.send_req(
                                        "stepIn",
                                        json!({ "threadId": active.current_thread_id }),
                                        PendingRequest::Other,
                                    ) {
                                        emit(DebugEvent::Error(err));
                                    } else {
                                        emit(DebugEvent::StateChanged(DebugState::Running));
                                    }
                                }
                            }
                            DebugCommand::StepOut => {
                                if let Some(active) = adapter.as_mut() {
                                    if let Err(err) = active.send_req(
                                        "stepOut",
                                        json!({ "threadId": active.current_thread_id }),
                                        PendingRequest::Other,
                                    ) {
                                        emit(DebugEvent::Error(err));
                                    } else {
                                        emit(DebugEvent::StateChanged(DebugState::Running));
                                    }
                                }
                            }
                            DebugCommand::Pause => {
                                if let Some(active) = adapter.as_mut() {
                                    if let Err(err) = active.send_req(
                                        "pause",
                                        json!({ "threadId": active.current_thread_id }),
                                        PendingRequest::Other,
                                    ) {
                                        emit(DebugEvent::Error(err));
                                    }
                                }
                            }
                            DebugCommand::Stop => {
                                if let Some(mut active) = adapter.take() {
                                    active.terminate();
                                    emit(DebugEvent::StateChanged(DebugState::Terminated));
                                }
                            }
                            DebugCommand::SelectFrame { frame_id } => {
                                if let Some(active) = adapter.as_mut() {
                                    active.current_frame_id = Some(frame_id);
                                    if let Err(err) = active.send_req(
                                        "scopes",
                                        json!({ "frameId": frame_id }),
                                        PendingRequest::Scopes { frame_id },
                                    ) {
                                        emit(DebugEvent::Error(err));
                                    }
                                }
                            }
                            DebugCommand::ExpandVariable {
                                variables_reference,
                            } => {
                                if let Some(active) = adapter.as_mut() {
                                    if let Err(err) = active.send_req(
                                        "variables",
                                        json!({ "variablesReference": variables_reference }),
                                        PendingRequest::Variables {
                                            variables_reference,
                                        },
                                    ) {
                                        emit(DebugEvent::Error(err));
                                    }
                                }
                            }
                            DebugCommand::Evaluate {
                                expression,
                                frame_id,
                            } => {
                                if let Some(active) = adapter.as_mut() {
                                    let fid = frame_id.or(active.current_frame_id);
                                    let mut args = json!({
                                        "expression": expression,
                                        "context": "repl",
                                    });
                                    if let Some(id) = fid {
                                        args["frameId"] = json!(id);
                                    }
                                    if let Err(err) = active.send_req(
                                        "evaluate",
                                        args,
                                        PendingRequest::Evaluate { expression },
                                    ) {
                                        emit(DebugEvent::Error(err));
                                    }
                                }
                            }
                            DebugCommand::Shutdown => {
                                if let Some(mut active) = adapter.take() {
                                    active.terminate();
                                }
                                break;
                            }
                        },
                        InternalMsg::Dap(val) => {
                            let Some(active) = adapter.as_mut() else {
                                continue;
                            };
                            let msg_type = val.get("type").and_then(Value::as_str).unwrap_or("");
                            if msg_type == "response" {
                                let req_seq =
                                    val.get("request_seq").and_then(Value::as_i64).unwrap_or(0);
                                let success =
                                    val.get("success").and_then(Value::as_bool).unwrap_or(false);
                                let pending = active.pending.remove(&req_seq);
                                match pending {
                                    Some(PendingRequest::Initialize) => {
                                        if success {
                                            let launch_args = json!({
                                                "type": "python",
                                                "request": "launch",
                                                "program": active.program.to_string_lossy(),
                                                "args": active.args,
                                                "cwd": active.cwd.to_string_lossy(),
                                                "python": [active.python_path.to_string_lossy()],
                                                "console": "internalConsole",
                                                "redirectOutput": true,
                                                "subProcess": false,
                                                "justMyCode": active.just_my_code,
                                            });
                                            // Do NOT block waiting for `launch` response before handling `initialized`.
                                            if let Err(err) = active.send_req(
                                                "launch",
                                                launch_args,
                                                PendingRequest::Launch,
                                            ) {
                                                emit(DebugEvent::Error(err));
                                            }
                                        } else {
                                            let msg = val
                                                .get("message")
                                                .and_then(Value::as_str)
                                                .unwrap_or("Initialize failed")
                                                .to_owned();
                                            emit(DebugEvent::Error(msg));
                                            emit(DebugEvent::StateChanged(DebugState::Terminated));
                                        }
                                    }
                                    Some(PendingRequest::Launch) => {
                                        if !success {
                                            let msg = val
                                                .get("message")
                                                .and_then(Value::as_str)
                                                .unwrap_or("Launch failed")
                                                .to_owned();
                                            if active.engine == DebugEngine::Debugpy && !active.configured {
                                                let spec = LaunchSpec {
                                                    python_path: active.python_path.clone(),
                                                    program: active.program.clone(),
                                                    args: active.args.clone(),
                                                    cwd: active.cwd.clone(),
                                                    breakpoints: active.breakpoints.clone(),
                                                    just_my_code: active.just_my_code,
                                                };
                                                if let Some(mut old) = adapter.take() {
                                                    old.terminate();
                                                }
                                                emit(DebugEvent::Output {
                                                    category: OutputCategory::Console,
                                                    text: format!(
                                                        "debugpy launch failed ({msg}); falling back to Built-in (bdb).\n"
                                                    ),
                                                });
                                                match spawn_session_adapter(
                                                    DebugEngine::BuiltinBdb,
                                                    spec,
                                                    &active_child_bg,
                                                    &loop_tx,
                                                    &event_tx,
                                                    &repaint,
                                                ) {
                                                    Ok(fb) => adapter = Some(fb),
                                                    Err(fb_err) => {
                                                        emit(DebugEvent::Error(fb_err));
                                                        emit(DebugEvent::StateChanged(
                                                            DebugState::Terminated,
                                                        ));
                                                    }
                                                }
                                            } else {
                                                emit(DebugEvent::Error(msg));
                                            }
                                        }
                                    }
                                    Some(PendingRequest::ConfigurationDone) => {
                                        if success {
                                            emit(DebugEvent::StateChanged(DebugState::Running));
                                        } else {
                                            let msg = val
                                                .get("message")
                                                .and_then(Value::as_str)
                                                .unwrap_or("configurationDone failed")
                                                .to_owned();
                                            emit(DebugEvent::Error(msg));
                                        }
                                    }
                                    Some(PendingRequest::StackTrace { thread_id, reason }) => {
                                        let frames = parse_stack_frames(val.get("body"));
                                        let top = frames.first().cloned();
                                        let top_file = top.as_ref().and_then(|f| f.file.clone());
                                        let top_line = top.as_ref().map(|f| f.line);
                                        emit(DebugEvent::StateChanged(DebugState::Paused {
                                            reason,
                                            thread_id,
                                            file: top_file,
                                            line: top_line,
                                        }));
                                        emit(DebugEvent::StackFrames(frames));
                                        if let Some(frame) = top {
                                            active.current_frame_id = Some(frame.id);
                                            let _ = active.send_req(
                                                "scopes",
                                                json!({ "frameId": frame.id }),
                                                PendingRequest::Scopes { frame_id: frame.id },
                                            );
                                        }
                                    }
                                    Some(PendingRequest::Scopes { frame_id }) => {
                                        let scopes = parse_scopes(val.get("body"));
                                        let to_fetch: Vec<i64> = scopes
                                            .iter()
                                            .filter(|s| s.variables_reference > 0)
                                            .map(|s| s.variables_reference)
                                            .collect();
                                        emit(DebugEvent::ScopesLoaded { frame_id, scopes });
                                        for vref in to_fetch {
                                            let _ = active.send_req(
                                                "variables",
                                                json!({ "variablesReference": vref }),
                                                PendingRequest::Variables {
                                                    variables_reference: vref,
                                                },
                                            );
                                        }
                                    }
                                    Some(PendingRequest::Variables {
                                        variables_reference,
                                    }) => {
                                        let variables = parse_variables(val.get("body"));
                                        emit(DebugEvent::VariablesLoaded {
                                            variables_reference,
                                            variables,
                                        });
                                    }
                                    Some(PendingRequest::Evaluate { expression }) => {
                                        let result = if success {
                                            Ok(val
                                                .get("body")
                                                .and_then(|b| b.get("result"))
                                                .and_then(Value::as_str)
                                                .unwrap_or("")
                                                .to_owned())
                                        } else {
                                            Err(val
                                                .get("message")
                                                .and_then(Value::as_str)
                                                .unwrap_or("Evaluation failed")
                                                .to_owned())
                                        };
                                        emit(DebugEvent::EvalResult { expression, result });
                                    }
                                    _ => {
                                        if !success {
                                            let cmd_name = val
                                                .get("command")
                                                .and_then(Value::as_str)
                                                .unwrap_or("DAP request");
                                            let msg = val
                                                .get("message")
                                                .and_then(Value::as_str)
                                                .unwrap_or("Request failed");
                                            emit(DebugEvent::Error(format!("{cmd_name}: {msg}")));
                                        }
                                    }
                                }
                            } else if msg_type == "event" {
                                let event_name =
                                    val.get("event").and_then(Value::as_str).unwrap_or("");
                                let body = val.get("body");
                                match event_name {
                                    "initialized" => {
                                        active.configured = true;
                                        let bp_entries: Vec<(PathBuf, Vec<usize>)> = active
                                            .breakpoints
                                            .iter()
                                            .map(|(p, l)| (p.clone(), l.clone()))
                                            .collect();
                                        for (path, lines) in bp_entries {
                                            if let Err(err) = active.send_breakpoints(&path, &lines) {
                                                emit(DebugEvent::Error(err));
                                            }
                                        }
                                        if let Err(err) = active.send_req(
                                            "configurationDone",
                                            json!({}),
                                            PendingRequest::ConfigurationDone,
                                        ) {
                                            emit(DebugEvent::Error(err));
                                        }
                                    }
                                    "stopped" => {
                                        let reason = body
                                            .and_then(|b| b.get("reason"))
                                            .and_then(Value::as_str)
                                            .unwrap_or("pause")
                                            .to_owned();
                                        let thread_id = body
                                            .and_then(|b| b.get("threadId"))
                                            .and_then(Value::as_i64)
                                            .unwrap_or(1);
                                        active.current_thread_id = thread_id;
                                        if let Err(err) = active.send_req(
                                            "stackTrace",
                                            json!({
                                                "threadId": thread_id,
                                                "startFrame": 0,
                                                "levels": 30,
                                            }),
                                            PendingRequest::StackTrace { thread_id, reason },
                                        ) {
                                            emit(DebugEvent::Error(err));
                                        }
                                    }
                                    "output" => {
                                        let cat_str = body
                                            .and_then(|b| b.get("category"))
                                            .and_then(Value::as_str)
                                            .unwrap_or("console");
                                        let text = body
                                            .and_then(|b| b.get("output"))
                                            .and_then(Value::as_str)
                                            .unwrap_or("")
                                            .to_owned();
                                        if !text.is_empty() {
                                            let category = match cat_str {
                                                "stdout" => OutputCategory::Stdout,
                                                "stderr" => OutputCategory::Stderr,
                                                _ => OutputCategory::Console,
                                            };
                                            emit(DebugEvent::Output { category, text });
                                        }
                                    }
                                    "terminated" => {
                                        let engine = active.engine;
                                        let _ = engine;
                                        if let Some(mut finished) = adapter.take() {
                                            finished.terminate();
                                        }
                                        emit(DebugEvent::StateChanged(DebugState::Terminated));
                                    }
                                    _ => {}
                                }
                            }
                        }
                        InternalMsg::ReaderClosed => {
                            if let Some(mut finished) = adapter.take() {
                                if finished.engine == DebugEngine::Debugpy && !finished.configured {
                                    let spec = LaunchSpec {
                                        python_path: finished.python_path.clone(),
                                        program: finished.program.clone(),
                                        args: finished.args.clone(),
                                        cwd: finished.cwd.clone(),
                                        breakpoints: finished.breakpoints.clone(),
                                        just_my_code: finished.just_my_code,
                                    };
                                    finished.terminate();
                                    emit(DebugEvent::Output {
                                        category: OutputCategory::Console,
                                        text: "debugpy closed before initializing; falling back to Built-in (bdb).\n".to_owned(),
                                    });
                                    match spawn_session_adapter(
                                        DebugEngine::BuiltinBdb,
                                        spec,
                                        &active_child_bg,
                                        &loop_tx,
                                        &event_tx,
                                        &repaint,
                                    ) {
                                        Ok(fb) => adapter = Some(fb),
                                        Err(fb_err) => {
                                            emit(DebugEvent::Error(fb_err));
                                            emit(DebugEvent::StateChanged(DebugState::Terminated));
                                        }
                                    }
                                } else {
                                    if !finished.configured {
                                        emit(DebugEvent::Error(
                                            "Debug adapter exited before initializing.".to_owned(),
                                        ));
                                    }
                                    finished.terminate();
                                    emit(DebugEvent::StateChanged(DebugState::Terminated));
                                }
                            }
                        }
                    }
                }
            });

        Self {
            cmd_tx,
            event_rx,
            active_child,
        }
    }

    pub fn send(&self, cmd: DebugCommand) {
        let _ = self.cmd_tx.send(InternalMsg::Cmd(cmd));
    }

    pub fn try_recv(&self) -> Result<DebugEvent, crossbeam_channel::TryRecvError> {
        self.event_rx.try_recv()
    }

    pub fn shutdown(&self) {
        let _ = self.cmd_tx.send(InternalMsg::Cmd(DebugCommand::Shutdown));
        if let Ok(mut guard) = self.active_child.lock() {
            if let Some(mut child) = guard.take() {
                kill_child_tree(&mut child);
            }
        }
    }
}

impl Drop for DebugSession {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn parse_stack_frames(body: Option<&Value>) -> Vec<StackFrameItem> {
    let Some(arr) = body.and_then(|b| b.get("stackFrames")).and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .map(|f| {
            let id = f.get("id").and_then(Value::as_i64).unwrap_or(0);
            let name = f
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("<frame>")
                .to_owned();
            let file = f
                .get("source")
                .and_then(|s| s.get("path"))
                .and_then(Value::as_str)
                .filter(|p| !p.is_empty())
                .map(|p| normalize_path(Path::new(p)));
            let line = f.get("line").and_then(Value::as_u64).unwrap_or(1) as usize;
            let col = f.get("column").and_then(Value::as_u64).unwrap_or(1) as usize;
            StackFrameItem {
                id,
                name,
                file,
                line,
                col,
            }
        })
        .collect()
}

fn parse_scopes(body: Option<&Value>) -> Vec<ScopeItem> {
    let Some(arr) = body.and_then(|b| b.get("scopes")).and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .map(|s| ScopeItem {
            name: s
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Scope")
                .to_owned(),
            variables_reference: s
                .get("variablesReference")
                .and_then(Value::as_i64)
                .unwrap_or(0),
            expensive: s
                .get("expensive")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
        .collect()
}

fn parse_variables(body: Option<&Value>) -> Vec<VariableItem> {
    let Some(arr) = body.and_then(|b| b.get("variables")).and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .map(|v| VariableItem {
            name: v
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            value: v
                .get("value")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            var_type: v
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            variables_reference: v
                .get("variablesReference")
                .and_then(Value::as_i64)
                .unwrap_or(0),
        })
        .collect()
}

/// Returns a platform-consistent lookup key for matching breakpoint file paths
/// across Windows drive-letter casing, slash directions, and `\\?\` verbatim prefixes.
pub fn breakpoint_path_key(path: &Path) -> String {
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

fn normalize_path(path: &Path) -> PathBuf {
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
