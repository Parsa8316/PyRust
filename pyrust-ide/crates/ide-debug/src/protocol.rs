use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugEngine {
    Debugpy,
    BuiltinBdb,
}

impl DebugEngine {
    pub fn label(self) -> &'static str {
        match self {
            Self::Debugpy => "debugpy",
            Self::BuiltinBdb => "Built-in (bdb)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebugState {
    Idle,
    Starting,
    Running,
    Paused {
        reason: String,
        thread_id: i64,
        file: Option<PathBuf>,
        /// 1-based line number matching DAP `linesStartAt1: true`.
        line: Option<usize>,
    },
    Terminated,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackFrameItem {
    pub id: i64,
    pub name: String,
    pub file: Option<PathBuf>,
    /// 1-based line number.
    pub line: usize,
    /// 1-based column number.
    pub col: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeItem {
    pub name: String,
    pub variables_reference: i64,
    pub expensive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariableItem {
    pub name: String,
    pub value: String,
    pub var_type: String,
    pub variables_reference: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputCategory {
    Stdout,
    Stderr,
    Console,
}

#[derive(Debug, Clone)]
pub enum DebugCommand {
    Start {
        python_path: PathBuf,
        program: PathBuf,
        args: Vec<String>,
        cwd: PathBuf,
        breakpoints: HashMap<PathBuf, Vec<usize>>,
        just_my_code: bool,
    },
    UpdateBreakpoints {
        path: PathBuf,
        lines: Vec<usize>,
    },
    Continue,
    StepOver,
    StepInto,
    StepOut,
    Pause,
    Stop,
    SelectFrame {
        frame_id: i64,
    },
    ExpandVariable {
        variables_reference: i64,
    },
    Evaluate {
        expression: String,
        frame_id: Option<i64>,
    },
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum DebugEvent {
    Started {
        engine: DebugEngine,
    },
    StateChanged(DebugState),
    StackFrames(Vec<StackFrameItem>),
    ScopesLoaded {
        frame_id: i64,
        scopes: Vec<ScopeItem>,
    },
    VariablesLoaded {
        variables_reference: i64,
        variables: Vec<VariableItem>,
    },
    EvalResult {
        expression: String,
        result: Result<String, String>,
    },
    Output {
        category: OutputCategory,
        text: String,
    },
    Error(String),
}

/// Encodes a DAP JSON message with a `Content-Length` header.
pub fn encode_dap_message(msg: &Value) -> Vec<u8> {
    let body = serde_json::to_vec(msg).unwrap_or_else(|_| b"{}".to_vec());
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    let mut out = Vec::with_capacity(header.len() + body.len());
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(&body);
    out
}

/// Streaming decoder for DAP `Content-Length`-framed UTF-8 JSON payloads.
#[derive(Default)]
pub struct DapDecoder {
    buf: Vec<u8>,
}

impl DapDecoder {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    pub fn next_message(&mut self) -> Result<Option<Value>, String> {
        let Some(header_end) = find_header_end(&self.buf) else {
            return Ok(None);
        };
        let header_bytes = &self.buf[..header_end];
        let header_str = std::str::from_utf8(header_bytes)
            .map_err(|e| format!("Invalid DAP header UTF-8: {e}"))?;

        let mut content_length: Option<usize> = None;
        for line in header_str.split("\r\n") {
            let trimmed = line.trim();
            if let Some((k, v)) = trimmed.split_once(':') {
                if k.trim().eq_ignore_ascii_case("content-length") {
                    let parsed = v
                        .trim()
                        .parse::<usize>()
                        .map_err(|e| format!("Invalid Content-Length '{v}': {e}"))?;
                    content_length = Some(parsed);
                }
            }
        }
        let body_len = content_length
            .ok_or_else(|| "Missing Content-Length header in DAP message.".to_owned())?;
        let sep_len = if self.buf.get(header_end..header_end + 4) == Some(b"\r\n\r\n") {
            4
        } else {
            2
        };
        let total_len = header_end + sep_len + body_len;
        if self.buf.len() < total_len {
            return Ok(None);
        }

        let body_bytes = self.buf[header_end + sep_len..total_len].to_vec();
        self.buf.drain(..total_len);
        let value = serde_json::from_slice::<Value>(&body_bytes)
            .map_err(|e| format!("Invalid DAP JSON payload: {e}"))?;
        Ok(Some(value))
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
        return Some(pos);
    }
    None
}
