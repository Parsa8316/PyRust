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
    fn send_req(&mut self, command: &str, arguments: Value, kind: PendingRequest) {
        let seq = self.seq;
        self.seq += 1;
        let msg = json!({
            "seq": seq,
            "type": "request",
            "command": command,
            "arguments": arguments,
        });
        let bytes = encode_dap_message(&msg);
        if self.stdin.write_all(&bytes).and_then(|()| self.stdin.flush()).is_ok() {
            self.pending.insert(seq, kind);
        }
    }

    fn send_breakpoints(&mut self, path: &Path, lines: &[usize]) {
        let mut sorted = lines.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        let bps: Vec<Value> = sorted.iter().map(|&line| json!({ "line": line })).collect();
        self.send_req(
            "setBreakpoints",
            json!({
                "source": { "path": path.to_string_lossy() },
                "breakpoints": bps,
            }),
            PendingRequest::Other,
        );
    }

    fn terminate(&mut self) {
        self.send_req(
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
                                let engine = select_engine(&python_path);
                                let mut child = match spawn_adapter(&python_path, engine, &cwd) {
                                    Ok(c) => c,
                                    Err(err) => {
                                        emit(DebugEvent::Error(err));
                                        emit(DebugEvent::StateChanged(DebugState::Terminated));
                                        continue;
                                    }
                                };
                                let Some(stdin) = child.stdin.take() else {
                                    let _ = child.kill();
                                    emit(DebugEvent::Error("Adapter stdin unavailable.".to_owned()));
                                    emit(DebugEvent::StateChanged(DebugState::Terminated));
                                    continue;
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
                                                        while let Ok(Some(val)) =
                                                            decoder.next_message()
                                                        {
                                                            if reader_tx
                                                                .send(InternalMsg::Dap(val))
                                                                .is_err()
                                                            {
                                                                return;
                                                            }
                                                        }
                                                    }
                                                    Err(e)
                                                        if e.kind() == std::io::ErrorKind::Interrupted =>
                                                    {
                                                        continue
                                                    }
                                                    Err(_) => break,
                                                }
                                            }
                                            let _ = reader_tx.send(InternalMsg::ReaderClosed);
                                        });
                                }

                                if let Some(err_pipe) = stderr {
                                    let tx_err = event_tx.clone();
                                    let rep_err = Arc::clone(&repaint);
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
                                    python_path,
                                    program,
                                    args,
                                    cwd,
                                    just_my_code,
                                    child: Arc::clone(&active_child_bg),
                                    stdin,
                                    seq: 1,
                                    pending: HashMap::new(),
                                    breakpoints,
                                    current_thread_id: 1,
                                    current_frame_id: None,
                                    configured: false,
                                };
                                emit(DebugEvent::Started { engine });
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
                                );
                                adapter = Some(active);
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
                                        active.send_breakpoints(&norm, &lines);
                                    }
                                }
                            }
                            DebugCommand::Continue => {
                                if let Some(active) = adapter.as_mut() {
                                    active.send_req(
                                        "continue",
                                        json!({ "threadId": active.current_thread_id }),
                                        PendingRequest::Other,
                                    );
                                    emit(DebugEvent::StateChanged(DebugState::Running));
                                }
                            }
                            DebugCommand::StepOver => {
                                if let Some(active) = adapter.as_mut() {
                                    active.send_req(
                                        "next",
                                        json!({ "threadId": active.current_thread_id }),
                                        PendingRequest::Other,
                                    );
                                    emit(DebugEvent::StateChanged(DebugState::Running));
                                }
                            }
                            DebugCommand::StepInto => {
                                if let Some(active) = adapter.as_mut() {
                                    active.send_req(
                                        "stepIn",
                                        json!({ "threadId": active.current_thread_id }),
                                        PendingRequest::Other,
                                    );
                                    emit(DebugEvent::StateChanged(DebugState::Running));
                                }
                            }
                            DebugCommand::StepOut => {
                                if let Some(active) = adapter.as_mut() {
                                    active.send_req(
                                        "stepOut",
                                        json!({ "threadId": active.current_thread_id }),
                                        PendingRequest::Other,
                                    );
                                    emit(DebugEvent::StateChanged(DebugState::Running));
                                }
                            }
                            DebugCommand::Pause => {
                                if let Some(active) = adapter.as_mut() {
                                    active.send_req(
                                        "pause",
                                        json!({ "threadId": active.current_thread_id }),
                                        PendingRequest::Other,
                                    );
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
                                    active.send_req(
                                        "scopes",
                                        json!({ "frameId": frame_id }),
                                        PendingRequest::Scopes { frame_id },
                                    );
                                }
                            }
                            DebugCommand::ExpandVariable {
                                variables_reference,
                            } => {
                                if let Some(active) = adapter.as_mut() {
                                    active.send_req(
                                        "variables",
                                        json!({ "variablesReference": variables_reference }),
                                        PendingRequest::Variables {
                                            variables_reference,
                                        },
                                    );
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
                                    active.send_req(
                                        "evaluate",
                                        args,
                                        PendingRequest::Evaluate { expression },
                                    );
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
                                                "justMyCode": active.just_my_code,
                                            });
                                            // Do NOT block waiting for `launch` response before handling `initialized`.
                                            active.send_req(
                                                "launch",
                                                launch_args,
                                                PendingRequest::Launch,
                                            );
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
                                            emit(DebugEvent::Error(msg));
                                        }
                                    }
                                    Some(PendingRequest::ConfigurationDone) => {
                                        if success {
                                            emit(DebugEvent::StateChanged(DebugState::Running));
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
                                            active.send_req(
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
                                            active.send_req(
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
                                    _ => {}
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
                                            active.send_breakpoints(&path, &lines);
                                        }
                                        active.send_req(
                                            "configurationDone",
                                            json!({}),
                                            PendingRequest::ConfigurationDone,
                                        );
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
                                        active.send_req(
                                            "stackTrace",
                                            json!({
                                                "threadId": thread_id,
                                                "startFrame": 0,
                                                "levels": 30,
                                            }),
                                            PendingRequest::StackTrace { thread_id, reason },
                                        );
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
                                finished.terminate();
                                emit(DebugEvent::StateChanged(DebugState::Terminated));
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
