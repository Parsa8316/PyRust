use egui::{
    Color32, CursorIcon, Event, EventFilter, FontId, Id, Key, Order, PointerButton, Pos2, Rect,
    Rounding, Sense, Stroke, TextFormat,
};
use ide_core::{CompletionItem, CompletionKind, Diagnostic};
use ide_editor::{Document, HighlightKind};
use std::ops::Range;

const GUTTER_WIDTH: f32 = 48.0;
const TEXT_LEFT_PAD: f32 = 10.0;
const POPUP_WIDTH: f32 = 360.0;
const POPUP_MAX_HEIGHT: f32 = 220.0;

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
}

/// Full virtualized code editor for text and Python tabs.
pub fn show_code_editor(
    ui: &mut egui::Ui,
    doc_id: u64,
    doc: &mut Document,
    diagnostics: &[Diagnostic],
    autocomplete: Option<&AutocompletePopupState>,
    force_scroll_to_cursor: bool,
    find_bar: &mut Option<FindBarState>,
) -> EditorOutcome {
    let editor_id = ui.make_persistent_id(("pyrust_code_editor", doc_id));
    if force_scroll_to_cursor {
        ui.memory_mut(|m| m.request_focus(editor_id));
    }
    let has_focus = ui.memory(|m| m.has_focus(editor_id));
    let popup_open = autocomplete.is_some_and(|ac| !ac.items.is_empty());

    let mut outcome = handle_editor_input(ui, editor_id, has_focus, popup_open, doc);
    if let Some(replace_open) = outcome.open_find.take() {
        *find_bar = Some(FindBarState::new(
            doc_id,
            replace_open,
            doc.selected_text().unwrap_or_default(),
        ));
    }
    if find_bar
        .as_ref()
        .is_some_and(|state| state.doc_id != doc_id)
    {
        *find_bar = None;
    }

    let font_id = egui::TextStyle::Monospace.resolve(ui.style());
    let char_width = ui.fonts(|f| f.glyph_width(&font_id, ' ')).max(6.0_f32);
    let row_height = ui.fonts(|f| f.row_height(&font_id)).max(16.0_f32) + 4.0_f32;
    let total_lines = doc.len_lines().max(1);

    let mut editor_rect = ui.available_rect_before_wrap();
    let find_outcome = show_find_bar(ui.ctx(), find_bar, doc, editor_id, editor_rect);
    outcome.modified |= find_outcome.modified;
    outcome.cursor_moved |= find_outcome.cursor_moved;
    let scroll_to_cursor = outcome.modified || force_scroll_to_cursor || outcome.cursor_moved;
    let visible_find = find_bar.as_ref().filter(|state| state.doc_id == doc_id);

    let mut caret_anchor_pos: Option<Pos2> = None;

    egui::Frame::none()
        .fill(Color32::from_rgb(30, 31, 34))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0_f32;
            editor_rect = ui.available_rect_before_wrap();
            egui::ScrollArea::both()
                .id_salt(("editor_scroll", doc_id))
                .auto_shrink([false, false])
                .show_rows(ui, row_height, total_lines, |ui, row_range| {
                    let render_res = render_lines_block(
                        ui,
                        editor_id,
                        has_focus,
                        popup_open,
                        doc,
                        diagnostics,
                        visible_find,
                        row_range,
                        &font_id,
                        char_width,
                        row_height,
                        scroll_to_cursor,
                        force_scroll_to_cursor,
                    );
                    caret_anchor_pos = render_res.caret_anchor_pos;
                    if render_res.goto_definition_at.is_some() {
                        outcome.goto_definition_at = render_res.goto_definition_at;
                    }
                    if render_res.dismiss_completion {
                        outcome.dismiss_completion = true;
                    }
                });
        });

    if let Some(ac) = autocomplete {
        if !ac.items.is_empty() {
            let fallback = Pos2::new(
                editor_rect.left() + GUTTER_WIDTH + TEXT_LEFT_PAD,
                editor_rect.top() + row_height,
            );
            let anchor = caret_anchor_pos.unwrap_or(fallback);
            if let Some(clicked_idx) =
                show_autocomplete_popup(ui.ctx(), doc_id, anchor, row_height, ac)
            {
                outcome.accept_completion_index = Some(clicked_idx);
                ui.memory_mut(|m| m.request_focus(editor_id));
            }
        }
    }

    let editor_has_focus = ui.memory(|m| m.has_focus(editor_id));

    EditorOutcome {
        modified: outcome.modified,
        has_focus: editor_has_focus,
        trigger_completion: outcome.trigger_completion,
        dismiss_completion: outcome.dismiss_completion,
        goto_definition_at: outcome.goto_definition_at,
        autocomplete_action: outcome.autocomplete_action,
        accept_completion_index: outcome.accept_completion_index,
    }
}

/// Inline code editor without internal vertical scroll (used by Jupyter notebook cells).
pub fn show_inline_code_editor(
    ui: &mut egui::Ui,
    editor_id: Id,
    doc: &mut Document,
) -> EditorOutcome {
    let has_focus = ui.memory(|m| m.has_focus(editor_id));
    let input_res = handle_editor_input(ui, editor_id, has_focus, false, doc);
    let scroll_to_cursor = input_res.modified || input_res.cursor_moved;

    let font_id = egui::TextStyle::Monospace.resolve(ui.style());
    let char_width = ui.fonts(|f| f.glyph_width(&font_id, ' ')).max(6.0_f32);
    let row_height = ui.fonts(|f| f.row_height(&font_id)).max(16.0_f32) + 4.0_f32;
    let total_lines = doc.len_lines().max(1);

    egui::Frame::none()
        .fill(Color32::from_rgb(26, 27, 30))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0_f32;
            egui::ScrollArea::horizontal()
                .id_salt(("cell_hscroll", editor_id))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let _ = render_lines_block(
                        ui,
                        editor_id,
                        has_focus,
                        false,
                        doc,
                        &[],
                        None,
                        0..total_lines,
                        &font_id,
                        char_width,
                        row_height,
                        scroll_to_cursor,
                        false,
                    );
                });
        });

    let editor_has_focus = ui.memory(|m| m.has_focus(editor_id));

    EditorOutcome {
        modified: input_res.modified,
        has_focus: editor_has_focus,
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
    doc: &mut Document,
) -> InputOutcome {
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
    // Detect `Ctrl+Space` upfront so any paired `Event::Text(" ")` in the same frame is ignored.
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
    if ctrl_space_pressed {
        out.trigger_completion = Some((doc.cursor_byte(), true));
    }

    for event in events {
        match event {
            Event::Text(text) => {
                if ctrl_space_pressed && text == " " {
                    continue;
                }
                let clean: String = text.chars().filter(|c| !c.is_control()).collect();
                if !clean.is_empty() {
                    let old_version = doc.version;
                    let old_cursor = doc.cursor;
                    for ch in clean.chars() {
                        match ch {
                            '(' => doc.insert_opening_pair('(', ')'),
                            '[' => doc.insert_opening_pair('[', ']'),
                            '{' => doc.insert_opening_pair('{', '}'),
                            '"' | '\'' => doc.type_quote(ch),
                            ')' | ']' | '}' => doc.type_closing_pair(ch),
                            _ => doc.insert_text(&ch.to_string()),
                        }
                    }
                    out.modified |= doc.version != old_version;
                    out.cursor_moved |= doc.cursor != old_cursor;

                    if doc.is_python() {
                        if clean == "." {
                            out.trigger_completion = Some((doc.cursor_byte(), false));
                        } else if clean.chars().all(|c| c.is_alphanumeric() || c == '_') {
                            let (prefix, after_dot) = doc.identifier_prefix_at_cursor();
                            if prefix.len() >= 2 || after_dot || popup_open {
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
                Key::F12 => {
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
                    if doc.backspace_empty_pair() || doc.smart_backspace() {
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
                    if !doc.insert_newline_inside_pair() {
                        doc.insert_newline_auto_indent();
                    }
                    out.modified = true;
                    out.cursor_moved = true;
                }
                Key::Tab if modifiers.shift => {
                    if doc.indent_lines(true) {
                        out.modified = true;
                        out.cursor_moved = true;
                    }
                }
                Key::Tab => {
                    if doc.selection_spans_multiple_lines() {
                        if doc.indent_lines(false) {
                            out.modified = true;
                            out.cursor_moved = true;
                        }
                    } else {
                        doc.insert_text("    ");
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
                .fill(Color32::from_rgb(42, 44, 49))
                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(76, 80, 90)))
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
                        if ui.small_button("↑").clicked() {
                            navigate = -1;
                        }
                        if ui.small_button("↓").clicked() {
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
                        if ui.small_button("×").clicked() {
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

struct RenderResult {
    caret_anchor_pos: Option<Pos2>,
    goto_definition_at: Option<usize>,
    dismiss_completion: bool,
}

#[allow(clippy::too_many_arguments)]
fn render_lines_block(
    ui: &mut egui::Ui,
    editor_id: Id,
    has_focus: bool,
    popup_open: bool,
    doc: &mut Document,
    diagnostics: &[Diagnostic],
    find_state: Option<&FindBarState>,
    row_range: Range<usize>,
    font_id: &FontId,
    char_width: f32,
    row_height: f32,
    scroll_to_cursor: bool,
    center_scroll: bool,
) -> RenderResult {
    let mut result = RenderResult {
        caret_anchor_pos: None,
        goto_definition_at: None,
        dismiss_completion: false,
    };

    let total_lines = doc.len_lines().max(1);
    let max_visible_cols = row_range
        .clone()
        .map(|l| doc.line_len_chars_no_newline(l))
        .max()
        .unwrap_or(60)
        .max(60);

    let block_width = ui
        .available_width()
        .max(GUTTER_WIDTH + TEXT_LEFT_PAD + (max_visible_cols as f32 + 4.0_f32) * char_width);
    let block_height = (row_range.len().max(1) as f32 * row_height).max(row_height);

    let (_, rect) = ui.allocate_space(egui::vec2(block_width, block_height));
    // Keep the focus ID attached to the actual editor interaction. The old
    // auto-generated response had a different ID from the one used by the
    // keyboard focus checks and focus lock.
    let response = ui.interact(rect, editor_id, Sense::click_and_drag());

    let ctrl_held = ui.input(|i| i.modifiers.command || i.modifiers.ctrl);
    if response.hovered() {
        if ctrl_held && doc.is_python() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        } else {
            ui.ctx().set_cursor_icon(CursorIcon::Text);
        }
    }

    let pos_to_line_col = |pos: Pos2| -> (usize, usize) {
        let rel_row = ((pos.y - rect.top()) / row_height).floor().max(0.0_f32) as usize;
        let line = (row_range.start + rel_row).min(total_lines - 1);
        let x_in_text = (pos.x - (rect.left() + GUTTER_WIDTH + TEXT_LEFT_PAD)).max(0.0_f32);
        let col = (x_in_text / char_width).round() as usize;
        (line, col)
    };

    if response.triple_clicked() {
        ui.memory_mut(|m| m.request_focus(editor_id));
        if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
            let (line, _) = pos_to_line_col(pos);
            doc.select_line_at(line);
        }
    } else if response.double_clicked() {
        ui.memory_mut(|m| m.request_focus(editor_id));
        if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
            let (line, col) = pos_to_line_col(pos);
            doc.select_word_at(line, col);
        }
    } else if response.hovered() && ui.input(|i| i.pointer.primary_pressed()) {
        ui.memory_mut(|m| m.request_focus(editor_id));
        if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
            let (line, col) = pos_to_line_col(pos);
            let (shift, cmd) =
                ui.input(|i| (i.modifiers.shift, i.modifiers.command || i.modifiers.ctrl));
            doc.set_cursor_line_col(line, col, shift && !cmd);
            if popup_open {
                result.dismiss_completion = true;
            }
            if cmd && !shift && doc.is_python() {
                result.goto_definition_at = Some(doc.cursor_byte());
            }
        }
    } else if response.dragged_by(PointerButton::Primary) {
        if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
            let (line, col) = pos_to_line_col(pos);
            doc.set_cursor_line_col(line, col, true);
        }
    }

    let (cursor_line, cursor_col) = doc.cursor_line_col();
    if scroll_to_cursor {
        let origin_y = rect.top() - (row_range.start as f32 * row_height);
        let cursor_y = origin_y + cursor_line as f32 * row_height;
        let cursor_x = rect.left() + GUTTER_WIDTH + TEXT_LEFT_PAD + cursor_col as f32 * char_width;
        let target = Rect::from_min_size(
            Pos2::new((cursor_x - char_width * 2.0_f32).max(rect.left()), cursor_y),
            egui::vec2(char_width * 6.0_f32, row_height),
        );
        let align = center_scroll.then_some(egui::Align::Center);
        ui.scroll_to_rect(target, align);
    }

    let visible_start_byte = doc.line_to_byte(row_range.start);
    let visible_end_byte = if row_range.end < doc.len_lines() {
        doc.line_to_byte(row_range.end)
    } else {
        doc.len_bytes()
    };
    let visible_styles = doc.highlight_range(visible_start_byte..visible_end_byte);

    let selection = doc
        .selection_range()
        .map(|r| (doc.char_to_line_col(r.start), doc.char_to_line_col(r.end)));

    let gutter_bg = Color32::from_rgb(36, 38, 42);
    let active_line_bg = Color32::from_rgb(43, 45, 48);
    let selection_bg = Color32::from_rgba_unmultiplied(33, 66, 131, 185);
    let caret_color = Color32::from_rgb(206, 208, 214);
    let gutter_text_color = Color32::from_rgb(104, 108, 117);
    let error_color = Color32::from_rgb(235, 87, 87);

    let painter = ui.painter_at(rect);

    let gutter_rect = Rect::from_min_max(
        rect.min,
        Pos2::new(rect.left() + GUTTER_WIDTH, rect.bottom()),
    );
    painter.rect_filled(gutter_rect, Rounding::ZERO, gutter_bg);
    painter.line_segment(
        [
            Pos2::new(rect.left() + GUTTER_WIDTH, rect.top()),
            Pos2::new(rect.left() + GUTTER_WIDTH, rect.bottom()),
        ],
        Stroke::new(1.0_f32, Color32::from_rgb(48, 50, 56)),
    );

    let text_x = rect.left() + GUTTER_WIDTH + TEXT_LEFT_PAD;
    let hover_pos = ui.input(|i| i.pointer.hover_pos());
    let mut hovered_diag_msg: Option<&str> = None;
    let identifier = if doc.selection_range().is_none() {
        doc.identifier_at_cursor().map(|(name, _)| name)
    } else {
        None
    };
    let bracket_pair = if doc.selection_range().is_none() {
        doc.matching_bracket_at_cursor()
    } else {
        None
    };

    for (i, line_idx) in row_range.enumerate() {
        let y = rect.top() + i as f32 * row_height;
        let line_cow = doc.line_cow(line_idx);
        let line_text = line_cow.as_ref();
        let line_start_char = doc.line_col_to_char(line_idx, 0);
        let line_len_chars = doc.line_len_chars_no_newline(line_idx);

        let indent_columns = line_text
            .chars()
            .take_while(|ch| matches!(ch, ' ' | '\t'))
            .fold(0_usize, |columns, ch| {
                if ch == '\t' {
                    columns + (4 - columns % 4)
                } else {
                    columns + 1
                }
            });
        for guide in 1..=indent_columns / 4 {
            let x = text_x + (guide * 4) as f32 * char_width;
            painter.line_segment(
                [
                    Pos2::new(x, y + 1.0_f32),
                    Pos2::new(x, y + row_height - 1.0_f32),
                ],
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(116, 122, 135, 32)),
            );
        }

        if has_focus && line_idx == cursor_line {
            let line_rect = Rect::from_min_max(
                Pos2::new(rect.left() + GUTTER_WIDTH + 1.0_f32, y),
                Pos2::new(rect.right(), y + row_height),
            );
            painter.rect_filled(line_rect, Rounding::ZERO, active_line_bg);
        }

        if let Some(((s_line, s_col), (e_line, e_col))) = selection {
            if line_idx >= s_line && line_idx <= e_line {
                let line_len = doc.line_len_chars_no_newline(line_idx);
                let from_col = if line_idx == s_line { s_col } else { 0 };
                let to_col = if line_idx == e_line {
                    e_col
                } else {
                    line_len + 1
                };
                if to_col > from_col {
                    let sel_rect = Rect::from_min_max(
                        Pos2::new(text_x + from_col as f32 * char_width, y),
                        Pos2::new(text_x + to_col as f32 * char_width, y + row_height),
                    );
                    painter.rect_filled(sel_rect, Rounding::ZERO, selection_bg);
                }
            }
        }

        if let Some(find) = find_state {
            let first = find
                .matches
                .partition_point(|range| range.end <= line_start_char);
            for (match_idx, range) in find.matches.iter().enumerate().skip(first) {
                if range.start >= line_start_char + line_len_chars {
                    break;
                }
                let from = range.start.max(line_start_char);
                let to = range.end.min(line_start_char + line_len_chars);
                if to <= from {
                    continue;
                }
                let from_col = from - line_start_char;
                let to_col = to - line_start_char;
                let color = if match_idx == find.current {
                    Color32::from_rgba_unmultiplied(209, 157, 48, 100)
                } else {
                    Color32::from_rgba_unmultiplied(206, 177, 80, 52)
                };
                painter.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(text_x + from_col as f32 * char_width, y + 1.0_f32),
                        Pos2::new(
                            text_x + to_col as f32 * char_width,
                            y + row_height - 1.0_f32,
                        ),
                    ),
                    Rounding::same(2.0_f32),
                    color,
                );
            }
        }

        if let Some(name) = identifier.as_deref() {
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
                    painter.rect_filled(
                        Rect::from_min_max(
                            Pos2::new(text_x + from_col as f32 * char_width, y + 1.0_f32),
                            Pos2::new(
                                text_x + to_col as f32 * char_width,
                                y + row_height - 1.0_f32,
                            ),
                        ),
                        Rounding::same(2.0_f32),
                        Color32::from_rgba_unmultiplied(86, 128, 172, 44),
                    );
                }
                search_from = byte_end.max(byte_start + 1);
            }
        }

        if let Some((left, right)) = bracket_pair {
            for bracket_col in [left, right] {
                let (bracket_line, col) = doc.char_to_line_col(bracket_col);
                if bracket_line as usize == line_idx {
                    let bracket_rect = Rect::from_min_size(
                        Pos2::new(text_x + col as f32 * char_width, y + 1.0_f32),
                        egui::vec2(char_width, row_height - 2.0_f32),
                    );
                    painter.rect_filled(
                        bracket_rect,
                        Rounding::same(2.0_f32),
                        Color32::from_rgba_unmultiplied(116, 164, 220, 48),
                    );
                    painter.rect_stroke(
                        bracket_rect,
                        Rounding::same(2.0_f32),
                        Stroke::new(1.0_f32, Color32::from_rgb(116, 164, 220)),
                    );
                }
            }
        }

        let num_color = if has_focus && line_idx == cursor_line {
            Color32::from_rgb(188, 190, 196)
        } else {
            gutter_text_color
        };
        painter.text(
            Pos2::new(rect.left() + GUTTER_WIDTH - 8.0_f32, y + 2.0_f32),
            egui::Align2::RIGHT_TOP,
            format!("{}", line_idx + 1),
            font_id.clone(),
            num_color,
        );

        if !line_text.is_empty() {
            let line_byte_start = doc.line_to_byte(line_idx);
            let rel_start = line_byte_start.saturating_sub(visible_start_byte);
            let line_styles = visible_styles
                .get(rel_start..rel_start + line_text.len())
                .unwrap_or(&[]);

            let job = build_highlighted_line(line_text, line_styles, font_id);
            let galley = ui.fonts(|f| f.layout_job(job));
            painter.galley(Pos2::new(text_x, y + 2.0_f32), galley, Color32::WHITE);
        }

        // Draw red wavy underlines for live syntax diagnostics touching this line.
        if !diagnostics.is_empty() {
            for diag in diagnostics {
                let d_start = diag.line as usize;
                let d_end = diag.end_line as usize;
                if line_idx < d_start || line_idx > d_end {
                    continue;
                }
                let from_col = if line_idx == d_start {
                    diag.col as usize
                } else {
                    0
                };
                let raw_to_col = if line_idx == d_end {
                    diag.end_col as usize
                } else {
                    line_len_chars
                };
                let to_col = raw_to_col.max(from_col + 1);
                let x0 = text_x + from_col as f32 * char_width;
                let x1 = text_x + to_col as f32 * char_width;
                let uy = y + row_height - 2.5_f32;
                draw_squiggly_underline(&painter, x0, x1, uy, error_color);

                if let Some(hp) = hover_pos {
                    let hit = Rect::from_min_max(Pos2::new(x0, y), Pos2::new(x1, y + row_height));
                    if hit.contains(hp) {
                        hovered_diag_msg = Some(diag.message.as_str());
                    }
                }
            }

            if diagnostics
                .iter()
                .any(|diag| line_idx >= diag.line as usize && line_idx <= diag.end_line as usize)
            {
                painter.circle_filled(
                    Pos2::new(rect.left() + 10.0_f32, y + row_height * 0.55_f32),
                    2.2_f32,
                    error_color,
                );
            }
        }

        if line_idx == cursor_line {
            let cx = text_x + cursor_col as f32 * char_width;
            result.caret_anchor_pos = Some(Pos2::new(cx, y + row_height + 2.0_f32));
            if has_focus {
                painter.line_segment(
                    [
                        Pos2::new(cx, y + 1.0_f32),
                        Pos2::new(cx, y + row_height - 1.0_f32),
                    ],
                    Stroke::new(1.8_f32, caret_color),
                );
            }
        }
    }

    if let Some(msg) = hovered_diag_msg {
        egui::show_tooltip_at_pointer(
            ui.ctx(),
            ui.layer_id(),
            Id::new(("diag_tooltip", editor_id)),
            |ui| {
                ui.label(
                    egui::RichText::new(msg)
                        .color(Color32::from_rgb(245, 165, 160))
                        .small(),
                );
            },
        );
    }

    result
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
    row_height: f32,
    ac: &AutocompletePopupState,
) -> Option<usize> {
    let screen = ctx.screen_rect();
    let max_x = (screen.right() - POPUP_WIDTH - 8.0_f32).max(screen.left() + 8.0_f32);
    let x = anchor.x.clamp(screen.left() + 8.0_f32, max_x);

    let est_height = (ac.items.len() as f32 * 22.0_f32 + 8.0_f32).min(POPUP_MAX_HEIGHT);
    let y = if anchor.y + est_height > screen.bottom() - 24.0_f32 {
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
                .fill(Color32::from_rgb(38, 41, 46))
                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(76, 82, 94)))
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
                                let row_bg = if selected {
                                    Color32::from_rgb(47, 82, 138)
                                } else {
                                    Color32::TRANSPARENT
                                };
                                let desired = egui::vec2(ui.available_width(), 20.0_f32);
                                let (row_rect, resp) =
                                    ui.allocate_exact_size(desired, Sense::click());
                                if resp.hovered() && !selected {
                                    ui.painter().rect_filled(
                                        row_rect,
                                        Rounding::same(2.0_f32),
                                        Color32::from_rgb(50, 54, 62),
                                    );
                                } else if selected {
                                    ui.painter().rect_filled(
                                        row_rect,
                                        Rounding::same(2.0_f32),
                                        row_bg,
                                    );
                                    resp.scroll_to_me(None);
                                }

                                let badge_font = FontId::monospace(11.0_f32);
                                let label_font = FontId::monospace(12.5_f32);
                                let detail_font = FontId::monospace(11.0_f32);

                                ui.painter().text(
                                    Pos2::new(row_rect.left() + 6.0_f32, row_rect.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    badge,
                                    badge_font,
                                    badge_color,
                                );
                                ui.painter().text(
                                    Pos2::new(row_rect.left() + 30.0_f32, row_rect.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    &item.label,
                                    label_font,
                                    Color32::from_rgb(222, 226, 232),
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
                                        Pos2::new(row_rect.right() - 6.0_f32, row_rect.center().y),
                                        egui::Align2::RIGHT_CENTER,
                                        trimmed,
                                        detail_font,
                                        Color32::from_rgb(138, 144, 156),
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
        CompletionKind::Class => ("C", Color32::from_rgb(78, 201, 176)),
        CompletionKind::Function => ("fn", Color32::from_rgb(86, 168, 245)),
        CompletionKind::Method => ("m", Color32::from_rgb(120, 188, 250)),
        CompletionKind::Variable => ("v", Color32::from_rgb(188, 190, 196)),
        CompletionKind::Parameter => ("p", Color32::from_rgb(225, 186, 108)),
        CompletionKind::Module => ("M", Color32::from_rgb(179, 146, 240)),
        CompletionKind::ImportAlias => ("i", Color32::from_rgb(112, 202, 214)),
        CompletionKind::Keyword => ("kw", Color32::from_rgb(207, 142, 109)),
        CompletionKind::Builtin => ("bi", Color32::from_rgb(199, 125, 187)),
    }
}

fn build_highlighted_line(
    text: &str,
    styles: &[HighlightKind],
    font_id: &FontId,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    if styles.len() < text.len() {
        job.append(text, 0.0_f32, text_format(font_id, HighlightKind::Plain));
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
                text_format(font_id, current_kind),
            );
            run_start = byte_idx;
            current_kind = kind;
        }
    }
    job.append(
        &text[run_start..],
        0.0_f32,
        text_format(font_id, current_kind),
    );
    job
}

fn text_format(font_id: &FontId, kind: HighlightKind) -> TextFormat {
    TextFormat {
        font_id: font_id.clone(),
        color: highlight_color(kind),
        ..Default::default()
    }
}

fn highlight_color(kind: HighlightKind) -> Color32 {
    match kind {
        HighlightKind::Plain | HighlightKind::Variable | HighlightKind::Operator => {
            Color32::from_rgb(188, 190, 196)
        }
        HighlightKind::Keyword => Color32::from_rgb(207, 142, 109),
        HighlightKind::String => Color32::from_rgb(106, 171, 115),
        HighlightKind::Comment => Color32::from_rgb(122, 126, 133),
        HighlightKind::Number => Color32::from_rgb(42, 172, 184),
        HighlightKind::Function => Color32::from_rgb(86, 168, 245),
        HighlightKind::Type => Color32::from_rgb(78, 201, 176),
        HighlightKind::Builtin | HighlightKind::Constant | HighlightKind::Property => {
            Color32::from_rgb(199, 125, 187)
        }
        HighlightKind::Decorator => Color32::from_rgb(179, 174, 96),
    }
}
