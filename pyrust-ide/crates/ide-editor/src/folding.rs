use ropey::Rope;
use std::collections::BTreeSet;
use std::ops::Range;
use tree_sitter::{Node, Tree};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldKind {
    Class,
    Function,
    Imports,
    ControlBlock,
    Docstring,
    Collection,
}

impl FoldKind {
    fn priority(self) -> u8 {
        match self {
            Self::Class => 5,
            Self::Function => 4,
            Self::Imports => 3,
            Self::ControlBlock => 2,
            Self::Docstring => 1,
            Self::Collection => 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldRange {
    pub start_line: usize,
    pub end_line: usize,
    pub kind: FoldKind,
}

#[derive(Debug, Clone, Default)]
pub struct FoldState {
    ranges: Vec<FoldRange>,
    collapsed_starts: BTreeSet<usize>,
    /// Sorted, non-overlapping inclusive intervals of hidden doc lines (`start_line + 1 ..= end_line`).
    hidden_intervals: Vec<(usize, usize)>,
}

impl FoldState {
    pub fn ranges(&self) -> &[FoldRange] {
        &self.ranges
    }

    pub fn collapsed_starts(&self) -> &BTreeSet<usize> {
        &self.collapsed_starts
    }

    pub fn has_folds(&self) -> bool {
        !self.ranges.is_empty()
    }

    pub fn has_collapsed_folds(&self) -> bool {
        !self.collapsed_starts.is_empty()
    }

    /// Returns `(header_start_line, is_currently_collapsed)` for the innermost fold range
    /// covering `doc_line`, if any.
    pub fn fold_target_at_line(&self, doc_line: usize) -> Option<(usize, bool)> {
        if self.collapsed_starts.contains(&doc_line) {
            return Some((doc_line, true));
        }
        // Prefer an innermost collapsed fold if the line lies inside one.
        if let Some(header) = self.enclosing_collapsed_header(doc_line) {
            return Some((header, true));
        }
        self.ranges
            .iter()
            .filter(|r| r.start_line <= doc_line && doc_line <= r.end_line)
            .min_by_key(|r| r.end_line - r.start_line)
            .map(|r| (r.start_line, self.collapsed_starts.contains(&r.start_line)))
    }

    pub fn toggle_at_line(&mut self, doc_line: usize) -> bool {
        let Some((header, is_collapsed)) = self.fold_target_at_line(doc_line) else {
            return false;
        };
        if is_collapsed {
            self.collapsed_starts.remove(&header);
        } else {
            self.collapsed_starts.insert(header);
        }
        self.rebuild_hidden_intervals();
        true
    }

    pub fn clear(&mut self) {
        self.ranges.clear();
        self.collapsed_starts.clear();
        self.hidden_intervals.clear();
    }

    pub fn set_ranges(&mut self, mut ranges: Vec<FoldRange>) {
        ranges.retain(|r| r.end_line > r.start_line);
        ranges.sort_by(|a, b| {
            a.start_line
                .cmp(&b.start_line)
                .then_with(|| b.end_line.cmp(&a.end_line))
                .then_with(|| b.kind.priority().cmp(&a.kind.priority()))
        });
        ranges.dedup_by(|next, kept| next.start_line == kept.start_line);
        self.ranges = ranges;
        let ranges_ref = &self.ranges;
        self.collapsed_starts
            .retain(|&start| ranges_ref.binary_search_by_key(&start, |r| r.start_line).is_ok());
        self.rebuild_hidden_intervals();
    }

    /// Shifts collapsed folds strictly below the edit and automatically unfolds any collapsed
    /// fold whose header or interior lines were directly modified.
    pub fn apply_line_edit(&mut self, edit_start_line: usize, old_end_line: usize, new_end_line: usize) {
        if self.collapsed_starts.is_empty() {
            return;
        }
        let line_delta = new_end_line as isize - old_end_line as isize;
        let mut updated = BTreeSet::new();

        for &start in &self.collapsed_starts {
            let Some(range) = self.range_at(start) else {
                continue;
            };
            // Directly touches the header or any line inside the collapsed region: unfold safely.
            if edit_start_line <= range.end_line && old_end_line >= range.start_line {
                continue;
            }
            if old_end_line < range.start_line {
                let shifted = start as isize + line_delta;
                if shifted >= 0 {
                    updated.insert(shifted as usize);
                }
            } else {
                updated.insert(start);
            }
        }

        self.collapsed_starts = updated;
        self.rebuild_hidden_intervals();
    }

    fn rebuild_hidden_intervals(&mut self) {
        self.hidden_intervals.clear();
        for &start in &self.collapsed_starts {
            let Some(range) = self.range_at(start) else {
                continue;
            };
            let lo = range.start_line + 1;
            let hi = range.end_line;
            if lo > hi {
                continue;
            }
            if let Some((_, prev_hi)) = self.hidden_intervals.last_mut() {
                if lo <= *prev_hi + 1 {
                    *prev_hi = (*prev_hi).max(hi);
                    continue;
                }
            }
            self.hidden_intervals.push((lo, hi));
        }
    }

    pub fn visible_line_count(&self, total_doc_lines: usize) -> usize {
        if total_doc_lines == 0 {
            return 0;
        }
        let last_doc_line = total_doc_lines - 1;
        let mut hidden = 0usize;
        for &(lo, hi) in &self.hidden_intervals {
            if lo > last_doc_line {
                break;
            }
            hidden += hi.min(last_doc_line) - lo + 1;
        }
        total_doc_lines.saturating_sub(hidden).max(1)
    }

    pub fn visual_to_doc_line(&self, visual_row: usize, total_doc_lines: usize) -> usize {
        if total_doc_lines == 0 {
            return 0;
        }
        let mut doc_line = visual_row;
        for &(lo, hi) in &self.hidden_intervals {
            if lo > doc_line {
                break;
            }
            doc_line += hi - lo + 1;
        }
        doc_line.min(total_doc_lines - 1)
    }

    pub fn doc_to_visual_line(&self, doc_line: usize) -> usize {
        let mut hidden_before = 0usize;
        for &(lo, hi) in &self.hidden_intervals {
            if doc_line < lo {
                break;
            }
            if doc_line <= hi {
                return (lo - 1).saturating_sub(hidden_before);
            }
            hidden_before += hi - lo + 1;
        }
        doc_line.saturating_sub(hidden_before)
    }

    pub fn visible_doc_lines_in_range(
        &self,
        visual_range: Range<usize>,
        total_doc_lines: usize,
    ) -> Vec<usize> {
        let visible_total = self.visible_line_count(total_doc_lines);
        let start = visual_range.start.min(visible_total);
        let end = visual_range.end.min(visible_total);
        if start >= end {
            return Vec::new();
        }
        let count = end - start;
        let mut out = Vec::with_capacity(count);
        let mut doc_line = self.visual_to_doc_line(start, total_doc_lines);
        let mut iv_idx = self.hidden_intervals.partition_point(|&(_, hi)| hi < doc_line);

        for _ in 0..count {
            while let Some(&(lo, hi)) = self.hidden_intervals.get(iv_idx) {
                if doc_line < lo {
                    break;
                }
                if doc_line <= hi {
                    doc_line = hi + 1;
                }
                iv_idx += 1;
            }
            if doc_line >= total_doc_lines {
                break;
            }
            out.push(doc_line);
            doc_line += 1;
        }
        out
    }

    pub fn is_line_hidden(&self, doc_line: usize) -> bool {
        let idx = self.hidden_intervals.partition_point(|&(_, hi)| hi < doc_line);
        self.hidden_intervals
            .get(idx)
            .is_some_and(|&(lo, hi)| doc_line >= lo && doc_line <= hi)
    }

    pub fn range_at(&self, start_line: usize) -> Option<&FoldRange> {
        self.ranges
            .binary_search_by_key(&start_line, |r| r.start_line)
            .ok()
            .map(|idx| &self.ranges[idx])
    }

    pub fn is_collapsed(&self, start_line: usize) -> bool {
        self.collapsed_starts.contains(&start_line)
    }

    pub fn hidden_count_at(&self, start_line: usize) -> Option<usize> {
        if !self.is_collapsed(start_line) {
            return None;
        }
        self.range_at(start_line)
            .map(|r| r.end_line.saturating_sub(r.start_line))
    }

    pub fn toggle(&mut self, start_line: usize) -> bool {
        if self.range_at(start_line).is_none() {
            return false;
        }
        if !self.collapsed_starts.remove(&start_line) {
            self.collapsed_starts.insert(start_line);
        }
        self.rebuild_hidden_intervals();
        true
    }

    /// Returns the enclosing visible header line if `doc_line` is currently hidden.
    pub fn enclosing_collapsed_header(&self, doc_line: usize) -> Option<usize> {
        let idx = self.hidden_intervals.partition_point(|&(_, hi)| hi < doc_line);
        let &(lo, hi) = self.hidden_intervals.get(idx)?;
        if doc_line >= lo && doc_line <= hi {
            Some(lo - 1)
        } else {
            None
        }
    }

    pub fn fold_at_line(&mut self, doc_line: usize) -> Option<usize> {
        let target = self
            .ranges
            .iter()
            .filter(|r| {
                r.start_line <= doc_line
                    && doc_line <= r.end_line
                    && !self.collapsed_starts.contains(&r.start_line)
            })
            .min_by_key(|r| r.end_line - r.start_line)
            .map(|r| r.start_line)?;
        self.collapsed_starts.insert(target);
        self.rebuild_hidden_intervals();
        Some(target)
    }

    pub fn unfold_at_line(&mut self, doc_line: usize) -> bool {
        if self.collapsed_starts.remove(&doc_line) {
            self.rebuild_hidden_intervals();
            return true;
        }
        let target = self
            .ranges
            .iter()
            .filter(|r| {
                r.start_line <= doc_line
                    && doc_line <= r.end_line
                    && self.collapsed_starts.contains(&r.start_line)
            })
            .min_by_key(|r| r.end_line - r.start_line)
            .map(|r| r.start_line);
        if let Some(start) = target {
            self.collapsed_starts.remove(&start);
            self.rebuild_hidden_intervals();
            true
        } else {
            false
        }
    }

    pub fn fold_all(&mut self) -> bool {
        let prev_len = self.collapsed_starts.len();
        for r in &self.ranges {
            self.collapsed_starts.insert(r.start_line);
        }
        if self.collapsed_starts.len() != prev_len {
            self.rebuild_hidden_intervals();
            true
        } else {
            false
        }
    }

    pub fn unfold_all(&mut self) -> bool {
        if self.collapsed_starts.is_empty() {
            return false;
        }
        self.collapsed_starts.clear();
        self.hidden_intervals.clear();
        true
    }

    pub fn fold_functions_and_classes(&mut self) -> bool {
        let prev_len = self.collapsed_starts.len();
        for r in &self.ranges {
            if matches!(r.kind, FoldKind::Class | FoldKind::Function) {
                self.collapsed_starts.insert(r.start_line);
            }
        }
        if self.collapsed_starts.len() != prev_len {
            self.rebuild_hidden_intervals();
            true
        } else {
            false
        }
    }

    /// Unfolds every collapsed fold whose hidden interior contains `doc_line`.
    pub fn unfold_containing(&mut self, doc_line: usize) -> bool {
        if self.collapsed_starts.is_empty() {
            return false;
        }
        let to_unfold: Vec<usize> = self
            .collapsed_starts
            .iter()
            .copied()
            .filter(|&start| {
                self.range_at(start)
                    .is_some_and(|r| r.start_line < doc_line && doc_line <= r.end_line)
            })
            .collect();
        if to_unfold.is_empty() {
            return false;
        }
        for start in to_unfold {
            self.collapsed_starts.remove(&start);
        }
        self.rebuild_hidden_intervals();
        true
    }
}

pub fn extract_python_folds(tree: &Tree, rope: &Rope) -> Vec<FoldRange> {
    let mut out = Vec::new();
    let root = tree.root_node();

    // Group consecutive top-level import statements into a single `Imports` fold range.
    let mut import_start: Option<usize> = None;
    let mut import_end: Option<usize> = None;
    let mut cursor = root.walk();
    for child in root.children(&mut cursor) {
        let is_import = matches!(
            child.kind(),
            "import_statement" | "import_from_statement"
        );
        if is_import {
            let (s, e) = node_line_span(child, rope);
            if import_start.is_none() {
                import_start = Some(s);
            }
            import_end = Some(e);
        } else {
            flush_import_run(&mut import_start, &mut import_end, rope, &mut out);
        }
    }
    flush_import_run(&mut import_start, &mut import_end, rope, &mut out);

    // Iterative DFS over the syntax tree so deep nesting cannot overflow the stack.
    let mut stack: Vec<Node<'_>> = Vec::with_capacity(64);
    stack.push(root);

    while let Some(node) = stack.pop() {
        let kind_str = node.kind();
        let fold_kind = match kind_str {
            "class_definition" => Some((FoldKind::Class, 2usize)),
            "function_definition" => Some((FoldKind::Function, 2usize)),
            "if_statement" | "for_statement" | "while_statement" | "try_statement"
            | "with_statement" | "match_statement" => Some((FoldKind::ControlBlock, 2usize)),
            "string" => Some((FoldKind::Docstring, 2usize)),
            "list" | "dictionary" | "tuple" | "set" | "argument_list" | "parameters" => {
                Some((FoldKind::Collection, 3usize))
            }
            _ => None,
        };

        if let Some((kind, min_lines)) = fold_kind {
            let (start_line, end_line) = node_line_span(node, rope);
            let trimmed_end = trim_trailing_blank_lines(rope, start_line, end_line);
            if trimmed_end + 1 >= start_line + min_lines && trimmed_end > start_line {
                out.push(FoldRange {
                    start_line,
                    end_line: trimmed_end,
                    kind,
                });
            }
        }

        // Push children in reverse so traversal remains top-down left-to-right.
        let child_count = node.child_count();
        for idx in (0..child_count).rev() {
            if let Some(child) = node.child(idx) {
                if child.end_position().row > child.start_position().row {
                    stack.push(child);
                }
            }
        }
    }

    out
}

fn flush_import_run(
    import_start: &mut Option<usize>,
    import_end: &mut Option<usize>,
    rope: &Rope,
    out: &mut Vec<FoldRange>,
) {
    if let (Some(s), Some(e)) = (import_start.take(), import_end.take()) {
        let trimmed_end = trim_trailing_blank_lines(rope, s, e);
        if trimmed_end > s {
            out.push(FoldRange {
                start_line: s,
                end_line: trimmed_end,
                kind: FoldKind::Imports,
            });
        }
    }
}

fn node_line_span(node: Node<'_>, rope: &Rope) -> (usize, usize) {
    let start_line = node.start_position().row;
    let end_pos = node.end_position();
    let mut end_line = end_pos.row;
    if end_pos.column == 0 && end_line > start_line {
        end_line -= 1;
    }
    let max_line = rope.len_lines().saturating_sub(1);
    (start_line.min(max_line), end_line.min(max_line))
}

fn trim_trailing_blank_lines(rope: &Rope, start_line: usize, mut end_line: usize) -> usize {
    let max_line = rope.len_lines().saturating_sub(1);
    end_line = end_line.min(max_line);
    while end_line > start_line {
        let is_blank = rope.line(end_line).chars().all(char::is_whitespace);
        if is_blank {
            end_line -= 1;
        } else {
            break;
        }
    }
    end_line
}

#[cfg(test)]
mod tests {
    use super::{extract_python_folds, FoldKind, FoldState};
    use crate::syntax::PythonHighlighter;
    use ropey::Rope;

    fn folds_for(src: &str) -> FoldState {
        let rope = Rope::from_str(src);
        let hl = PythonHighlighter::new(&rope);
        let mut state = FoldState::default();
        if let Some(tree) = hl.tree() {
            state.set_ranges(extract_python_folds(tree, &rope));
        }
        state
    }

    #[test]
    fn extracts_python_folds_and_trims_trailing_blank_lines() {
        let src = "\
import os
import sys
from pathlib import Path

class Service:
    \"\"\"Service
    docstring
    \"\"\"

    async def fetch(self, url: str):
        if url:
            data = [
                1,
                2,
                3,
            ]
            return data

    def close(self):
        return None
";
        let state = folds_for(src);
        let find_kind = |line: usize| state.range_at(line).map(|r| (r.end_line, r.kind));

        // Consecutive top-level imports merged into lines 0..=2.
        assert_eq!(find_kind(0), Some((2, FoldKind::Imports)));
        // Class starts at 4, ends at line 19 (NOT blank lines).
        assert_eq!(find_kind(4), Some((19, FoldKind::Class)));
        // Docstring lines 5..=7.
        assert_eq!(find_kind(5), Some((7, FoldKind::Docstring)));
        // async def fetch lines 9..=16 (blank line 17 excluded!).
        assert_eq!(find_kind(9), Some((16, FoldKind::Function)));
        // if block lines 10..=16.
        assert_eq!(find_kind(10), Some((16, FoldKind::ControlBlock)));
        // multi-line list lines 11..=15.
        assert_eq!(find_kind(11), Some((15, FoldKind::Collection)));
        // def close lines 18..=19.
        assert_eq!(find_kind(18), Some((19, FoldKind::Function)));
    }

    #[test]
    fn visual_doc_mapping_handles_nested_folds_and_unfold_containing() {
        let mut state = FoldState::default();
        state.set_ranges(vec![
            super::FoldRange {
                start_line: 0,
                end_line: 9,
                kind: FoldKind::Class,
            },
            super::FoldRange {
                start_line: 2,
                end_line: 6,
                kind: FoldKind::Function,
            },
            super::FoldRange {
                start_line: 11,
                end_line: 14,
                kind: FoldKind::Function,
            },
        ]);
        let total = 16;

        // Collapse inner (2..=6) and second function (11..=14).
        assert!(state.toggle(2));
        assert!(state.toggle(11));
        assert_eq!(state.visible_line_count(total), total - 4 - 3);
        assert_eq!(state.visual_to_doc_line(2, total), 2);
        assert_eq!(state.visual_to_doc_line(3, total), 7);
        assert_eq!(state.doc_to_visual_line(5), 2); // hidden inside 2..=6 -> header 2
        assert_eq!(state.doc_to_visual_line(7), 3);
        assert_eq!(state.doc_to_visual_line(11), 7);
        assert_eq!(state.doc_to_visual_line(14), 7); // hidden inside 11..=14 -> header 11
        assert_eq!(state.doc_to_visual_line(15), 8);
        assert_eq!(
            state.visible_doc_lines_in_range(0..9, total),
            vec![0, 1, 2, 7, 8, 9, 10, 11, 15]
        );

        // Collapse outer class (0..=9): inner fold stays in collapsed_starts, hidden count covers 1..=9.
        assert!(state.toggle(0));
        assert_eq!(state.visible_line_count(total), total - 9 - 3);
        assert_eq!(state.doc_to_visual_line(5), 0); // hidden under outer header 0
        assert!(state.is_line_hidden(2));
        assert!(state.is_line_hidden(5));
        assert!(!state.is_line_hidden(10));

        // unfold_containing(5) must unfold BOTH outer (0) and inner (2) folds.
        assert!(state.unfold_containing(5));
        assert!(!state.is_collapsed(0));
        assert!(!state.is_collapsed(2));
        assert!(state.is_collapsed(11));
        assert!(!state.is_line_hidden(5));
    }

    #[test]
    fn document_vertical_navigation_skips_hidden_lines_and_edits_preserve_or_unfold() {
        let src = "\
def alpha():
    a = 1
    b = 2
    return a + b

def beta():
    x = 10
    y = 20
    return x + y
";
        let mut doc = crate::Document::from_text("t.py", src);
        // Collapse `alpha` (lines 0..=3) and `beta` (lines 5..=8).
        assert!(doc.toggle_fold(0));
        assert!(doc.toggle_fold(5));

        // Vertical cursor movement skips hidden lines 1..=3 cleanly.
        doc.set_cursor_line_col(0, 0, false);
        doc.move_vertical(1, false);
        assert_eq!(doc.cursor_line_col().0, 4); // blank line between alpha & beta
        doc.move_vertical(1, false);
        assert_eq!(doc.cursor_line_col().0, 5); // `def beta():`
        doc.move_vertical(-1, false);
        assert_eq!(doc.cursor_line_col().0, 4);
        doc.move_vertical(-1, false);
        assert_eq!(doc.cursor_line_col().0, 0);

        // Inserting two lines ABOVE `beta` shifts `beta`'s collapsed fold from 5 -> 7 while keeping it collapsed.
        doc.set_cursor_line_col(4, 0, false);
        doc.insert_text("\n\n");
        assert!(doc.folds.is_collapsed(7));
        assert!(!doc.folds.is_collapsed(5));
        assert!(doc.folds.is_collapsed(0));

        // Editing directly on a collapsed fold header unfolds it safely while keeping it foldable.
        doc.set_cursor_line_col(0, 9, false);
        doc.insert_text("_v2");
        assert!(!doc.folds.is_collapsed(0));
        assert!(doc.folds.is_collapsed(7));

        // Fold all -> cursor inside hidden line clamps safely to visible line.
        doc.set_cursor_line_col(2, 4, false);
        assert!(doc.fold_all());
        assert!(doc.folds.is_collapsed(0));
        assert!(!doc.folds.is_line_hidden(doc.cursor_line_col().0));

        // Unfold all restores full visibility.
        assert!(doc.unfold_all());
        assert_eq!(doc.folds.visible_line_count(doc.len_lines()), doc.len_lines());
    }

    #[test]
    fn toggle_at_line_and_collapse_all_safely_clamp_all_cursors() {
        let src = "\
class Box:
    def a(self):
        x = 1
        return x

    def b(self):
        y = 2
        return y
";
        let mut doc = crate::Document::from_text("box.py", src);
        assert!(doc.folds.has_folds());
        assert!(!doc.folds.has_collapsed_folds());

        // Fold inner method `a` by targeting a body line inside it.
        assert_eq!(doc.folds.fold_target_at_line(2), Some((1, false)));
        assert!(doc.toggle_fold_at_line(2));
        assert!(doc.folds.is_collapsed(1));
        assert!(doc.folds.has_collapsed_folds());
        assert_eq!(doc.folds.fold_target_at_line(2), Some((1, true)));

        // Unfold `a` via toggle_at_line on body line.
        assert!(doc.toggle_fold_at_line(2));
        assert!(!doc.folds.is_collapsed(1));
        assert!(!doc.folds.has_collapsed_folds());

        // Place multiple cursors inside methods `a` and `b`, then Collapse All.
        doc.set_cursor_line_col(2, 8, false);
        assert!(doc.add_cursor_vertical(1)); // line 3 inside `a`
        assert!(doc.fold_all());
        assert!(doc.folds.has_collapsed_folds());
        for c in doc.cursor_states() {
            let line = doc.char_to_line_col(c.head).0;
            assert!(
                !doc.folds.is_line_hidden(line),
                "cursor line {line} must be visible after fold_all"
            );
            assert_eq!(line, 0); // outermost collapsed header `class Box:`
        }
        // Cursors merged cleanly onto the visible header end.
        assert_eq!(doc.cursor_count(), 1);

        // Expand All clears all collapsed folds cleanly.
        assert!(doc.unfold_all());
        assert!(!doc.folds.has_collapsed_folds());
        assert_eq!(doc.folds.visible_line_count(doc.len_lines()), doc.len_lines());
    }
}
