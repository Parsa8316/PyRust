use crate::Document;
use serde_json::{json, Value};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellKind {
    Code,
    Markdown,
    Raw,
}

impl CellKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Markdown => "markdown",
            Self::Raw => "raw",
        }
    }

    fn from_str(s: &str) -> Self {
        match s {
            "code" => Self::Code,
            "markdown" => Self::Markdown,
            _ => Self::Raw,
        }
    }
}

#[derive(Debug, Clone)]
pub enum CellOutput {
    Stream {
        is_stderr: bool,
        text: String,
    },
    PlainText(String),
    ImagePlaceholder(String),
    Error {
        ename: String,
        evalue: String,
        traceback: String,
    },
}

pub struct NotebookCell {
    pub kind: CellKind,
    pub execution_count: Option<u64>,
    pub doc: Document,
    pub outputs: Vec<CellOutput>,
    pub running: bool,
    raw_cell: Value,
}

pub struct NotebookDocument {
    pub title: String,
    pub path: Option<PathBuf>,
    pub cells: Vec<NotebookCell>,
    pub active_cell: usize,
    pub show_outputs: bool,
    pub version: u64,
    raw_root: Value,
    structural_dirty: bool,
}

/// Returns a minimal valid Jupyter Notebook JSON (`nbformat` 4.5) matching `NotebookDocument`.
pub fn minimal_notebook_json() -> String {
    let root = json!({
        "cells": [
            {
                "cell_type": "code",
                "execution_count": null,
                "id": "cell-1",
                "metadata": {},
                "outputs": [],
                "source": []
            }
        ],
        "metadata": {
            "kernelspec": {
                "display_name": "Python 3",
                "language": "python",
                "name": "python3"
            },
            "language_info": {
                "name": "python"
            }
        },
        "nbformat": 4,
        "nbformat_minor": 5
    });
    serde_json::to_string_pretty(&root).unwrap_or_else(|_| "{}".to_owned())
}

impl NotebookDocument {
    pub fn from_file(path: PathBuf) -> io::Result<Self> {
        let content = fs::read_to_string(&path)?;
        let raw_root: Value = serde_json::from_str(&content).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Invalid .ipynb JSON: {e}"),
            )
        })?;

        let title = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "notebook.ipynb".to_owned());

        let mut cells = Vec::new();
        if let Some(arr) = raw_root.get("cells").and_then(|v| v.as_array()) {
            for (idx, cell_val) in arr.iter().enumerate() {
                let kind = cell_val
                    .get("cell_type")
                    .and_then(|v| v.as_str())
                    .map(CellKind::from_str)
                    .unwrap_or(CellKind::Code);

                let execution_count = cell_val.get("execution_count").and_then(|v| v.as_u64());
                let source = json_lines_to_string(cell_val.get("source"));
                let outputs = parse_outputs(cell_val.get("outputs"));

                let doc = Document::from_text_with_syntax(
                    format!("cell_{idx}"),
                    &source,
                    kind == CellKind::Code,
                );

                cells.push(NotebookCell {
                    kind,
                    execution_count,
                    doc,
                    outputs,
                    running: false, // running
                    raw_cell: cell_val.clone(),
                });
            }
        }

        Ok(Self {
            title,
            path: Some(path),
            cells,
            active_cell: 0,
            show_outputs: true,
            version: 0,
            raw_root,
            structural_dirty: false,
        })
    }

    pub fn is_dirty(&self) -> bool {
        self.structural_dirty || self.cells.iter().any(|c| c.doc.is_dirty())
    }

    pub fn tab_title(&self) -> String {
        if self.is_dirty() {
            format!("{} *", self.title)
        } else {
            self.title.clone()
        }
    }

    pub fn add_cell(&mut self, index: usize, kind: CellKind) {
        let idx = index.min(self.cells.len());
        let raw_cell = match kind {
            CellKind::Code => json!({
                "cell_type": "code",
                "execution_count": null,
                "metadata": {},
                "outputs": [],
                "source": []
            }),
            CellKind::Markdown => json!({
                "cell_type": "markdown",
                "metadata": {},
                "source": []
            }),
            CellKind::Raw => json!({
                "cell_type": "raw",
                "metadata": {},
                "source": []
            }),
        };

        let doc = Document::from_text_with_syntax("cell", "", kind == CellKind::Code);
        self.cells.insert(
            idx,
            NotebookCell {
                kind,
                execution_count: None,
                doc,
                outputs: Vec::new(),
                running: false, // running
                raw_cell,
            },
        );
        self.active_cell = idx;
        self.structural_dirty = true;
        self.version += 1;
    }

    pub fn delete_cell(&mut self, index: usize) {
        if index < self.cells.len() {
            self.cells.remove(index);
            if self.active_cell >= self.cells.len() {
                self.active_cell = self.cells.len().saturating_sub(1);
            }
            self.structural_dirty = true;
            self.version += 1;
        }
    }

    pub fn move_cell(&mut self, index: usize, delta: isize) {
        let target = index as isize + delta;
        if index < self.cells.len() && target >= 0 && (target as usize) < self.cells.len() {
            self.cells.swap(index, target as usize);
            self.active_cell = target as usize;
            self.structural_dirty = true;
            self.version += 1;
        }
    }

    pub fn save(&mut self) -> io::Result<PathBuf> {
        let Some(path) = self.path.clone() else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "Notebook has no file path",
            ));
        };
        self.save_as(path)
    }

    pub fn save_as(&mut self, path: PathBuf) -> io::Result<PathBuf> {
        let mut serialized_cells = Vec::with_capacity(self.cells.len());

        for cell in &mut self.cells {
            let text = cell.doc.to_string_content();
            let lines: Vec<Value> = text.split_inclusive('\n').map(Value::from).collect();

            if let Some(obj) = cell.raw_cell.as_object_mut() {
                obj.insert("cell_type".into(), Value::from(cell.kind.as_str()));
                obj.insert("source".into(), Value::Array(lines));
            }
            serialized_cells.push(cell.raw_cell.clone());
        }

        if let Some(root_obj) = self.raw_root.as_object_mut() {
            root_obj.insert("cells".into(), Value::Array(serialized_cells));
        }

        let pretty = serde_json::to_string_pretty(&self.raw_root)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        fs::write(&path, pretty)?;

        for cell in &mut self.cells {
            cell.doc.mark_saved();
        }
        self.structural_dirty = false;
        self.title = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.title.clone());
        self.path = Some(path.clone());
        Ok(path)
    }

    pub fn status_summary(&self) -> String {
        if self.cells.is_empty() {
            return "0 cells".to_owned();
        }
        let idx = self.active_cell.min(self.cells.len() - 1);
        let kind = self.cells[idx].kind.as_str();
        format!("Cell {}/{} ({kind})", idx + 1, self.cells.len())
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn relocate_path(&mut self, old_base: &Path, new_base: &Path) -> bool {
        let Some(ref current) = self.path else {
            return false;
        };
        let Some(new_path) = crate::remap_path(current, old_base, new_base) else {
            return false;
        };
        self.title = new_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.title.clone());
        self.path = Some(new_path);
        true
    }

    pub fn mark_cell_running(&mut self, cell_idx: usize) {
        if let Some(cell) = self.cells.get_mut(cell_idx) {
            cell.running = true;
            self.active_cell = cell_idx;
        }
    }

    pub fn clear_running_flags(&mut self) {
        for cell in &mut self.cells {
            cell.running = false;
        }
    }

    pub fn apply_cell_result(
        &mut self,
        cell_idx: usize,
        execution_count: u64,
        outputs: Vec<CellOutput>,
    ) {
        let Some(cell) = self.cells.get_mut(cell_idx) else {
            return;
        };
        cell.running = false;
        cell.execution_count = Some(execution_count);
        cell.outputs = outputs;

        // همگام‌سازی raw_cell تا Ctrl+S خروجی‌های جدید را داخل فایل .ipynb ذخیره کند
        if let Some(obj) = cell.raw_cell.as_object_mut() {
            obj.insert("execution_count".into(), Value::from(execution_count));
            obj.insert(
                "outputs".into(),
                Value::Array(outputs_to_json(&cell.outputs)),
            );
        }

        self.structural_dirty = true;
        self.version += 1;
    }
}

fn json_lines_to_string(val: Option<&Value>) -> String {
    match val {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(arr)) => arr.iter().filter_map(|v| v.as_str()).collect::<String>(),
        _ => String::new(),
    }
}

fn parse_outputs(val: Option<&Value>) -> Vec<CellOutput> {
    let Some(arr) = val.and_then(|v| v.as_array()) else {
        return Vec::new();
    };

    let mut result = Vec::new();
    for out in arr {
        let out_type = out
            .get("output_type")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        match out_type {
            "stream" => {
                let is_stderr = out.get("name").and_then(|v| v.as_str()) == Some("stderr");
                let text = strip_ansi_codes(&json_lines_to_string(out.get("text")));
                if !text.is_empty() {
                    result.push(CellOutput::Stream { is_stderr, text });
                }
            }
            "execute_result" | "display_data" => {
                if let Some(data) = out.get("data").and_then(|v| v.as_object()) {
                    if data.contains_key("image/png") {
                        result.push(CellOutput::ImagePlaceholder("image/png".to_owned()));
                    } else if data.contains_key("image/jpeg") {
                        result.push(CellOutput::ImagePlaceholder("image/jpeg".to_owned()));
                    }
                    if let Some(plain) = data.get("text/plain") {
                        let text = strip_ansi_codes(&json_lines_to_string(Some(plain)));
                        if !text.is_empty() {
                            result.push(CellOutput::PlainText(text));
                        }
                    } else if data.contains_key("text/html") {
                        result.push(CellOutput::ImagePlaceholder("text/html".to_owned()));
                    }
                }
            }
            "error" => {
                let ename = out
                    .get("ename")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Error")
                    .to_owned();
                let evalue = out
                    .get("evalue")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned();
                let tb_raw = out
                    .get("traceback")
                    .and_then(|v| v.as_array())
                    .map(|lines| {
                        lines
                            .iter()
                            .filter_map(|v| v.as_str())
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default();
                result.push(CellOutput::Error {
                    ename,
                    evalue,
                    traceback: strip_ansi_codes(&tb_raw),
                });
            }
            _ => {}
        }
    }
    result
}

/// پاک‌سازی کدهای رنگی ANSI در خروجی خطاهای پایتون
fn strip_ansi_codes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if ('@'..='~').contains(&next) {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn outputs_to_json(outputs: &[CellOutput]) -> Vec<Value> {
    outputs
        .iter()
        .filter_map(|o| match o {
            CellOutput::Stream { is_stderr, text } => {
                let lines: Vec<Value> = text.split_inclusive('\n').map(Value::from).collect();
                Some(json!({
                    "output_type": "stream",
                    "name": if *is_stderr { "stderr" } else { "stdout" },
                    "text": lines,
                }))
            }
            CellOutput::PlainText(text) => {
                let lines: Vec<Value> = text.split_inclusive('\n').map(Value::from).collect();
                Some(json!({
                    "output_type": "execute_result",
                    "execution_count": null,
                    "metadata": {},
                    "data": { "text/plain": lines },
                }))
            }
            CellOutput::Error {
                ename,
                evalue,
                traceback,
            } => {
                let tb: Vec<Value> = traceback.lines().map(Value::from).collect();
                Some(json!({
                    "output_type": "error",
                    "ename": ename,
                    "evalue": evalue,
                    "traceback": tb,
                }))
            }
            CellOutput::ImagePlaceholder(_) => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn minimal_notebook_json_loads_and_saves_preserving_metadata() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "pyrust_notebook_min_{}_{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("empty.ipynb");
        fs::write(&path, minimal_notebook_json()).unwrap();

        let mut nb = NotebookDocument::from_file(path.clone()).expect("load minimal notebook");
        assert_eq!(nb.cells.len(), 1);
        assert_eq!(nb.cells[0].kind, CellKind::Code);
        assert_eq!(nb.cells[0].execution_count, None);
        assert!(nb.cells[0].outputs.is_empty());
        assert_eq!(nb.cells[0].doc.to_string_content(), "");
        assert!(!nb.is_dirty());

        nb.save().expect("save minimal notebook");
        let saved: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["nbformat"], 4);
        assert_eq!(saved["nbformat_minor"], 5);
        assert_eq!(saved["metadata"]["kernelspec"]["name"], "python3");
        assert_eq!(saved["cells"][0]["id"], "cell-1");

        let _ = fs::remove_dir_all(&dir);
    }
}
