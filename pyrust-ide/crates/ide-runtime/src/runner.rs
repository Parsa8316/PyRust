use crate::env::hidden_command;
use crate::{RepaintFn, RuntimeEvent, TerminalLineKind};
use crossbeam_channel::Sender;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

pub enum ScriptTarget {
    File(PathBuf),
    InlineCode { label: String, code: String },
    ModuleArgs { args: Vec<String>, label: String },
}

pub struct ScriptRunner {
    active_child: Arc<Mutex<Option<Child>>>,
}

impl Default for ScriptRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl ScriptRunner {
    pub fn new() -> Self {
        Self {
            active_child: Arc::new(Mutex::new(None)),
        }
    }

    pub fn is_running(&self) -> bool {
        self.active_child
            .lock()
            .map(|guard| guard.is_some())
            .unwrap_or(false)
    }

    pub fn stop(&self) {
        if let Ok(mut guard) = self.active_child.lock() {
            if let Some(child) = guard.as_mut() {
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

    pub fn run(
        &self,
        python: PathBuf,
        target: ScriptTarget,
        cwd: PathBuf,
        tx: Sender<RuntimeEvent>,
        repaint: RepaintFn,
    ) {
        self.stop();

        let mut cmd = hidden_command(&python);
        cmd.arg("-u"); // بدون بافر برای نمایش آنی print()
        let header_line = match &target {
            ScriptTarget::File(path) => {
                cmd.arg(path);
                format!("$ \"{}\" \"{}\"", python.display(), path.display())
            }
            ScriptTarget::InlineCode { label, code } => {
                cmd.arg("-c").arg(code);
                format!("$ \"{}\" <{label}>", python.display())
            }
            ScriptTarget::ModuleArgs { args, label } => {
                for arg in args {
                    cmd.arg(arg);
                }
                format!(
                    "$ \"{}\" -u {}  ({label})",
                    python.display(),
                    args.join(" ")
                )
            }
        };

        cmd.current_dir(&cwd)
            .env("PYTHONUNBUFFERED", "1")
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let _ = tx.send(RuntimeEvent::TerminalLine {
            kind: TerminalLineKind::System,
            text: header_line,
        });
        repaint();

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.send(RuntimeEvent::TerminalLine {
                    kind: TerminalLineKind::Stderr,
                    text: format!("Failed to start Python: {e}"),
                });
                let _ = tx.send(RuntimeEvent::ScriptFinished { exit_code: None });
                repaint();
                return;
            }
        };

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        if let Ok(mut guard) = self.active_child.lock() {
            *guard = Some(child);
        }

        let active_slot = Arc::clone(&self.active_child);

        thread::Builder::new()
            .name("ide-script-runner".into())
            .spawn(move || {
                let out_handle = stdout.map(|pipe| {
                    let tx = tx.clone();
                    let repaint = Arc::clone(&repaint);
                    thread::spawn(move || {
                        let reader = BufReader::new(pipe);
                        for line in reader.lines().map_while(Result::ok) {
                            let _ = tx.send(RuntimeEvent::TerminalLine {
                                kind: TerminalLineKind::Stdout,
                                text: line,
                            });
                            repaint();
                        }
                    })
                });

                let err_handle = stderr.map(|pipe| {
                    let tx = tx.clone();
                    let repaint = Arc::clone(&repaint);
                    thread::spawn(move || {
                        let reader = BufReader::new(pipe);
                        for line in reader.lines().map_while(Result::ok) {
                            let _ = tx.send(RuntimeEvent::TerminalLine {
                                kind: TerminalLineKind::Stderr,
                                text: line,
                            });
                            repaint();
                        }
                    })
                });

                let exit_code = loop {
                    let status_opt = {
                        let mut guard = match active_slot.lock() {
                            Ok(g) => g,
                            Err(_) => break None,
                        };
                        match guard.as_mut() {
                            Some(child) => match child.try_wait() {
                                Ok(Some(status)) => {
                                    *guard = None;
                                    Some(status.code())
                                }
                                Ok(None) => None,
                                Err(_) => {
                                    *guard = None;
                                    Some(None)
                                }
                            },
                            None => Some(None),
                        }
                    };

                    if let Some(code) = status_opt {
                        break code;
                    }
                    thread::sleep(Duration::from_millis(25));
                };

                if let Some(h) = out_handle {
                    let _ = h.join();
                }
                if let Some(h) = err_handle {
                    let _ = h.join();
                }

                let finish_msg = match exit_code {
                    Some(code) => format!("Process finished with exit code {code}"),
                    None => "Process terminated".to_owned(),
                };
                let _ = tx.send(RuntimeEvent::TerminalLine {
                    kind: TerminalLineKind::System,
                    text: finish_msg,
                });
                let _ = tx.send(RuntimeEvent::ScriptFinished { exit_code });
                repaint();
            })
            .ok();
    }
}
