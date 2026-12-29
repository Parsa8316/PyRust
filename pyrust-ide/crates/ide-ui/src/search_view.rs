use egui::{
    text::LayoutJob, Align, Color32, FontId, Id, Key, Layout, Margin, Order, Pos2, Rect, RichText,
    Rounding, Sense, Stroke, TextFormat,
};
use ide_search::{FileSearchResults, SearchMatch, SearchOptions, SearchSummary};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const MODAL_BG: Color32 = Color32::from_rgb(43, 45, 48);
const MODAL_BORDER: Color32 = Color32::from_rgb(67, 69, 74);
const DIVIDER_COLOR: Color32 = Color32::from_rgb(57, 59, 64);
const INPUT_BG: Color32 = Color32::from_rgb(30, 31, 34);
const INPUT_BORDER: Color32 = Color32::from_rgb(76, 82, 94);
const SELECTED_BG: Color32 = Color32::from_rgb(46, 67, 110);
const HOVER_BG: Color32 = Color32::from_rgb(40, 43, 49);
const PILL_ACTIVE_BG: Color32 = Color32::from_rgb(46, 67, 110);
const PILL_ACTIVE_BORDER: Color32 = Color32::from_rgb(86, 168, 245);
const PILL_INACTIVE_BG: Color32 = Color32::from_rgb(38, 40, 45);
const ACCENT_BLUE: Color32 = Color32::from_rgb(53, 116, 240);
const MATCH_BG: Color32 = Color32::from_rgb(46, 67, 110);
const MATCH_FG: Color32 = Color32::from_rgb(124, 196, 255);
const TEXT_BRIGHT: Color32 = Color32::from_rgb(228, 232, 238);
const TEXT_MUTED: Color32 = Color32::from_rgb(148, 154, 166);
const ERROR_COLOR: Color32 = Color32::from_rgb(240, 118, 112);
const OK_COLOR: Color32 = Color32::from_rgb(106, 171, 115);

#[derive(Debug, Clone)]
pub struct ReplaceAllConfirmState {
    pub total_matches: usize,
    pub total_files: usize,
    pub target_files: Vec<PathBuf>,
    pub options: SearchOptions,
    pub replacement: String,
    just_opened: bool,
}

impl ReplaceAllConfirmState {
    pub fn from_summary(summary: &SearchSummary, options: SearchOptions, replacement: String) -> Self {
        Self {
            total_matches: summary.total_matches,
            total_files: summary.total_files,
            target_files: summary.files.iter().map(|f| f.path.clone()).collect(),
            options,
            replacement,
            just_opened: true,
        }
    }
}

pub enum ReplaceConfirmAction {
    None,
    Cancel,
    Confirm {
        target_files: Vec<PathBuf>,
        options: SearchOptions,
        replacement: String,
    },
}

pub struct SearchPanelState {
    pub options: SearchOptions,
    pub replacement: String,
    pub replace_expanded: bool,
    pub filters_expanded: bool,
    pub searching: bool,
    pub latest_request_id: u64,
    pub summary: Option<SearchSummary>,
    pub collapsed_files: HashSet<PathBuf>,
    pub selected_match: Option<(PathBuf, usize)>,
    pub scroll_to_selected: bool,
    pub reset_scroll_top: bool,
    pub focus_query_input: bool,
    pub last_feedback: Option<(bool, String)>,
}

impl Default for SearchPanelState {
    fn default() -> Self {
        Self {
            options: SearchOptions::default(),
            replacement: String::new(),
            replace_expanded: false,
            filters_expanded: false,
            searching: false,
            latest_request_id: 0,
            summary: None,
            collapsed_files: HashSet::new(),
            selected_match: None,
            scroll_to_selected: false,
            reset_scroll_top: false,
            focus_query_input: false,
            last_feedback: None,
        }
    }
}

impl SearchPanelState {
    pub fn reset_for_workspace(&mut self) {
        self.searching = false;
        self.summary = None;
        self.collapsed_files.clear();
        self.selected_match = None;
        self.scroll_to_selected = false;
        self.reset_scroll_top = false;
        self.last_feedback = None;
    }

    pub fn apply_summary(&mut self, summary: SearchSummary) {
        if summary.request_id != self.latest_request_id {
            return;
        }
        let is_new_request = self.summary.as_ref().map(|s| s.request_id) != Some(summary.request_id);
        self.searching = false;
        self.collapsed_files
            .retain(|p| summary.files.iter().any(|f| &f.path == p));
        if let Some((ref path, idx)) = self.selected_match {
            let valid = summary
                .files
                .iter()
                .find(|f| &f.path == path)
                .is_some_and(|f| idx < f.matches.len());
            if !valid {
                self.selected_match = first_match_key(&summary);
            }
        } else {
            self.selected_match = first_match_key(&summary);
        }
        if is_new_request {
            self.reset_scroll_top = true;
            self.scroll_to_selected = false;
        }
        self.summary = Some(summary);
    }

    pub fn active_match_count(&self) -> usize {
        if self.options.query.is_empty() {
            return 0;
        }
        self.summary.as_ref().map_or(0, |s| s.total_matches)
    }

    pub fn selected_match_data(&self) -> Option<(&Path, &SearchMatch)> {
        let (ref path, idx) = self.selected_match.as_ref()?;
        let summary = self.summary.as_ref()?;
        let file = summary.files.iter().find(|f| &f.path == path)?;
        let mat = file.matches.get(*idx)?;
        Some((file.path.as_path(), mat))
    }
}

#[derive(Debug, Clone)]
pub enum SearchViewAction {
    None,
    RunSearch,
    OpenMatch {
        path: PathBuf,
        line: usize,
        col_char: usize,
        match_len_chars: usize,
    },
    ReplaceSingle {
        path: PathBuf,
        byte_range: (usize, usize),
    },
    ReplaceFile {
        path: PathBuf,
    },
    RequestReplaceAll,
    FocusEditor,
}

pub fn show_search_view(
    ui: &mut egui::Ui,
    state: &mut SearchPanelState,
    modal_open: bool,
) -> SearchViewAction {
    let mut action = SearchViewAction::None;
    let query_input_id = Id::new("pyrust_search_query_input");
    let replace_input_id = Id::new("pyrust_search_replace_input");
    let results_focus_id = Id::new("pyrust_search_results_focus");

    if state.focus_query_input && !modal_open {
        ui.memory_mut(|m| m.request_focus(query_input_id));
        state.focus_query_input = false;
    }

    let query_focused = !modal_open && ui.memory(|m| m.has_focus(query_input_id));
    let replace_focused = !modal_open && ui.memory(|m| m.has_focus(replace_input_id));
    let results_focused = !modal_open && ui.memory(|m| m.has_focus(results_focus_id));

    if !modal_open
        && (query_focused || replace_focused || results_focused)
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape))
    {
        return SearchViewAction::FocusEditor;
    }

    let total_w = ui.available_width().max(240.0_f32);
    let mut query_changed = false;

    // Row 1: expand toggle, search box, option pills, and right-aligned status summary.
    ui.allocate_ui_with_layout(
        egui::vec2(total_w, 26.0_f32),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 5.0_f32;
            let chevron = if state.replace_expanded { "v" } else { ">" };
            if ui
                .add_enabled(!modal_open, egui::Button::new(chevron).small())
                .on_hover_text("Toggle Replace (Ctrl+Shift+R)")
                .clicked()
            {
                state.replace_expanded = !state.replace_expanded;
            }

            let summary_w = if total_w > 640.0_f32 { 195.0_f32 } else { 110.0_f32 };
            let controls_w = 186.0_f32;
            let search_w = (total_w - 28.0_f32 - controls_w - summary_w - 24.0_f32).clamp(110.0_f32, 380.0_f32);

            egui::Frame::none()
                .fill(INPUT_BG)
                .stroke(Stroke::new(
                    1.0_f32,
                    if query_focused {
                        PILL_ACTIVE_BORDER
                    } else {
                        INPUT_BORDER
                    },
                ))
                .rounding(Rounding::same(3.0_f32))
                .inner_margin(Margin::symmetric(6.0_f32, 3.0_f32))
                .show(ui, |ui| {
                    let resp = ui.add_enabled(
                        !modal_open,
                        egui::TextEdit::singleline(&mut state.options.query)
                            .id(query_input_id)
                            .frame(false)
                            .hint_text("Search in project...")
                            .desired_width(search_w),
                    );
                    if resp.changed() {
                        query_changed = true;
                        state.last_feedback = None;
                    }
                    if resp.lost_focus() && !modal_open && ui.input(|i| i.key_pressed(Key::Enter)) {
                        if let Some((path, mat)) = state.selected_match_data() {
                            if !state.searching && !state.options.query.is_empty() {
                                action = SearchViewAction::OpenMatch {
                                    path: path.to_path_buf(),
                                    line: mat.line,
                                    col_char: mat.col_char,
                                    match_len_chars: mat.match_len_chars,
                                };
                            } else {
                                action = SearchViewAction::RunSearch;
                            }
                        } else {
                            action = SearchViewAction::RunSearch;
                        }
                        ui.memory_mut(|m| m.request_focus(query_input_id));
                    }
                });

            if toggle_pill(
                ui,
                !modal_open,
                state.options.case_sensitive,
                "Aa",
                "Match Case",
            ) {
                state.options.case_sensitive = !state.options.case_sensitive;
                query_changed = true;
            }
            if toggle_pill(
                ui,
                !modal_open,
                state.options.whole_word,
                "W",
                "Match Whole Word",
            ) {
                state.options.whole_word = !state.options.whole_word;
                query_changed = true;
            }
            if toggle_pill(
                ui,
                !modal_open,
                state.options.use_regex,
                ".*",
                "Use Regular Expression",
            ) {
                state.options.use_regex = !state.options.use_regex;
                query_changed = true;
            }
            if toggle_pill(
                ui,
                !modal_open,
                state.filters_expanded,
                "Filters",
                "Include / Exclude glob filters",
            ) {
                state.filters_expanded = !state.filters_expanded;
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let status_label = format_summary_text(state);
                ui.add(
                    egui::Label::new(RichText::new(status_label).small().color(TEXT_MUTED))
                        .truncate(),
                );
            });
        },
    );

    // Row 2: Replace input and Replace All button (when expanded).
    if state.replace_expanded {
        ui.add_space(4.0_f32);
        ui.allocate_ui_with_layout(
            egui::vec2(total_w, 26.0_f32),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add_space(25.0_f32);
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                let replace_w = (total_w - 150.0_f32).clamp(110.0_f32, 380.0_f32);
                egui::Frame::none()
                    .fill(INPUT_BG)
                    .stroke(Stroke::new(
                        1.0_f32,
                        if replace_focused {
                            PILL_ACTIVE_BORDER
                        } else {
                            INPUT_BORDER
                        },
                    ))
                    .rounding(Rounding::same(3.0_f32))
                    .inner_margin(Margin::symmetric(6.0_f32, 3.0_f32))
                    .show(ui, |ui| {
                        ui.add_enabled(
                            !modal_open,
                            egui::TextEdit::singleline(&mut state.replacement)
                                .id(replace_input_id)
                                .frame(false)
                                .hint_text(if state.options.use_regex {
                                    "Replace with... ($1, $2 captures)"
                                } else {
                                    "Replace with..."
                                })
                                .desired_width(replace_w),
                        );
                    });

                let can_replace_all = !modal_open
                    && !state.searching
                    && !state.options.query.is_empty()
                    && state
                        .summary
                        .as_ref()
                        .is_some_and(|s| s.error.is_none() && s.total_matches > 0);
                if ui
                    .add_enabled(
                        can_replace_all,
                        egui::Button::new(
                            RichText::new("Replace All")
                                .small()
                                .color(if can_replace_all {
                                    Color32::WHITE
                                } else {
                                    TEXT_MUTED
                                }),
                        )
                        .fill(if can_replace_all {
                            ACCENT_BLUE
                        } else {
                            PILL_INACTIVE_BG
                        }),
                    )
                    .clicked()
                {
                    action = SearchViewAction::RequestReplaceAll;
                }
            },
        );
    }

    // Row 3: Include/Exclude globs and `.gitignore` toggle (when Filters active).
    if state.filters_expanded {
        ui.add_space(4.0_f32);
        ui.allocate_ui_with_layout(
            egui::vec2(total_w, 24.0_f32),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add_space(25.0_f32);
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                let glob_w = ((total_w - 260.0_f32) * 0.5_f32).clamp(90.0_f32, 220.0_f32);

                ui.label(RichText::new("Include:").small().color(TEXT_MUTED));
                egui::Frame::none()
                    .fill(INPUT_BG)
                    .stroke(Stroke::new(1.0_f32, INPUT_BORDER))
                    .rounding(Rounding::same(3.0_f32))
                    .inner_margin(Margin::symmetric(5.0_f32, 2.0_f32))
                    .show(ui, |ui| {
                        if ui
                            .add_enabled(
                                !modal_open,
                                egui::TextEdit::singleline(&mut state.options.include_glob)
                                    .frame(false)
                                    .hint_text("e.g. *.py, *.toml")
                                    .desired_width(glob_w),
                            )
                            .changed()
                        {
                            query_changed = true;
                        }
                    });

                ui.label(RichText::new("Exclude:").small().color(TEXT_MUTED));
                egui::Frame::none()
                    .fill(INPUT_BG)
                    .stroke(Stroke::new(1.0_f32, INPUT_BORDER))
                    .rounding(Rounding::same(3.0_f32))
                    .inner_margin(Margin::symmetric(5.0_f32, 2.0_f32))
                    .show(ui, |ui| {
                        if ui
                            .add_enabled(
                                !modal_open,
                                egui::TextEdit::singleline(&mut state.options.exclude_glob)
                                    .frame(false)
                                    .hint_text("e.g. tests/*")
                                    .desired_width(glob_w),
                            )
                            .changed()
                        {
                            query_changed = true;
                        }
                    });

                if ui
                    .add_enabled(
                        !modal_open,
                        egui::Checkbox::new(&mut state.options.respect_gitignore, ".gitignore"),
                    )
                    .changed()
                {
                    query_changed = true;
                }
            },
        );
    }

    // Inline error or last replace feedback banner.
    if let Some(err) = state.summary.as_ref().and_then(|s| s.error.as_deref()) {
        ui.add_space(3.0_f32);
        ui.add(egui::Label::new(RichText::new(err).small().color(ERROR_COLOR)).wrap());
    } else if let Some((ok, msg)) = &state.last_feedback {
        ui.add_space(3.0_f32);
        let color = if *ok { OK_COLOR } else { ERROR_COLOR };
        ui.add(egui::Label::new(RichText::new(msg).small().color(color)).wrap());
    }

    ui.add_space(4.0_f32);
    ui.separator();

    if query_changed && matches!(action, SearchViewAction::None) {
        action = SearchViewAction::RunSearch;
    }

    // Keyboard navigation across visible matches when focused inside Search.
    if !modal_open && (query_focused || results_focused) {
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::ArrowDown)) {
            move_selection(state, 1);
        } else if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::ArrowUp)) {
            move_selection(state, -1);
        } else if results_focused
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter))
        {
            if let Some((path, mat)) = state.selected_match_data() {
                action = SearchViewAction::OpenMatch {
                    path: path.to_path_buf(),
                    line: mat.line,
                    col_char: mat.col_char,
                    match_len_chars: mat.match_len_chars,
                };
            }
        }
    }

    // Results list
    let mut scroll_area = egui::ScrollArea::vertical()
        .id_salt("pyrust_search_results_scroll")
        .auto_shrink([false, false])
        .enable_scrolling(!modal_open);
    if state.reset_scroll_top {
        scroll_area = scroll_area.vertical_scroll_offset(0.0_f32);
        state.reset_scroll_top = false;
    }

    let scroll_resp = scroll_area.show(ui, |ui| {
            if state.options.query.is_empty() {
                ui.add_space(8.0_f32);
                ui.label(
                    RichText::new(
                        "Type to search across the workspace (Ctrl+Shift+F / Ctrl+Shift+R).",
                    )
                    .weak(),
                );
                return;
            }
            let Some(summary) = state.summary.as_ref() else {
                if state.searching {
                    ui.add_space(8.0_f32);
                    ui.label(RichText::new("Searching...").weak());
                }
                return;
            };
            if summary.error.is_some() {
                return;
            }
            if summary.files.is_empty() {
                ui.add_space(8.0_f32);
                ui.label(RichText::new("No matches found.").weak());
                return;
            }

            let replace_expanded = state.replace_expanded;
            let mut toggle_file: Option<PathBuf> = None;

            for file_res in &summary.files {
                let is_collapsed = state.collapsed_files.contains(&file_res.path);
                render_file_header(
                    ui,
                    file_res,
                    is_collapsed,
                    replace_expanded,
                    modal_open,
                    &mut toggle_file,
                    &mut action,
                );

                if is_collapsed {
                    continue;
                }

                for (idx, mat) in file_res.matches.iter().enumerate() {
                    let is_selected = state
                        .selected_match
                        .as_ref()
                        .is_some_and(|(p, i)| p == &file_res.path && *i == idx);
                    let row_w = ui.available_width().max(160.0_f32);
                    let (row_rect, row_resp) = ui.allocate_exact_size(
                        egui::vec2(row_w, 20.0_f32),
                        if modal_open {
                            Sense::hover()
                        } else {
                            Sense::click()
                        },
                    );
                    if is_selected {
                        ui.painter()
                            .rect_filled(row_rect, Rounding::same(2.0_f32), SELECTED_BG);
                        if state.scroll_to_selected {
                            row_resp.scroll_to_me(Some(Align::Center));
                            state.scroll_to_selected = false;
                        }
                    } else if !modal_open && row_resp.hovered() {
                        ui.painter()
                            .rect_filled(row_rect, Rounding::same(2.0_f32), HOVER_BG);
                    }

                    // Line number right-aligned
                    let line_no_text = format!("{}:", mat.line + 1);
                    let mono_font = FontId::monospace(12.0_f32);
                    ui.painter().text(
                        Pos2::new(row_rect.left() + 56.0_f32, row_rect.center().y),
                        egui::Align2::RIGHT_CENTER,
                        line_no_text,
                        mono_font.clone(),
                        TEXT_MUTED,
                    );

                    // Reserve space for hover `Replace` button when replace mode is open.
                    let btn_w = if replace_expanded { 62.0_f32 } else { 8.0_f32 };
                    let text_clip = Rect::from_min_max(
                        Pos2::new(row_rect.left() + 64.0_f32, row_rect.top()),
                        Pos2::new((row_rect.right() - btn_w).max(row_rect.left() + 80.0_f32), row_rect.bottom()),
                    );
                    let job = build_match_layout_job(mat, &mono_font);
                    let galley = ui.painter().layout_job(job);
                    ui.painter().with_clip_rect(text_clip).galley(
                        Pos2::new(text_clip.left(), row_rect.center().y - galley.size().y * 0.5_f32),
                        galley,
                        TEXT_BRIGHT,
                    );

                    let mut replaced_row = false;
                    if replace_expanded && !modal_open && (row_resp.hovered() || is_selected) {
                        let btn_rect = Rect::from_min_max(
                            Pos2::new(row_rect.right() - 58.0_f32, row_rect.top() + 1.0_f32),
                            Pos2::new(row_rect.right() - 4.0_f32, row_rect.bottom() - 1.0_f32),
                        );
                        let mut child = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(btn_rect)
                                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
                        );
                        if child.small_button("Replace").clicked() {
                            action = SearchViewAction::ReplaceSingle {
                                path: file_res.path.clone(),
                                byte_range: mat.file_byte_range,
                            };
                            replaced_row = true;
                        }
                    }

                    if !replaced_row && !modal_open && row_resp.clicked() {
                        state.selected_match = Some((file_res.path.clone(), idx));
                        ui.memory_mut(|m| m.request_focus(results_focus_id));
                        action = SearchViewAction::OpenMatch {
                            path: file_res.path.clone(),
                            line: mat.line,
                            col_char: mat.col_char,
                            match_len_chars: mat.match_len_chars,
                        };
                    }
                }
            }

            if let Some(path) = toggle_file {
                if !state.collapsed_files.remove(&path) {
                    state.collapsed_files.insert(path);
                }
            }
        });

    ui.interact(
        scroll_resp.inner_rect,
        results_focus_id,
        Sense::focusable_noninteractive(),
    );
    state.scroll_to_selected = false;

    action
}

pub fn show_replace_all_confirm_modal(
    ctx: &egui::Context,
    state: &mut ReplaceAllConfirmState,
) -> ReplaceConfirmAction {
    let screen = ctx.screen_rect();
    let popup_open = ctx.memory(|m| m.any_popup_open());

    if !popup_open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        return ReplaceConfirmAction::Cancel;
    }

    let modal_w = (screen.width() - 48.0_f32).clamp(360.0_f32, 460.0_f32);
    let modal_h = 176.0_f32;
    let card_rect = Rect::from_center_size(screen.center(), egui::vec2(modal_w, modal_h));
    let header_h = 38.0_f32;
    let footer_h = 44.0_f32;
    let body_h = (modal_h - header_h - footer_h - 2.0_f32).max(64.0_f32);

    let primary_pressed = ctx.input(|i| i.pointer.primary_pressed());
    let interact_pos = ctx.input(|i| i.pointer.interact_pos());
    if should_close_on_outside_click(state.just_opened, popup_open, primary_pressed, interact_pos, card_rect)
    {
        return ReplaceConfirmAction::Cancel;
    }

    let mut action = ReplaceConfirmAction::None;

    // Single fullscreen `Order::Foreground` area keeps the backdrop behind the card
    // without calling `move_to_top`.
    egui::Area::new(Id::new("pyrust_replace_all_confirm_modal"))
        .order(Order::Foreground)
        .fixed_pos(screen.min)
        .interactable(true)
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            ui.painter().rect_filled(
                screen,
                Rounding::ZERO,
                Color32::from_rgba_unmultiplied(10, 12, 16, 150),
            );
            ui.interact(
                screen,
                Id::new("pyrust_replace_all_backdrop_sink"),
                Sense::click_and_drag(),
            );

            let mut card_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(card_rect)
                    .layout(Layout::top_down(Align::Min)),
            );

            egui::Frame::none()
                .fill(MODAL_BG)
                .stroke(Stroke::new(1.0_f32, MODAL_BORDER))
                .rounding(Rounding::same(6.0_f32))
                .shadow(egui::epaint::Shadow {
                    offset: egui::vec2(0.0_f32, 10.0_f32),
                    blur: 24.0_f32,
                    spread: 0.0_f32,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, 160),
                })
                .inner_margin(Margin::same(0.0_f32))
                .show(&mut card_ui, |ui| {
                    ui.set_min_size(egui::vec2(modal_w, modal_h));
                    ui.set_max_size(egui::vec2(modal_w, modal_h));
                    ui.spacing_mut().item_spacing = egui::vec2(0.0_f32, 0.0_f32);

                    ui.allocate_ui_with_layout(
                        egui::vec2(modal_w, header_h),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.add_space(14.0_f32);
                            ui.label(
                                RichText::new("Replace in Files")
                                    .size(14.5_f32)
                                    .strong()
                                    .color(TEXT_BRIGHT),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add_space(10.0_f32);
                                if ui
                                    .add(
                                        egui::Button::new(RichText::new("X").color(TEXT_MUTED))
                                            .frame(false),
                                    )
                                    .on_hover_text("Cancel (Esc)")
                                    .clicked()
                                {
                                    action = ReplaceConfirmAction::Cancel;
                                }
                            });
                        },
                    );

                    draw_h_divider(ui, modal_w);

                    ui.allocate_ui_with_layout(
                        egui::vec2(modal_w, body_h),
                        Layout::top_down(Align::Min),
                        |ui| {
                            egui::Frame::none()
                                .inner_margin(Margin::symmetric(14.0_f32, 12.0_f32))
                                .show(ui, |ui| {
                                    let occ_word = if state.total_matches == 1 {
                                        "occurrence"
                                    } else {
                                        "occurrences"
                                    };
                                    let file_word = if state.total_files == 1 {
                                        "file"
                                    } else {
                                        "files"
                                    };
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!(
                                                "Replace {} {occ_word} across {} {file_word}?",
                                                state.total_matches, state.total_files
                                            ))
                                            .color(TEXT_BRIGHT),
                                        )
                                        .wrap(),
                                    );
                                    ui.add_space(6.0_f32);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(
                                                "Closed files are updated directly on disk. Open editable tabs stay undoable with Ctrl+Z.",
                                            )
                                            .small()
                                            .color(TEXT_MUTED),
                                        )
                                        .wrap(),
                                    );
                                });
                        },
                    );

                    draw_h_divider(ui, modal_w);

                    ui.allocate_ui_with_layout(
                        egui::vec2(modal_w, footer_h),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.add_space(12.0_f32);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Replace All").color(Color32::WHITE).strong(),
                                    )
                                    .fill(ACCENT_BLUE)
                                    .min_size(egui::vec2(96.0_f32, 26.0_f32)),
                                )
                                .clicked()
                            {
                                action = ReplaceConfirmAction::Confirm {
                                    target_files: state.target_files.clone(),
                                    options: state.options.clone(),
                                    replacement: state.replacement.clone(),
                                };
                            }
                            ui.add_space(8.0_f32);
                            if ui
                                .add(
                                    egui::Button::new("Cancel")
                                        .min_size(egui::vec2(72.0_f32, 26.0_f32)),
                                )
                                .clicked()
                            {
                                action = ReplaceConfirmAction::Cancel;
                            }
                        },
                    );
                });
        });

    state.just_opened = false;
    action
}

fn should_close_on_outside_click(
    just_opened: bool,
    popup_open: bool,
    primary_pressed: bool,
    interact_pos: Option<Pos2>,
    card_rect: Rect,
) -> bool {
    !just_opened && !popup_open && primary_pressed && interact_pos.is_some_and(|p| !card_rect.contains(p))
}

fn render_file_header(
    ui: &mut egui::Ui,
    file_res: &FileSearchResults,
    is_collapsed: bool,
    replace_expanded: bool,
    modal_open: bool,
    toggle_file: &mut Option<PathBuf>,
    action: &mut SearchViewAction,
) {
    let row_w = ui.available_width().max(160.0_f32);
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(row_w, 22.0_f32),
        if modal_open {
            Sense::hover()
        } else {
            Sense::click()
        },
    );
    if !modal_open && resp.hovered() {
        ui.painter()
            .rect_filled(rect, Rounding::same(2.0_f32), HOVER_BG);
    }

    let chevron = if is_collapsed { ">" } else { "v" };
    let (tag, tag_color) = file_badge(&file_res.path);
    let mono = FontId::monospace(11.5_f32);
    let text_font = FontId::proportional(12.5_f32);

    ui.painter().text(
        Pos2::new(rect.left() + 10.0_f32, rect.center().y),
        egui::Align2::CENTER_CENTER,
        chevron,
        mono.clone(),
        TEXT_MUTED,
    );
    let tag_galley = ui.painter().layout_no_wrap(tag.to_owned(), mono, tag_color);
    let tag_w = tag_galley.size().x;
    ui.painter().galley(
        Pos2::new(rect.left() + 20.0_f32, rect.center().y - tag_galley.size().y * 0.5_f32),
        tag_galley,
        tag_color,
    );
    let path_x = rect.left() + 20.0_f32 + tag_w + 6.0_f32;
    let label = format!("{}  ({})", file_res.rel_path, file_res.matches.len());
    ui.painter().text(
        Pos2::new(path_x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        text_font,
        TEXT_BRIGHT,
    );

    let mut clicked_replace = false;
    if replace_expanded && !modal_open {
        let btn_rect = Rect::from_min_max(
            Pos2::new(rect.right() - 88.0_f32, rect.top() + 2.0_f32),
            Pos2::new(rect.right() - 6.0_f32, rect.bottom() - 2.0_f32),
        );
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(btn_rect)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        if child.small_button("Replace File").clicked() {
            *action = SearchViewAction::ReplaceFile {
                path: file_res.path.clone(),
            };
            clicked_replace = true;
        }
    }

    if !clicked_replace && !modal_open && resp.clicked() {
        *toggle_file = Some(file_res.path.clone());
    }
}

fn toggle_pill(
    ui: &mut egui::Ui,
    enabled: bool,
    active: bool,
    label: &str,
    tooltip: &str,
) -> bool {
    let fill = if active {
        PILL_ACTIVE_BG
    } else {
        PILL_INACTIVE_BG
    };
    let stroke = if active {
        Stroke::new(1.0_f32, PILL_ACTIVE_BORDER)
    } else {
        Stroke::new(1.0_f32, INPUT_BORDER)
    };
    let text_color = if active { TEXT_BRIGHT } else { TEXT_MUTED };
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(label).small().color(text_color))
            .fill(fill)
            .stroke(stroke)
            .rounding(Rounding::same(3.0_f32)),
    )
    .on_hover_text(tooltip)
    .clicked()
}

fn build_match_layout_job(mat: &SearchMatch, font_id: &FontId) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let text = &mat.line_text;
    let start = mat.match_start_byte.min(text.len());
    let end = mat.match_end_byte.min(text.len()).max(start);
    let safe_start = floor_char_boundary(text, start);
    let safe_end = ceil_char_boundary(text, end);

    let normal_fmt = TextFormat {
        font_id: font_id.clone(),
        color: TEXT_BRIGHT,
        ..Default::default()
    };
    let match_fmt = TextFormat {
        font_id: font_id.clone(),
        color: MATCH_FG,
        background: MATCH_BG,
        ..Default::default()
    };

    if safe_start > 0 {
        job.append(&text[..safe_start], 0.0_f32, normal_fmt.clone());
    }
    if safe_end > safe_start {
        job.append(&text[safe_start..safe_end], 0.0_f32, match_fmt);
    }
    if safe_end < text.len() {
        job.append(&text[safe_end..], 0.0_f32, normal_fmt);
    }
    job
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn ceil_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

fn format_summary_text(state: &SearchPanelState) -> String {
    if state.searching {
        return "Searching...".to_owned();
    }
    let Some(ref summary) = state.summary else {
        return String::new();
    };
    if summary.error.is_some() {
        return "Invalid pattern".to_owned();
    }
    if summary.truncated {
        return format!(
            "{}+ matches in {} files (truncated)",
            summary.total_matches, summary.total_files
        );
    }
    let m_word = if summary.total_matches == 1 {
        "match"
    } else {
        "matches"
    };
    let f_word = if summary.total_files == 1 {
        "file"
    } else {
        "files"
    };
    format!(
        "{} {m_word} in {} {f_word} ({} ms)",
        summary.total_matches, summary.total_files, summary.elapsed_ms
    )
}

fn first_match_key(summary: &SearchSummary) -> Option<(PathBuf, usize)> {
    summary
        .files
        .iter()
        .find(|f| !f.matches.is_empty())
        .map(|f| (f.path.clone(), 0))
}

fn move_selection(state: &mut SearchPanelState, delta: isize) {
    let Some(ref summary) = state.summary else {
        return;
    };
    let mut flat = Vec::new();
    for file in &summary.files {
        if state.collapsed_files.contains(&file.path) {
            continue;
        }
        for idx in 0..file.matches.len() {
            flat.push((file.path.clone(), idx));
        }
    }
    if flat.is_empty() {
        return;
    }
    let cur = state
        .selected_match
        .as_ref()
        .and_then(|sel| flat.iter().position(|item| item == sel));
    let next = match cur {
        Some(idx) => {
            let len = flat.len() as isize;
            ((idx as isize + delta).rem_euclid(len)) as usize
        }
        None => 0,
    };
    let next_key = flat[next].clone();
    if state.selected_match.as_ref() != Some(&next_key) {
        state.selected_match = Some(next_key);
        state.scroll_to_selected = true;
    }
}

fn draw_h_divider(ui: &mut egui::Ui, width: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 1.0_f32), Sense::hover());
    ui.painter().rect_filled(rect, Rounding::ZERO, DIVIDER_COLOR);
}

fn file_badge(path: &Path) -> (&'static str, Color32) {
    match path.extension().and_then(|e| e.to_str()) {
        Some("py" | "pyi" | "pyw") => ("[py]", Color32::from_rgb(112, 184, 255)),
        Some("ipynb") => ("[nb]", Color32::from_rgb(245, 165, 75)),
        Some("toml" | "yaml" | "yml" | "json") => ("[cfg]", Color32::from_rgb(210, 170, 110)),
        Some("md" | "txt") => ("[doc]", Color32::from_rgb(140, 195, 145)),
        Some("rs") => ("[rs]", Color32::from_rgb(225, 145, 115)),
        _ => ("[file]", Color32::from_rgb(175, 178, 185)),
    }
}

#[cfg(test)]
mod tests {
    use super::should_close_on_outside_click;
    use egui::{Pos2, Rect};

    #[test]
    fn confirm_modal_outside_click_respects_bounds_popup_and_opening_frame() {
        let card = Rect::from_min_max(Pos2::new(100.0, 100.0), Pos2::new(500.0, 300.0));
        assert!(!should_close_on_outside_click(true, false, true, Some(Pos2::new(10.0, 10.0)), card));
        assert!(!should_close_on_outside_click(false, true, true, Some(Pos2::new(10.0, 10.0)), card));
        assert!(!should_close_on_outside_click(false, false, true, Some(Pos2::new(200.0, 200.0)), card));
        assert!(should_close_on_outside_click(false, false, true, Some(Pos2::new(10.0, 10.0)), card));
    }
}
