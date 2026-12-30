use crate::icons::close_icon_button_compact;
use crate::theme::IdeTheme;
use egui::text::CCursor;
use egui::{
    Color32, CursorIcon, Event, EventFilter, FontId, Galley, Id, Key, Order, PointerButton, Pos2,
    Rect, Rounding, Sense, Stroke, TextFormat,
};
use ide_core::{CompletionItem, CompletionKind, Diagnostic, DiagnosticSeverity, GutterDiffMark};
use ide_editor::{Document, HighlightKind};
use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

pub const DEFAULT_EDITOR_FONT_SIZE: f32 = 14.5;
pub const MIN_EDITOR_FONT_SIZE: f32 = 10.0;
pub const MAX_EDITOR_FONT_SIZE: f32 = 28.0;

const TEXT_LEFT_PAD: f32 = 14.0;
const BREAKPOINT_ZONE_WIDTH: f32 = 18.0;
const FOLD_ZONE_WIDTH: f32 = 16.0;
const GIT_BAR_ZONE_WIDTH: f32 = 5.0;
const CARET_BLINK_SECS: f64 = 0.530;
const DRAG_SCROLL_EDGE_MARGIN: f32 = 28.0;
const INDENT_ACTIVE_SCAN_LIMIT: usize = 500;
const INDENT_BLANK_SCAN_LIMIT: usize = 40;
const POPUP_WIDTH: f32 = 380.0;
const POPUP_MAX_HEIGHT: f32 = 240.0;

const ERROR_COLOR: Color32 = Color32::from_rgb(0xF7, 0x54, 0x64);
const WARNING_COLOR: Color32 = Color32::from_rgb(0xE5, 0xB5, 0x67);
const INFO_COLOR: Color32 = Color32::from_rgb(0x90, 0x99, 0xA8);

#[derive(Debug, Clone, Copy)]
pub struct EditorViewConfig {
    pub editor_font_size: f32,
    pub line_height_multiplier: f32,
    pub tab_size: usize,
    pub auto_close_pairs: bool,
    pub show_indent_guides: bool,
    pub show_occurrence_highlights: bool,
    pub show_gutter_git_diff: bool,
    pub show_code_folding: bool,
    pub caret_blink: bool,
}

impl Default for EditorViewConfig {
    fn default() -> Self {
        Self {
            editor_font_size: DEFAULT_EDITOR_FONT_SIZE,
            line_height_multiplier: 1.48,
            tab_size: 4,
            auto_close_pairs: true,
            show_indent_guides: true,
            show_occurrence_highlights: true,
            show_gutter_git_diff: true,
            show_code_folding: true,
            caret_blink: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutocompleteAction {
    MoveUp,
    MoveDown,
    Accept,
    Dismiss,
}

#[derive(Debug, Clone)]
pub struct AutocompletePopupState {
    pub doc_id: u64,
    pub version: u64,
    pub replace_start_byte: usize,
    pub replace_end_byte: usize,
    pub items: Vec<CompletionItem>,
    pub selected: usize,
}

#[derive(Debug, Clone)]
pub struct FindBarState {
    pub doc_id: u64,
    pub query: String,
    pub replacement: String,
    pub replace_open: bool,
    pub case_sensitive: bool,
    pub matches: Vec<Range<usize>>,
    pub current: usize,
    computed_query: String,
    computed_case_sensitive: bool,
    computed_version: u64,
    focus_query: bool,
}

impl FindBarState {
    fn new(doc_id: u64, replace_open: bool, query: String) -> Self {
        Self {
            doc_id,
            query,
            replacement: String::new(),
            replace_open,
            case_sensitive: false,
            matches: Vec::new(),
            current: 0,
            computed_query: String::new(),
            computed_case_sensitive: false,
            computed_version: u64::MAX,
            focus_query: true,
        }
    }

    fn refresh(&mut self, doc: &mut Document) -> bool {
        if self.computed_query == self.query
            && self.computed_case_sensitive == self.case_sensitive
            && self.computed_version == doc.version
        {
            return false;
        }
        let cursor = doc.cursor.head;
        self.matches = doc.find_matches(&self.query, self.case_sensitive);
        self.current = self
            .matches
            .iter()
            .position(|range| range.start >= cursor)
            .unwrap_or(0);
        self.computed_query.clone_from(&self.query);
        self.computed_case_sensitive = self.case_sensitive;
        self.computed_version = doc.version;
        if let Some(range) = self.matches.get(self.current).cloned() {
            let line = doc.char_to_line_col(range.start).0;
            doc.unfold_containing(line);
            doc.select_char_range(range);
        } else {
            let (line, col) = doc.cursor_line_col();
            doc.set_cursor_line_col(line, col, false);
        }
        true
    }
}

#[derive(Debug, Clone, Default)]
pub struct EditorOutcome {
    pub modified: bool,
    pub has_focus: bool,
    pub trigger_completion: Option<(usize, bool)>,
    pub dismiss_completion: bool,
    pub goto_definition_at: Option<usize>,
    pub autocomplete_action: Option<AutocompleteAction>,
    pub accept_completion_index: Option<usize>,
    pub new_editor_font_size: Option<f32>,
    /// 1-based line number toggled by clicking the gutter.
    pub toggle_breakpoint_line: Option<usize>,
}

#[derive(Debug, Clone, Copy)]
struct CaretBlinkState {
    last_activity: f64,
    last_cursor_head: usize,
    last_cursor_anchor: Option<usize>,
    last_version: u64,
    was_focused: bool,
    was_window_focused: bool,
}

fn caret_blink_phase(now: f64, last_activity: f64) -> (bool, f64) {
    let elapsed = (now - last_activity).max(0.0);
    let phase = (elapsed / CARET_BLINK_SECS) as u64;
    let visible = phase % 2 == 0;
    let rem = elapsed % CARET_BLINK_SECS;
    let next_toggle_in = (CARET_BLINK_SECS - rem).clamp(0.016, CARET_BLINK_SECS);
    (visible, next_toggle_in)
}

fn update_caret_blink(
    ctx: &egui::Context,
    editor_id: Id,
    has_focus: bool,
    window_focused: bool,
    caret_blink: bool,
    theme: &IdeTheme,
    doc: &Document,
    user_activity: bool,
) -> Option<Color32> {
    let now = ctx.input(|i| i.time);
    let prev = ctx.data_mut(|d| d.get_temp::<CaretBlinkState>(editor_id));

    let cursor_changed = prev.is_none_or(|p| {
        p.last_cursor_head != doc.cursor.head
            || p.last_cursor_anchor != doc.cursor.anchor
            || p.last_version != doc.version
    });
    let focus_gained = prev.is_none_or(|p| !p.was_focused || !p.was_window_focused);

    let mut last_activity = prev.map_or(now, |p| p.last_activity);
    if has_focus && window_focused && (user_activity || cursor_changed || focus_gained) {
        last_activity = now;
    }

    ctx.data_mut(|d| {
        d.insert_temp(
            editor_id,
            CaretBlinkState {
                last_activity,
                last_cursor_head: doc.cursor.head,
                last_cursor_anchor: doc.cursor.anchor,
                last_version: doc.version,
                was_focused: has_focus,
                was_window_focused: window_focused,
            },
        );
    });

    if !has_focus {
        return None;
    }

    if !window_focused {
        // OS window is unfocused: schedule zero repaints and draw a muted static caret.
        return Some(theme.caret_unfocused);
    }

    if !caret_blink {
        // Caret blinking disabled: draw a solid caret with zero repaint timer.
        return Some(theme.caret);
    }

    let (visible, wait_secs) = caret_blink_phase(now, last_activity);
    ctx.request_repaint_after(Duration::from_secs_f64(wait_secs));
    visible.then_some(theme.caret)
}

fn editor_row_height(font_size: f32, line_height_multiplier: f32) -> f32 {
    (font_size * line_height_multiplier.clamp(1.2, 1.9) * 2.0_f32).round() / 2.0_f32
}

fn apply_wheel_zoom(
    ui: &egui::Ui,
    rect: Rect,
    current_font_size: f32,
) -> Option<f32> {
    if !ui.rect_contains_pointer(rect) {
        return None;
    }
    let zoom_delta = ui.input(|i| i.zoom_delta());
    if (zoom_delta - 1.0_f32).abs() <= 0.001_f32 {
        return None;
    }
    // Dampen wheel zoom slightly so one mouse notch steps smoothly like PyCharm.
    let next = (current_font_size * zoom_delta.powf(0.45_f32))
        .clamp(MIN_EDITOR_FONT_SIZE, MAX_EDITOR_FONT_SIZE);
    ((next - current_font_size).abs() > 0.01_f32).then_some(next)
}

fn measure_space_width(ui: &egui::Ui, font_id: &FontId) -> f32 {
    let mut job = egui::text::LayoutJob::simple("    ".to_owned(), font_id.clone(), Color32::WHITE, f32::INFINITY);
    job.wrap.max_width = f32::INFINITY;
    let galley = ui.fonts(|f| f.layout_job(job));
    let from_galley = galley.pos_from_ccursor(CCursor::new(4)).min.x / 4.0_f32;
    if from_galley > 1.0_f32 {
        from_galley
    } else {
        ui.fonts(|f| f.glyph_width(font_id, ' ')).max(6.0_f32)
    }
}

fn compute_gutter_width(
    ui: &egui::Ui,
    font_id: &FontId,
    total_lines: usize,
    space_width: f32,
    use_folding: bool,
) -> f32 {
    let digits = total_lines.max(1).to_string().len().max(3);
    let digit_width = ui.fonts(|f| f.glyph_width(font_id, '0')).max(space_width);
    let fold_w = if use_folding { FOLD_ZONE_WIDTH } else { 0.0_f32 };
    let min_w = if use_folding { 76.0_f32 } else { 62.0_f32 };
    (BREAKPOINT_ZONE_WIDTH + digits as f32 * digit_width + 12.0_f32 + fold_w + GIT_BAR_ZONE_WIDTH)
        .max(min_w)
}

fn snap_to_pixel(coord: f32, ppp: f32) -> f32 {
    (coord * ppp).round() / ppp
}

fn snap_to_pixel_center(coord: f32, ppp: f32) -> f32 {
    (coord * ppp).floor() / ppp + 0.5_f32 / ppp
}

/// Full virtualized code editor for text and Python tabs.
#[allow(clippy::too_many_arguments)]
pub fn show_code_editor(
    ui: &mut egui::Ui,
    doc_id: u64,
    doc: &mut Document,
    diagnostics: &[Diagnostic],
    gutter_marks: &[GutterDiffMark],
    breakpoints: Option<&BTreeSet<usize>>,
    paused_line: Option<usize>,
    autocomplete: Option<&AutocompletePopupState>,
    force_scroll_to_cursor: bool,
    request_focus_only: bool,
    modal_open: bool,
    find_bar: &mut Option<FindBarState>,
    config: &EditorViewConfig,
    theme: &IdeTheme,
) -> EditorOutcome {
    let editor_id = Id::new(("pyrust_code_editor", doc_id));
    if !modal_open && (force_scroll_to_cursor || request_focus_only) {
        ui.memory_mut(|m| {
            if !m.has_focus(editor_id) {
                m.request_focus(editor_id);
            }
        });
    }
    let has_focus = !modal_open && ui.memory(|m| m.has_focus(editor_id));
    let popup_open = !modal_open && autocomplete.is_some_and(|ac| !ac.items.is_empty());

    let mut outcome = if modal_open {
        InputOutcome::default()
    } else {
        handle_editor_input(ui, editor_id, has_focus, popup_open, config, doc)
    };
    if !modal_open {
        if let Some(replace_open) = outcome.open_find.take() {
            *find_bar = Some(FindBarState::new(
                doc_id,
                replace_open,
                doc.selected_text().unwrap_or_default(),
            ));
        }
    }
    if find_bar
        .as_ref()
        .is_some_and(|state| state.doc_id != doc_id)
    {
        *find_bar = None;
    }

    let font_id = FontId::monospace(config.editor_font_size);
    let row_height = editor_row_height(config.editor_font_size, config.line_height_multiplier);
    let total_lines = doc.len_lines().max(1);

    let mut editor_rect = ui.available_rect_before_wrap();
    if !modal_open {
        let find_outcome = show_find_bar(ui.ctx(), find_bar, doc, editor_id, editor_rect, theme);
        outcome.modified |= find_outcome.modified;
        outcome.cursor_moved |= find_outcome.cursor_moved;
    }
    let scroll_to_cursor =
        !modal_open && (outcome.modified || force_scroll_to_cursor || outcome.cursor_moved);
    if force_scroll_to_cursor {
        let target_line = doc.cursor_line_col().0;
        doc.unfold_containing(target_line);
    }
    let use_folding = config.show_code_folding && doc.is_python();
    let visible_line_count = if use_folding {
        doc.folds.visible_line_count(total_lines)
    } else {
        total_lines
    };
    let visible_find = find_bar.as_ref().filter(|state| state.doc_id == doc_id);
    let ac_token_start = autocomplete.map(|ac| doc.byte_to_line_col(ac.replace_start_byte));

    let mut caret_anchor_pos: Option<Pos2> = None;
    let mut gutter_width_used = if use_folding { 76.0_f32 } else { 62.0_f32 };
    let mut new_editor_font_size = None;
    let mut toggle_breakpoint_line = None;

    egui::Frame::none()
        .fill(theme.editor_bg)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0_f32;
            editor_rect = ui.available_rect_before_wrap();
            if !modal_open {
                new_editor_font_size = apply_wheel_zoom(ui, editor_rect, config.editor_font_size);
            }
            egui::ScrollArea::both()
                .id_salt(("editor_scroll", doc_id))
                .auto_shrink([false, false])
                .enable_scrolling(!modal_open)
                .show_rows(ui, row_height, visible_line_count, |ui, row_range| {
                    let render_res = render_lines_block(
                        ui,
                        editor_id,
                        popup_open,
                        modal_open,
                        doc,
                        diagnostics,
                        gutter_marks,
                        breakpoints,
                        paused_line,
                        visible_find,
                        ac_token_start,
                        row_range,
                        &font_id,
                        row_height,
                        scroll_to_cursor,
                        force_scroll_to_cursor,
                        outcome.modified || outcome.cursor_moved,
                        config,
                        theme,
                        theme.editor_bg,
                        true,
                    );
                    caret_anchor_pos = render_res.caret_anchor_pos;
                    gutter_width_used = render_res.gutter_width;
                    if render_res.goto_definition_at.is_some() {
                        outcome.goto_definition_at = render_res.goto_definition_at;
                    }
                    if render_res.dismiss_completion {
                        outcome.dismiss_completion = true;
                    }
                    if render_res.toggle_breakpoint_line.is_some() {
                        toggle_breakpoint_line = render_res.toggle_breakpoint_line;
                    }
                });
        });

    if !modal_open {
        if let Some(ac) = autocomplete {
            if !ac.items.is_empty() {
                let fallback = Pos2::new(
                    editor_rect.left() + gutter_width_used + TEXT_LEFT_PAD,
                    editor_rect.top() + row_height,
                );
                let anchor = caret_anchor_pos.unwrap_or(fallback);
                if let Some(clicked_idx) = show_autocomplete_popup(
                    ui.ctx(),
                    doc_id,
                    anchor,
                    editor_rect,
                    row_height,
                    ac,
                    theme,
                ) {
                    outcome.accept_completion_index = Some(clicked_idx);
                    ui.memory_mut(|m| {
                        if !m.has_focus(editor_id) {
                            m.request_focus(editor_id);
                        }
                    });
                }
            }
        }
    }

    let editor_has_focus = !modal_open && ui.memory(|m| m.has_focus(editor_id));

    EditorOutcome {
        modified: outcome.modified,
        has_focus: editor_has_focus,
        trigger_completion: outcome.trigger_completion,
        dismiss_completion: outcome.dismiss_completion,
        goto_definition_at: outcome.goto_definition_at,
        autocomplete_action: outcome.autocomplete_action,
        accept_completion_index: outcome.accept_completion_index,
        new_editor_font_size,
        toggle_breakpoint_line,
    }
}

/// Inline code editor without internal vertical scroll (used by Jupyter notebook cells).
pub fn show_inline_code_editor(
    ui: &mut egui::Ui,
    editor_id: Id,
    doc: &mut Document,
    config: &EditorViewConfig,
    theme: &IdeTheme,
    modal_open: bool,
) -> EditorOutcome {
    let has_focus = !modal_open && ui.memory(|m| m.has_focus(editor_id));
    let input_res = if modal_open {
        InputOutcome::default()
    } else {
        handle_editor_input(ui, editor_id, has_focus, false, config, doc)
    };
    let scroll_to_cursor = !modal_open && (input_res.modified || input_res.cursor_moved);

    let font_id = FontId::monospace(config.editor_font_size);
    let row_height = editor_row_height(config.editor_font_size, config.line_height_multiplier);
    let total_lines = doc.len_lines().max(1);
    let mut new_editor_font_size = None;

    egui::Frame::none()
        .fill(theme.cell_bg)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0_f32;
            let cell_rect = ui.available_rect_before_wrap();
            let est_cell_height = total_lines as f32 * row_height;
            let zoom_rect = Rect::from_min_size(
                cell_rect.min,
                egui::vec2(cell_rect.width(), est_cell_height.max(row_height)),
            );
            if !modal_open {
                new_editor_font_size = apply_wheel_zoom(ui, zoom_rect, config.editor_font_size);
            }
            egui::ScrollArea::horizontal()
                .id_salt(("cell_hscroll", editor_id))
                .auto_shrink([false, true])
                .enable_scrolling(!modal_open)
                .show(ui, |ui| {
                    let _ = render_lines_block(
                        ui,
                        editor_id,
                        false,
                        modal_open,
                        doc,
                        &[],
                        &[],
                        None,
                        None,
                        None,
                        None,
                        0..total_lines,
                        &font_id,
                        row_height,
                        scroll_to_cursor,
                        false,
                        input_res.modified || input_res.cursor_moved,
                        config,
                        theme,
                        theme.cell_bg,
                        false,
                    );
                });
        });

    let editor_has_focus = !modal_open && ui.memory(|m| m.has_focus(editor_id));

    EditorOutcome {
        modified: input_res.modified,
        has_focus: editor_has_focus,
        new_editor_font_size,
        ..Default::default()
    }
}

#[derive(Default)]
struct InputOutcome {
    modified: bool,
    cursor_moved: bool,
    trigger_completion: Option<(usize, bool)>,
    dismiss_completion: bool,
    goto_definition_at: Option<usize>,
    autocomplete_action: Option<AutocompleteAction>,
    accept_completion_index: Option<usize>,
    open_find: Option<bool>,
}

fn handle_editor_input(
    ui: &mut egui::Ui,
    editor_id: Id,
    has_focus: bool,
    popup_open: bool,
    config: &EditorViewConfig,
    doc: &mut Document,
) -> InputOutcome {
    let tab_size = if config.tab_size == 2 { 2 } else { 4 };
    let mut out = InputOutcome::default();

    if !has_focus {
        return out;
    }

    ui.memory_mut(|m| {
        m.set_focus_lock_filter(
            editor_id,
            EventFilter {
                tab: true,
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: popup_open,
            },
        );
    });

    let events = ui.input(|i| i.events.clone());
    // Detect `Ctrl+Space` and folding bracket shortcuts upfront so paired `Event::Text` is ignored.
    let ctrl_space_pressed = events.iter().any(|ev| {
        matches!(
            ev,
            Event::Key {
                key: Key::Space,
                pressed: true,
                modifiers,
                ..
            } if (modifiers.command || modifiers.ctrl) && !modifiers.alt
        )
    });
    let fold_shortcut_pressed = config.show_code_folding
        && events.iter().any(|ev| {
            matches!(
                ev,
                Event::Key {
                    key: Key::OpenBracket | Key::CloseBracket,
                    pressed: true,
                    modifiers,
                    ..
                } if (modifiers.command || modifiers.ctrl) && (modifiers.shift ^ modifiers.alt)
            )
        });
    if ctrl_space_pressed {
        out.trigger_completion = Some((doc.cursor_byte(), true));
    }

    for event in events {
        match event {
            Event::Text(text) => {
                if (ctrl_space_pressed && text == " ")
                    || (fold_shortcut_pressed
                        && matches!(text.as_str(), "[" | "]" | "{" | "}"))
                {
                    continue;
                }
                let clean: String = text.chars().filter(|c| !c.is_control()).collect();
                if !clean.is_empty() {
                    let old_version = doc.version;
                    let old_cursor = doc.cursor;
                    for ch in clean.chars() {
                        if config.auto_close_pairs {
                            match ch {
                                '(' => doc.insert_opening_pair('(', ')'),
                                '[' => doc.insert_opening_pair('[', ']'),
                                '{' => doc.insert_opening_pair('{', '}'),
                                '"' | '\'' => doc.type_quote(ch),
                                ')' | ']' | '}' => doc.type_closing_pair(ch),
                                _ => doc.insert_text(&ch.to_string()),
                            }
                        } else {
                            doc.insert_text(&ch.to_string());
                        }
                    }
                    out.modified |= doc.version != old_version;
                    out.cursor_moved |= doc.cursor != old_cursor;

                    if doc.is_python() && !doc.read_only {
                        let line_idx = doc.cursor_line_col().0;
                        let line_col = doc.cursor_line_col().1;
                        let line_cow = doc.line_cow(line_idx);
                        let prefix_on_line: String = line_cow.chars().take(line_col).collect();
                        let trimmed_line = prefix_on_line.trim_start();
                        let in_import_stmt = trimmed_line.starts_with("import ")
                            || trimmed_line.starts_with("from ");

                        if clean == "." {
                            out.trigger_completion = Some((doc.cursor_byte(), false));
                        } else if clean == " "
                            && (trimmed_line == "import "
                                || trimmed_line == "from "
                                || (in_import_stmt && trimmed_line.ends_with(" import ")))
                        {
                            out.trigger_completion = Some((doc.cursor_byte(), false));
                        } else if clean.chars().all(|c| c.is_alphanumeric() || c == '_') {
                            let (prefix, after_dot) = doc.identifier_prefix_at_cursor();
                            if prefix.len() >= 2
                                || after_dot
                                || popup_open
                                || (in_import_stmt && !prefix.is_empty())
                            {
                                out.trigger_completion = Some((doc.cursor_byte(), false));
                            }
                        } else if popup_open {
                            out.dismiss_completion = true;
                        }
                    }
                }
            }
            Event::Paste(text) => {
                if !text.is_empty() {
                    doc.insert_text(&text);
                    out.modified = true;
                    out.cursor_moved = true;
                    if popup_open {
                        out.dismiss_completion = true;
                    }
                }
            }
            Event::Copy => {
                if let Some(sel) = doc.selected_text() {
                    ui.ctx().copy_text(sel);
                } else {
                    ui.ctx().copy_text(doc.current_line_text());
                }
            }
            Event::Cut => {
                if let Some(sel) = doc.selected_text() {
                    ui.ctx().copy_text(sel);
                    doc.backspace();
                    out.modified = true;
                    out.cursor_moved = true;
                    if popup_open {
                        out.dismiss_completion = true;
                    }
                } else {
                    ui.ctx().copy_text(doc.current_line_text());
                    if doc.delete_current_line() {
                        out.modified = true;
                        out.cursor_moved = true;
                    }
                }
            }
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => match key {
                Key::Space if (modifiers.command || modifiers.ctrl) && !modifiers.alt => {
                    // Already handled via `ctrl_space_pressed`.
                }
                Key::F if modifiers.command || modifiers.ctrl => {
                    out.open_find = Some(false);
                }
                Key::H if modifiers.command || modifiers.ctrl => {
                    out.open_find = Some(true);
                }
                Key::OpenBracket
                    if config.show_code_folding
                        && (modifiers.command || modifiers.ctrl)
                        && modifiers.shift
                        && !modifiers.alt =>
                {
                    if doc.fold_at_cursor() {
                        out.cursor_moved = true;
                        if popup_open {
                            out.dismiss_completion = true;
                        }
                    }
                }
                Key::CloseBracket
                    if config.show_code_folding
                        && (modifiers.command || modifiers.ctrl)
                        && modifiers.shift
                        && !modifiers.alt =>
                {
                    if doc.unfold_at_cursor() {
                        out.cursor_moved = true;
                    }
                }
                Key::OpenBracket
                    if config.show_code_folding
                        && (modifiers.command || modifiers.ctrl)
                        && modifiers.alt
                        && !modifiers.shift =>
                {
                    if doc.fold_all() {
                        out.cursor_moved = true;
                        if popup_open {
                            out.dismiss_completion = true;
                        }
                    }
                }
                Key::CloseBracket
                    if config.show_code_folding
                        && (modifiers.command || modifiers.ctrl)
                        && modifiers.alt
                        && !modifiers.shift =>
                {
                    if doc.unfold_all() {
                        out.cursor_moved = true;
                    }
                }
                Key::F12 if !modifiers.command && !modifiers.ctrl && !modifiers.alt => {
                    if doc.is_python() {
                        out.goto_definition_at = Some(doc.cursor_byte());
                    }
                }
                Key::Escape if popup_open => {
                    out.autocomplete_action = Some(AutocompleteAction::Dismiss);
                }
                Key::ArrowUp if popup_open && !modifiers.shift && !modifiers.command => {
                    out.autocomplete_action = Some(AutocompleteAction::MoveUp);
                }
                Key::ArrowDown if popup_open && !modifiers.shift && !modifiers.command => {
                    out.autocomplete_action = Some(AutocompleteAction::MoveDown);
                }
                Key::Tab if popup_open && !modifiers.shift && !modifiers.command => {
                    out.autocomplete_action = Some(AutocompleteAction::Accept);
                }
                Key::Enter if popup_open && !modifiers.shift && !modifiers.command => {
                    out.autocomplete_action = Some(AutocompleteAction::Accept);
                }
                Key::Z if (modifiers.command || modifiers.ctrl) && modifiers.shift => {
                    if doc.redo() {
                        out.modified = true;
                        out.cursor_moved = true;
                        if popup_open {
                            out.dismiss_completion = true;
                        }
                    }
                }
                Key::Z if modifiers.command || modifiers.ctrl => {
                    if doc.undo() {
                        out.modified = true;
                        out.cursor_moved = true;
                        if popup_open {
                            out.dismiss_completion = true;
                        }
                    }
                }
                Key::Y if modifiers.command || modifiers.ctrl => {
                    if doc.redo() {
                        out.modified = true;
                        out.cursor_moved = true;
                        if popup_open {
                            out.dismiss_completion = true;
                        }
                    }
                }
                Key::D if modifiers.command || modifiers.ctrl => {
                    doc.duplicate_selection_or_line();
                    out.modified = true;
                    out.cursor_moved = true;
                }
                Key::Slash if modifiers.command || modifiers.ctrl => {
                    if doc.toggle_line_comments() {
                        out.modified = true;
                        out.cursor_moved = true;
                    }
                }
                Key::A if modifiers.command || modifiers.ctrl => {
                    doc.select_all();
                    out.cursor_moved = true;
                    if popup_open {
                        out.dismiss_completion = true;
                    }
                }
                Key::ArrowUp if modifiers.alt && modifiers.shift => {
                    if doc.move_line_block(-1) {
                        out.modified = true;
                        out.cursor_moved = true;
                    }
                }
                Key::ArrowDown if modifiers.alt && modifiers.shift => {
                    if doc.move_line_block(1) {
                        out.modified = true;
                        out.cursor_moved = true;
                    }
                }
                Key::ArrowLeft if modifiers.command || modifiers.ctrl => {
                    doc.move_word_left(modifiers.shift);
                    out.cursor_moved = true;
                    if popup_open {
                        out.dismiss_completion = true;
                    }
                }
                Key::ArrowRight if modifiers.command || modifiers.ctrl => {
                    doc.move_word_right(modifiers.shift);
                    out.cursor_moved = true;
                    if popup_open {
                        out.dismiss_completion = true;
                    }
                }
                Key::ArrowLeft => {
                    doc.move_left(modifiers.shift);
                    out.cursor_moved = true;
                    if popup_open {
                        out.dismiss_completion = true;
                    }
                }
                Key::ArrowRight => {
                    doc.move_right(modifiers.shift);
                    out.cursor_moved = true;
                    if popup_open {
                        out.dismiss_completion = true;
                    }
                }
                Key::ArrowUp => {
                    doc.move_vertical(-1, modifiers.shift);
                    out.cursor_moved = true;
                }
                Key::ArrowDown => {
                    doc.move_vertical(1, modifiers.shift);
                    out.cursor_moved = true;
                }
                Key::PageUp => {
                    doc.move_vertical(-25, modifiers.shift);
                    out.cursor_moved = true;
                    if popup_open {
                        out.dismiss_completion = true;
                    }
                }
                Key::PageDown => {
                    doc.move_vertical(25, modifiers.shift);
                    out.cursor_moved = true;
                    if popup_open {
                        out.dismiss_completion = true;
                    }
                }
                Key::Home => {
                    doc.move_home(modifiers.shift);
                    out.cursor_moved = true;
                    if popup_open {
                        out.dismiss_completion = true;
                    }
                }
                Key::End => {
                    doc.move_end(modifiers.shift);
                    out.cursor_moved = true;
                    if popup_open {
                        out.dismiss_completion = true;
                    }
                }
                Key::Backspace if modifiers.command || modifiers.ctrl => {
                    if doc.delete_word_backward() {
                        out.modified = true;
                        out.cursor_moved = true;
                        if popup_open {
                            out.dismiss_completion = true;
                        }
                    }
                }
                Key::Backspace => {
                    let removed = (config.auto_close_pairs && doc.backspace_empty_pair())
                        || doc.smart_backspace_with_tab_size(tab_size);
                    if removed {
                        out.modified = true;
                        out.cursor_moved = true;
                        if popup_open && doc.is_python() {
                            let (prefix, after_dot) = doc.identifier_prefix_at_cursor();
                            if prefix.len() >= 2 || after_dot || popup_open {
                                out.trigger_completion = Some((doc.cursor_byte(), false));
                            } else {
                                out.dismiss_completion = true;
                            }
                        }
                    }
                }
                Key::Delete if modifiers.command || modifiers.ctrl => {
                    if doc.delete_word_forward() {
                        out.modified = true;
                        out.cursor_moved = true;
                        if popup_open {
                            out.dismiss_completion = true;
                        }
                    }
                }
                Key::Delete => {
                    if doc.delete_forward() {
                        out.modified = true;
                        out.cursor_moved = true;
                        if popup_open {
                            out.dismiss_completion = true;
                        }
                    }
                }
                Key::Enter => {
                    if !(config.auto_close_pairs
                        && doc.insert_newline_inside_pair_with_tab_size(tab_size))
                    {
                        doc.insert_newline_auto_indent_with_tab_size(tab_size);
                    }
                    out.modified = true;
                    out.cursor_moved = true;
                }
                Key::Tab if modifiers.shift => {
                    if doc.indent_lines_with_tab_size(true, tab_size) {
                        out.modified = true;
                        out.cursor_moved = true;
                    }
                }
                Key::Tab => {
                    if doc.selection_spans_multiple_lines() {
                        if doc.indent_lines_with_tab_size(false, tab_size) {
                            out.modified = true;
                            out.cursor_moved = true;
                        }
                    } else {
                        let spaces = " ".repeat(tab_size);
                        doc.insert_text(&spaces);
                        out.modified = true;
                        out.cursor_moved = true;
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    out
}

#[derive(Default)]
struct FindBarOutcome {
    modified: bool,
    cursor_moved: bool,
}

fn show_find_bar(
    ctx: &egui::Context,
    find_bar: &mut Option<FindBarState>,
    doc: &mut Document,
    editor_id: Id,
    editor_rect: Rect,
    theme: &IdeTheme,
) -> FindBarOutcome {
    let Some(state) = find_bar.as_mut() else {
        return FindBarOutcome::default();
    };

    let mut outcome = FindBarOutcome::default();
    let mut close = false;
    let mut navigate = 0_isize;
    let mut replace_one = false;
    let mut replace_all = false;
    let mut bar_has_focus = false;
    let max_x = (editor_rect.right() - 382.0_f32).max(editor_rect.left() + 8.0_f32);
    let pos = Pos2::new(max_x, editor_rect.top() + 6.0_f32);

    egui::Area::new(Id::new(("pyrust_find_bar", state.doc_id)))
        .order(Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(theme.card_bg)
                .stroke(Stroke::new(1.0_f32, theme.border))
                .rounding(Rounding::same(4.0_f32))
                .inner_margin(egui::Margin::same(6.0_f32))
                .show(ui, |ui| {
                    ui.set_min_width(360.0_f32);
                    ui.horizontal(|ui| {
                        ui.label("Find");
                        let query = ui.add(
                            egui::TextEdit::singleline(&mut state.query)
                                .desired_width(170.0_f32)
                                .hint_text("Find in file"),
                        );
                        if state.focus_query {
                            query.request_focus();
                            state.focus_query = false;
                        }
                        bar_has_focus |= query.has_focus();
                        if ui.small_button("Prev").clicked() {
                            navigate = -1;
                        }
                        if ui.small_button("Next").clicked() {
                            navigate = 1;
                        }
                        let count = if state.matches.is_empty() {
                            "0 / 0".to_owned()
                        } else {
                            format!("{} / {}", state.current + 1, state.matches.len())
                        };
                        ui.label(egui::RichText::new(count).small().weak());
                        if ui.selectable_label(state.case_sensitive, "Aa").clicked() {
                            state.case_sensitive = !state.case_sensitive;
                        }
                        if ui.small_button("Replace").clicked() {
                            state.replace_open = !state.replace_open;
                        }
                        if close_icon_button_compact(ui, "Close Find bar (Esc)", theme).clicked() {
                            close = true;
                        }
                        if query.has_focus() {
                            let (escape, enter, shift_enter, f3, shift_f3, ctrl_h) =
                                ui.input(|i| {
                                    (
                                        i.key_pressed(Key::Escape),
                                        i.key_pressed(Key::Enter),
                                        i.key_pressed(Key::Enter) && i.modifiers.shift,
                                        i.key_pressed(Key::F3),
                                        i.key_pressed(Key::F3) && i.modifiers.shift,
                                        i.key_pressed(Key::H)
                                            && (i.modifiers.command || i.modifiers.ctrl),
                                    )
                                });
                            close |= escape;
                            if shift_enter || shift_f3 {
                                navigate = -1;
                            } else if enter || f3 {
                                navigate = 1;
                            }
                            if ctrl_h {
                                state.replace_open = true;
                            }
                        }
                    });
                    if state.replace_open {
                        ui.horizontal(|ui| {
                            ui.label("With");
                            let replace_field = ui.add(
                                egui::TextEdit::singleline(&mut state.replacement)
                                    .desired_width(170.0_f32)
                                    .hint_text("Replacement"),
                            );
                            bar_has_focus |= replace_field.has_focus();
                            if ui.small_button("Replace").clicked() {
                                replace_one = true;
                            }
                            if ui.small_button("Replace all").clicked() {
                                replace_all = true;
                            }
                        });
                    }
                });
        });

    if bar_has_focus && ctx.input(|i| i.key_pressed(Key::Escape)) {
        close = true;
    }
    let refreshed = state.refresh(doc);
    outcome.cursor_moved = refreshed;
    if navigate != 0 && !state.matches.is_empty() {
        if navigate < 0 {
            state.current = if state.current == 0 {
                state.matches.len() - 1
            } else {
                state.current - 1
            };
        } else {
            state.current = (state.current + 1) % state.matches.len();
        }
        if let Some(range) = state.matches.get(state.current).cloned() {
            let line = doc.char_to_line_col(range.start).0;
            doc.unfold_containing(line);
            doc.select_char_range(range);
            outcome.cursor_moved = true;
        }
    }
    if replace_all {
        let count = doc.replace_all_matches(&state.matches, &state.replacement);
        outcome.modified = count > 0;
    } else if replace_one {
        if let Some(range) = state.matches.get(state.current).cloned() {
            doc.replace_char_range(range, &state.replacement);
            outcome.modified = true;
        }
    }
    if outcome.modified {
        state.computed_version = u64::MAX;
        outcome.cursor_moved |= state.refresh(doc);
    }
    if close {
        *find_bar = None;
        ctx.memory_mut(|memory| memory.request_focus(editor_id));
    }
    outcome
}

struct LineLayout {
    line_idx: usize,
    line_start_char: usize,
    line_len_chars: usize,
    indent_columns: usize,
    is_blank: bool,
    galley: Option<Arc<Galley>>,
}

impl LineLayout {
    fn text(&self) -> &str {
        self.galley.as_deref().map_or("", |g| g.text())
    }

    fn x_for_col(&self, col: usize, text_x: f32) -> f32 {
        match &self.galley {
            Some(galley) => {
                let clamped = col.min(self.line_len_chars);
                text_x + galley.pos_from_ccursor(CCursor::new(clamped)).min.x
            }
            None => text_x,
        }
    }

    fn col_for_x(&self, x: f32, text_x: f32) -> usize {
        match &self.galley {
            Some(galley) => {
                let local_x = x - text_x;
                let local_y = galley.size().y * 0.5_f32;
                galley
                    .cursor_from_pos(egui::vec2(local_x, local_y))
                    .ccursor
                    .index
                    .min(self.line_len_chars)
            }
            None => 0,
        }
    }
}

struct RenderResult {
    caret_anchor_pos: Option<Pos2>,
    gutter_width: f32,
    goto_definition_at: Option<usize>,
    dismiss_completion: bool,
    toggle_breakpoint_line: Option<usize>,
}

#[allow(clippy::too_many_arguments)]
fn render_lines_block(
    ui: &mut egui::Ui,
    editor_id: Id,
    popup_open: bool,
    input_blocked: bool,
    doc: &mut Document,
    diagnostics: &[Diagnostic],
    gutter_marks: &[GutterDiffMark],
    breakpoints: Option<&BTreeSet<usize>>,
    paused_line: Option<usize>,
    find_state: Option<&FindBarState>,
    ac_token_start: Option<(usize, usize)>,
    row_range: Range<usize>,
    font_id: &FontId,
    row_height: f32,
    scroll_to_cursor: bool,
    center_scroll: bool,
    input_activity: bool,
    config: &EditorViewConfig,
    theme: &IdeTheme,
    bg_color: Color32,
    extend_to_viewport: bool,
) -> RenderResult {
    let tab_size = if config.tab_size == 2 { 2 } else { 4 };
    let total_lines = doc.len_lines().max(1);
    let use_folding = extend_to_viewport && config.show_code_folding && doc.is_python();
    let visible_line_count = if use_folding {
        doc.folds.visible_line_count(total_lines)
    } else {
        total_lines
    };
    let space_width = measure_space_width(ui, font_id);
    let gutter_width = compute_gutter_width(ui, font_id, total_lines, space_width, use_folding);
    let font_row_height = ui.fonts(|f| f.row_height(font_id));
    let ppp = ui.ctx().pixels_per_point();

    // Map visible row range to real doc lines (preserving viewport virtualization with folds).
    let doc_lines: Vec<usize> = if use_folding {
        doc.folds
            .visible_doc_lines_in_range(row_range.clone(), total_lines)
    } else {
        row_range
            .clone()
            .filter(|&l| l < total_lines)
            .collect()
    };

    // Highlight ONLY the visible lines (splitting by contiguous runs if a huge fold sits in between).
    let line_styles_list = highlight_visible_lines(doc, &doc_lines);

    let mut layouts = Vec::with_capacity(doc_lines.len());
    let mut max_line_width = 0.0_f32;
    for (idx, &line_idx) in doc_lines.iter().enumerate() {
        let line_start_char = doc.line_col_to_char(line_idx, 0);
        let line_len_chars = doc.line_len_chars_no_newline(line_idx);
        let line_cow = doc.line_cow(line_idx);
        let line_text = line_cow.as_ref();
        let is_blank = line_text.trim().is_empty();
        let indent_columns = if is_blank {
            0
        } else {
            leading_indent_columns(line_text)
        };

        let (galley, width) = if line_text.is_empty() {
            (None, 0.0_f32)
        } else {
            let line_styles = line_styles_list.get(idx).map(Vec::as_slice).unwrap_or(&[]);
            let job = build_highlighted_line(line_text, line_styles, font_id, theme);
            let g = ui.fonts(|f| f.layout_job(job));
            let w = g
                .pos_from_ccursor(CCursor::new(line_len_chars))
                .min
                .x
                .max(g.size().x);
            (Some(g), w)
        };

        if width > max_line_width {
            max_line_width = width;
        }

        layouts.push(LineLayout {
            line_idx,
            line_start_char,
            line_len_chars,
            indent_columns,
            is_blank,
            galley,
        });
    }

    // Fill blank line indent columns smoothly inside indented blocks.
    for layout in &mut layouts {
        if layout.is_blank {
            layout.indent_columns = effective_blank_indent(doc, layout.line_idx, total_lines);
        }
    }

    let pill_font = FontId::monospace((font_id.size * 0.78_f32).clamp(9.5_f32, 12.0_f32));
    let pill_w = (pill_font.size * 3.0_f32).max(28.0_f32);
    let pill_h = (row_height - 5.0_f32).clamp(12.0_f32, 20.0_f32);
    let extra_pill_pad = if use_folding { pill_w + 14.0_f32 } else { 0.0_f32 };

    let block_width = ui
        .available_width()
        .max(gutter_width + TEXT_LEFT_PAD + max_line_width + extra_pill_pad + 32.0_f32);
    let block_height = (row_range.len().max(1) as f32 * row_height).max(row_height);

    let (_, rect) = ui.allocate_space(egui::vec2(block_width, block_height));
    let scroll_clip = ui.clip_rect();
    let text_x = rect.left() + gutter_width + TEXT_LEFT_PAD;

    // Non-overlapping gutter sub-zones (left to right):
    // Zone 1: Breakpoints | Zone 2: Line numbers | Zone 3: Fold chevrons | Zone 4: Git diff bar
    let bp_zone_right = rect.left() + BREAKPOINT_ZONE_WIDTH;
    let fold_zone_right = rect.left() + gutter_width - GIT_BAR_ZONE_WIDTH;
    let fold_zone_left = if use_folding {
        fold_zone_right - FOLD_ZONE_WIDTH
    } else {
        fold_zone_right
    };
    let line_num_right_x = fold_zone_left - 4.0_f32;

    // Precompute inline collapsed `"..."` pill rects for visible collapsed headers.
    let collapsed_pills: Vec<(usize, usize, Rect, bool, bool)> = if use_folding {
        layouts
            .iter()
            .enumerate()
            .filter_map(|(i, layout)| {
                let range = doc.folds.range_at(layout.line_idx)?;
                if !doc.folds.is_collapsed(layout.line_idx) {
                    return None;
                }
                let hidden_count = range.end_line.saturating_sub(range.start_line);
                let text_end_x = layout
                    .galley
                    .as_ref()
                    .map_or(text_x, |g| text_x + g.rect.max.x);
                let line_center_y = rect.top() + i as f32 * row_height + row_height * 0.5_f32;
                let pill_rect = Rect::from_center_size(
                    Pos2::new(text_end_x + 6.0_f32 + pill_w * 0.5_f32, line_center_y),
                    egui::vec2(pill_w, pill_h),
                );
                let hidden_has_bp = breakpoints.is_some_and(|set| {
                    set.range((range.start_line + 2)..=(range.end_line + 1))
                        .next()
                        .is_some()
                });
                let hidden_has_diag = diagnostics.iter().any(|d| {
                    let dl = d.line as usize;
                    dl > range.start_line && dl <= range.end_line
                });
                Some((
                    layout.line_idx,
                    hidden_count,
                    pill_rect,
                    hidden_has_bp,
                    hidden_has_diag,
                ))
            })
            .collect()
    } else {
        Vec::new()
    };

    // Extend interactive click area below the last line when the file is shorter than the viewport.
    let interact_rect = if extend_to_viewport {
        Rect::from_min_max(
            rect.min,
            Pos2::new(
                rect.right().max(scroll_clip.right()),
                rect.bottom().max(scroll_clip.bottom()),
            ),
        )
    } else {
        rect
    };

    // Keep the focus ID attached to the actual editor interaction; drop pointer sensing when a modal is open.
    let sense = if input_blocked {
        Sense::hover()
    } else {
        Sense::click_and_drag()
    };
    let response = ui.interact(interact_rect, editor_id, sense);

    if !input_blocked {
        let ctrl_held = ui.input(|i| i.modifiers.command || i.modifiers.ctrl);
        if response.hovered() {
            if ctrl_held && doc.is_python() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            } else {
                ui.ctx().set_cursor_icon(CursorIcon::Text);
            }
        }
    }

    let pos_to_line_col = |pos: Pos2, doc: &Document| -> (usize, usize) {
        let rel_y = pos.y - rect.top();
        if rel_y < 0.0_f32 {
            let line = layouts.first().map_or(0, |l| l.line_idx);
            let col = layouts
                .first()
                .map_or(0, |l| l.col_for_x(pos.x, text_x));
            return (line, col);
        }
        let rel_row = (rel_y / row_height).floor() as usize;
        if rel_row >= layouts.len() {
            let last_visible_line = if use_folding {
                doc.folds
                    .visual_to_doc_line(visible_line_count.saturating_sub(1), total_lines)
            } else {
                total_lines.saturating_sub(1)
            };
            // Clicking in empty space below the last line jumps to the end of the last visible line.
            if row_range.end >= visible_line_count {
                return (
                    last_visible_line,
                    doc.line_len_chars_no_newline(last_visible_line),
                );
            }
            let clamped_line = layouts.last().map_or(last_visible_line, |l| l.line_idx);
            let col = layouts
                .last()
                .map_or(0, |l| l.col_for_x(pos.x, text_x));
            return (clamped_line, col);
        }
        let layout = &layouts[rel_row];
        (layout.line_idx, layout.col_for_x(pos.x, text_x))
    };

    let mut result = RenderResult {
        caret_anchor_pos: None,
        gutter_width,
        goto_definition_at: None,
        dismiss_completion: false,
        toggle_breakpoint_line: None,
    };

    let gutter_hit_rect = Rect::from_min_max(
        rect.min,
        Pos2::new(rect.left() + gutter_width, rect.bottom()),
    );
    let hover_pos = ui.input(|i| i.pointer.hover_pos());
    let hover_in_gutter = extend_to_viewport
        && !input_blocked
        && hover_pos.is_some_and(|p| gutter_hit_rect.contains(p));
    let hover_in_bp_zone = extend_to_viewport
        && !input_blocked
        && hover_pos.is_some_and(|p| {
            p.x >= rect.left() && p.x < bp_zone_right && p.y >= rect.top() && p.y < rect.bottom()
        });
    let hover_in_fold_zone = use_folding
        && !input_blocked
        && hover_pos.is_some_and(|p| {
            p.x >= fold_zone_left
                && p.x < fold_zone_right
                && p.y >= rect.top()
                && p.y < rect.bottom()
                && layouts
                    .get(((p.y - rect.top()) / row_height).floor() as usize)
                    .is_some_and(|l| doc.folds.range_at(l.line_idx).is_some())
        });
    let hovered_pill_line = if !input_blocked {
        hover_pos.and_then(|hp| {
            collapsed_pills
                .iter()
                .find(|(_, _, pr, _, _)| pr.contains(hp))
                .map(|&(line_idx, _, _, _, _)| line_idx)
        })
    } else {
        None
    };

    if hover_in_bp_zone || hover_in_fold_zone || hovered_pill_line.is_some() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let mut pointer_activity = false;
    let interact_pos = ui.input(|i| i.pointer.interact_pos());
    let primary_pressed = ui.input(|i| i.pointer.primary_pressed());
    let press_origin = ui.input(|i| i.pointer.press_origin());

    let pill_primary_press = if !input_blocked && response.hovered() && primary_pressed {
        interact_pos.and_then(|pos| {
            collapsed_pills
                .iter()
                .find(|(_, _, pr, _, _)| pr.contains(pos))
                .map(|&(line_idx, _, _, _, _)| line_idx)
        })
    } else {
        None
    };
    let fold_primary_press = if use_folding && !input_blocked && response.hovered() && primary_pressed
    {
        interact_pos.and_then(|pos| {
            if pos.x >= fold_zone_left
                && pos.x < fold_zone_right
                && pos.y >= rect.top()
                && pos.y < rect.bottom()
            {
                let rel_row = ((pos.y - rect.top()) / row_height).floor() as usize;
                layouts
                    .get(rel_row)
                    .map(|l| l.line_idx)
                    .filter(|&dl| doc.folds.range_at(dl).is_some())
            } else {
                None
            }
        })
    } else {
        None
    };
    let bp_primary_press = extend_to_viewport
        && !input_blocked
        && response.hovered()
        && primary_pressed
        && interact_pos.is_some_and(|p| {
            p.x >= rect.left() && p.x < bp_zone_right && p.y >= rect.top() && p.y < rect.bottom()
        });
    let gutter_any_press = extend_to_viewport
        && !input_blocked
        && primary_pressed
        && interact_pos.is_some_and(|p| gutter_hit_rect.contains(p));
    let drag_started_on_pill = press_origin.is_some_and(|orig| {
        collapsed_pills.iter().any(|(_, _, pr, _, _)| pr.contains(orig))
    });

    if let Some(fold_line) = pill_primary_press.or(fold_primary_press) {
        doc.toggle_fold(fold_line);
        ui.memory_mut(|m| {
            if !m.has_focus(editor_id) {
                m.request_focus(editor_id);
            }
        });
        pointer_activity = true;
    } else if bp_primary_press {
        if let Some(pos) = interact_pos {
            let rel_row = ((pos.y - rect.top()) / row_height).floor() as usize;
            if let Some(layout) = layouts.get(rel_row) {
                result.toggle_breakpoint_line = Some(layout.line_idx + 1);
            }
        }
    } else if gutter_any_press {
        // Ignore clicks on line numbers / git bars so they don't start text selection or toggle BPs.
    } else if !input_blocked && response.triple_clicked() {
        ui.memory_mut(|m| {
            if !m.has_focus(editor_id) {
                m.request_focus(editor_id);
            }
        });
        if let Some(pos) = interact_pos {
            let (line, _) = pos_to_line_col(pos, doc);
            doc.select_line_at(line);
            pointer_activity = true;
        }
    } else if !input_blocked && response.double_clicked() {
        ui.memory_mut(|m| {
            if !m.has_focus(editor_id) {
                m.request_focus(editor_id);
            }
        });
        if let Some(pos) = interact_pos {
            let (line, col) = pos_to_line_col(pos, doc);
            doc.select_word_at(line, col);
            pointer_activity = true;
        }
    } else if !input_blocked && response.hovered() && primary_pressed {
        ui.memory_mut(|m| {
            if !m.has_focus(editor_id) {
                m.request_focus(editor_id);
            }
        });
        if let Some(pos) = interact_pos {
            let (line, col) = pos_to_line_col(pos, doc);
            let (shift, cmd) =
                ui.input(|i| (i.modifiers.shift, i.modifiers.command || i.modifiers.ctrl));
            doc.set_cursor_line_col(line, col, shift && !cmd);
            pointer_activity = true;
            if popup_open {
                result.dismiss_completion = true;
            }
            if cmd && !shift && doc.is_python() {
                result.goto_definition_at = Some(doc.cursor_byte());
            }
        }
    } else if !input_blocked
        && response.dragged_by(PointerButton::Primary)
        && !press_origin.is_some_and(|p| extend_to_viewport && gutter_hit_rect.contains(p))
        && !drag_started_on_pill
    {
        if let Some(pos) = interact_pos {
            let (line, col) = pos_to_line_col(pos, doc);
            doc.set_cursor_line_col(line, col, true);
            pointer_activity = true;
        }
        // Auto-scroll smoothly when dragging a selection past the viewport edges.
        if extend_to_viewport {
            if let Some(pos) = ui.input(|i| i.pointer.latest_pos()) {
                let mut delta = egui::Vec2::ZERO;
                if pos.y < scroll_clip.top() + DRAG_SCROLL_EDGE_MARGIN && row_range.start > 0 {
                    let over = (scroll_clip.top() + DRAG_SCROLL_EDGE_MARGIN - pos.y).min(120.0_f32);
                    delta.y = (over * 0.35_f32).max(4.0_f32);
                } else if pos.y > scroll_clip.bottom() - DRAG_SCROLL_EDGE_MARGIN
                    && row_range.end < visible_line_count
                {
                    let over =
                        (pos.y - (scroll_clip.bottom() - DRAG_SCROLL_EDGE_MARGIN)).min(120.0_f32);
                    delta.y = -(over * 0.35_f32).max(4.0_f32);
                }
                let left_edge = scroll_clip.left() + gutter_width + 16.0_f32;
                if pos.x < left_edge && rect.left() < scroll_clip.left() {
                    let over = (left_edge - pos.x).min(120.0_f32);
                    delta.x = (over * 0.35_f32).max(4.0_f32);
                } else if pos.x > scroll_clip.right() - DRAG_SCROLL_EDGE_MARGIN
                    && rect.right() > scroll_clip.right()
                {
                    let over =
                        (pos.x - (scroll_clip.right() - DRAG_SCROLL_EDGE_MARGIN)).min(120.0_f32);
                    delta.x = -(over * 0.35_f32).max(4.0_f32);
                }
                if delta != egui::Vec2::ZERO {
                    ui.scroll_with_delta_animation(delta, egui::style::ScrollAnimation::none());
                    ui.ctx().request_repaint_after(Duration::from_millis(16));
                }
            }
        }
    }

    let effective_has_focus = !input_blocked && ui.memory(|m| m.has_focus(editor_id));
    let window_focused = ui.input(|i| i.focused);
    let caret_color = update_caret_blink(
        ui.ctx(),
        editor_id,
        effective_has_focus,
        window_focused,
        config.caret_blink,
        theme,
        doc,
        input_activity || pointer_activity,
    );

    let (cursor_line, cursor_col) = doc.cursor_line_col();
    if scroll_to_cursor {
        let cursor_visual = if use_folding {
            doc.folds.doc_to_visual_line(cursor_line)
        } else {
            cursor_line
        };
        let origin_y = rect.top() - (row_range.start as f32 * row_height);
        let cursor_y = origin_y + cursor_visual as f32 * row_height;
        let cursor_x = layouts
            .iter()
            .find(|l| l.line_idx == cursor_line)
            .map_or_else(
                || text_x + cursor_col as f32 * space_width,
                |l| l.x_for_col(cursor_col, text_x),
            );
        let target = Rect::from_min_size(
            Pos2::new((cursor_x - space_width * 2.0_f32).max(rect.left()), cursor_y),
            egui::vec2(space_width * 6.0_f32, row_height),
        );
        let align = center_scroll.then_some(egui::Align::Center);
        ui.scroll_to_rect(target, align);
    }

    let selection = doc
        .selection_range()
        .map(|r| (doc.char_to_line_col(r.start), doc.char_to_line_col(r.end)));

    let identifier = if config.show_occurrence_highlights && selection.is_none() {
        doc.identifier_at_cursor().map(|(name, _)| name)
    } else {
        None
    };
    let bracket_pair = if selection.is_none() {
        doc.matching_bracket_at_cursor()
    } else {
        None
    };
    let active_indent_guide = if config.show_indent_guides {
        compute_active_indent_guide(doc, cursor_line, total_lines, tab_size)
    } else {
        None
    };

    // Collect visible identifier occurrences upfront so we skip highlighting single occurrences.
    let mut visible_occurrences: Vec<(usize, usize, usize)> = Vec::new();
    if let Some(name) = identifier.as_deref() {
        for (i, layout) in layouts.iter().enumerate() {
            let line_text = layout.text();
            if line_text.is_empty() {
                continue;
            }
            let mut search_from = 0;
            while search_from < line_text.len() {
                let Some(relative) = line_text[search_from..].find(name) else {
                    break;
                };
                let byte_start = search_from + relative;
                let byte_end = byte_start + name.len();
                let left_ok = line_text[..byte_start]
                    .chars()
                    .next_back()
                    .is_none_or(|ch| !is_identifier_char(ch));
                let right_ok = line_text[byte_end..]
                    .chars()
                    .next()
                    .is_none_or(|ch| !is_identifier_char(ch));
                if left_ok && right_ok {
                    let from_col = line_text[..byte_start].chars().count();
                    let to_col = from_col + name.chars().count();
                    visible_occurrences.push((i, from_col, to_col));
                }
                search_from = byte_end.max(byte_start + 1);
            }
        }
    }
    let show_occurrences = visible_occurrences.len() >= 2;
    let mut occ_cursor = 0usize;

    let paint_clip = if extend_to_viewport {
        scroll_clip
    } else {
        rect.intersect(scroll_clip)
    };
    let painter = ui.painter_at(paint_clip);

    let (fill_top, fill_bottom) = if extend_to_viewport {
        (rect.top().min(scroll_clip.top()), rect.bottom().max(scroll_clip.bottom()))
    } else {
        (rect.top(), rect.bottom())
    };
    let line_bg_right = if extend_to_viewport {
        rect.right().max(scroll_clip.right())
    } else {
        rect.right()
    };

    // Paint full-viewport editor background, gutter background, and divider.
    if extend_to_viewport {
        painter.rect_filled(paint_clip, Rounding::ZERO, bg_color);
    }
    let gutter_rect = Rect::from_min_max(
        Pos2::new(rect.left(), fill_top),
        Pos2::new(rect.left() + gutter_width, fill_bottom),
    );
    painter.rect_filled(gutter_rect, Rounding::ZERO, theme.gutter_bg);

    // Paint full-width active line highlight across BOTH the gutter and the code area.
    if effective_has_focus {
        if let Some(rel_idx) = layouts.iter().position(|l| l.line_idx == cursor_line) {
            let active_y = rect.top() + rel_idx as f32 * row_height;
            let active_rect = Rect::from_min_max(
                Pos2::new(rect.left(), active_y),
                Pos2::new(line_bg_right, active_y + row_height),
            );
            painter.rect_filled(active_rect, Rounding::ZERO, theme.active_line_bg);
        }
    }

    // Paint paused debugger execution line highlight across both gutter and code.
    if let Some(pline) = paused_line {
        let pline_idx = pline.saturating_sub(1);
        if let Some(rel_idx) = layouts.iter().position(|l| l.line_idx == pline_idx) {
            let py = rect.top() + rel_idx as f32 * row_height;
            let paused_rect = Rect::from_min_max(
                Pos2::new(rect.left(), py),
                Pos2::new(line_bg_right, py + row_height),
            );
            painter.rect_filled(paused_rect, Rounding::ZERO, theme.debug_paused_bg);
        }
    }

    let divider_x = snap_to_pixel_center(rect.left() + gutter_width, ppp);
    painter.line_segment(
        [Pos2::new(divider_x, fill_top), Pos2::new(divider_x, fill_bottom)],
        Stroke::new(1.0_f32, theme.gutter_divider),
    );

    let mut hovered_diag: Option<&Diagnostic> = None;
    let mut hovered_fold_tooltip: Option<String> = None;
    let caret_height = (font_id.size * 1.25_f32).clamp(12.0_f32, row_height - 2.0_f32);

    for (i, layout) in layouts.iter().enumerate() {
        let line_idx = layout.line_idx;
        let y = rect.top() + i as f32 * row_height;
        let text_y = y + (row_height - font_row_height) * 0.5_f32;
        let line_center_y = y + row_height * 0.5_f32;

        // Subtle indent guides positioned under the first space of each indent level.
        if config.show_indent_guides {
            let guide_levels = layout.indent_columns / tab_size;
            for level in 1..=guide_levels {
                let col = (level - 1) * tab_size;
                let raw_x = text_x + col as f32 * space_width;
                let x = snap_to_pixel_center(raw_x, ppp);
                let is_active = active_indent_guide
                    .is_some_and(|(lvl, start, end)| lvl == level && line_idx >= start && line_idx <= end);
                let color = if is_active {
                    theme.indent_guide_active
                } else {
                    theme.indent_guide
                };
                painter.line_segment(
                    [Pos2::new(x, y), Pos2::new(x, y + row_height)],
                    Stroke::new(1.0_f32, color),
                );
            }
        }

        // Exact Galley-aligned selection background.
        if let Some(((s_line, s_col), (e_line, e_col))) = selection {
            if line_idx >= s_line && line_idx <= e_line {
                let from_col = if line_idx == s_line { s_col } else { 0 };
                let to_col = if line_idx == e_line {
                    e_col
                } else {
                    layout.line_len_chars
                };
                let x0 = layout.x_for_col(from_col, text_x);
                let mut x1 = layout.x_for_col(to_col, text_x);
                if line_idx < e_line {
                    x1 += space_width * 0.75_f32;
                }
                if x1 > x0 {
                    painter.rect_filled(
                        Rect::from_min_max(Pos2::new(x0, y), Pos2::new(x1, y + row_height)),
                        Rounding::ZERO,
                        theme.selection_bg,
                    );
                }
            }
        }

        // Exact Galley-aligned Find/Replace match highlights.
        if let Some(find) = find_state {
            let line_start_char = layout.line_start_char;
            let line_end_char = line_start_char + layout.line_len_chars;
            let first = find
                .matches
                .partition_point(|range| range.end <= line_start_char);
            for (match_idx, range) in find.matches.iter().enumerate().skip(first) {
                if range.start >= line_end_char {
                    break;
                }
                let from = range.start.max(line_start_char);
                let to = range.end.min(line_end_char);
                if to <= from {
                    continue;
                }
                let x0 = layout.x_for_col(from - line_start_char, text_x);
                let x1 = layout.x_for_col(to - line_start_char, text_x);
                let color = if match_idx == find.current {
                    Color32::from_rgba_unmultiplied(209, 157, 48, 108)
                } else {
                    Color32::from_rgba_unmultiplied(206, 177, 80, 52)
                };
                painter.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(x0, y + 2.0_f32),
                        Pos2::new(x1, y + row_height - 2.0_f32),
                    ),
                    Rounding::same(2.0_f32),
                    color,
                );
            }
        }

        // Subtle muted identifier occurrence highlights (only when >= 2 occurrences are visible).
        if show_occurrences {
            while occ_cursor < visible_occurrences.len() && visible_occurrences[occ_cursor].0 == i {
                let (_, from_col, to_col) = visible_occurrences[occ_cursor];
                occ_cursor += 1;
                let x0 = layout.x_for_col(from_col, text_x);
                let x1 = layout.x_for_col(to_col, text_x);
                let occ_rect = Rect::from_min_max(
                    Pos2::new(x0, y + 2.0_f32),
                    Pos2::new(x1, y + row_height - 2.0_f32),
                );
                painter.rect_filled(occ_rect, Rounding::same(2.0_f32), theme.occurrence_bg);
                painter.rect_stroke(
                    occ_rect,
                    Rounding::same(2.0_f32),
                    Stroke::new(1.0_f32, theme.occurrence_stroke),
                );
            }
        }

        // Crisp subtle matching bracket box aligned via Galley.
        if let Some((left, right)) = bracket_pair {
            for bracket_char in [left, right] {
                let (bracket_line, col) = doc.char_to_line_col(bracket_char);
                if bracket_line == line_idx {
                    let x0 = layout.x_for_col(col, text_x);
                    let x1 = layout.x_for_col(col + 1, text_x).max(x0 + space_width);
                    let bracket_rect = Rect::from_min_max(
                        Pos2::new(x0, y + 2.0_f32),
                        Pos2::new(x1, y + row_height - 2.0_f32),
                    );
                    painter.rect_filled(bracket_rect, Rounding::same(2.0_f32), theme.bracket_bg);
                    painter.rect_stroke(
                        bracket_rect,
                        Rounding::same(2.0_f32),
                        Stroke::new(1.0_f32, theme.bracket_stroke),
                    );
                }
            }
        }

        // Vertically centered gutter line number (Zone 2).
        let num_color = if effective_has_focus && line_idx == cursor_line {
            theme.active_line_num
        } else {
            theme.inactive_line_num
        };
        painter.text(
            Pos2::new(line_num_right_x, line_center_y),
            egui::Align2::RIGHT_CENTER,
            format!("{}", line_idx + 1),
            font_id.clone(),
            num_color,
        );

        // Debugger breakpoint dot, hover preview dot & paused execution arrow (Zone 1).
        let line_no_1 = line_idx + 1;
        let bp_center = Pos2::new(rect.left() + BREAKPOINT_ZONE_WIDTH * 0.55_f32, line_center_y);
        let has_bp = breakpoints.is_some_and(|set| set.contains(&line_no_1));
        if has_bp {
            painter.circle_filled(bp_center, 4.5_f32, theme.breakpoint_dot);
        } else if extend_to_viewport
            && !input_blocked
            && hover_pos.is_some_and(|hp| {
                hp.x >= rect.left()
                    && hp.x < bp_zone_right
                    && hp.y >= y
                    && hp.y < y + row_height
            })
        {
            painter.circle_filled(
                bp_center,
                4.0_f32,
                Color32::from_rgba_unmultiplied(
                    theme.breakpoint_dot.r(),
                    theme.breakpoint_dot.g(),
                    theme.breakpoint_dot.b(),
                    95,
                ),
            );
        }
        if paused_line == Some(line_no_1) {
            let tip = Pos2::new(bp_center.x + 4.5_f32, bp_center.y);
            let top_l = Pos2::new(bp_center.x - 3.5_f32, bp_center.y - 4.0_f32);
            let bot_l = Pos2::new(bp_center.x - 3.5_f32, bp_center.y + 4.0_f32);
            painter.add(egui::Shape::convex_polygon(
                vec![top_l, tip, bot_l],
                theme.debug_arrow,
                Stroke::new(0.8_f32, Color32::from_rgb(80, 60, 12)),
            ));
        }

        // Vector fold chevron (Zone 3): always visible when collapsed, soft when expanded (brightens on hover).
        if use_folding && doc.folds.range_at(line_idx).is_some() {
            let collapsed = doc.folds.is_collapsed(line_idx);
            let chevron_hovered = !input_blocked
                && hover_pos.is_some_and(|hp| {
                    hp.x >= fold_zone_left
                        && hp.x < fold_zone_right
                        && hp.y >= y
                        && hp.y < y + row_height
                });
            let color = if chevron_hovered {
                theme.fold_chevron_hover
            } else if collapsed {
                theme.fold_chevron_hover
            } else if hover_in_gutter {
                theme.fold_chevron_hover
            } else {
                Color32::from_rgba_unmultiplied(
                    theme.fold_chevron.r(),
                    theme.fold_chevron.g(),
                    theme.fold_chevron.b(),
                    165,
                )
            };
            let cx = (fold_zone_left + fold_zone_right) * 0.5_f32;
            let cy = line_center_y;
            let stroke = Stroke::new(1.3_f32, color);
            if collapsed {
                let p0 = Pos2::new(cx - 1.8_f32, cy - 3.4_f32);
                let p1 = Pos2::new(cx + 2.2_f32, cy);
                let p2 = Pos2::new(cx - 1.8_f32, cy + 3.4_f32);
                painter.line_segment([p0, p1], stroke);
                painter.line_segment([p1, p2], stroke);
            } else {
                let p0 = Pos2::new(cx - 3.4_f32, cy - 1.8_f32);
                let p1 = Pos2::new(cx, cy + 2.2_f32);
                let p2 = Pos2::new(cx + 3.4_f32, cy - 1.8_f32);
                painter.line_segment([p0, p1], stroke);
                painter.line_segment([p1, p2], stroke);
            }
        }

        // Git gutter diff markers on the right edge of the gutter (virtualized to `row_range`).
        if config.show_gutter_git_diff && !gutter_marks.is_empty() {
            let bar_left = divider_x - 4.0_f32;
            let bar_right = divider_x - 1.0_f32;
            for mark in gutter_marks {
                match *mark {
                    GutterDiffMark::Added {
                        start_line,
                        end_line,
                    } if line_idx >= start_line && line_idx < end_line => {
                        painter.rect_filled(
                            Rect::from_min_max(
                                Pos2::new(bar_left, y),
                                Pos2::new(bar_right, y + row_height),
                            ),
                            Rounding::ZERO,
                            theme.git_added,
                        );
                    }
                    GutterDiffMark::Modified {
                        start_line,
                        end_line,
                    } if line_idx >= start_line && line_idx < end_line => {
                        painter.rect_filled(
                            Rect::from_min_max(
                                Pos2::new(bar_left, y),
                                Pos2::new(bar_right, y + row_height),
                            ),
                            Rounding::ZERO,
                            theme.git_modified,
                        );
                    }
                    GutterDiffMark::DeletedAfter { line, before_first } if line == line_idx => {
                        let tick_y = if before_first {
                            y + 1.5_f32
                        } else {
                            y + row_height - 1.5_f32
                        };
                        painter.rect_filled(
                            Rect::from_min_max(
                                Pos2::new(divider_x - 7.0_f32, tick_y - 1.25_f32),
                                Pos2::new(bar_right, tick_y + 1.25_f32),
                            ),
                            Rounding::same(1.0_f32),
                            theme.git_deleted,
                        );
                    }
                    _ => {}
                }
            }
        }

        // Reuse the cached Galley to draw syntax-highlighted text.
        if let Some(galley) = &layout.galley {
            painter.galley(Pos2::new(text_x, text_y), Arc::clone(galley), Color32::WHITE);
        }

        // Inline clickable collapsed badge (`...`) right after the header text.
        if let Some(&(_, hidden_count, pill_rect, hidden_has_bp, hidden_has_diag)) =
            collapsed_pills.iter().find(|&&(dl, _, _, _, _)| dl == line_idx)
        {
            let is_hovered = hovered_pill_line == Some(line_idx);
            let has_alert = hidden_has_bp || hidden_has_diag;
            let border_color = if has_alert {
                theme.breakpoint_dot
            } else if is_hovered {
                theme.fold_chevron_hover
            } else {
                theme.fold_pill_border
            };
            painter.rect_filled(pill_rect, Rounding::same(3.0_f32), theme.fold_pill_bg);
            painter.rect_stroke(
                pill_rect,
                Rounding::same(3.0_f32),
                Stroke::new(1.0_f32, border_color),
            );
            painter.text(
                pill_rect.center(),
                egui::Align2::CENTER_CENTER,
                "...",
                pill_font.clone(),
                if is_hovered {
                    theme.text_primary
                } else {
                    theme.fold_pill_text
                },
            );
            if has_alert {
                painter.circle_filled(
                    Pos2::new(pill_rect.right() - 4.0_f32, pill_rect.top() + 4.0_f32),
                    2.2_f32,
                    theme.breakpoint_dot,
                );
            }
            if is_hovered {
                let mut tip = format!(
                    "{hidden_count} hidden line{} -- click to expand",
                    if hidden_count == 1 { "" } else { "s" }
                );
                if hidden_has_bp {
                    tip.push_str(" [contains breakpoint]");
                }
                if hidden_has_diag {
                    tip.push_str(" [contains error]");
                }
                hovered_fold_tooltip = Some(tip);
            }
        }

        // Exact Galley-aligned squiggly/dotted underlines for live diagnostics.
        if !diagnostics.is_empty() {
            let mut line_top_severity: Option<DiagnosticSeverity> = None;
            for diag in diagnostics {
                let d_start = diag.line as usize;
                let d_end = diag.end_line as usize;
                if line_idx < d_start || line_idx > d_end {
                    continue;
                }
                line_top_severity = Some(match line_top_severity {
                    Some(prev) if prev <= diag.severity => prev,
                    _ => diag.severity,
                });
                let from_col = if line_idx == d_start {
                    diag.col as usize
                } else {
                    0
                };
                let raw_to_col = if line_idx == d_end {
                    diag.end_col as usize
                } else {
                    layout.line_len_chars
                };
                let to_col = raw_to_col.max(from_col + 1);
                let x0 = if from_col >= layout.line_len_chars && layout.line_len_chars > 0 {
                    layout.x_for_col(layout.line_len_chars, text_x)
                } else {
                    layout.x_for_col(from_col.min(layout.line_len_chars), text_x)
                };
                let x1 = if to_col > layout.line_len_chars {
                    layout.x_for_col(layout.line_len_chars, text_x) + space_width
                } else {
                    layout
                        .x_for_col(to_col, text_x)
                        .max(x0 + space_width * 0.6_f32)
                };
                let uy = (text_y + font_row_height - 1.0_f32).min(y + row_height - 2.0_f32);
                match diag.severity {
                    DiagnosticSeverity::Error => {
                        draw_squiggly_underline(&painter, x0, x1, uy, ERROR_COLOR);
                    }
                    DiagnosticSeverity::Warning => {
                        draw_squiggly_underline(&painter, x0, x1, uy, WARNING_COLOR);
                    }
                    DiagnosticSeverity::Info => {
                        draw_dotted_underline(&painter, x0, x1, uy, INFO_COLOR);
                    }
                }

                if let Some(hp) = hover_pos {
                    let hit = Rect::from_min_max(Pos2::new(x0, y), Pos2::new(x1, y + row_height));
                    if hit.contains(hp) {
                        let replace = hovered_diag
                            .is_none_or(|prev| diag.severity < prev.severity);
                        if replace {
                            hovered_diag = Some(diag);
                        }
                    }
                }
            }

            if let Some(sev) = line_top_severity {
                let dot_color = diagnostic_severity_color(sev);
                painter.circle_filled(
                    Pos2::new(rect.left() + 8.0_f32, line_center_y),
                    2.4_f32,
                    dot_color,
                );
            }
        }

        // Exact Galley-aligned caret and autocomplete popup anchor.
        if line_idx == cursor_line {
            let cx = layout.x_for_col(cursor_col, text_x);
            let anchor_x = match ac_token_start {
                Some((tok_line, tok_col)) if tok_line == cursor_line => {
                    layout.x_for_col(tok_col, text_x)
                }
                _ => cx,
            };
            result.caret_anchor_pos = Some(Pos2::new(anchor_x, y + row_height + 2.0_f32));

            if let Some(color) = caret_color {
                let cx_snapped = snap_to_pixel(cx, ppp);
                let caret_rect = Rect::from_center_size(
                    Pos2::new(cx_snapped, line_center_y),
                    egui::vec2(2.0_f32, caret_height),
                );
                painter.rect_filled(caret_rect, Rounding::same(1.0_f32), color);
            }
        }
    }

    if let Some(diag) = hovered_diag.filter(|_| !input_blocked) {
        let (badge, sev_color) = diagnostic_severity_badge(diag.severity);
        egui::show_tooltip_at_pointer(
            ui.ctx(),
            ui.layer_id(),
            Id::new(("diag_tooltip", editor_id)),
            |ui| {
                ui.set_max_width(480.0_f32);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(badge)
                            .color(sev_color)
                            .strong()
                            .small(),
                    );
                    if let Some(code) = diag.code.as_deref() {
                        ui.label(
                            egui::RichText::new(format!("[{code}]"))
                                .color(theme.text_muted)
                                .monospace()
                                .small(),
                        );
                    }
                });
                ui.label(
                    egui::RichText::new(diag.message.as_str())
                        .color(theme.text_primary)
                        .small(),
                );
            },
        );
    } else if let Some(msg) = hovered_fold_tooltip.filter(|_| !input_blocked) {
        egui::show_tooltip_at_pointer(
            ui.ctx(),
            ui.layer_id(),
            Id::new(("fold_tooltip", editor_id)),
            |ui| {
                ui.label(
                    egui::RichText::new(msg)
                        .color(theme.text_primary)
                        .small(),
                );
            },
        );
    }

    result
}

fn highlight_visible_lines(doc: &mut Document, doc_lines: &[usize]) -> Vec<Vec<HighlightKind>> {
    if doc_lines.is_empty() {
        return Vec::new();
    }
    const SINGLE_SPAN_LIMIT: usize = 64 * 1024;
    let total_lines = doc.len_lines();
    let first = doc_lines[0];
    let last = *doc_lines.last().unwrap();
    let full_start = doc.line_to_byte(first);
    let full_end = if last + 1 < total_lines {
        doc.line_to_byte(last + 1)
    } else {
        doc.len_bytes()
    };

    if full_end.saturating_sub(full_start) <= SINGLE_SPAN_LIMIT {
        let styles = doc.highlight_range(full_start..full_end);
        return doc_lines
            .iter()
            .map(|&line_idx| {
                let line_len = doc.line_cow(line_idx).len();
                let rel_start = doc.line_to_byte(line_idx).saturating_sub(full_start);
                styles
                    .get(rel_start..rel_start + line_len)
                    .map(|s| s.to_vec())
                    .unwrap_or_default()
            })
            .collect();
    }

    // Large collapsed block between visible lines: highlight each contiguous run separately.
    let mut out = Vec::with_capacity(doc_lines.len());
    let mut run_start_idx = 0usize;
    while run_start_idx < doc_lines.len() {
        let mut run_end_idx = run_start_idx;
        while run_end_idx + 1 < doc_lines.len()
            && doc_lines[run_end_idx + 1] == doc_lines[run_end_idx] + 1
        {
            run_end_idx += 1;
        }
        let r_first = doc_lines[run_start_idx];
        let r_last = doc_lines[run_end_idx];
        let b_start = doc.line_to_byte(r_first);
        let b_end = if r_last + 1 < total_lines {
            doc.line_to_byte(r_last + 1)
        } else {
            doc.len_bytes()
        };
        let styles = doc.highlight_range(b_start..b_end);
        for &line_idx in &doc_lines[run_start_idx..=run_end_idx] {
            let line_len = doc.line_cow(line_idx).len();
            let rel_start = doc.line_to_byte(line_idx).saturating_sub(b_start);
            out.push(
                styles
                    .get(rel_start..rel_start + line_len)
                    .map(|s| s.to_vec())
                    .unwrap_or_default(),
            );
        }
        run_start_idx = run_end_idx + 1;
    }
    out
}

fn leading_indent_columns(text: &str) -> usize {
    text.chars()
        .take_while(|ch| matches!(ch, ' ' | '\t'))
        .fold(0_usize, |columns, ch| {
            if ch == '\t' {
                columns + (4 - columns % 4)
            } else {
                columns + 1
            }
        })
}

fn line_indent_info(doc: &Document, line_idx: usize) -> Option<(usize, bool)> {
    let line_cow = doc.line_cow(line_idx);
    let trimmed = line_cow.trim();
    if trimmed.is_empty() {
        return None;
    }
    let indent = leading_indent_columns(line_cow.as_ref());
    let opens_block = trimmed.ends_with(':');
    Some((indent, opens_block))
}

fn effective_blank_indent(doc: &Document, line_idx: usize, total_lines: usize) -> usize {
    let mut prev: Option<(usize, bool)> = None;
    let up_limit = line_idx.saturating_sub(INDENT_BLANK_SCAN_LIMIT);
    for l in (up_limit..line_idx).rev() {
        if let Some(info) = line_indent_info(doc, l) {
            prev = Some(info);
            break;
        }
    }
    let Some((prev_indent, prev_opens)) = prev else {
        return 0;
    };
    let mut next_indent: Option<usize> = None;
    let down_limit = (line_idx + 1 + INDENT_BLANK_SCAN_LIMIT).min(total_lines);
    for l in (line_idx + 1)..down_limit {
        if let Some((indent, _)) = line_indent_info(doc, l) {
            next_indent = Some(indent);
            break;
        }
    }
    let Some(next) = next_indent else {
        return 0;
    };
    let prev_body = if prev_opens {
        prev_indent + 4
    } else {
        prev_indent
    };
    prev_body.min(next)
}

fn compute_active_indent_guide(
    doc: &Document,
    cursor_line: usize,
    total_lines: usize,
    tab_size: usize,
) -> Option<(usize, usize, usize)> {
    let step = tab_size.clamp(1, 8);
    if total_lines == 0 || cursor_line >= total_lines {
        return None;
    }

    let (base_indent, opens_block) = line_indent_info(doc, cursor_line)
        .unwrap_or_else(|| (effective_blank_indent(doc, cursor_line, total_lines), false));

    let active_level = if opens_block {
        let mut child_exists = false;
        let down_limit = (cursor_line + 1 + INDENT_BLANK_SCAN_LIMIT).min(total_lines);
        for l in (cursor_line + 1)..down_limit {
            if let Some((indent, _)) = line_indent_info(doc, l) {
                child_exists = indent >= base_indent + step;
                break;
            }
        }
        if child_exists {
            (base_indent / step) + 1
        } else {
            base_indent / step
        }
    } else {
        base_indent / step
    };

    if active_level == 0 {
        return None;
    }
    let min_indent = active_level * step;

    let mut start = if opens_block && active_level == (base_indent / 4) + 1 {
        (cursor_line + 1).min(total_lines.saturating_sub(1))
    } else {
        cursor_line
    };
    let mut end = start;

    let up_limit = start.saturating_sub(INDENT_ACTIVE_SCAN_LIMIT);
    let mut l = start;
    while l > up_limit {
        l -= 1;
        match line_indent_info(doc, l) {
            Some((indent, _)) if indent >= min_indent => start = l,
            Some(_) => break,
            None => start = l,
        }
    }

    let down_limit = (end + INDENT_ACTIVE_SCAN_LIMIT).min(total_lines);
    let mut l = end + 1;
    while l < down_limit {
        match line_indent_info(doc, l) {
            Some((indent, _)) if indent >= min_indent => {
                end = l;
                l += 1;
            }
            Some(_) => break,
            None => {
                end = l;
                l += 1;
            }
        }
    }

    // Trim leading/trailing blank lines so the brightened guide stays inside the block.
    while start < end && line_indent_info(doc, start).is_none() {
        start += 1;
    }
    while end > start && line_indent_info(doc, end).is_none() {
        end -= 1;
    }

    Some((active_level, start, end))
}

fn diagnostic_severity_color(severity: DiagnosticSeverity) -> Color32 {
    match severity {
        DiagnosticSeverity::Error => ERROR_COLOR,
        DiagnosticSeverity::Warning => WARNING_COLOR,
        DiagnosticSeverity::Info => INFO_COLOR,
    }
}

fn diagnostic_severity_badge(severity: DiagnosticSeverity) -> (&'static str, Color32) {
    match severity {
        DiagnosticSeverity::Error => ("ERROR", ERROR_COLOR),
        DiagnosticSeverity::Warning => ("WARNING", WARNING_COLOR),
        DiagnosticSeverity::Info => ("INFO", INFO_COLOR),
    }
}

fn draw_dotted_underline(painter: &egui::Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    let mut x = x0;
    while x < x1 {
        let seg_end = (x + 2.0_f32).min(x1);
        painter.line_segment([Pos2::new(x, y), Pos2::new(seg_end, y)], Stroke::new(1.2_f32, color));
        x += 4.5_f32;
    }
}

fn draw_squiggly_underline(painter: &egui::Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    let step = 4.0_f32;
    let amp = 1.6_f32;
    let mut points = Vec::new();
    let mut x = x0;
    let mut up = true;
    points.push(Pos2::new(x, y));
    while x < x1 {
        x = (x + step).min(x1);
        let offset = if up { -amp } else { amp };
        points.push(Pos2::new(x, y + offset));
        up = !up;
    }
    painter.add(egui::Shape::line(points, Stroke::new(1.2_f32, color)));
}

fn show_autocomplete_popup(
    ctx: &egui::Context,
    doc_id: u64,
    anchor: Pos2,
    editor_rect: Rect,
    row_height: f32,
    ac: &AutocompletePopupState,
    theme: &IdeTheme,
) -> Option<usize> {
    let screen = ctx.screen_rect();
    let max_x = (screen.right() - POPUP_WIDTH - 8.0_f32).max(screen.left() + 8.0_f32);
    let x = anchor.x.clamp(screen.left() + 8.0_f32, max_x);

    let est_height = (ac.items.len() as f32 * 24.0_f32 + 8.0_f32).min(POPUP_MAX_HEIGHT);
    let viewport_bottom = editor_rect.bottom().min(screen.bottom() - 24.0_f32);
    let y = if anchor.y + est_height > viewport_bottom {
        (anchor.y - row_height - est_height - 4.0_f32).max(screen.top() + 8.0_f32)
    } else {
        anchor.y
    };

    let mut accepted_idx = None;

    egui::Area::new(Id::new(("pyrust_autocomplete_popup", doc_id)))
        .order(Order::Foreground)
        .fixed_pos(Pos2::new(x, y))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(theme.card_bg)
                .stroke(Stroke::new(1.0_f32, theme.border))
                .rounding(Rounding::same(4.0_f32))
                .inner_margin(egui::Margin::same(4.0_f32))
                .show(ui, |ui| {
                    ui.set_width(POPUP_WIDTH);
                    egui::ScrollArea::vertical()
                        .id_salt(("ac_scroll", doc_id))
                        .max_height(POPUP_MAX_HEIGHT)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for (idx, item) in ac.items.iter().enumerate() {
                                let selected = idx == ac.selected;
                                let (badge, badge_color) = completion_badge(item.kind);
                                let desired = egui::vec2(ui.available_width(), 22.0_f32);
                                let (row_rect, resp) =
                                    ui.allocate_exact_size(desired, Sense::click());
                                if selected {
                                    ui.painter().rect_filled(
                                        row_rect,
                                        Rounding::same(3.0_f32),
                                        theme.selected_bg,
                                    );
                                    resp.scroll_to_me(None);
                                } else if resp.hovered() {
                                    ui.painter().rect_filled(
                                        row_rect,
                                        Rounding::same(3.0_f32),
                                        theme.hover_bg,
                                    );
                                }

                                let badge_rect = Rect::from_center_size(
                                    Pos2::new(row_rect.left() + 13.0_f32, row_rect.center().y),
                                    egui::vec2(16.0_f32, 16.0_f32),
                                );
                                let badge_bg = Color32::from_rgba_unmultiplied(
                                    badge_color.r(),
                                    badge_color.g(),
                                    badge_color.b(),
                                    38,
                                );
                                ui.painter().rect_filled(
                                    badge_rect,
                                    Rounding::same(3.0_f32),
                                    badge_bg,
                                );

                                let badge_font = FontId::monospace(11.0_f32);
                                let label_font = FontId::monospace(12.5_f32);
                                let detail_font = FontId::monospace(11.0_f32);

                                ui.painter().text(
                                    badge_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    badge,
                                    badge_font,
                                    badge_color,
                                );
                                ui.painter().text(
                                    Pos2::new(row_rect.left() + 28.0_f32, row_rect.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    &item.label,
                                    label_font,
                                    theme.text_primary,
                                );
                                if let Some(detail) = &item.detail {
                                    let max_chars = 24;
                                    let trimmed = if detail.chars().count() > max_chars {
                                        let mut s: String =
                                            detail.chars().take(max_chars).collect();
                                        s.push_str("...");
                                        s
                                    } else {
                                        detail.clone()
                                    };
                                    ui.painter().text(
                                        Pos2::new(row_rect.right() - 8.0_f32, row_rect.center().y),
                                        egui::Align2::RIGHT_CENTER,
                                        trimmed,
                                        detail_font,
                                        theme.text_muted,
                                    );
                                }

                                if resp.clicked() {
                                    accepted_idx = Some(idx);
                                }
                            }
                        });
                });
        });

    accepted_idx
}

fn is_identifier_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn completion_badge(kind: CompletionKind) -> (&'static str, Color32) {
    match kind {
        CompletionKind::Function => ("f", Color32::from_rgb(86, 168, 245)),
        CompletionKind::Class => ("C", Color32::from_rgb(78, 201, 176)),
        CompletionKind::Method => ("m", Color32::from_rgb(179, 146, 240)),
        CompletionKind::Variable => ("v", Color32::from_rgb(224, 155, 92)),
        CompletionKind::Keyword => ("k", Color32::from_rgb(232, 118, 118)),
        CompletionKind::Parameter => ("p", Color32::from_rgb(218, 178, 115)),
        CompletionKind::Module => ("M", Color32::from_rgb(179, 146, 240)),
        CompletionKind::ImportAlias => ("i", Color32::from_rgb(112, 202, 214)),
        CompletionKind::Builtin => ("b", Color32::from_rgb(136, 136, 198)),
    }
}

fn build_highlighted_line(
    text: &str,
    styles: &[HighlightKind],
    font_id: &FontId,
    theme: &IdeTheme,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    if styles.len() < text.len() {
        job.append(
            text,
            0.0_f32,
            text_format(font_id, HighlightKind::Plain, theme),
        );
        return job;
    }

    let mut run_start = 0;
    let mut current_kind = styles[0];

    for (byte_idx, _) in text.char_indices().skip(1) {
        let kind = styles[byte_idx];
        if kind != current_kind {
            job.append(
                &text[run_start..byte_idx],
                0.0_f32,
                text_format(font_id, current_kind, theme),
            );
            run_start = byte_idx;
            current_kind = kind;
        }
    }
    job.append(
        &text[run_start..],
        0.0_f32,
        text_format(font_id, current_kind, theme),
    );
    job
}

fn text_format(font_id: &FontId, kind: HighlightKind, theme: &IdeTheme) -> TextFormat {
    TextFormat {
        font_id: font_id.clone(),
        color: theme.highlight_color(kind),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        caret_blink_phase, compute_active_indent_guide, effective_blank_indent,
        leading_indent_columns, CARET_BLINK_SECS,
    };
    use ide_editor::Document;

    #[test]
    fn caret_blink_stays_solid_then_toggles_cleanly() {
        let (vis0, wait0) = caret_blink_phase(10.0, 10.0);
        assert!(vis0);
        assert!((wait0 - CARET_BLINK_SECS).abs() < 1e-6);

        let (vis_mid, wait_mid) = caret_blink_phase(10.30, 10.0);
        assert!(vis_mid);
        assert!((wait_mid - (CARET_BLINK_SECS - 0.30)).abs() < 1e-6);

        let (vis_off, wait_off) = caret_blink_phase(10.60, 10.0);
        assert!(!vis_off);
        assert!(wait_off >= 0.016 && wait_off <= CARET_BLINK_SECS);

        let (vis_back, _) = caret_blink_phase(10.0 + CARET_BLINK_SECS * 2.0 + 0.05, 10.0);
        assert!(vis_back);
    }

    #[test]
    fn indent_guide_calculation_handles_nested_blocks_and_blanks() {
        assert_eq!(leading_indent_columns("    x"), 4);
        assert_eq!(leading_indent_columns("\tx"), 4);
        assert_eq!(leading_indent_columns("  \tx"), 4);
        assert_eq!(leading_indent_columns("        x"), 8);

        let src = "def f():\n    if True:\n        x = 1\n\n        return x\n\ndef g():\n    pass\n";
        let doc = Document::from_text("t.py", src);
        // Blank line inside `if True:` continues both guides (8 cols).
        assert_eq!(effective_blank_indent(&doc, 3, doc.len_lines()), 8);
        // Blank line between functions has 0 indent.
        assert_eq!(effective_blank_indent(&doc, 5, doc.len_lines()), 0);
        // Cursor on `x = 1` highlights level 2 across lines 2..=4.
        assert_eq!(
            compute_active_indent_guide(&doc, 2, doc.len_lines(), 4),
            Some((2, 2, 4))
        );
        // Cursor on `if True:` highlights its child body (level 2, lines 2..=4).
        assert_eq!(
            compute_active_indent_guide(&doc, 1, doc.len_lines(), 4),
            Some((2, 2, 4))
        );
        // Cursor on `def f():` highlights its body (level 1, lines 1..=4).
        assert_eq!(
            compute_active_indent_guide(&doc, 0, doc.len_lines(), 4),
            Some((1, 1, 4))
        );
    }
}
