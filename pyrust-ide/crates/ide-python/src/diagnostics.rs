use crate::parser::ParsedDocument;
use ide_core::{Diagnostic, DiagnosticSeverity};
use std::path::Path;

const MAX_DIAGNOSTICS_PER_FILE: usize = 100;

/// Extracts live syntax errors (`ERROR` / `MISSING` tree-sitter nodes) from `doc`.
pub(crate) fn collect_syntax_diagnostics(
    doc: &ParsedDocument,
    doc_id: Option<u64>,
    path: Option<&Path>,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let root = doc.root_node();
    if !root.has_error() {
        return diagnostics;
    }
    let mut stack = vec![root];

    while let Some(node) = stack.pop() {
        if diagnostics.len() >= MAX_DIAGNOSTICS_PER_FILE {
            break;
        }

        if node.is_missing() {
            let start_byte = node.start_byte().min(doc.source().len());
            let end_byte = node.end_byte().min(doc.source().len()).max(start_byte);
            let (line, col) = doc.byte_to_line_col(start_byte);
            let (end_line, end_col) = doc.byte_to_line_col(end_byte);
            let kind = node.kind();
            let message = if kind.is_empty() || kind == "ERROR" {
                "Syntax error: missing expected token".to_owned()
            } else {
                format!("Missing '{kind}'")
            };
            diagnostics.push(Diagnostic {
                doc_id,
                path: path.map(Path::to_path_buf),
                line,
                col,
                end_line,
                // Keep a visible character-cell range for missing/EOF tokens,
                // even though the tree-sitter byte range is zero-width.
                end_col: end_col.max(col + 1),
                start_byte: start_byte as u32,
                end_byte: end_byte as u32,
                severity: DiagnosticSeverity::Error,
                message,
            });
            continue;
        }

        if node.is_error() {
            let start_byte = node.start_byte().min(doc.source().len());
            let end_byte = node.end_byte().min(doc.source().len()).max(start_byte);
            let (line, col) = doc.byte_to_line_col(start_byte);
            let (end_line, end_col) = doc.byte_to_line_col(end_byte);
            let snippet = compact_snippet(doc.node_text(node));
            let message = if snippet.is_empty() {
                "Syntax error".to_owned()
            } else {
                format!("Syntax error near '{snippet}'")
            };
            diagnostics.push(Diagnostic {
                doc_id,
                path: path.map(Path::to_path_buf),
                line,
                col,
                end_line,
                end_col: if end_line == line {
                    end_col.max(col + 1)
                } else {
                    end_col.max(1)
                },
                start_byte: start_byte as u32,
                end_byte: end_byte as u32,
                severity: DiagnosticSeverity::Error,
                message,
            });
            // Do not descend into children of an ERROR node to avoid cascading noise.
            continue;
        }

        if node.has_error() {
            let mut cursor = node.walk();
            let children: Vec<_> = node.children(&mut cursor).collect();
            for child in children.into_iter().rev() {
                if child.has_error() || child.is_error() || child.is_missing() {
                    stack.push(child);
                }
            }
        }
    }

    diagnostics.sort_by_key(|d| (d.line, d.col, d.start_byte));
    diagnostics
}

fn compact_snippet(raw: &str) -> String {
    let first_line = raw.lines().next().unwrap_or("").trim();
    let mut out = String::new();
    for ch in first_line.chars().take(36) {
        out.push(ch);
    }
    if first_line.chars().count() > 36 {
        out.push_str("...");
    }
    out
}
