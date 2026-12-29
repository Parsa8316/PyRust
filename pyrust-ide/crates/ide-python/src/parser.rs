//! Internal parser boundary wrapping `tree-sitter` + `tree-sitter-python`.
//! Keeping all CST types isolated in this module allows swapping or layering
//! another Python parser (e.g. `ruff_python_parser`) in a later phase cleanly.

use std::cell::RefCell;
use std::ops::Range;
use tree_sitter::{InputEdit, Language, Node, Parser, Point, Tree};

thread_local! {
    static PY_PARSER: RefCell<Parser> = RefCell::new({
        let language: Language = tree_sitter_python::LANGUAGE.into();
        let mut parser = Parser::new();
        parser
            .set_language(&language)
            .expect("failed to load tree-sitter-python language");
        parser
    });
}

pub(crate) struct ParsedDocument {
    source: String,
    tree: Tree,
    line_starts: Vec<usize>,
}

impl ParsedDocument {
    pub(crate) fn parse(source: String) -> Option<Self> {
        let tree = PY_PARSER.with(|cell| cell.borrow_mut().parse(&source, None))?;
        let line_starts = compute_line_starts(&source);
        Some(Self {
            source,
            tree,
            line_starts,
        })
    }

    /// Incrementally reparses `new_source` using a minimal prefix/suffix `InputEdit`.
    pub(crate) fn reparse(&mut self, new_source: String) -> bool {
        if self.source == new_source {
            return true;
        }
        let edit = compute_input_edit(&self.source, &self.line_starts, &new_source);
        self.tree.edit(&edit);
        let new_tree =
            PY_PARSER.with(|cell| cell.borrow_mut().parse(&new_source, Some(&self.tree)));
        match new_tree {
            Some(tree) => {
                self.line_starts = compute_line_starts(&new_source);
                self.source = new_source;
                self.tree = tree;
                true
            }
            None => false,
        }
    }

    pub(crate) fn source(&self) -> &str {
        &self.source
    }

    pub(crate) fn root_node(&self) -> Node<'_> {
        self.tree.root_node()
    }

    pub(crate) fn slice(&self, range: Range<usize>) -> &str {
        self.source.get(range).unwrap_or("")
    }

    pub(crate) fn node_text(&self, node: Node<'_>) -> &str {
        self.slice(node.byte_range())
    }

    /// Converts a byte offset to 0-based `(line, char_col)`.
    pub(crate) fn byte_to_line_col(&self, byte_idx: usize) -> (u32, u32) {
        let clamped = byte_idx.min(self.source.len());
        let line_idx = match self.line_starts.binary_search(&clamped) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        let line_start = self.line_starts[line_idx];
        let mut prefix_end = clamped;
        while prefix_end > line_start && !self.source.is_char_boundary(prefix_end) {
            prefix_end -= 1;
        }
        let char_col = self
            .source
            .get(line_start..prefix_end)
            .map(|s| s.chars().count())
            .unwrap_or(0);
        (line_idx as u32, char_col as u32)
    }

    pub(crate) fn is_in_comment_or_string(&self, byte_idx: usize) -> bool {
        let mut target = byte_idx.min(self.source.len());
        if target > 0 && target == self.source.len() {
            target -= 1;
        }
        let Some(mut node) = self.root_node().descendant_for_byte_range(target, target) else {
            return false;
        };
        loop {
            match node.kind() {
                "comment" | "string_content" | "string_start" | "string_end" => return true,
                "interpolation" => return false,
                "string" => {
                    // Cursor right after closing quote is outside the string.
                    if byte_idx >= node.end_byte() {
                        return false;
                    }
                    // Cursor right before opening quote is outside the string.
                    if byte_idx <= node.start_byte() {
                        return false;
                    }
                    return true;
                }
                _ => match node.parent() {
                    Some(parent) => node = parent,
                    None => return false,
                },
            }
        }
    }
}

pub(crate) fn parse_ephemeral<T>(source: &str, f: impl FnOnce(&ParsedDocument) -> T) -> Option<T> {
    let parsed = ParsedDocument::parse(source.to_owned())?;
    Some(f(&parsed))
}

fn compute_line_starts(source: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (idx, byte) in source.bytes().enumerate() {
        if byte == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

fn byte_to_point(line_starts: &[usize], byte_idx: usize) -> Point {
    let row = match line_starts.binary_search(&byte_idx) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    };
    Point {
        row,
        column: byte_idx.saturating_sub(line_starts[row]),
    }
}

fn compute_input_edit(old: &str, old_line_starts: &[usize], new: &str) -> InputEdit {
    let old_bytes = old.as_bytes();
    let new_bytes = new.as_bytes();
    let min_len = old_bytes.len().min(new_bytes.len());

    let mut start = 0usize;
    while start < min_len && old_bytes[start] == new_bytes[start] {
        start += 1;
    }

    let mut old_end = old_bytes.len();
    let mut new_end = new_bytes.len();
    while old_end > start && new_end > start && old_bytes[old_end - 1] == new_bytes[new_end - 1] {
        old_end -= 1;
        new_end -= 1;
    }

    let start_position = byte_to_point(old_line_starts, start);
    let old_end_position = byte_to_point(old_line_starts, old_end);

    let new_slice = &new_bytes[start..new_end];
    let added_newlines = new_slice.iter().filter(|&&b| b == b'\n').count();
    let new_end_position = if added_newlines == 0 {
        Point {
            row: start_position.row,
            column: start_position.column + (new_end - start),
        }
    } else {
        let last_nl = new_slice.iter().rposition(|&b| b == b'\n').unwrap_or(0);
        Point {
            row: start_position.row + added_newlines,
            column: new_slice.len().saturating_sub(last_nl + 1),
        }
    };

    InputEdit {
        start_byte: start,
        old_end_byte: old_end,
        new_end_byte: new_end,
        start_position,
        old_end_position,
        new_end_position,
    }
}
