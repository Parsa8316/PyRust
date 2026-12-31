use crate::icons::{close_icon_button, paint_entry_icon, EntryIconKind};
use crate::theme::{ui_font_size, IdeTheme};
use crate::ui_kit::{danger_solid_button, primary_button, subtle_button_sized};
use egui::{
    text::{CCursor, CCursorRange},
    Align, Color32, CursorIcon, FontId, Id, Key, Layout, Margin, Order, Pos2, Rect, RichText,
    Rounding, Sense, Stroke,
};
use ide_core::{resolve_new_file_name, validate_entry_name, LocaleTable, NewFileKind};
use std::path::{Path, PathBuf};

const ERROR_COLOR: Color32 = Color32::from_rgb(240, 118, 112);
const HEADER_HEIGHT: f32 = 38.0;
const FOOTER_HEIGHT: f32 = 44.0;
const DIVIDER_THICKNESS: f32 = 1.0;
const TYPE_COLUMN_WIDTH: f32 = 180.0;

#[derive(Debug, Clone)]
pub enum TreeDialogKind {
    NewFile {
        parent_dir: PathBuf,
        file_kind: NewFileKind,
    },
    NewFolder {
        parent_dir: PathBuf,
    },
    Rename {
        target: PathBuf,
        original_name: String,
        is_dir: bool,
    },
    Delete {
        target: PathBuf,
        name: String,
        is_dir: bool,
    },
}

pub struct TreeDialogState {
    pub kind: TreeDialogKind,
    pub input: String,
    pub error_text: Option<String>,
    just_opened: bool,
    focus_input: bool,
}

impl TreeDialogState {
    pub fn new_file(parent_dir: PathBuf) -> Self {
        Self::new_file_with_kind(parent_dir, NewFileKind::Python)
    }

    pub fn new_file_with_kind(parent_dir: PathBuf, file_kind: NewFileKind) -> Self {
        Self {
            kind: TreeDialogKind::NewFile {
                parent_dir,
                file_kind,
            },
            input: String::new(),
            error_text: None,
            just_opened: true,
            focus_input: true,
        }
    }

    pub fn new_folder(parent_dir: PathBuf) -> Self {
        Self {
            kind: TreeDialogKind::NewFolder { parent_dir },
            input: String::new(),
            error_text: None,
            just_opened: true,
            focus_input: true,
        }
    }

    pub fn rename(target: PathBuf, is_dir: bool) -> Self {
        let original_name = target
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self {
            input: original_name.clone(),
            kind: TreeDialogKind::Rename {
                target,
                original_name,
                is_dir,
            },
            error_text: None,
            just_opened: true,
            focus_input: true,
        }
    }

    pub fn delete(target: PathBuf, is_dir: bool) -> Self {
        let name = target
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| target.display().to_string());
        Self {
            kind: TreeDialogKind::Delete {
                target,
                name,
                is_dir,
            },
            input: String::new(),
            error_text: None,
            just_opened: true,
            focus_input: false,
        }
    }
}

pub enum TreeDialogAction {
    None,
    Cancel,
    ConfirmCreateFile {
        parent_dir: PathBuf,
        name: String,
        kind: NewFileKind,
    },
    ConfirmCreateFolder {
        parent_dir: PathBuf,
        name: String,
    },
    ConfirmRename {
        target: PathBuf,
        new_name: String,
    },
    ConfirmDelete {
        target: PathBuf,
    },
}

fn validate_dialog_input(state: &TreeDialogState) -> Result<String, String> {
    match &state.kind {
        TreeDialogKind::NewFile {
            parent_dir,
            file_kind,
        } => {
            let final_name = resolve_new_file_name(&state.input, *file_kind);
            validate_entry_name(&final_name)?;
            if parent_dir.join(&final_name).symlink_metadata().is_ok() {
                return Err(format!("'{final_name}' already exists."));
            }
            Ok(final_name)
        }
        TreeDialogKind::NewFolder { parent_dir } => {
            let name = state.input.clone();
            validate_entry_name(&name)?;
            if parent_dir.join(&name).symlink_metadata().is_ok() {
                return Err(format!("'{name}' already exists."));
            }
            Ok(name)
        }
        TreeDialogKind::Rename {
            target,
            original_name,
            ..
        } => {
            let new_name = state.input.clone();
            validate_entry_name(&new_name)?;
            if new_name != *original_name
                && new_name.to_lowercase() != original_name.to_lowercase()
            {
                if let Some(parent) = target.parent() {
                    if parent.join(&new_name).symlink_metadata().is_ok() {
                        return Err(format!("An item named '{new_name}' already exists."));
                    }
                }
            }
            Ok(new_name)
        }
        TreeDialogKind::Delete { .. } => Ok(String::new()),
    }
}

fn stem_selection_len(name: &str, is_dir: bool) -> usize {
    if is_dir {
        return name.chars().count();
    }
    if let Some((stem, ext)) = name.rsplit_once('.') {
        if !stem.is_empty() && !ext.is_empty() {
            return stem.chars().count();
        }
    }
    name.chars().count()
}

fn file_kind_icon(kind: NewFileKind) -> EntryIconKind {
    match kind {
        NewFileKind::Python => EntryIconKind::Python,
        NewFileKind::Notebook => EntryIconKind::Notebook,
        NewFileKind::Text => EntryIconKind::Markdown,
        NewFileKind::Custom => EntryIconKind::GenericFile,
    }
}

pub fn show_tree_dialog(
    ctx: &egui::Context,
    state: &mut TreeDialogState,
    theme: &IdeTheme,
    locale: &LocaleTable,
) -> TreeDialogAction {
    let screen = ctx.screen_rect();
    let ui_fs = ui_font_size(ctx);
    let popup_open = ctx.memory(|m| m.any_popup_open());

    if !popup_open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        return TreeDialogAction::Cancel;
    }

    let is_delete = matches!(state.kind, TreeDialogKind::Delete { .. });
    let is_new_file = matches!(state.kind, TreeDialogKind::NewFile { .. });
    let modal_w = if is_new_file {
        (screen.width() - 48.0_f32).clamp(480.0_f32, 560.0_f32)
    } else {
        (screen.width() - 48.0_f32).clamp(360.0_f32, 460.0_f32)
    };
    let modal_h = if is_new_file {
        262.0_f32
    } else if is_delete {
        176.0_f32
    } else {
        190.0_f32
    };
    let card_rect = Rect::from_center_size(screen.center(), egui::vec2(modal_w, modal_h));
    let body_h = (modal_h - HEADER_HEIGHT - FOOTER_HEIGHT - DIVIDER_THICKNESS * 2.0_f32)
        .max(64.0_f32);

    let primary_pressed = ctx.input(|i| i.pointer.primary_pressed());
    let interact_pos = ctx.input(|i| i.pointer.interact_pos());
    if !state.just_opened
        && !popup_open
        && primary_pressed
        && interact_pos.is_some_and(|p| !card_rect.contains(p))
    {
        return TreeDialogAction::Cancel;
    }

    let validation = validate_dialog_input(state);
    let display_error = state
        .error_text
        .as_deref()
        .or_else(|| {
            if !is_delete && !state.input.is_empty() {
                validation.as_ref().err().map(String::as_str)
            } else {
                None
            }
        })
        .map(str::to_owned);

    let enter_pressed = !state.just_opened
        && !popup_open
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));

    let (title, prompt, confirm_label, cancel_label) = match &state.kind {
        TreeDialogKind::NewFile { parent_dir, .. } => (
            locale.get("dialog.new_file.title").to_owned(),
            format!("In: {}", short_dir_label(parent_dir)),
            locale.get("dialog.new_file.create").to_owned(),
            locale.get("dialog.new_file.cancel").to_owned(),
        ),
        TreeDialogKind::NewFolder { parent_dir } => (
            "New Folder".to_owned(),
            format!("In: {}", short_dir_label(parent_dir)),
            "Create".to_owned(),
            locale.get("btn.cancel").to_owned(),
        ),
        TreeDialogKind::Rename { is_dir, .. } => (
            if *is_dir {
                "Rename Folder"
            } else {
                "Rename File"
            }
            .to_owned(),
            "Enter new name:".to_owned(),
            "Rename".to_owned(),
            locale.get("btn.cancel").to_owned(),
        ),
        TreeDialogKind::Delete { name, is_dir, .. } => (
            if *is_dir {
                "Delete Folder"
            } else {
                "Delete File"
            }
            .to_owned(),
            if *is_dir {
                format!(
                    "Permanently delete folder '{name}' and all of its contents? This cannot be undone."
                )
            } else {
                format!("Permanently delete file '{name}'? This cannot be undone.")
            },
            locale.get("btn.delete").to_owned(),
            locale.get("btn.cancel").to_owned(),
        ),
    };

    let backdrop_alpha = if theme.is_light { 105 } else { 150 };
    let mut action = TreeDialogAction::None;
    let mut trigger_confirm = enter_pressed;

    // Single fullscreen `Order::Foreground` area keeps backdrop strictly behind the card
    // without calling `move_to_top`.
    egui::Area::new(Id::new("pyrust_tree_dialog_modal"))
        .order(Order::Foreground)
        .fixed_pos(screen.min)
        .interactable(true)
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            ui.painter().rect_filled(
                screen,
                Rounding::ZERO,
                Color32::from_rgba_unmultiplied(10, 12, 16, backdrop_alpha),
            );
            ui.interact(
                screen,
                Id::new("pyrust_tree_dialog_backdrop_sink"),
                Sense::click_and_drag(),
            );

            let mut card_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(card_rect)
                    .layout(Layout::top_down(Align::Min)),
            );

            egui::Frame::none()
                .fill(theme.card_bg)
                .stroke(Stroke::new(1.0_f32, theme.border))
                .rounding(Rounding::same(8.0_f32))
                .shadow(egui::epaint::Shadow {
                    offset: egui::vec2(0.0_f32, 10.0_f32),
                    blur: 24.0_f32,
                    spread: 0.0_f32,
                    color: Color32::from_rgba_unmultiplied(
                        0,
                        0,
                        0,
                        if theme.is_light { 45 } else { 150 },
                    ),
                })
                .inner_margin(Margin::same(0.0_f32))
                .show(&mut card_ui, |ui| {
                    ui.set_min_size(egui::vec2(modal_w, modal_h));
                    ui.set_max_size(egui::vec2(modal_w, modal_h));
                    ui.spacing_mut().item_spacing = egui::vec2(0.0_f32, 0.0_f32);

                    // Header
                    ui.allocate_ui_with_layout(
                        egui::vec2(modal_w, HEADER_HEIGHT),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.add_space(14.0_f32);
                            ui.label(
                                RichText::new(&title)
                                    .font(FontId::proportional((ui_fs + 1.0_f32).max(14.5_f32)))
                                    .strong()
                                    .color(theme.text_primary),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add_space(10.0_f32);
                                if close_icon_button(ui, theme).clicked() {
                                    action = TreeDialogAction::Cancel;
                                }
                            });
                        },
                    );

                    draw_h_divider(ui, modal_w, theme);

                    // Body
                    if is_new_file {
                        render_new_file_body(
                            ctx,
                            ui,
                            state,
                            &prompt,
                            display_error.as_deref(),
                            modal_w,
                            body_h,
                            ui_fs,
                            theme,
                            locale,
                        );
                    } else {
                        ui.allocate_ui_with_layout(
                            egui::vec2(modal_w, body_h),
                            Layout::top_down(Align::Min),
                            |ui| {
                                egui::Frame::none()
                                    .inner_margin(Margin::symmetric(14.0_f32, 12.0_f32))
                                    .show(ui, |ui| {
                                        ui.spacing_mut().item_spacing.y = 7.0_f32;
                                        ui.add(
                                            egui::Label::new(RichText::new(&prompt).color(
                                                if is_delete {
                                                    theme.text_primary
                                                } else {
                                                    theme.text_muted
                                                },
                                            ))
                                            .wrap(),
                                        );

                                        if !is_delete {
                                            let hint = match &state.kind {
                                                TreeDialogKind::NewFolder { .. } => "folder_name",
                                                TreeDialogKind::Rename { .. } => "new_name",
                                                _ => "",
                                            };
                                            let input_id = Id::new("pyrust_tree_dialog_input");
                                            let out = egui::Frame::none()
                                                .fill(theme.input_bg)
                                                .stroke(Stroke::new(1.0_f32, theme.border))
                                                .rounding(Rounding::same(5.0_f32))
                                                .inner_margin(Margin::symmetric(8.0_f32, 5.0_f32))
                                                .show(ui, |ui| {
                                                    egui::TextEdit::singleline(&mut state.input)
                                                        .id(input_id)
                                                        .frame(false)
                                                        .hint_text(hint)
                                                        .desired_width(f32::INFINITY)
                                                        .show(ui)
                                                })
                                                .inner;

                                            if out.response.changed() {
                                                state.error_text = None;
                                            }

                                            if state.focus_input {
                                                ui.memory_mut(|m| m.request_focus(input_id));
                                                if let TreeDialogKind::Rename {
                                                    original_name,
                                                    is_dir,
                                                    ..
                                                } = &state.kind
                                                {
                                                    let end =
                                                        stem_selection_len(original_name, *is_dir);
                                                    let mut te_state = out.state;
                                                    te_state.cursor.set_char_range(Some(
                                                        CCursorRange::two(
                                                            CCursor::new(0),
                                                            CCursor::new(end),
                                                        ),
                                                    ));
                                                    te_state.store(ctx, input_id);
                                                }
                                                state.focus_input = false;
                                            }
                                        }

                                        if let Some(err) = &display_error {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(err).small().color(ERROR_COLOR),
                                                )
                                                .wrap(),
                                            );
                                        }
                                    });
                            },
                        );
                    }

                    draw_h_divider(ui, modal_w, theme);

                    // Footer
                    ui.allocate_ui_with_layout(
                        egui::vec2(modal_w, FOOTER_HEIGHT),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.add_space(12.0_f32);
                            let can_confirm = is_delete || validation.is_ok();
                            let confirm_resp = if is_delete {
                                danger_solid_button(
                                    ui,
                                    theme,
                                    &confirm_label,
                                    can_confirm,
                                    egui::vec2(82.0_f32, 26.0_f32),
                                )
                            } else {
                                primary_button(
                                    ui,
                                    theme,
                                    &confirm_label,
                                    can_confirm,
                                    egui::vec2(82.0_f32, 26.0_f32),
                                )
                            };
                            if confirm_resp.clicked() {
                                trigger_confirm = true;
                            }
                            ui.add_space(8.0_f32);
                            if subtle_button_sized(
                                ui,
                                theme,
                                &cancel_label,
                                true,
                                egui::vec2(72.0_f32, 26.0_f32),
                            )
                            .clicked()
                            {
                                action = TreeDialogAction::Cancel;
                            }
                        },
                    );
                });
        });

    state.just_opened = false;

    if matches!(action, TreeDialogAction::None) && trigger_confirm {
        match &state.kind {
            TreeDialogKind::Delete { target, .. } => {
                action = TreeDialogAction::ConfirmDelete {
                    target: target.clone(),
                };
            }
            TreeDialogKind::NewFile {
                parent_dir,
                file_kind,
            } => match validation {
                Ok(name) => {
                    action = TreeDialogAction::ConfirmCreateFile {
                        parent_dir: parent_dir.clone(),
                        name,
                        kind: *file_kind,
                    };
                }
                Err(err) => state.error_text = Some(err),
            },
            TreeDialogKind::NewFolder { parent_dir } => match validation {
                Ok(name) => {
                    action = TreeDialogAction::ConfirmCreateFolder {
                        parent_dir: parent_dir.clone(),
                        name,
                    };
                }
                Err(err) => state.error_text = Some(err),
            },
            TreeDialogKind::Rename { target, .. } => match validation {
                Ok(new_name) => {
                    action = TreeDialogAction::ConfirmRename {
                        target: target.clone(),
                        new_name,
                    };
                }
                Err(err) => state.error_text = Some(err),
            },
        }
    }

    action
}

#[allow(clippy::too_many_arguments)]
fn render_new_file_body(
    _ctx: &egui::Context,
    ui: &mut egui::Ui,
    state: &mut TreeDialogState,
    prompt: &str,
    display_error: Option<&str>,
    modal_w: f32,
    body_h: f32,
    ui_fs: f32,
    theme: &IdeTheme,
    locale: &LocaleTable,
) {
    let mut selected_kind = match &state.kind {
        TreeDialogKind::NewFile { file_kind, .. } => *file_kind,
        _ => return,
    };
    let mut kind_changed = false;

    ui.allocate_ui_with_layout(
        egui::vec2(modal_w, body_h),
        Layout::left_to_right(Align::Min),
        |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0_f32, 0.0_f32);

            // Left column: 4 selectable file-type options
            let (left_bg_rect, _) =
                ui.allocate_exact_size(egui::vec2(TYPE_COLUMN_WIDTH, body_h), Sense::hover());
            ui.painter()
                .rect_filled(left_bg_rect, Rounding::ZERO, theme.panel_bg);
            let mut left_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(left_bg_rect)
                    .layout(Layout::top_down(Align::Min)),
            );
            egui::Frame::none()
                .inner_margin(Margin::symmetric(10.0_f32, 10.0_f32))
                .show(&mut left_ui, |ui| {
                    ui.set_max_width(TYPE_COLUMN_WIDTH - 20.0_f32);
                    ui.label(
                        RichText::new(locale.get("dialog.new_file.type_heading"))
                            .font(FontId::proportional((ui_fs - 1.5_f32).max(11.0_f32)))
                            .strong()
                            .color(theme.text_muted),
                    );
                    ui.add_space(6.0_f32);

                    for &kind in NewFileKind::ALL {
                        let is_selected = selected_kind == kind;
                        let row_h = (ui_fs + 16.0_f32).max(30.0_f32);
                        let (row_rect, resp) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), row_h),
                            Sense::click(),
                        );
                        let resp = if resp.hovered() {
                            resp.on_hover_cursor(CursorIcon::PointingHand)
                        } else {
                            resp
                        };

                        let fill = if is_selected {
                            Color32::from_rgba_unmultiplied(
                                theme.accent.r(),
                                theme.accent.g(),
                                theme.accent.b(),
                                if theme.is_light { 30 } else { 44 },
                            )
                        } else if resp.hovered() {
                            theme.hover_bg
                        } else {
                            Color32::TRANSPARENT
                        };
                        ui.painter()
                            .rect_filled(row_rect, Rounding::same(6.0_f32), fill);
                        if is_selected {
                            let bar = Rect::from_min_max(
                                Pos2::new(row_rect.left() + 2.0_f32, row_rect.top() + 6.0_f32),
                                Pos2::new(row_rect.left() + 5.0_f32, row_rect.bottom() - 6.0_f32),
                            );
                            ui.painter()
                                .rect_filled(bar, Rounding::same(2.0_f32), theme.accent);
                        }

                        let icon_rect = Rect::from_center_size(
                            Pos2::new(row_rect.left() + 19.0_f32, row_rect.center().y),
                            egui::vec2(16.0_f32, 16.0_f32),
                        );
                        paint_entry_icon(
                            ui.painter(),
                            icon_rect,
                            file_kind_icon(kind),
                            theme,
                            false,
                        );

                        ui.painter().text(
                            Pos2::new(row_rect.left() + 34.0_f32, row_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            locale.get(kind.locale_key()),
                            FontId::proportional((ui_fs - 0.8_f32).max(12.0_f32)),
                            if is_selected {
                                theme.text_primary
                            } else {
                                theme.text_muted
                            },
                        );

                        if resp.clicked() && !is_selected {
                            selected_kind = kind;
                            kind_changed = true;
                        }
                        ui.add_space(4.0_f32);
                    }
                });

            // Vertical divider
            let (vdiv_rect, _) =
                ui.allocate_exact_size(egui::vec2(DIVIDER_THICKNESS, body_h), Sense::hover());
            ui.painter()
                .rect_filled(vdiv_rect, Rounding::ZERO, theme.divider);

            // Right column: target path, filename input, live preview, inline validation
            let right_w = (modal_w - TYPE_COLUMN_WIDTH - DIVIDER_THICKNESS).max(200.0_f32);
            let (right_rect, _) =
                ui.allocate_exact_size(egui::vec2(right_w, body_h), Sense::hover());
            let mut right_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(right_rect)
                    .layout(Layout::top_down(Align::Min)),
            );
            egui::Frame::none()
                .inner_margin(Margin::symmetric(16.0_f32, 14.0_f32))
                .show(&mut right_ui, |ui| {
                    ui.set_max_width(right_w - 32.0_f32);
                    ui.spacing_mut().item_spacing.y = 8.0_f32;

                    ui.add(
                        egui::Label::new(
                            RichText::new(prompt)
                                .font(FontId::proportional((ui_fs - 1.2_f32).max(11.5_f32)))
                                .color(theme.text_muted),
                        )
                        .wrap(),
                    );

                    ui.label(
                        RichText::new(locale.get("dialog.new_file.name_label"))
                            .font(FontId::proportional((ui_fs - 0.5_f32).max(12.0_f32)))
                            .strong()
                            .color(theme.text_primary),
                    );

                    let input_id = Id::new("pyrust_tree_dialog_input");
                    let has_error = display_error.is_some();
                    let is_focused = ui.memory(|m| m.has_focus(input_id));
                    let input_stroke = if has_error {
                        Stroke::new(1.0_f32, ERROR_COLOR)
                    } else if is_focused {
                        Stroke::new(1.2_f32, theme.accent)
                    } else {
                        Stroke::new(1.0_f32, theme.border)
                    };
                    let out = egui::Frame::none()
                        .fill(theme.input_bg)
                        .stroke(input_stroke)
                        .rounding(Rounding::same(5.0_f32))
                        .inner_margin(Margin::symmetric(9.0_f32, 6.0_f32))
                        .show(ui, |ui| {
                            egui::TextEdit::singleline(&mut state.input)
                                .id(input_id)
                                .frame(false)
                                .hint_text(locale.get(selected_kind.hint_locale_key()))
                                .desired_width(f32::INFINITY)
                                .show(ui)
                        })
                        .inner;

                    if out.response.changed() {
                        state.error_text = None;
                    }
                    if state.focus_input || kind_changed {
                        ui.memory_mut(|m| m.request_focus(input_id));
                        state.focus_input = false;
                    }

                    // Live preview of final filename
                    let preview_name = resolve_new_file_name(&state.input, selected_kind);
                    if !preview_name.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0_f32;
                            ui.label(
                                RichText::new(locale.get("dialog.new_file.preview"))
                                    .font(FontId::proportional((ui_fs - 1.2_f32).max(11.5_f32)))
                                    .color(theme.text_muted),
                            );
                            egui::Frame::none()
                                .fill(theme.panel_bg)
                                .stroke(Stroke::new(1.0_f32, theme.divider))
                                .rounding(Rounding::same(4.0_f32))
                                .inner_margin(Margin::symmetric(6.0_f32, 1.5_f32))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(&preview_name)
                                            .font(FontId::monospace(
                                                (ui_fs - 1.2_f32).max(11.5_f32),
                                            ))
                                            .color(if has_error {
                                                ERROR_COLOR
                                            } else {
                                                theme.text_primary
                                            }),
                                    );
                                });
                        });
                    }

                    if let Some(err) = display_error {
                        ui.add(
                            egui::Label::new(
                                RichText::new(err)
                                    .font(FontId::proportional((ui_fs - 1.2_f32).max(11.5_f32)))
                                    .color(ERROR_COLOR),
                            )
                            .wrap(),
                        );
                    }
                });
        },
    );

    if kind_changed {
        if let TreeDialogKind::NewFile { file_kind, .. } = &mut state.kind {
            *file_kind = selected_kind;
        }
        state.error_text = None;
    }
}

fn draw_h_divider(ui: &mut egui::Ui, width: f32, theme: &IdeTheme) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, DIVIDER_THICKNESS), Sense::hover());
    ui.painter()
        .rect_filled(rect, Rounding::ZERO, theme.divider);
}

fn short_dir_label(dir: &Path) -> String {
    let s = dir.display().to_string();
    if s.chars().count() > 42 {
        let tail: String = s
            .chars()
            .rev()
            .take(39)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        format!("...{tail}")
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ide_editor::NotebookDocument;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn created_notebook_matches_ide_editor_schema_and_opens_cleanly() {
        assert_eq!(
            ide_core::minimal_notebook_json(),
            ide_editor::minimal_notebook_json()
        );
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "pyrust_nb_dialog_{}_{nonce}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = ide_core::create_new_file(&dir, "demo", NewFileKind::Notebook)
            .expect("create notebook file");
        let nb = NotebookDocument::from_file(path).expect("open created notebook");
        assert_eq!(nb.cells.len(), 1);
        assert_eq!(nb.cells[0].kind, ide_editor::CellKind::Code);
        assert!(nb.cells[0].outputs.is_empty());
        assert_eq!(nb.cells[0].execution_count, None);
        assert!(nb.cells[0].doc.is_python());
        assert_eq!(nb.cells[0].doc.to_string_content(), "");
        assert!(!nb.is_dirty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
