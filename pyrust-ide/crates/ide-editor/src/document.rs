use crate::folding::{extract_python_folds, FoldState};
use crate::syntax::{HighlightKind, PythonHighlighter};
use ropey::Rope;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use tree_sitter::{InputEdit, Point};

const MAX_UNDO_HISTORY: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CursorState {
    pub head: usize,
    pub anchor: Option<usize>,
}

#[derive(Debug, Clone)]
struct EditOp {
    start_char: usize,
    deleted_text: String,
    inserted_text: String,
    cursor_before: CursorState,
    cursor_after: CursorState,
}

pub struct Document {
    pub title: String,
    pub path: Option<PathBuf>,
    pub version: u64,
    pub read_only: bool,
    saved_version: u64,
    rope: Rope,
    pub cursor: CursorState,
    preferred_col: Option<usize>,
    undo_stack: VecDeque<EditOp>,
    redo_stack: Vec<EditOp>,
    highlighter: Option<PythonHighlighter>,
    pub folds: FoldState,
    pending_triple_quote: Option<char>,
}

impl Document {
    pub fn from_text(title: impl Into<String>, text: &str) -> Self {
        Self::from_text_with_syntax(title, text, true)
    }

    pub fn from_text_with_syntax(
        title: impl Into<String>,
        text: &str,
        python_syntax: bool,
    ) -> Self {
        let rope = Rope::from_str(text);
        let highlighter = if python_syntax {
            Some(PythonHighlighter::new(&rope))
        } else {
            None
        };
        let mut folds = FoldState::default();
        if let Some(tree) = highlighter.as_ref().and_then(PythonHighlighter::tree) {
            folds.set_ranges(extract_python_folds(tree, &rope));
        }
        Self {
            title: title.into(),
            path: None,
            version: 0,
            read_only: false,
            saved_version: 0,
            rope,
            cursor: CursorState::default(),
            preferred_col: None,
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            highlighter,
            folds,
            pending_triple_quote: None,
        }
    }

    pub fn to_string_content(&self) -> String {
        self.rope.to_string()
    }

    pub fn mark_saved(&mut self) {
        self.saved_version = self.version;
    }

    /// بارگذاری مستقیم فایل از دیسک به Rope بدون ساخت String میانی
    pub fn from_file(path: PathBuf) -> io::Result<Self> {
        let file = File::open(&path)?;
        let rope = Rope::from_reader(BufReader::new(file))?;
        let title = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".to_owned());

        let highlighter = if is_python_file(&path) {
            Some(PythonHighlighter::new(&rope))
        } else {
            None
        };
        let mut folds = FoldState::default();
        if let Some(tree) = highlighter.as_ref().and_then(PythonHighlighter::tree) {
            folds.set_ranges(extract_python_folds(tree, &rope));
        }

        Ok(Self {
            title,
            path: Some(path),
            version: 0,
            read_only: false,
            saved_version: 0,
            rope,
            cursor: CursorState::default(),
            preferred_col: None,
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            highlighter,
            folds,
            pending_triple_quote: None,
        })
    }

    pub fn is_dirty(&self) -> bool {
        self.version != self.saved_version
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
        let should_be_py = is_python_file(&new_path);
        if should_be_py && self.highlighter.is_none() {
            self.highlighter = Some(PythonHighlighter::new(&self.rope));
            self.recompute_folds();
        } else if !should_be_py && self.highlighter.is_some() {
            self.highlighter = None;
            self.folds.clear();
        }
        self.path = Some(new_path);
        true
    }

    pub fn is_python(&self) -> bool {
        self.highlighter.is_some()
    }

    pub fn tab_title(&self) -> String {
        if self.is_dirty() {
            format!("{} *", self.title)
        } else {
            self.title.clone()
        }
    }

    pub fn save(&mut self) -> io::Result<PathBuf> {
        if self.read_only {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Cannot save read-only library file",
            ));
        }
        let Some(path) = self.path.clone() else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "Document has no file path",
            ));
        };
        self.save_as(path)
    }

    pub fn save_as(&mut self, path: PathBuf) -> io::Result<PathBuf> {
        if self.read_only {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Cannot overwrite read-only library file",
            ));
        }
        let file = File::create(&path)?;
        let mut writer = BufWriter::new(file);
        self.rope.write_to(&mut writer)?;
        writer.flush()?;

        self.title = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.title.clone());

        if is_python_file(&path) && self.highlighter.is_none() {
            self.highlighter = Some(PythonHighlighter::new(&self.rope));
            self.recompute_folds();
        }

        self.path = Some(path.clone());
        self.saved_version = self.version;
        Ok(path)
    }

    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    pub fn line_to_byte(&self, line_idx: usize) -> usize {
        let clamped = line_idx.min(self.rope.len_lines().saturating_sub(1));
        self.rope.line_to_byte(clamped)
    }

    pub fn line_cow(&self, line_idx: usize) -> Cow<'_, str> {
        let slice = self.rope.line(line_idx);
        match slice.as_str() {
            Some(s) => Cow::Borrowed(s.trim_end_matches(&['\r', '\n'][..])),
            None => Cow::Owned(
                slice
                    .to_string()
                    .trim_end_matches(&['\r', '\n'][..])
                    .to_owned(),
            ),
        }
    }

    pub fn line_len_chars_no_newline(&self, line_idx: usize) -> usize {
        let line = self.rope.line(line_idx);
        let mut len = line.len_chars();
        if len > 0 && line.char(len - 1) == '\n' {
            len -= 1;
            if len > 0 && line.char(len - 1) == '\r' {
                len -= 1;
            }
        }
        len
    }

    pub fn char_to_line_col(&self, char_idx: usize) -> (usize, usize) {
        let clamped = char_idx.min(self.rope.len_chars());
        let line = self.rope.char_to_line(clamped);
        let col = clamped - self.rope.line_to_char(line);
        (line, col)
    }

    pub fn cursor_line_col(&self) -> (usize, usize) {
        self.char_to_line_col(self.cursor.head)
    }

    pub fn cursor_byte(&self) -> usize {
        self.rope
            .char_to_byte(self.cursor.head.min(self.rope.len_chars()))
    }

    pub fn byte_to_line_col(&self, byte_idx: usize) -> (usize, usize) {
        let clamped = byte_idx.min(self.rope.len_bytes());
        let char_idx = self.rope.byte_to_char(clamped);
        self.char_to_line_col(char_idx)
    }

    pub fn line_col_to_char(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.rope.len_lines().saturating_sub(1));
        let max_col = self.line_len_chars_no_newline(line);
        self.rope.line_to_char(line) + col.min(max_col)
    }

    pub fn select_char_range(&mut self, range: Range<usize>) {
        let start = range.start.min(self.rope.len_chars());
        let end = range.end.min(self.rope.len_chars()).max(start);
        self.cursor = CursorState {
            head: end,
            anchor: Some(start),
        };
        self.preferred_col = None;
        self.pending_triple_quote = None;
    }

    pub fn selection_spans_multiple_lines(&self) -> bool {
        self.selection_range().is_some_and(|range| {
            self.char_to_line_col(range.start).0 != self.char_to_line_col(range.end).0
        })
    }

    pub fn current_line_range(&self) -> Range<usize> {
        let line = self.cursor_line_col().0;
        let start = self.rope.line_to_char(line);
        let end = if line + 1 < self.rope.len_lines() {
            self.rope.line_to_char(line + 1)
        } else {
            self.rope.len_chars()
        };
        start..end
    }

    pub fn current_line_text(&self) -> String {
        self.rope.slice(self.current_line_range()).to_string()
    }

    pub fn select_word_at(&mut self, line: usize, col: usize) {
        let line_start = self
            .rope
            .line_to_char(line.min(self.rope.len_lines().saturating_sub(1)));
        let line_end = line_start + self.line_len_chars_no_newline(line);
        let mut at = (line_start + col).min(line_end);
        if at == line_end && at > line_start {
            at -= 1;
        }
        if at >= self.rope.len_chars() {
            self.move_cursor_to(at, false);
            return;
        }

        let ch = self.rope.char(at);
        let class = word_class(ch);
        let mut start = at;
        while start > line_start && word_class(self.rope.char(start - 1)) == class {
            start -= 1;
        }
        let mut end = at;
        while end < line_end && word_class(self.rope.char(end)) == class {
            end += 1;
        }
        self.cursor = CursorState {
            head: end,
            anchor: Some(start),
        };
        self.preferred_col = None;
        self.pending_triple_quote = None;
    }

    pub fn select_line_at(&mut self, line: usize) {
        let line = line.min(self.rope.len_lines().saturating_sub(1));
        let start = self.rope.line_to_char(line);
        let end = if line + 1 < self.rope.len_lines() {
            self.rope.line_to_char(line + 1)
        } else {
            self.rope.len_chars()
        };
        self.select_char_range(start..end);
    }

    pub fn move_word_left(&mut self, extend: bool) {
        if !extend {
            if let Some(selection) = self.selection_range() {
                self.move_cursor_to(selection.start, false);
                self.preferred_col = None;
                return;
            }
        }
        let target = self.word_left_target(self.cursor.head);
        self.move_cursor_to(target, extend);
        self.preferred_col = None;
    }

    pub fn move_word_right(&mut self, extend: bool) {
        if !extend {
            if let Some(selection) = self.selection_range() {
                self.move_cursor_to(selection.end, false);
                self.preferred_col = None;
                return;
            }
        }
        let target = self.word_right_target(self.cursor.head);
        self.move_cursor_to(target, extend);
        self.preferred_col = None;
    }

    pub fn delete_word_backward(&mut self) -> bool {
        if self.read_only {
            return false;
        }
        if let Some(selection) = self.selection_range() {
            self.record_and_apply_edit(selection, String::new());
            return true;
        }
        let start = self.word_left_target(self.cursor.head);
        if start == self.cursor.head {
            return false;
        }
        self.record_and_apply_edit(start..self.cursor.head, String::new());
        true
    }

    pub fn delete_word_forward(&mut self) -> bool {
        if self.read_only {
            return false;
        }
        if let Some(selection) = self.selection_range() {
            self.record_and_apply_edit(selection, String::new());
            return true;
        }
        let end = self.word_right_target(self.cursor.head);
        if end == self.cursor.head {
            return false;
        }
        self.record_and_apply_edit(self.cursor.head..end, String::new());
        true
    }

    fn word_left_target(&self, mut at: usize) -> usize {
        at = at.min(self.rope.len_chars());
        while at > 0 && self.rope.char(at - 1).is_whitespace() {
            at -= 1;
        }
        if at == 0 {
            return 0;
        }
        let class = word_class(self.rope.char(at - 1));
        while at > 0 && word_class(self.rope.char(at - 1)) == class {
            at -= 1;
        }
        at
    }

    fn word_right_target(&self, mut at: usize) -> usize {
        at = at.min(self.rope.len_chars());
        if at == self.rope.len_chars() {
            return at;
        }
        let class = word_class(self.rope.char(at));
        while at < self.rope.len_chars() && word_class(self.rope.char(at)) == class {
            at += 1;
        }
        while at < self.rope.len_chars() && self.rope.char(at).is_whitespace() {
            at += 1;
        }
        at
    }

    pub fn duplicate_selection_or_line(&mut self) {
        if self.read_only {
            return;
        }
        if let Some(selection) = self.selection_range() {
            let selected = self.rope.slice(selection.clone()).to_string();
            self.record_and_apply_edit(selection.end..selection.end, selected);
            return;
        }

        let line_range = self.current_line_range();
        let line_text = self.rope.slice(line_range.clone()).to_string();
        if line_text.is_empty() {
            return;
        }
        let duplicate = if line_text.ends_with('\n') || line_text.ends_with('\r') {
            line_text
        } else {
            format!("\n{line_text}")
        };
        self.record_and_apply_edit(line_range.end..line_range.end, duplicate);
    }

    pub fn delete_current_line(&mut self) -> bool {
        if self.read_only || self.selection_range().is_some() {
            return false;
        }
        let line_range = self.current_line_range();
        if line_range.is_empty() {
            return false;
        }
        let mut start = line_range.start;
        let end = line_range.end;
        if end == self.rope.len_chars() && start > 0 {
            let previous = self.rope.char(start - 1);
            if previous == '\n' {
                start -= 1;
                if start > 0 && self.rope.char(start - 1) == '\r' {
                    start -= 1;
                }
            }
        }
        self.record_and_apply_edit(start..end, String::new());
        true
    }

    pub fn toggle_line_comments(&mut self) -> bool {
        if self.read_only {
            return false;
        }
        let old_cursor = self.cursor;
        let (first_line, last_line) = self.selected_line_range();
        let start = self.rope.line_to_char(first_line);
        let end = if last_line + 1 < self.rope.len_lines() {
            self.rope.line_to_char(last_line + 1)
        } else {
            self.rope.len_chars()
        };
        let original = self.rope.slice(start..end).to_string();
        let lines: Vec<&str> = original.split_inclusive('\n').collect();
        let nonblank: Vec<_> = lines
            .iter()
            .filter(|line| !split_line_ending(line).0.trim().is_empty())
            .collect();
        let all_commented =
            !nonblank.is_empty() && nonblank.iter().all(|line| comment_marker(line).is_some());

        let mut replacement = String::with_capacity(original.len() + lines.len() * 2);
        let mut edits = Vec::new();
        for (offset, line) in lines.iter().enumerate() {
            let (body, ending) = split_line_ending(line);
            let indent_chars = body
                .chars()
                .take_while(|ch| matches!(ch, ' ' | '\t'))
                .count();
            if body.trim().is_empty() {
                replacement.push_str(line);
                continue;
            }
            if all_commented {
                let marker_len = if body[indent_chars..].starts_with("# ") {
                    2
                } else {
                    1
                };
                replacement.push_str(&body[..indent_chars]);
                replacement.push_str(&body[indent_chars + marker_len..]);
                replacement.push_str(ending);
                edits.push((first_line + offset, indent_chars, marker_len, 0));
            } else {
                replacement.push_str(&body[..indent_chars]);
                replacement.push_str("# ");
                replacement.push_str(&body[indent_chars..]);
                replacement.push_str(ending);
                edits.push((first_line + offset, indent_chars, 0, 2));
            }
        }
        if edits.is_empty() {
            return false;
        }
        let head = self.char_to_line_col(old_cursor.head);
        let anchor = old_cursor.anchor.map(|idx| self.char_to_line_col(idx));
        self.record_and_apply_edit(start..end, replacement);
        self.restore_line_positions(head, anchor, &edits);
        true
    }

    pub fn indent_lines(&mut self, dedent: bool) -> bool {
        self.indent_lines_with_tab_size(dedent, 4)
    }

    pub fn indent_lines_with_tab_size(&mut self, dedent: bool, tab_size: usize) -> bool {
        if self.read_only {
            return false;
        }
        let step = tab_size.clamp(1, 8);
        let pad = " ".repeat(step);
        let old_cursor = self.cursor;
        let (first_line, last_line) = self.selected_line_range();
        let start = self.rope.line_to_char(first_line);
        let end = if last_line + 1 < self.rope.len_lines() {
            self.rope.line_to_char(last_line + 1)
        } else {
            self.rope.len_chars()
        };
        let original = self.rope.slice(start..end).to_string();
        let lines: Vec<&str> = original.split_inclusive('\n').collect();
        let mut replacement = String::with_capacity(original.len() + lines.len() * step);
        let mut edits = Vec::with_capacity(lines.len());
        for (offset, line) in lines.iter().enumerate() {
            let (body, ending) = split_line_ending(line);
            if dedent {
                let remove_chars = body.chars().take(step).take_while(|ch| *ch == ' ').count();
                let remove_chars = if remove_chars == 0 && body.starts_with('\t') {
                    1
                } else {
                    remove_chars
                };
                replacement.push_str(&body.chars().skip(remove_chars).collect::<String>());
                replacement.push_str(ending);
                edits.push((first_line + offset, 0, remove_chars, 0));
            } else {
                replacement.push_str(&pad);
                replacement.push_str(body);
                replacement.push_str(ending);
                edits.push((first_line + offset, 0, 0, step));
            }
        }
        if replacement == original {
            return false;
        }
        let head = self.char_to_line_col(old_cursor.head);
        let anchor = old_cursor.anchor.map(|idx| self.char_to_line_col(idx));
        self.record_and_apply_edit(start..end, replacement);
        self.restore_line_positions(head, anchor, &edits);
        true
    }

    pub fn move_line_block(&mut self, direction: isize) -> bool {
        if self.read_only || direction == 0 {
            return false;
        }
        let (first_line, last_line) = self.selected_line_range();
        let selection = self.selection_range();
        let max_line = self.rope.len_lines().saturating_sub(1);
        if (direction < 0 && first_line == 0) || (direction > 0 && last_line >= max_line) {
            return false;
        }
        let old_cursor = self.cursor;
        let head = self.char_to_line_col(old_cursor.head);
        let anchor = old_cursor.anchor.map(|idx| self.char_to_line_col(idx));
        let moving_up = direction < 0;
        let range_first = if moving_up {
            first_line - 1
        } else {
            first_line
        };
        let range_last = if moving_up { last_line } else { last_line + 1 };
        let start = self.rope.line_to_char(range_first);
        let end = if range_last + 1 < self.rope.len_lines() {
            self.rope.line_to_char(range_last + 1)
        } else {
            self.rope.len_chars()
        };
        let had_final_newline = end > start && self.rope.char(end - 1) == '\n';
        let newline = self.line_ending();
        let mut line_texts: Vec<String> = (range_first..=range_last)
            .map(|line| self.line_cow(line).into_owned())
            .collect();
        if moving_up {
            line_texts.rotate_left(1);
        } else {
            line_texts.rotate_right(1);
        }
        let mut replacement = line_texts.join(newline);
        if had_final_newline {
            replacement.push_str(newline);
        }
        self.record_and_apply_edit(start..end, replacement);

        if selection.is_some() {
            let new_start = if moving_up {
                first_line - 1
            } else {
                first_line + 1
            };
            let new_end_line = new_start + (last_line - first_line) + 1;
            let new_end = if new_end_line < self.rope.len_lines() {
                self.rope.line_to_char(new_end_line)
            } else {
                self.rope.len_chars()
            };
            self.cursor = CursorState {
                head: new_end,
                anchor: Some(self.rope.line_to_char(new_start)),
            };
            self.preferred_col = None;
            return true;
        }

        let moved_line = |line: usize| {
            if moving_up {
                if line == first_line - 1 {
                    last_line
                } else if (first_line..=last_line).contains(&line) {
                    line - 1
                } else {
                    line
                }
            } else if line == last_line + 1 {
                first_line
            } else if (first_line..=last_line).contains(&line) {
                line + 1
            } else {
                line
            }
        };
        let new_head = self.line_col_to_char(moved_line(head.0), head.1);
        let new_anchor = anchor.map(|(line, col)| self.line_col_to_char(moved_line(line), col));
        self.cursor = CursorState {
            head: new_head,
            anchor: new_anchor,
        };
        true
    }

    /// Returns the identifier prefix ending at the cursor and whether it is immediately preceded by `.`.
    pub fn identifier_prefix_at_cursor(&self) -> (String, bool) {
        let head = self.cursor.head.min(self.rope.len_chars());
        let line = self.rope.char_to_line(head);
        let line_start = self.rope.line_to_char(line);

        let mut chars_before = Vec::new();
        let mut idx = head;
        while idx > line_start && chars_before.len() < 128 {
            idx -= 1;
            let ch = self.rope.char(idx);
            if ch.is_alphanumeric() || ch == '_' {
                chars_before.push(ch);
            } else {
                let after_dot = ch == '.';
                chars_before.reverse();
                return (chars_before.into_iter().collect(), after_dot);
            }
        }
        chars_before.reverse();
        (chars_before.into_iter().collect(), false)
    }

    /// Replaces a byte range using normal undo/redo recording and incremental syntax updates.
    pub fn replace_byte_range(&mut self, start_byte: usize, end_byte: usize, text: &str) {
        if self.read_only {
            return;
        }
        let max_byte = self.rope.len_bytes();
        let start = start_byte.min(max_byte);
        let end = end_byte.min(max_byte).max(start);
        let start_char = self.rope.byte_to_char(start);
        let end_char = self.rope.byte_to_char(end);
        let normalized = text.replace("\r\n", "\n");
        self.record_and_apply_edit(start_char..end_char, normalized);
    }

    pub fn selection_range(&self) -> Option<Range<usize>> {
        let anchor = self.cursor.anchor?;
        if anchor == self.cursor.head {
            None
        } else {
            Some(anchor.min(self.cursor.head)..anchor.max(self.cursor.head))
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        let range = self.selection_range()?;
        Some(self.rope.slice(range).to_string())
    }

    pub fn replace_char_range(&mut self, range: Range<usize>, text: &str) {
        if self.read_only {
            return;
        }
        let start = range.start.min(self.rope.len_chars());
        let end = range.end.min(self.rope.len_chars()).max(start);
        self.record_and_apply_edit(start..end, text.replace("\r\n", "\n"));
    }

    pub fn find_matches(&self, query: &str, case_sensitive: bool) -> Vec<Range<usize>> {
        let pattern: Vec<char> = query.chars().collect();
        if pattern.is_empty() {
            return Vec::new();
        }
        let normalized = |ch: char| {
            if case_sensitive {
                ch
            } else {
                ch.to_ascii_lowercase()
            }
        };
        let pattern: Vec<char> = pattern.into_iter().map(normalized).collect();
        let mut failure = vec![0; pattern.len()];
        for idx in 1..pattern.len() {
            let mut matched = failure[idx - 1];
            while matched > 0 && pattern[idx] != pattern[matched] {
                matched = failure[matched - 1];
            }
            if pattern[idx] == pattern[matched] {
                matched += 1;
            }
            failure[idx] = matched;
        }

        let mut matches = Vec::new();
        let mut matched = 0;
        for (idx, ch) in self.rope.chars().enumerate() {
            let ch = normalized(ch);
            while matched > 0 && ch != pattern[matched] {
                matched = failure[matched - 1];
            }
            if ch == pattern[matched] {
                matched += 1;
            }
            if matched == pattern.len() {
                matches.push(idx + 1 - pattern.len()..idx + 1);
                // Find/replace uses the conventional left-to-right, non-overlapping
                // matches (for example, replacing "aa" in "aaa" finds one match).
                matched = 0;
            }
        }
        matches
    }

    pub fn replace_all_matches(&mut self, matches: &[Range<usize>], replacement: &str) -> usize {
        if self.read_only || matches.is_empty() {
            return 0;
        }
        let start = matches[0].start;
        let end = matches.last().map(|range| range.end).unwrap_or(start);
        let mut result = String::new();
        let mut cursor = start;
        for range in matches {
            if range.start < cursor || range.end > self.rope.len_chars() {
                continue;
            }
            result.push_str(&self.rope.slice(cursor..range.start).to_string());
            result.push_str(replacement);
            cursor = range.end;
        }
        result.push_str(&self.rope.slice(cursor..end).to_string());
        self.record_and_apply_edit(start..end, result);
        matches.len()
    }

    /// Replaces the entire buffer with `new_text` as a single undoable edit covering only
    /// the minimal changed span. Returns `true` if the buffer changed.
    pub fn replace_full_text(&mut self, new_text: &str) -> bool {
        if self.read_only {
            return false;
        }
        let normalized = new_text.replace("\r\n", "\n");
        let current = self.rope.to_string();
        if current == normalized {
            return false;
        }
        let old_chars: Vec<char> = current.chars().collect();
        let new_chars: Vec<char> = normalized.chars().collect();
        let mut prefix = 0usize;
        let max_prefix = old_chars.len().min(new_chars.len());
        while prefix < max_prefix && old_chars[prefix] == new_chars[prefix] {
            prefix += 1;
        }
        let mut old_end = old_chars.len();
        let mut new_end = new_chars.len();
        while old_end > prefix && new_end > prefix && old_chars[old_end - 1] == new_chars[new_end - 1]
        {
            old_end -= 1;
            new_end -= 1;
        }
        let replacement: String = new_chars[prefix..new_end].iter().collect();
        self.record_and_apply_edit(prefix..old_end, replacement);
        true
    }

    pub fn identifier_at_cursor(&self) -> Option<(String, Range<usize>)> {
        if self.rope.len_chars() == 0 {
            return None;
        }
        let mut at = self.cursor.head.min(self.rope.len_chars());
        if at == self.rope.len_chars() || !is_identifier_char(self.rope.char(at)) {
            if at == 0 || !is_identifier_char(self.rope.char(at - 1)) {
                return None;
            }
            at -= 1;
        }
        let mut start = at;
        while start > 0 && is_identifier_char(self.rope.char(start - 1)) {
            start -= 1;
        }
        let mut end = at + 1;
        while end < self.rope.len_chars() && is_identifier_char(self.rope.char(end)) {
            end += 1;
        }
        let text = self.rope.slice(start..end).to_string();
        Some((text, start..end))
    }

    pub fn insert_opening_pair(&mut self, open: char, close: char) {
        if self.read_only {
            return;
        }
        let selection = self.selection_range();
        let start = selection
            .as_ref()
            .map_or(self.cursor.head, |range| range.start);
        let end = selection
            .as_ref()
            .map_or(self.cursor.head, |range| range.end);
        let selected = selection
            .as_ref()
            .map(|range| self.rope.slice(range.clone()).to_string())
            .unwrap_or_default();
        let mut wrapped = String::with_capacity(selected.len() + 2);
        wrapped.push(open);
        wrapped.push_str(&selected);
        wrapped.push(close);
        self.record_and_apply_edit(start..end, wrapped);
        if selection.is_some() {
            self.cursor = CursorState {
                head: start + 1 + selected.chars().count(),
                anchor: Some(start + 1),
            };
        } else {
            self.cursor.head = start + 1;
        }
    }

    pub fn type_quote(&mut self, quote: char) {
        if self.read_only {
            return;
        }
        if self.pending_triple_quote == Some(quote) {
            self.pending_triple_quote = None;
            return;
        }
        self.pending_triple_quote = None;

        if self.selection_range().is_some() {
            self.insert_opening_pair(quote, quote);
            return;
        }
        let at = self.cursor.head;
        if at > 0 && is_identifier_char(self.rope.char(at - 1)) {
            self.insert_text(&quote.to_string());
            return;
        }

        if at > 0
            && at < self.rope.len_chars()
            && self.rope.char(at - 1) == quote
            && self.rope.char(at) == quote
        {
            self.record_and_apply_edit(at - 1..at + 1, quote.to_string().repeat(6));
            self.cursor.head = at - 1 + 3;
            self.pending_triple_quote = Some(quote);
            return;
        }

        if self.has_quote_triplet_at(at, quote) {
            self.move_cursor_to(at + 3, false);
        } else if at < self.rope.len_chars() && self.rope.char(at) == quote {
            self.move_cursor_to(at + 1, false);
        } else {
            self.insert_opening_pair(quote, quote);
        }
    }

    fn has_quote_triplet_at(&self, at: usize, quote: char) -> bool {
        at + 3 <= self.rope.len_chars() && (at..at + 3).all(|idx| self.rope.char(idx) == quote)
    }

    pub fn type_closing_pair(&mut self, close: char) {
        if self.read_only {
            return;
        }
        self.pending_triple_quote = None;
        if self.selection_range().is_none()
            && self.cursor.head < self.rope.len_chars()
            && self.rope.char(self.cursor.head) == close
        {
            self.move_cursor_to(self.cursor.head + 1, false);
        } else {
            self.insert_text(&close.to_string());
        }
    }

    pub fn backspace_empty_pair(&mut self) -> bool {
        if self.read_only
            || self.selection_range().is_some()
            || self.cursor.head == 0
            || self.cursor.head >= self.rope.len_chars()
        {
            return false;
        }
        let open = self.rope.char(self.cursor.head - 1);
        let close = self.rope.char(self.cursor.head);
        if matching_close(open) != Some(close) {
            return false;
        }
        self.record_and_apply_edit(self.cursor.head - 1..self.cursor.head + 1, String::new());
        true
    }

    /// Applies optional save formatting (trimming trailing whitespace per line and ensuring
    /// a single trailing newline for non-empty buffers) as a single undo-safe edit.
    pub fn apply_save_formatting(
        &mut self,
        trim_trailing_whitespace: bool,
        ensure_final_newline: bool,
    ) -> bool {
        if self.read_only || (!trim_trailing_whitespace && !ensure_final_newline) {
            return false;
        }
        let current = self.rope.to_string();
        if current.is_empty() {
            return false;
        }
        let mut formatted = if trim_trailing_whitespace {
            let mut out = String::with_capacity(current.len());
            for segment in current.split_inclusive('\n') {
                let (body, ending) = split_line_ending(segment);
                out.push_str(body.trim_end_matches(|ch| ch == ' ' || ch == '\t'));
                out.push_str(ending);
            }
            out
        } else {
            current.clone()
        };
        if ensure_final_newline && !formatted.is_empty() && !formatted.ends_with('\n') {
            formatted.push('\n');
        }
        if formatted == current {
            return false;
        }
        let old_head = self.cursor.head;
        let old_anchor = self.cursor.anchor;
        let changed = self.replace_full_text(&formatted);
        if changed {
            let max_chars = self.rope.len_chars();
            self.cursor.head = old_head.min(max_chars);
            self.cursor.anchor = old_anchor.map(|a| a.min(max_chars));
        }
        changed
    }

    pub fn insert_newline_inside_pair(&mut self) -> bool {
        self.insert_newline_inside_pair_with_tab_size(4)
    }

    pub fn insert_newline_inside_pair_with_tab_size(&mut self, tab_size: usize) -> bool {
        if self.read_only
            || self.selection_range().is_some()
            || self.cursor.head == 0
            || self.cursor.head >= self.rope.len_chars()
        {
            return false;
        }
        if matching_bracket_close(self.rope.char(self.cursor.head - 1))
            != Some(self.rope.char(self.cursor.head))
        {
            return false;
        }
        let step = tab_size.clamp(1, 8);
        let line = self.cursor_line_col().0;
        let line_text = self.line_cow(line);
        let base_indent: String = line_text
            .chars()
            .take_while(|ch| matches!(ch, ' ' | '\t'))
            .collect();
        let inner_indent = format!("{base_indent}{}", " ".repeat(step));
        let inserted = format!("\n{inner_indent}\n{base_indent}");
        let start = self.cursor.head;
        self.record_and_apply_edit(start..start, inserted);
        self.cursor.head = start + 1 + inner_indent.chars().count();
        true
    }

    pub fn matching_bracket_at_cursor(&self) -> Option<(usize, usize)> {
        let len = self.rope.len_chars();
        if len == 0 {
            return None;
        }
        let head = self.cursor.head.min(len);
        let at = if head < len && is_open_bracket(self.rope.char(head)) {
            head
        } else if head > 0 && is_open_bracket(self.rope.char(head - 1)) {
            head - 1
        } else if head < len && is_closing_bracket(self.rope.char(head)) {
            head
        } else if head > 0 && is_closing_bracket(self.rope.char(head - 1)) {
            head - 1
        } else {
            return None;
        };
        let bracket = self.rope.char(at);
        let (expected, forward) = if let Some(close) = matching_bracket_close(bracket) {
            (close, true)
        } else {
            let open = matching_open(bracket)?;
            (open, false)
        };
        let max_scan = 100_000usize;
        if forward {
            let mut expected_closes = vec![expected];
            for idx in at + 1..len.min(at + max_scan + 1) {
                let ch = self.rope.char(idx);
                if let Some(close) = matching_bracket_close(ch) {
                    expected_closes.push(close);
                } else if is_closing_bracket(ch) {
                    if expected_closes.last().copied() == Some(ch) {
                        expected_closes.pop();
                    } else {
                        return None;
                    }
                    if expected_closes.is_empty() {
                        return Some((at, idx));
                    }
                }
            }
        } else {
            let mut expected_opens = vec![expected];
            for idx in (at.saturating_sub(max_scan)..at).rev() {
                let ch = self.rope.char(idx);
                if is_closing_bracket(ch) {
                    expected_opens.push(matching_open(ch)?);
                } else if is_open_bracket(ch) {
                    if expected_opens.last().copied() == Some(ch) {
                        expected_opens.pop();
                    } else {
                        return None;
                    }
                    if expected_opens.is_empty() {
                        return Some((idx, at));
                    }
                }
            }
        }
        None
    }

    pub fn highlight_range(&mut self, byte_range: Range<usize>) -> Vec<HighlightKind> {
        match &mut self.highlighter {
            Some(hl) => hl.highlight_range(&self.rope, byte_range),
            None => Vec::new(),
        }
    }

    // --- حرکت کرسر و انتخاب متن ---

    fn move_cursor_to(&mut self, target: usize, extend: bool) {
        self.pending_triple_quote = None;
        let target = target.min(self.rope.len_chars());
        if extend {
            if self.cursor.anchor.is_none() {
                self.cursor.anchor = Some(self.cursor.head);
            }
        } else {
            self.cursor.anchor = None;
        }
        self.cursor.head = target;
    }

    pub fn set_cursor_line_col(&mut self, line: usize, col: usize, extend: bool) {
        let target = self.line_col_to_char(line, col);
        self.move_cursor_to(target, extend);
        self.preferred_col = None;
    }

    pub fn select_all(&mut self) {
        self.cursor.anchor = Some(0);
        self.cursor.head = self.rope.len_chars();
        self.preferred_col = None;
    }

    pub fn move_left(&mut self, extend: bool) {
        if !extend {
            if let Some(sel) = self.selection_range() {
                self.move_cursor_to(sel.start, false);
                self.preferred_col = None;
                return;
            }
        }
        let mut target = self.cursor.head.saturating_sub(1);
        if target > 0 && self.rope.char(target) == '\n' && self.rope.char(target - 1) == '\r' {
            target -= 1;
        }
        self.move_cursor_to(target, extend);
        self.preferred_col = None;
    }

    pub fn move_right(&mut self, extend: bool) {
        if !extend {
            if let Some(sel) = self.selection_range() {
                self.move_cursor_to(sel.end, false);
                self.preferred_col = None;
                return;
            }
        }
        let len = self.rope.len_chars();
        if self.cursor.head >= len {
            return;
        }
        let mut target = self.cursor.head + 1;
        if target < len
            && self.rope.char(self.cursor.head) == '\r'
            && self.rope.char(target) == '\n'
        {
            target += 1;
        }
        self.move_cursor_to(target, extend);
        self.preferred_col = None;
    }

    pub fn move_vertical(&mut self, delta_lines: isize, extend: bool) {
        let (line, col) = self.cursor_line_col();
        let wanted_col = *self.preferred_col.get_or_insert(col);
        let total_doc_lines = self.rope.len_lines().max(1);
        let cur_visual = self.folds.doc_to_visual_line(line);
        let max_visual = self.folds.visible_line_count(total_doc_lines).saturating_sub(1) as isize;
        let next_visual = (cur_visual as isize + delta_lines).clamp(0, max_visual) as usize;
        let next_line = self.folds.visual_to_doc_line(next_visual, total_doc_lines);
        let target = self.line_col_to_char(next_line, wanted_col);
        self.move_cursor_to(target, extend);
    }

    pub fn toggle_fold(&mut self, start_line: usize) -> bool {
        if !self.folds.toggle(start_line) {
            return false;
        }
        self.clamp_cursor_to_visible_line();
        true
    }

    pub fn fold_at_cursor(&mut self) -> bool {
        let line = self.cursor_line_col().0;
        if self.folds.fold_at_line(line).is_none() {
            return false;
        }
        self.clamp_cursor_to_visible_line();
        true
    }

    pub fn unfold_at_cursor(&mut self) -> bool {
        let line = self.cursor_line_col().0;
        self.folds.unfold_at_line(line)
    }

    pub fn fold_all(&mut self) -> bool {
        let changed = self.folds.fold_all();
        self.clamp_cursor_to_visible_line();
        changed
    }

    pub fn unfold_all(&mut self) -> bool {
        self.folds.unfold_all()
    }

    pub fn fold_functions_and_classes(&mut self) -> bool {
        let changed = self.folds.fold_functions_and_classes();
        self.clamp_cursor_to_visible_line();
        changed
    }

    pub fn unfold_containing(&mut self, doc_line: usize) -> bool {
        self.folds.unfold_containing(doc_line)
    }

    fn clamp_cursor_to_visible_line(&mut self) {
        let line = self.cursor_line_col().0;
        if let Some(header) = self.folds.enclosing_collapsed_header(line) {
            let end_col = self.line_len_chars_no_newline(header);
            let target = self.line_col_to_char(header, end_col);
            self.move_cursor_to(target, false);
            self.preferred_col = None;
        }
    }

    fn recompute_folds(&mut self) {
        if let Some(tree) = self.highlighter.as_ref().and_then(PythonHighlighter::tree) {
            self.folds.set_ranges(extract_python_folds(tree, &self.rope));
        } else {
            self.folds.clear();
        }
    }

    pub fn move_home(&mut self, extend: bool) {
        let (line, col) = self.cursor_line_col();
        let text = self.line_cow(line);
        let first_non_ws = text.chars().take_while(|c| *c == ' ' || *c == '\t').count();
        let target_col = if col == first_non_ws { 0 } else { first_non_ws };
        let target = self.line_col_to_char(line, target_col);
        self.move_cursor_to(target, extend);
        self.preferred_col = None;
    }

    pub fn move_end(&mut self, extend: bool) {
        let (line, _) = self.cursor_line_col();
        let end_col = self.line_len_chars_no_newline(line);
        let target = self.line_col_to_char(line, end_col);
        self.move_cursor_to(target, extend);
        self.preferred_col = None;
    }

    // --- ویرایش متن، تورفتگی خودکار و Undo/Redo ---

    pub fn insert_text(&mut self, text: &str) {
        if self.read_only || text.is_empty() {
            return;
        }
        let normalized = text.replace("\r\n", "\n");
        let range = self
            .selection_range()
            .unwrap_or(self.cursor.head..self.cursor.head);
        self.record_and_apply_edit(range, normalized);
    }

    pub fn insert_newline_auto_indent(&mut self) {
        self.insert_newline_auto_indent_with_tab_size(4);
    }

    pub fn insert_newline_auto_indent_with_tab_size(&mut self, tab_size: usize) {
        if self.read_only {
            return;
        }
        let step = tab_size.clamp(1, 8);
        let (line, col) = self.cursor_line_col();
        let line_text = self.line_cow(line).into_owned();
        let before_cursor: String = line_text.chars().take(col).collect();

        let base_indent: String = before_cursor
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();

        let mut inserted = String::with_capacity(base_indent.len() + step + 1);
        inserted.push('\n');
        inserted.push_str(&base_indent);
        if before_cursor.trim_end().ends_with(':') {
            for _ in 0..step {
                inserted.push(' ');
            }
        }

        let range = self
            .selection_range()
            .unwrap_or(self.cursor.head..self.cursor.head);
        self.record_and_apply_edit(range, inserted);
    }

    pub fn backspace(&mut self) -> bool {
        if self.read_only {
            return false;
        }
        if let Some(range) = self.selection_range() {
            self.record_and_apply_edit(range, String::new());
            return true;
        }
        if self.cursor.head == 0 {
            return false;
        }
        let mut start = self.cursor.head - 1;
        if start > 0 && self.rope.char(start) == '\n' && self.rope.char(start - 1) == '\r' {
            start -= 1;
        }
        self.record_and_apply_edit(start..self.cursor.head, String::new());
        true
    }

    pub fn smart_backspace(&mut self) -> bool {
        self.smart_backspace_with_tab_size(4)
    }

    pub fn smart_backspace_with_tab_size(&mut self, tab_size: usize) -> bool {
        if self.read_only {
            return false;
        }
        if self.selection_range().is_some() {
            return self.backspace();
        }
        let step = tab_size.clamp(1, 8);
        let (line, col) = self.cursor_line_col();
        if col == 0 {
            return self.backspace();
        }
        let line_text = self.line_cow(line);
        if line_text.chars().take(col).all(|ch| ch == ' ') {
            let target_col = ((col - 1) / step) * step;
            let start = self.line_col_to_char(line, target_col);
            self.record_and_apply_edit(start..self.cursor.head, String::new());
            return true;
        }
        self.backspace()
    }

    pub fn delete_forward(&mut self) -> bool {
        if self.read_only {
            return false;
        }
        if let Some(range) = self.selection_range() {
            self.record_and_apply_edit(range, String::new());
            return true;
        }
        let len = self.rope.len_chars();
        if self.cursor.head >= len {
            return false;
        }
        let mut end = self.cursor.head + 1;
        if end < len && self.rope.char(self.cursor.head) == '\r' && self.rope.char(end) == '\n' {
            end += 1;
        }
        self.record_and_apply_edit(self.cursor.head..end, String::new());
        true
    }

    pub fn undo(&mut self) -> bool {
        if self.read_only {
            return false;
        }
        let Some(op) = self.undo_stack.pop_back() else {
            return false;
        };
        let ins_chars = op.inserted_text.chars().count();
        self.apply_raw_edit(op.start_char, ins_chars, &op.deleted_text);
        self.cursor = op.cursor_before;
        self.preferred_col = None;
        self.redo_stack.push(op);
        true
    }

    pub fn redo(&mut self) -> bool {
        if self.read_only {
            return false;
        }
        let Some(op) = self.redo_stack.pop() else {
            return false;
        };
        let del_chars = op.deleted_text.chars().count();
        self.apply_raw_edit(op.start_char, del_chars, &op.inserted_text);
        self.cursor = op.cursor_after;
        self.preferred_col = None;
        self.undo_stack.push_back(op);
        true
    }

    fn selected_line_range(&self) -> (usize, usize) {
        let Some(selection) = self.selection_range() else {
            let line = self.cursor_line_col().0;
            return (line, line);
        };
        let first = self.char_to_line_col(selection.start).0;
        let mut last = self.char_to_line_col(selection.end).0;
        if last > first && selection.end == self.rope.line_to_char(last) {
            last -= 1;
        }
        (first, last.max(first))
    }

    fn restore_line_positions(
        &mut self,
        head: (usize, usize),
        anchor: Option<(usize, usize)>,
        edits: &[(usize, usize, usize, usize)],
    ) {
        let adjust = |(line, mut col): (usize, usize)| {
            for &(edit_line, start_col, removed, inserted) in edits {
                if line != edit_line || col < start_col {
                    continue;
                }
                if col < start_col + removed {
                    col = start_col + inserted;
                } else {
                    col = col - removed + inserted;
                }
            }
            (line, col)
        };
        let (head_line, head_col) = adjust(head);
        let new_head = self.line_col_to_char(head_line, head_col);
        let new_anchor = anchor
            .map(adjust)
            .map(|(line, col)| self.line_col_to_char(line, col));
        self.cursor = CursorState {
            head: new_head,
            anchor: new_anchor,
        };
        self.preferred_col = None;
    }

    fn line_ending(&self) -> &'static str {
        let mut previous_was_cr = false;
        for ch in self.rope.chars() {
            if ch == '\n' {
                return if previous_was_cr { "\r\n" } else { "\n" };
            }
            previous_was_cr = ch == '\r';
        }
        "\n"
    }

    fn record_and_apply_edit(&mut self, delete_range: Range<usize>, inserted_text: String) {
        if self.read_only {
            return;
        }
        self.pending_triple_quote = None;
        let cursor_before = self.cursor;
        let deleted_text = self.rope.slice(delete_range.clone()).to_string();
        let del_chars = delete_range.end - delete_range.start;
        let ins_chars = inserted_text.chars().count();

        self.apply_raw_edit(delete_range.start, del_chars, &inserted_text);

        let cursor_after = CursorState {
            head: delete_range.start + ins_chars,
            anchor: None,
        };
        self.cursor = cursor_after;
        self.preferred_col = None;
        self.redo_stack.clear();

        let can_coalesce = deleted_text.is_empty()
            && ins_chars == 1
            && inserted_text
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_');

        if can_coalesce {
            if let Some(last) = self.undo_stack.back_mut() {
                let last_ins_chars = last.inserted_text.chars().count();
                let last_is_word = last.deleted_text.is_empty()
                    && !last.inserted_text.is_empty()
                    && last
                        .inserted_text
                        .chars()
                        .all(|c| c.is_alphanumeric() || c == '_');
                if last_is_word && delete_range.start == last.start_char + last_ins_chars {
                    last.inserted_text.push_str(&inserted_text);
                    last.cursor_after = cursor_after;
                    return;
                }
            }
        }

        if self.undo_stack.len() >= MAX_UNDO_HISTORY {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(EditOp {
            start_char: delete_range.start,
            deleted_text,
            inserted_text,
            cursor_before,
            cursor_after,
        });
    }

    fn apply_raw_edit(&mut self, start_char: usize, del_chars: usize, insert_text: &str) {
        let old_end_char = start_char + del_chars;
        let start_byte = self.rope.char_to_byte(start_char);
        let old_end_byte = self.rope.char_to_byte(old_end_char);
        let start_position = byte_to_point(&self.rope, start_byte);
        let old_end_position = byte_to_point(&self.rope, old_end_byte);

        if del_chars > 0 {
            self.rope.remove(start_char..old_end_char);
        }
        if !insert_text.is_empty() {
            self.rope.insert(start_char, insert_text);
        }

        if let Some(hl) = &mut self.highlighter {
            let new_end_byte = start_byte + insert_text.len();
            let new_end_position = byte_to_point(&self.rope, new_end_byte);
            self.folds.apply_line_edit(
                start_position.row,
                old_end_position.row,
                new_end_position.row,
            );
            hl.apply_edit(
                &self.rope,
                InputEdit {
                    start_byte,
                    old_end_byte,
                    new_end_byte,
                    start_position,
                    old_end_position,
                    new_end_position,
                },
            );
            self.recompute_folds();
        }
        self.version += 1;
    }
}

fn word_class(ch: char) -> u8 {
    if ch.is_alphanumeric() || ch == '_' {
        0
    } else if ch.is_whitespace() {
        1
    } else {
        2
    }
}

fn is_identifier_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn split_line_ending(line: &str) -> (&str, &str) {
    if let Some(body) = line.strip_suffix("\r\n") {
        (body, "\r\n")
    } else if let Some(body) = line.strip_suffix('\n') {
        (body, "\n")
    } else {
        (line, "")
    }
}

fn comment_marker(line: &str) -> Option<usize> {
    let (body, _) = split_line_ending(line);
    let indent = body
        .chars()
        .take_while(|ch| matches!(ch, ' ' | '\t'))
        .count();
    let rest = body.get(indent..)?;
    rest.starts_with('#').then_some(indent)
}

fn matching_close(open: char) -> Option<char> {
    match open {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '"' => Some('"'),
        '\'' => Some('\''),
        _ => None,
    }
}

fn matching_bracket_close(open: char) -> Option<char> {
    match open {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        _ => None,
    }
}

fn matching_open(close: char) -> Option<char> {
    match close {
        ')' => Some('('),
        ']' => Some('['),
        '}' => Some('{'),
        _ => None,
    }
}

fn is_open_bracket(ch: char) -> bool {
    matches!(ch, '(' | '[' | '{')
}

fn is_closing_bracket(ch: char) -> bool {
    matches!(ch, ')' | ']' | '}')
}

fn is_python_file(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("py" | "pyi" | "pyw")
    )
}

fn byte_to_point(rope: &Rope, byte_idx: usize) -> Point {
    let clamped = byte_idx.min(rope.len_bytes());
    let row = rope.byte_to_line(clamped);
    let line_start_byte = rope.line_to_byte(row);
    Point {
        row,
        column: clamped - line_start_byte,
    }
}

#[cfg(test)]
mod tests {
    use super::Document;

    #[test]
    fn cursor_byte_maps_character_columns_to_exact_utf8_offsets() {
        let mut doc = Document::from_text("scratch.py", "λ\r\ngreet");

        doc.set_cursor_line_col(1, 0, false);
        assert_eq!(doc.cursor_byte(), "λ\r\n".len());

        doc.set_cursor_line_col(1, 2, false);
        assert_eq!(doc.cursor_byte(), "λ\r\ngr".len());

        doc.set_cursor_line_col(1, 5, false);
        assert_eq!(doc.cursor_byte(), doc.len_bytes());

        doc.insert_text("!");
        assert_eq!(doc.to_string_content(), "λ\r\ngreet!");
        assert_eq!(doc.version, 1);
    }

    #[test]
    fn word_navigation_and_deletion_use_undoable_token_boundaries() {
        let source = "alpha, beta  gamma";
        let mut doc = Document::from_text("scratch.py", source);
        let beta = source.find("beta").unwrap();
        doc.set_cursor_line_col(0, beta + 4, false);
        doc.move_word_left(false);
        assert_eq!(doc.cursor.head, beta);
        doc.move_word_right(false);
        assert_eq!(doc.cursor.head, source.find("gamma").unwrap());

        doc.set_cursor_line_col(0, beta + 4, false);
        assert!(doc.delete_word_backward());
        assert_eq!(doc.to_string_content(), "alpha,   gamma");
        assert!(doc.undo());
        assert_eq!(doc.to_string_content(), source);

        doc.set_cursor_line_col(0, beta, false);
        assert!(doc.delete_word_forward());
        assert_eq!(doc.to_string_content(), "alpha, gamma");
        assert!(doc.undo());
        assert_eq!(doc.to_string_content(), source);
    }

    #[test]
    fn smart_backspace_returns_to_previous_four_space_indent_stop() {
        let mut doc = Document::from_text("scratch.py", "        value");
        doc.set_cursor_line_col(0, 8, false);
        assert!(doc.smart_backspace());
        assert_eq!(doc.to_string_content(), "    value");
        assert_eq!(doc.cursor_line_col(), (0, 4));
        assert!(doc.undo());
        assert_eq!(doc.to_string_content(), "        value");

        doc.set_cursor_line_col(0, 4, false);
        assert!(doc.smart_backspace());
        assert_eq!(doc.to_string_content(), "    value");
        assert_eq!(doc.cursor_line_col(), (0, 0));
    }

    #[test]
    fn duplicates_lines_and_selections_in_one_undo_step() {
        let mut doc = Document::from_text("scratch.py", "a\nb\nc");
        doc.set_cursor_line_col(1, 0, false);
        doc.duplicate_selection_or_line();
        assert_eq!(doc.to_string_content(), "a\nb\nb\nc");
        assert!(doc.undo());
        assert_eq!(doc.to_string_content(), "a\nb\nc");

        doc.select_char_range(2..3);
        doc.duplicate_selection_or_line();
        assert_eq!(doc.to_string_content(), "a\nbb\nc");
        assert!(doc.undo());
        assert_eq!(doc.to_string_content(), "a\nb\nc");
    }

    #[test]
    fn toggles_comments_and_indents_selected_lines_reversibly() {
        let mut doc = Document::from_text("scratch.py", "    a\n      b\n");
        doc.select_char_range(0..doc.len_chars());
        assert!(doc.toggle_line_comments());
        assert_eq!(doc.to_string_content(), "    # a\n      # b\n");
        assert!(doc.toggle_line_comments());
        assert_eq!(doc.to_string_content(), "    a\n      b\n");
        assert!(doc.undo());
        assert_eq!(doc.to_string_content(), "    # a\n      # b\n");

        doc.select_char_range(0..doc.len_chars());
        assert!(doc.indent_lines(false));
        assert_eq!(doc.to_string_content(), "        # a\n          # b\n");
        assert!(doc.indent_lines(true));
        assert_eq!(doc.to_string_content(), "    # a\n      # b\n");
    }

    #[test]
    fn moving_line_blocks_keeps_the_block_selected_and_undoable() {
        let mut doc = Document::from_text("scratch.py", "a\nb\nc");
        doc.select_char_range(2..4);
        assert!(doc.move_line_block(-1));
        assert_eq!(doc.to_string_content(), "b\na\nc");
        assert_eq!(doc.selected_text().as_deref(), Some("b\n"));
        assert!(doc.move_line_block(1));
        assert_eq!(doc.to_string_content(), "a\nb\nc");
        assert_eq!(doc.selected_text().as_deref(), Some("b\n"));
        assert!(doc.undo());
        assert_eq!(doc.to_string_content(), "b\na\nc");
    }

    #[test]
    fn auto_pairs_surround_overtype_backspace_and_expand_on_enter() {
        let mut doc = Document::from_text("scratch.py", "");
        doc.insert_opening_pair('(', ')');
        assert_eq!(doc.to_string_content(), "()");
        assert_eq!(doc.cursor.head, 1);
        doc.type_closing_pair(')');
        assert_eq!(doc.to_string_content(), "()");
        assert_eq!(doc.cursor.head, 2);
        assert!(doc.undo());
        assert_eq!(doc.to_string_content(), "");

        doc = Document::from_text("scratch.py", "word");
        doc.select_char_range(0..4);
        doc.insert_opening_pair('[', ']');
        assert_eq!(doc.to_string_content(), "[word]");
        assert_eq!(doc.selected_text().as_deref(), Some("word"));
        assert!(doc.undo());
        assert_eq!(doc.to_string_content(), "word");

        doc = Document::from_text("scratch.py", "");
        doc.insert_opening_pair('{', '}');
        assert!(doc.insert_newline_inside_pair());
        assert_eq!(doc.to_string_content(), "{\n    \n}");
        assert!(doc.undo());
        assert!(doc.backspace_empty_pair());
        assert_eq!(doc.to_string_content(), "");
        assert!(doc.undo());
        assert_eq!(doc.to_string_content(), "{}");
    }

    #[test]
    fn quote_pairing_avoids_identifier_apostrophes_and_handles_triples() {
        let mut doc = Document::from_text("scratch.py", "dont");
        doc.set_cursor_line_col(0, 3, false);
        doc.type_quote('\'');
        assert_eq!(doc.to_string_content(), "don't");

        let mut triple = Document::from_text("scratch.py", "");
        triple.type_quote('"');
        triple.type_quote('"');
        triple.type_quote('"');
        assert_eq!(triple.to_string_content(), "\"\"\"\"\"\"");
        assert_eq!(triple.cursor.head, 3);
    }

    #[test]
    fn bracket_matching_and_find_replace_work_across_rope_text() {
        let mut doc = Document::from_text("scratch.py", "([x])\nfoo FOO foo");
        doc.set_cursor_line_col(0, 0, false);
        assert_eq!(doc.matching_bracket_at_cursor(), Some((0, 4)));
        doc.set_cursor_line_col(0, 5, false);
        assert_eq!(doc.matching_bracket_at_cursor(), Some((0, 4)));

        let all = doc.find_matches("foo", false);
        assert_eq!(all, vec![6..9, 10..13, 14..17]);
        assert_eq!(doc.find_matches("foo", true), vec![6..9, 14..17]);
        assert_eq!(doc.replace_all_matches(&all, "bar"), 3);
        assert_eq!(doc.to_string_content(), "([x])\nbar bar bar");
        assert!(doc.undo());
        assert_eq!(doc.to_string_content(), "([x])\nfoo FOO foo");

        let overlap = Document::from_text("scratch.py", "aaa");
        assert_eq!(overlap.find_matches("aa", true), vec![0..2]);
    }

    #[test]
    fn read_only_document_blocks_edits_while_allowing_navigation_selection_and_copy() {
        let mut doc = Document::from_text("lib.py", "def alpha():\n    return 1\n");
        doc.read_only = true;

        doc.insert_text("NOPE");
        doc.insert_newline_auto_indent();
        assert!(!doc.backspace());
        assert!(!doc.smart_backspace());
        assert!(!doc.delete_forward());
        assert!(!doc.delete_word_backward());
        assert!(!doc.delete_word_forward());
        assert!(!doc.delete_current_line());
        doc.duplicate_selection_or_line();
        assert!(!doc.toggle_line_comments());
        assert!(!doc.indent_lines(false));
        assert!(!doc.move_line_block(1));
        doc.insert_opening_pair('(', ')');
        doc.type_quote('"');
        doc.type_closing_pair(')');
        assert!(!doc.backspace_empty_pair());
        assert!(!doc.insert_newline_inside_pair());
        doc.replace_byte_range(0, 3, "xyz");
        doc.replace_char_range(0..3, "xyz");
        assert_eq!(doc.replace_all_matches(&[0..3], "xyz"), 0);
        assert!(!doc.undo());
        assert!(!doc.redo());
        assert!(doc.save().is_err());
        assert_eq!(doc.to_string_content(), "def alpha():\n    return 1\n");
        assert_eq!(doc.version, 0);

        // Navigation, selection, find, and copy remain functional.
        doc.set_cursor_line_col(0, 4, false);
        doc.move_word_right(true);
        assert_eq!(doc.selected_text().as_deref(), Some("alpha"));
        assert_eq!(doc.find_matches("return", true).len(), 1);
    }

    #[test]
    fn relocate_path_updates_title_highlighter_and_preserves_unsaved_edits() {
        use std::path::{Path, PathBuf};

        let mut doc = Document::from_text_with_syntax("note.txt", "def f():\n    return 1\n", false);
        doc.path = Some(PathBuf::from("/ws/pkg/note.txt"));
        doc.insert_text("# edited\n");
        let saved_version = doc.version;
        assert!(doc.is_dirty());
        assert!(!doc.is_python());

        // Direct rename `.txt` -> `.py` enables Python highlighter while keeping unsaved text.
        assert!(doc.relocate_path(Path::new("/ws/pkg/note.txt"), Path::new("/ws/pkg/mod.py")));
        assert_eq!(doc.path.as_deref(), Some(Path::new("/ws/pkg/mod.py")));
        assert_eq!(doc.title, "mod.py");
        assert!(doc.is_python());
        assert!(doc.is_dirty());
        assert_eq!(doc.version, saved_version);
        assert!(doc.to_string_content().starts_with("# edited\n"));

        // Renaming parent directory remaps nested path cleanly and keeps undo history intact.
        assert!(doc.relocate_path(Path::new("/ws/pkg"), Path::new("/ws/app")));
        assert_eq!(doc.path.as_deref(), Some(Path::new("/ws/app/mod.py")));
        assert_eq!(doc.title, "mod.py");
        assert!(doc.undo());
        assert_eq!(doc.to_string_content(), "def f():\n    return 1\n");

        // Unrelated base path returns false and leaves document untouched.
        assert!(!doc.relocate_path(Path::new("/ws/other"), Path::new("/ws/moved")));
        assert_eq!(doc.path.as_deref(), Some(Path::new("/ws/app/mod.py")));

        // Renaming `.py` -> `.md` disables Python highlighter.
        assert!(doc.relocate_path(Path::new("/ws/app/mod.py"), Path::new("/ws/app/mod.md")));
        assert!(!doc.is_python());
        assert_eq!(doc.title, "mod.md");
    }

    #[test]
    fn replace_full_text_is_single_undo_step() {
        let mut doc = Document::from_text("a.py", "foo = 1\nbar = foo + 2\n");
        assert!(doc.replace_full_text("baz = 1\nbar = baz + 2\n"));
        assert_eq!(doc.to_string_content(), "baz = 1\nbar = baz + 2\n");
        assert!(!doc.replace_full_text("baz = 1\nbar = baz + 2\n"));
        assert!(doc.undo());
        assert_eq!(doc.to_string_content(), "foo = 1\nbar = foo + 2\n");
    }

    #[test]
    fn save_formatting_trims_and_ensures_single_final_newline_safely() {
        let mut doc = Document::from_text("fmt.py", "a = 1   \nb = 2\t ");
        doc.set_cursor_line_col(1, 7, false);
        assert!(doc.apply_save_formatting(true, true));
        assert_eq!(doc.to_string_content(), "a = 1\nb = 2\n");
        assert!(doc.cursor.head <= doc.len_chars());
        // Already clean -> no-op
        assert!(!doc.apply_save_formatting(true, true));
        assert!(doc.undo());
        assert_eq!(doc.to_string_content(), "a = 1   \nb = 2\t ");
    }

    #[test]
    fn configurable_tab_size_two_and_four_spaces() {
        let mut doc = Document::from_text("tab.py", "if True:");
        doc.set_cursor_line_col(0, 8, false);
        doc.insert_newline_auto_indent_with_tab_size(2);
        assert_eq!(doc.to_string_content(), "if True:\n  ");
        assert!(doc.indent_lines_with_tab_size(false, 2));
        assert_eq!(doc.to_string_content(), "if True:\n    ");
        assert!(doc.indent_lines_with_tab_size(true, 2));
        assert_eq!(doc.to_string_content(), "if True:\n  ");
        assert!(doc.smart_backspace_with_tab_size(2));
        assert_eq!(doc.to_string_content(), "if True:\n");
    }

    #[test]
    fn undo_history_is_capped_at_max_undo_history() {
        let mut doc = Document::from_text("undo.py", "");
        for i in 0..(super::MAX_UNDO_HISTORY + 100) {
            doc.set_cursor_line_col(0, 0, false);
            doc.insert_text(&format!("#{i}\n"));
        }
        assert_eq!(doc.undo_stack.len(), super::MAX_UNDO_HISTORY);
    }
}
