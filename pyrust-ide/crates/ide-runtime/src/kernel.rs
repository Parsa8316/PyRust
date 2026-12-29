use crate::env::hidden_command;
use crate::{KernelOutput, RepaintFn, RuntimeEvent, TerminalLineKind};
use crossbeam_channel::Sender;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

const RESULT_PREFIX: &str = "__PYRUST_CELL_RESULT__:";

const KERNEL_SCRIPT: &str = r#"
import ast, io, json, sys, traceback

_ns = {"__name__": "__main__"}
_exec_count = 0

def _send(obj):
    sys.__stdout__.write("__PYRUST_CELL_RESULT__:" + json.dumps(obj, ensure_ascii=False) + "\n")
    sys.__stdout__.flush()

for _raw in sys.stdin:
    _raw = _raw.strip()
    if not _raw:
        continue
    try:
        _req = json.loads(_raw)
    except Exception:
        continue
    if _req.get("cmd") == "shutdown":
        break
    _cell_idx = _req["cell_idx"]
    _code = _req["code"]
    _exec_count += 1
    _out_buf = io.StringIO()
    _err_buf = io.StringIO()
    _outputs = []
    _old_out, _old_err = sys.stdout, sys.stderr
    sys.stdout, sys.stderr = _out_buf, _err_buf
    try:
        _tree = ast.parse(_code, filename=f"<cell-{_exec_count}>", mode="exec")
        _last_expr = None
        if _tree.body and isinstance(_tree.body[-1], ast.Expr):
            _last_expr = ast.Expression(_tree.body.pop().value)
        if _tree.body:
            exec(compile(_tree, f"<cell-{_exec_count}>", "exec"), _ns, _ns)
        if _last_expr is not None:
            _val = eval(compile(_last_expr, f"<cell-{_exec_count}>", "eval"), _ns, _ns)
            if _val is not None:
                _outputs.append({"kind": "plain", "text": repr(_val)})
    except BaseException as _e:
        _outputs.append({
            "kind": "error",
            "ename": type(_e).__name__,
            "evalue": str(_e),
            "traceback": traceback.format_exc(),
        })
    finally:
        sys.stdout, sys.stderr = _old_out, _old_err
    _so = _out_buf.getvalue()
    _se = _err_buf.getvalue()
    if _so:
        _outputs.insert(0, {"kind": "stdout", "text": _so})
    if _se:
        _outputs.append({"kind": "stderr", "text": _se})
    _send({
        "cell_idx": _cell_idx,
        "execution_count": _exec_count,
        "outputs": _outputs,
    })
"#;

enum KernelRequest {
    Execute { cell_idx: usize, code: String },
    Shutdown,
}

pub struct NotebookKernel {
    python_path: PathBuf,
    req_tx: Sender<KernelRequest>,
    child: Arc<Mutex<Option<Child>>>,
}

impl NotebookKernel {
    pub fn spawn(
        doc_id: u64,
        python_path: PathBuf,
        cwd: PathBuf,
        event_tx: Sender<RuntimeEvent>,
        repaint: RepaintFn,
    ) -> Result<Self, String> {
        let mut child = hidden_command(&python_path)
            .args(["-u", "-c", KERNEL_SCRIPT])
            .current_dir(&cwd)
            .env("PYTHONUNBUFFERED", "1")
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Failed to start notebook kernel: {e}"))?;

        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| "Kernel stdin unavailable".to_owned())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Kernel stdout unavailable".to_owned())?;
        let stderr = child.stderr.take();

        let child_slot = Arc::new(Mutex::new(Some(child)));
        let (req_tx, req_rx) = crossbeam_channel::unbounded::<KernelRequest>();

        // نخ ارسال غیرمسدودکننده دستورات به کرنل
        thread::Builder::new()
            .name(format!("nb-kernel-in-{doc_id}"))
            .spawn(move || {
                while let Ok(req) = req_rx.recv() {
                    let payload = match &req {
                        KernelRequest::Execute { cell_idx, code } => {
                            json!({ "cmd": "exec", "cell_idx": cell_idx, "code": code })
                        }
                        KernelRequest::Shutdown => json!({ "cmd": "shutdown" }),
                    };
                    if writeln!(stdin, "{payload}").is_err() || stdin.flush().is_err() {
                        break;
                    }
                    if matches!(req, KernelRequest::Shutdown) {
                        break;
                    }
                }
            })
            .ok();

        // نخ دریافت نتایج JSON از کرنل
        {
            let event_tx = event_tx.clone();
            let repaint = Arc::clone(&repaint);
            let child_slot = Arc::clone(&child_slot);
            thread::Builder::new()
                .name(format!("nb-kernel-out-{doc_id}"))
                .spawn(move || {
                    let reader = BufReader::new(stdout);
                    let mut raw_stdout_buf = String::new();

                    for line in reader.lines().map_while(Result::ok) {
                        if let Some(json_str) = line.strip_prefix(RESULT_PREFIX) {
                            if let Ok(val) = serde_json::from_str::<Value>(json_str) {
                                let cell_idx = val["cell_idx"].as_u64().unwrap_or(0) as usize;
                                let execution_count = val["execution_count"].as_u64().unwrap_or(1);
                                let mut outputs = parse_kernel_outputs(&val["outputs"]);

                                if !raw_stdout_buf.is_empty() {
                                    outputs.insert(
                                        0,
                                        KernelOutput::Stream {
                                            is_stderr: false,
                                            text: std::mem::take(&mut raw_stdout_buf),
                                        },
                                    );
                                }

                                let _ = event_tx.send(RuntimeEvent::CellFinished {
                                    doc_id,
                                    cell_idx,
                                    execution_count,
                                    outputs,
                                });
                                repaint();
                            }
                        } else {
                            // خروجی‌های مستقیم C/CUDA به fd 1
                            raw_stdout_buf.push_str(&line);
                            raw_stdout_buf.push('\n');
                        }
                    }

                    if let Ok(mut guard) = child_slot.lock() {
                        if let Some(mut c) = guard.take() {
                            let _ = c.wait();
                        }
                    }
                    let _ = event_tx.send(RuntimeEvent::KernelStopped { doc_id });
                    repaint();
                })
                .ok();
        }

        // نخ خواندن خطاهای سطح فرآیند کرنل
        if let Some(err_pipe) = stderr {
            thread::Builder::new()
                .name(format!("nb-kernel-err-{doc_id}"))
                .spawn(move || {
                    let reader = BufReader::new(err_pipe);
                    for line in reader.lines().map_while(Result::ok) {
                        let _ = event_tx.send(RuntimeEvent::TerminalLine {
                            kind: TerminalLineKind::Stderr,
                            text: format!("[kernel] {line}"),
                        });
                        repaint();
                    }
                })
                .ok();
        }

        Ok(Self {
            python_path,
            req_tx,
            child: child_slot,
        })
    }

    pub fn python_path(&self) -> &Path {
        &self.python_path
    }

    pub fn execute_cell(&self, cell_idx: usize, code: String) -> bool {
        self.req_tx
            .send(KernelRequest::Execute { cell_idx, code })
            .is_ok()
    }

    pub fn shutdown(&self) {
        let _ = self.req_tx.send(KernelRequest::Shutdown);
        if let Ok(mut guard) = self.child.lock() {
            if let Some(mut c) = guard.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }
}

impl Drop for NotebookKernel {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn parse_kernel_outputs(val: &Value) -> Vec<KernelOutput> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        match item["kind"].as_str().unwrap_or("") {
            "stdout" => out.push(KernelOutput::Stream {
                is_stderr: false,
                text: item["text"].as_str().unwrap_or("").to_owned(),
            }),
            "stderr" => out.push(KernelOutput::Stream {
                is_stderr: true,
                text: item["text"].as_str().unwrap_or("").to_owned(),
            }),
            "plain" => out.push(KernelOutput::PlainText(
                item["text"].as_str().unwrap_or("").to_owned(),
            )),
            "error" => out.push(KernelOutput::Error {
                ename: item["ename"].as_str().unwrap_or("Error").to_owned(),
                evalue: item["evalue"].as_str().unwrap_or("").to_owned(),
                traceback: item["traceback"].as_str().unwrap_or("").to_owned(),
            }),
            _ => {}
        }
    }
    out
}
