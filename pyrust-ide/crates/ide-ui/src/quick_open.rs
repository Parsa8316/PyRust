use egui::{
    Color32, FontId, Id, Key, Margin, Order, Pos2, Rect, Rounding, Sense, Stroke, TextFormat,
};
use ide_core::{QuickOpenItem, QuickOpenKind, QuickOpenMode};
use ide_editor::Document;
use std::collections::HashSet;
use std::path::Path;

const MODAL_BG: Color32 = Color32::from_rgb(43, 45, 48);
const MODAL_BORDER: Color32 = Color32::from_rgb(67, 69, 74);
const INPUT_BG: Color32 = Color32::from_rgb(30, 31, 34);
const SELECTED_ROW_BG: Color32 = Color32::from_rgb(46, 67, 110);
const HOVER_ROW_BG: Color32 = Color32::from_rgb(53, 56, 62);
const MATCH_HIGHLIGHT: Color32 = Color32::from_rgb(108, 182, 255);
const TITLE_COLOR: Color32 = Color32::from_rgb(228, 232, 238);
const SUBTITLE_COLOR: Color32 = Color32::from_rgb(140, 146, 158);
const MAX_LIST_HEIGHT: f32 = 360.0;
const ROW_HEIGHT: f32 = 28.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteMode {
    Files,
    WorkspaceSymbols,
    DocumentSymbols,
    GoToLine,
}

impl PaletteMode {
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Files => "",
            Self::WorkspaceSymbols => "#",
            Self::DocumentSymbols => "@",
            Self::GoToLine => ":",
        }
    }

    pub fn backend_mode(self) -> Option<QuickOpenMode> {
        match self {
            Self::Files => Some(QuickOpenMode::Files),
            Self::WorkspaceSymbols => Some(QuickOpenMode::WorkspaceSymbols),
            Self::DocumentSymbols => Some(QuickOpenMode::DocumentSymbols),
            Self::GoToLine => None,
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Files => "Search project files... (# symbols, @ structure, : line)",
            Self::WorkspaceSymbols => "Search classes, functions, methods across workspace...",
            Self::DocumentSymbols => "Search classes and functions in current file...",
            Self::GoToLine => "Enter line[:column] (e.g. 42 or 42:12)...",
        }
    }
}

pub struct QuickOpenState {
    pub raw_input: String,
    pub selected: usize,
    pub items: Vec<QuickOpenItem>,
    pub active_request_id: u64,
    last_dispatched: Option<(QuickOpenMode, String, Option<u64>)>,
    focus_input: bool,
    focus_attempts: u8,
    was_window_focused: bool,
    just_opened: bool,
    last_card_rect: Option<Rect>,
    scroll_to_selected: bool,
}

impl QuickOpenState {
    pub fn open_with_mode(mode: PaletteMode) -> Self {
        Self {
            raw_input: mode.prefix().to_owned(),
            selected: 0,
            items: Vec::new(),
            active_request_id: 0,
            last_dispatched: None,
            focus_input: true,
            focus_attempts: 3,
            was_window_focused: true,
            just_opened: true,
            last_card_rect: None,
            scroll_to_selected: false,
        }
    }

    pub fn switch_mode(&mut self, mode: PaletteMode) {
        let (_, query) = parse_palette_input(&self.raw_input);
        let new_input = format!("{}{}", mode.prefix(), query);
        if self.raw_input != new_input {
            self.raw_input = new_input;
            self.selected = 0;
            self.items.clear();
            self.last_dispatched = None;
            self.scroll_to_selected = true;
        }
        self.focus_input = true;
        self.focus_attempts = 3;
    }

    pub fn apply_results(&mut self, request_id: u64, items: Vec<QuickOpenItem>) {
        if request_id != self.active_request_id {
            return;
        }
        self.items = items;
        if self.items.is_empty() {
            self.selected = 0;
        } else if self.selected >= self.items.len() {
            self.selected = self.items.len() - 1;
        }
    }
}

pub enum QuickOpenAction {
    None,
    Close,
    QueryBackend {
        mode: QuickOpenMode,
        query: String,
    },
    Accept(QuickOpenItem),
}

pub fn parse_palette_input(raw: &str) -> (PaletteMode, &str) {
    if let Some(rest) = raw.strip_prefix('#') {
        (PaletteMode::WorkspaceSymbols, rest)
    } else if let Some(rest) = raw.strip_prefix('@') {
        (PaletteMode::DocumentSymbols, rest)
    } else if let Some(rest) = raw.strip_prefix(':') {
        (PaletteMode::GoToLine, rest)
    } else {
        (PaletteMode::Files, raw)
    }
}

fn should_close_on_backdrop_click(
    just_opened: bool,
    popup_open: bool,
    primary_pressed: bool,
    interact_pos: Option<Pos2>,
    card_rect: Option<Rect>,
) -> bool {
    if just_opened || popup_open || !primary_pressed {
        return false;
    }
    match (interact_pos, card_rect) {
        (Some(pos), Some(rect)) => !rect.contains(pos),
        _ => false,
    }
}

pub fn show_quick_open(
    ctx: &egui::Context,
    state: &mut QuickOpenState,
    active_doc_id: Option<u64>,
    active_text_doc: Option<&Document>,
) -> QuickOpenAction {
    let screen = ctx.screen_rect();
    let mut action = QuickOpenAction::None;

    // Recover search box focus automatically when the OS window regains focus (e.g. after `rfd::FileDialog`).
    let window_focused = ctx.input(|i| i.focused);
    if !state.was_window_focused && window_focused {
        state.focus_input = true;
        state.focus_attempts = 3;
    }
    state.was_window_focused = window_focused;

    let popup_open = ctx.memory(|m| m.any_popup_open());
    // Consume palette navigation keys BEFORE rendering TextEdit so no keystrokes leak or steal focus.
    let (escape, up, down, enter) = ctx.input_mut(|i| {
        (
            !popup_open && i.consume_key(egui::Modifiers::NONE, Key::Escape),
            i.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
            i.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
            i.consume_key(egui::Modifiers::NONE, Key::Enter),
        )
    });
    if escape {
        return QuickOpenAction::Close;
    }

    let primary_pressed = ctx.input(|i| i.pointer.primary_pressed());
    let interact_pos = ctx.input(|i| i.pointer.interact_pos());
    if should_close_on_backdrop_click(
        state.just_opened,
        popup_open,
        primary_pressed,
        interact_pos,
        state.last_card_rect,
    ) {
        return QuickOpenAction::Close;
    }

    let modal_width = (screen.width() - 48.0_f32).clamp(320.0_f32, 620.0_f32);
    let modal_x = screen.center().x - modal_width * 0.5_f32;
    let modal_y = (screen.top() + 68.0_f32)
        .min((screen.bottom() - 220.0_f32).max(screen.top() + 16.0_f32));

    let mut accepted_item: Option<QuickOpenItem> = None;
    let mut switch_to_mode: Option<PaletteMode> = None;
    let (current_mode, current_query) = parse_palette_input(&state.raw_input);
    let current_query_owned = current_query.to_owned();

    // Evaluate Go to Line instantaneously on the active text document.
    let goto_line_preview = if current_mode == PaletteMode::GoToLine {
        Some(build_goto_line_items(
            active_doc_id,
            active_text_doc,
            &current_query_owned,
        ))
    } else {
        None
    };

    let display_items: &[QuickOpenItem] = match &goto_line_preview {
        Some(preview) => preview.as_slice(),
        None => state.items.as_slice(),
    };

    if up && !display_items.is_empty() {
        state.selected = if state.selected == 0 {
            display_items.len() - 1
        } else {
            state.selected - 1
        };
        state.scroll_to_selected = true;
    } else if down && !display_items.is_empty() {
        state.selected = (state.selected + 1) % display_items.len();
        state.scroll_to_selected = true;
    }

    if enter {
        if let Some(item) = display_items.get(state.selected).cloned() {
            if item.path.is_some() || item.doc_id.is_some() {
                return QuickOpenAction::Accept(item);
            }
        }
    }

    // Single fullscreen `Order::Foreground` area paints the backdrop behind the card so
    // the backdrop can never cover the modal and no `move_to_top` call is needed.
    let mut rendered_card_rect = None;
    egui::Area::new(Id::new("pyrust_quick_open_modal"))
        .order(Order::Foreground)
        .fixed_pos(screen.min)
        .interactable(true)
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            ui.painter().rect_filled(
                screen,
                Rounding::ZERO,
                Color32::from_rgba_unmultiplied(10, 12, 16, 130),
            );
            ui.interact(
                screen,
                Id::new("pyrust_quick_open_backdrop_sink"),
                Sense::click_and_drag(),
            );

            let card_bounds = Rect::from_min_max(
                Pos2::new(modal_x, modal_y),
                Pos2::new(modal_x + modal_width, (screen.bottom() - 16.0_f32).max(modal_y + 120.0_f32)),
            );
            let mut card_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(card_bounds)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );

            rendered_card_rect = Some(
                egui::Frame::none()
                    .fill(MODAL_BG)
                    .stroke(Stroke::new(1.0_f32, MODAL_BORDER))
                    .rounding(Rounding::same(6.0_f32))
                    .shadow(egui::epaint::Shadow {
                        offset: egui::vec2(0.0_f32, 10.0_f32),
                        blur: 24.0_f32,
                        spread: 0.0_f32,
                        color: Color32::from_rgba_unmultiplied(0, 0, 0, 140),
                    })
                    .inner_margin(Margin::same(10.0_f32))
                    .show(&mut card_ui, |ui| {
                    ui.set_width(modal_width - 20.0_f32);
                    ui.spacing_mut().item_spacing.y = 8.0_f32;

                    // Mode indicator pills (clickable to switch mode live).
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        for (mode, label) in [
                            (PaletteMode::Files, "Files"),
                            (PaletteMode::WorkspaceSymbols, "# Symbols"),
                            (PaletteMode::DocumentSymbols, "@ Structure"),
                            (PaletteMode::GoToLine, ": Line"),
                        ] {
                            let active = current_mode == mode;
                            let fill = if active {
                                SELECTED_ROW_BG
                            } else {
                                Color32::from_rgb(52, 55, 61)
                            };
                            let stroke = if active {
                                Stroke::new(1.0_f32, Color32::from_rgb(86, 168, 245))
                            } else {
                                Stroke::new(1.0_f32, Color32::from_rgb(67, 69, 74))
                            };
                            let text_color = if active {
                                Color32::from_rgb(232, 238, 248)
                            } else {
                                Color32::from_rgb(168, 174, 186)
                            };
                            let btn = egui::Button::new(
                                egui::RichText::new(label).small().color(text_color),
                            )
                            .fill(fill)
                            .stroke(stroke)
                            .rounding(Rounding::same(4.0_f32));
                            if ui.add(btn).clicked() {
                                switch_to_mode = Some(mode);
                            }
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new("Esc to close")
                                    .small()
                                    .color(SUBTITLE_COLOR),
                            );
                        });
                    });

                    // Single-line auto-focused search input.
                    egui::Frame::none()
                        .fill(INPUT_BG)
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(76, 82, 94)))
                        .rounding(Rounding::same(4.0_f32))
                        .inner_margin(Margin::symmetric(8.0_f32, 6.0_f32))
                        .show(ui, |ui| {
                            let edit = egui::TextEdit::singleline(&mut state.raw_input)
                                .desired_width(f32::INFINITY)
                                .frame(false)
                                .font(FontId::monospace(14.0_f32))
                                .hint_text(current_mode.hint());
                            let resp = ui.add(edit);
                            if state.focus_input
                                || (state.focus_attempts > 0 && !resp.has_focus())
                            {
                                resp.request_focus();
                                if state.focus_input {
                                    // Keep the caret at the end when opened with a prefilled prefix (`#`, `@`, `:`).
                                    if let Some(mut edit_state) =
                                        egui::TextEdit::load_state(ui.ctx(), resp.id)
                                    {
                                        let end = egui::text::CCursor::new(
                                            state.raw_input.chars().count(),
                                        );
                                        edit_state.cursor.set_char_range(Some(
                                            egui::text::CCursorRange::one(end),
                                        ));
                                        edit_state.store(ui.ctx(), resp.id);
                                    }
                                    state.focus_input = false;
                                }
                            }
                            if resp.has_focus() {
                                state.focus_attempts = 0;
                            } else if state.focus_attempts > 0 && window_focused {
                                state.focus_attempts -= 1;
                            }
                            if resp.changed() {
                                state.selected = 0;
                                state.scroll_to_selected = true;
                            }
                        });

                    // Scrollable results list.
                    if display_items.is_empty() {
                        let empty_msg = match current_mode {
                            PaletteMode::Files => "No matching files.",
                            PaletteMode::WorkspaceSymbols => "No matching symbols.",
                            PaletteMode::DocumentSymbols => "No symbols in current file.",
                            PaletteMode::GoToLine => "Enter a line number.",
                        };
                        ui.add_space(6.0_f32);
                        ui.label(egui::RichText::new(empty_msg).color(SUBTITLE_COLOR).small());
                        ui.add_space(6.0_f32);
                    } else {
                        let selected_idx = state.selected.min(display_items.len() - 1);
                        egui::ScrollArea::vertical()
                            .id_salt("pyrust_quick_open_scroll")
                            .max_height(MAX_LIST_HEIGHT)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 2.0_f32;
                                for (idx, item) in display_items.iter().enumerate() {
                                    let is_selected = idx == selected_idx;
                                    let (row_rect, resp) = ui.allocate_exact_size(
                                        egui::vec2(ui.available_width(), ROW_HEIGHT),
                                        Sense::click(),
                                    );

                                    if is_selected {
                                        ui.painter().rect_filled(
                                            row_rect,
                                            Rounding::same(4.0_f32),
                                            SELECTED_ROW_BG,
                                        );
                                        if state.scroll_to_selected {
                                            resp.scroll_to_me(None);
                                        }
                                    } else if resp.hovered() {
                                        ui.painter().rect_filled(
                                            row_rect,
                                            Rounding::same(4.0_f32),
                                            HOVER_ROW_BG,
                                        );
                                    }

                                    let (badge, badge_color, is_file_badge) =
                                        item_badge(item, current_mode);
                                    let badge_w = if is_file_badge { 36.0_f32 } else { 20.0_f32 };
                                    let badge_rect = Rect::from_center_size(
                                        Pos2::new(
                                            row_rect.left() + 8.0_f32 + badge_w * 0.5_f32,
                                            row_rect.center().y,
                                        ),
                                        egui::vec2(badge_w, 18.0_f32),
                                    );
                                    ui.painter().rect_filled(
                                        badge_rect,
                                        Rounding::same(3.0_f32),
                                        Color32::from_rgba_unmultiplied(
                                            badge_color.r(),
                                            badge_color.g(),
                                            badge_color.b(),
                                            38,
                                        ),
                                    );
                                    let ui_fs = crate::theme::ui_font_size(ui.ctx());
                                    ui.painter().text(
                                        badge_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        badge,
                                        FontId::monospace((ui_fs - 2.5_f32).max(11.0_f32)),
                                        badge_color,
                                    );

                                    // Muted right-aligned subtitle.
                                    let subtitle_text = truncate_left(&item.subtitle, 42);
                                    let sub_galley = ui.painter().layout_no_wrap(
                                        subtitle_text,
                                        FontId::monospace((ui_fs - 1.5_f32).max(11.5_f32)),
                                        SUBTITLE_COLOR,
                                    );
                                    let sub_width = sub_galley.size().x;
                                    let sub_x = (row_rect.right() - 10.0_f32 - sub_width)
                                        .max(badge_rect.right() + 120.0_f32);
                                    ui.painter().galley(
                                        Pos2::new(
                                            sub_x,
                                            row_rect.center().y - sub_galley.size().y * 0.5_f32,
                                        ),
                                        sub_galley,
                                        SUBTITLE_COLOR,
                                    );

                                    // Title with matched character highlighting.
                                    let title_font = FontId::monospace((ui_fs - 0.5_f32).max(12.0_f32));
                                    let title_job =
                                        build_highlighted_title(&item.title, &item.match_indices, title_font);
                                    let title_galley = ui.painter().layout_job(title_job);
                                    let title_x = badge_rect.right() + 10.0_f32;
                                    let max_title_x = (sub_x - 10.0_f32).max(title_x + 20.0_f32);
                                    let title_clip = Rect::from_min_max(
                                        Pos2::new(title_x, row_rect.top()),
                                        Pos2::new(max_title_x, row_rect.bottom()),
                                    );
                                    ui.painter().with_clip_rect(title_clip).galley(
                                        Pos2::new(
                                            title_x,
                                            row_rect.center().y - title_galley.size().y * 0.5_f32,
                                        ),
                                        title_galley,
                                        TITLE_COLOR,
                                    );

                                    if resp.clicked() {
                                        state.selected = idx;
                                        if item.path.is_some() || item.doc_id.is_some() {
                                            accepted_item = Some(item.clone());
                                        }
                                    }
                                }
                                state.scroll_to_selected = false;
                            });
                    }
                    })
                    .response
                    .rect,
            );
        });

    state.last_card_rect = rendered_card_rect;
    state.just_opened = false;

    if let Some(mode) = switch_to_mode {
        state.switch_mode(mode);
    }

    if let Some(item) = accepted_item {
        return QuickOpenAction::Accept(item);
    }

    // Dispatch backend query only when `(mode, query, active_doc_id)` actually changed.
    let (new_mode, new_query) = parse_palette_input(&state.raw_input);
    if let Some(backend_mode) = new_mode.backend_mode() {
        let key = (backend_mode, new_query.to_owned(), active_doc_id);
        if state.last_dispatched.as_ref() != Some(&key) {
            state.last_dispatched = Some(key.clone());
            action = QuickOpenAction::QueryBackend {
                mode: key.0,
                query: key.1,
            };
        }
    } else {
        state.last_dispatched = None;
    }

    action
}

fn build_goto_line_items(
    active_doc_id: Option<u64>,
    active_text_doc: Option<&Document>,
    raw_query: &str,
) -> Vec<QuickOpenItem> {
    let (Some(doc_id), Some(doc)) = (active_doc_id, active_text_doc) else {
        return vec![QuickOpenItem {
            title: "Open a text file to jump to a line".to_owned(),
            subtitle: String::new(),
            kind: QuickOpenKind::File,
            path: None,
            doc_id: None,
            line: None,
            col: None,
            match_indices: Vec::new(),
        }];
    };

    let total_lines = doc.len_lines().max(1);
    let trimmed = raw_query.trim();
    if trimmed.is_empty() {
        let (cur_line, cur_col) = doc.cursor_line_col();
        let preview = line_preview(doc, cur_line);
        return vec![QuickOpenItem {
            title: format!("Current: Line {}, Column {}", cur_line + 1, cur_col + 1),
            subtitle: format!("{preview}  (1..={total_lines})"),
            kind: QuickOpenKind::File,
            path: doc.path.clone(),
            doc_id: Some(doc_id),
            line: Some(cur_line),
            col: Some(cur_col),
            match_indices: Vec::new(),
        }];
    }

    let mut parts = trimmed.split(':');
    let line_part = parts.next().unwrap_or("").trim();
    let col_part = parts.next().map(str::trim);
    if parts.next().is_some() {
        return vec![invalid_goto_item(total_lines)];
    }

    let Ok(parsed_line) = line_part.parse::<usize>() else {
        return vec![invalid_goto_item(total_lines)];
    };
    let parsed_col = match col_part {
        Some("") | None => 1usize,
        Some(c) => match c.parse::<usize>() {
            Ok(val) => val,
            Err(_) => return vec![invalid_goto_item(total_lines)],
        },
    };

    let target_line = parsed_line.clamp(1, total_lines) - 1;
    let max_col = doc.line_len_chars_no_newline(target_line);
    let target_col = parsed_col.saturating_sub(1).min(max_col);
    let clamped_note = if parsed_line == 0 || parsed_line > total_lines {
        " (clamped)"
    } else {
        ""
    };
    let preview = line_preview(doc, target_line);

    vec![QuickOpenItem {
        title: format!(
            "Line {}, Column {}{}",
            target_line + 1,
            target_col + 1,
            clamped_note
        ),
        subtitle: format!("{preview}  (1..={total_lines})"),
        kind: QuickOpenKind::File,
        path: doc.path.clone(),
        doc_id: Some(doc_id),
        line: Some(target_line),
        col: Some(target_col),
        match_indices: Vec::new(),
    }]
}

fn invalid_goto_item(total_lines: usize) -> QuickOpenItem {
    QuickOpenItem {
        title: "Enter line or line:column".to_owned(),
        subtitle: format!("Valid lines: 1..={total_lines}"),
        kind: QuickOpenKind::File,
        path: None,
        doc_id: None,
        line: None,
        col: None,
        match_indices: Vec::new(),
    }
}

fn line_preview(doc: &Document, line_idx: usize) -> String {
    let cow = doc.line_cow(line_idx);
    let trimmed = cow.trim();
    if trimmed.is_empty() {
        return "(blank line)".to_owned();
    }
    if trimmed.chars().count() > 48 {
        let mut s: String = trimmed.chars().take(48).collect();
        s.push_str("...");
        s
    } else {
        trimmed.to_owned()
    }
}

fn item_badge(item: &QuickOpenItem, mode: PaletteMode) -> (&'static str, Color32, bool) {
    if mode == PaletteMode::GoToLine {
        return (":", Color32::from_rgb(86, 168, 245), false);
    }
    match item.kind {
        QuickOpenKind::File => {
            let (tag, color) = item
                .path
                .as_deref()
                .map(file_badge)
                .unwrap_or(("[file]", Color32::from_rgb(175, 178, 185)));
            (tag, color, true)
        }
        QuickOpenKind::Class => ("C", Color32::from_rgb(78, 201, 176), false),
        QuickOpenKind::Function => ("f", Color32::from_rgb(86, 168, 245), false),
        QuickOpenKind::Method => ("m", Color32::from_rgb(179, 146, 240), false),
        QuickOpenKind::Variable => ("v", Color32::from_rgb(224, 155, 92), false),
        QuickOpenKind::Parameter => ("p", Color32::from_rgb(218, 178, 115), false),
        QuickOpenKind::Module => ("M", Color32::from_rgb(179, 146, 240), false),
        QuickOpenKind::ImportAlias => ("i", Color32::from_rgb(112, 202, 214), false),
    }
}

fn file_badge(path: &Path) -> (&'static str, Color32) {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("py" | "pyi" | "pyw") => ("[py]", Color32::from_rgb(112, 184, 255)),
        Some("ipynb") => ("[nb]", Color32::from_rgb(245, 165, 75)),
        Some("toml" | "yaml" | "yml" | "json" | "cfg" | "ini") => {
            ("[cfg]", Color32::from_rgb(210, 170, 110))
        }
        Some("md" | "txt") => ("[doc]", Color32::from_rgb(140, 195, 145)),
        Some("rs") => ("[rs]", Color32::from_rgb(225, 145, 115)),
        _ => ("[file]", Color32::from_rgb(175, 178, 185)),
    }
}

fn build_highlighted_title(
    title: &str,
    match_indices: &[usize],
    font_id: FontId,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    if match_indices.is_empty() {
        job.append(
            title,
            0.0_f32,
            TextFormat {
                font_id,
                color: TITLE_COLOR,
                ..Default::default()
            },
        );
        return job;
    }

    let matched: HashSet<usize> = match_indices.iter().copied().collect();
    let mut current_buf = String::new();
    let mut current_hit = false;

    for (char_idx, ch) in title.chars().enumerate() {
        let hit = matched.contains(&char_idx);
        if !current_buf.is_empty() && hit != current_hit {
            append_title_run(&mut job, &current_buf, current_hit, &font_id);
            current_buf.clear();
        }
        current_hit = hit;
        current_buf.push(ch);
    }
    if !current_buf.is_empty() {
        append_title_run(&mut job, &current_buf, current_hit, &font_id);
    }
    job
}

fn append_title_run(
    job: &mut egui::text::LayoutJob,
    text: &str,
    highlighted: bool,
    font_id: &FontId,
) {
    let format = if highlighted {
        TextFormat {
            font_id: font_id.clone(),
            color: MATCH_HIGHLIGHT,
            background: Color32::from_rgba_unmultiplied(108, 182, 255, 36),
            ..Default::default()
        }
    } else {
        TextFormat {
            font_id: font_id.clone(),
            color: TITLE_COLOR,
            ..Default::default()
        }
    };
    job.append(text, 0.0_f32, format);
}

fn truncate_left(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        text.to_owned()
    } else {
        let tail: String = text.chars().skip(count - max_chars + 1).collect();
        format!("...{tail}")
    }
}

#[cfg(test)]
mod tests {
    use super::should_close_on_backdrop_click;
    use egui::{Pos2, Rect};

    #[test]
    fn backdrop_click_closes_only_outside_card_and_after_opening_frame() {
        let card = Rect::from_min_max(Pos2::new(200.0, 68.0), Pos2::new(820.0, 460.0));
        let inside = Pos2::new(400.0, 180.0);
        let outside = Pos2::new(100.0, 300.0);

        assert!(!should_close_on_backdrop_click(
            true,
            false,
            true,
            Some(outside),
            Some(card)
        ));
        assert!(!should_close_on_backdrop_click(
            false,
            true,
            true,
            Some(outside),
            Some(card)
        ));
        assert!(!should_close_on_backdrop_click(
            false,
            false,
            true,
            Some(inside),
            Some(card)
        ));
        assert!(!should_close_on_backdrop_click(
            false,
            false,
            false,
            Some(outside),
            Some(card)
        ));
        assert!(!should_close_on_backdrop_click(
            false,
            false,
            true,
            Some(outside),
            None
        ));
        assert!(should_close_on_backdrop_click(
            false,
            false,
            true,
            Some(outside),
            Some(card)
        ));
    }
}
