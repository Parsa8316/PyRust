use egui::{
    text::{CCursor, CCursorRange},
    Align, Color32, Id, Key, Layout, Margin, Order, Rect, Rounding, Sense, Stroke,
};
use ide_core::validate_entry_name;
use std::path::{Path, PathBuf};

const MODAL_BG: Color32 = Color32::from_rgb(43, 45, 48);
const MODAL_BORDER: Color32 = Color32::from_rgb(67, 69, 74);
const DIVIDER_COLOR: Color32 = Color32::from_rgb(57, 59, 64);
const INPUT_BG: Color32 = Color32::from_rgb(30, 31, 34);
const INPUT_BORDER: Color32 = Color32::from_rgb(76, 82, 94);
const ACCENT_BLUE: Color32 = Color32::from_rgb(53, 116, 240);
const DANGER_RED: Color32 = Color32::from_rgb(212, 72, 68);
const TEXT_BRIGHT: Color32 = Color32::from_rgb(228, 232, 238);
const TEXT_MUTED: Color32 = Color32::from_rgb(148, 154, 166);
const ERROR_COLOR: Color32 = Color32::from_rgb(240, 118, 112);

const HEADER_HEIGHT: f32 = 38.0;
const FOOTER_HEIGHT: f32 = 44.0;
const DIVIDER_THICKNESS: f32 = 1.0;

#[derive(Debug, Clone)]
pub enum TreeDialogKind {
    NewPythonFile {
        parent_dir: PathBuf,
    },
    NewFile {
        parent_dir: PathBuf,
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
    pub fn new_python_file(parent_dir: PathBuf) -> Self {
        Self {
            kind: TreeDialogKind::NewPythonFile { parent_dir },
            input: String::new(),
            error_text: None,
            just_opened: true,
            focus_input: true,
        }
    }

    pub fn new_file(parent_dir: PathBuf) -> Self {
        Self {
            kind: TreeDialogKind::NewFile { parent_dir },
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

fn resolved_python_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('.') {
        trimmed.to_owned()
    } else {
        format!("{trimmed}.py")
    }
}

fn validate_dialog_input(state: &TreeDialogState) -> Result<String, String> {
    match &state.kind {
        TreeDialogKind::NewPythonFile { parent_dir } => {
            let final_name = resolved_python_name(&state.input);
            validate_entry_name(&final_name)?;
            if parent_dir.join(&final_name).symlink_metadata().is_ok() {
                return Err(format!("'{final_name}' already exists."));
            }
            Ok(final_name)
        }
        TreeDialogKind::NewFile { parent_dir } => {
            let name = state.input.clone();
            validate_entry_name(&name)?;
            if parent_dir.join(&name).symlink_metadata().is_ok() {
                return Err(format!("'{name}' already exists."));
            }
            Ok(name)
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

pub fn show_tree_dialog(ctx: &egui::Context, state: &mut TreeDialogState) -> TreeDialogAction {
    let screen = ctx.screen_rect();
    let popup_open = ctx.memory(|m| m.any_popup_open());

    if !popup_open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        return TreeDialogAction::Cancel;
    }

    let is_delete = matches!(state.kind, TreeDialogKind::Delete { .. });
    let modal_w = (screen.width() - 48.0_f32).clamp(360.0_f32, 460.0_f32);
    let modal_h = if is_delete { 176.0_f32 } else { 190.0_f32 };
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

    let (title, prompt, confirm_label) = match &state.kind {
        TreeDialogKind::NewPythonFile { parent_dir } => (
            "New Python File",
            format!("In: {}", short_dir_label(parent_dir)),
            "Create",
        ),
        TreeDialogKind::NewFile { parent_dir } => (
            "New File",
            format!("In: {}", short_dir_label(parent_dir)),
            "Create",
        ),
        TreeDialogKind::NewFolder { parent_dir } => (
            "New Folder",
            format!("In: {}", short_dir_label(parent_dir)),
            "Create",
        ),
        TreeDialogKind::Rename { is_dir, .. } => (
            if *is_dir {
                "Rename Folder"
            } else {
                "Rename File"
            },
            "Enter new name:".to_owned(),
            "Rename",
        ),
        TreeDialogKind::Delete { name, is_dir, .. } => (
            if *is_dir {
                "Delete Folder"
            } else {
                "Delete File"
            },
            if *is_dir {
                format!(
                    "Permanently delete folder '{name}' and all of its contents? This cannot be undone."
                )
            } else {
                format!("Permanently delete file '{name}'? This cannot be undone.")
            },
            "Delete",
        ),
    };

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
                Color32::from_rgba_unmultiplied(10, 12, 16, 150),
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

                    // Header
                    ui.allocate_ui_with_layout(
                        egui::vec2(modal_w, HEADER_HEIGHT),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.add_space(14.0_f32);
                            ui.label(
                                egui::RichText::new(title)
                                    .size(14.5_f32)
                                    .strong()
                                    .color(TEXT_BRIGHT),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add_space(10.0_f32);
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new("X").color(TEXT_MUTED),
                                        )
                                        .frame(false),
                                    )
                                    .on_hover_text("Cancel (Esc)")
                                    .clicked()
                                {
                                    action = TreeDialogAction::Cancel;
                                }
                            });
                        },
                    );

                    draw_h_divider(ui, modal_w);

                    // Body
                    ui.allocate_ui_with_layout(
                        egui::vec2(modal_w, body_h),
                        Layout::top_down(Align::Min),
                        |ui| {
                            egui::Frame::none()
                                .inner_margin(Margin::symmetric(14.0_f32, 12.0_f32))
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 7.0_f32;
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(prompt).color(if is_delete {
                                                TEXT_BRIGHT
                                            } else {
                                                TEXT_MUTED
                                            }),
                                        )
                                        .wrap(),
                                    );

                                    if !is_delete {
                                        let hint = match &state.kind {
                                            TreeDialogKind::NewPythonFile { .. } => {
                                                "module_name (.py added automatically)"
                                            }
                                            TreeDialogKind::NewFile { .. } => "filename.ext",
                                            TreeDialogKind::NewFolder { .. } => "folder_name",
                                            TreeDialogKind::Rename { .. } => "new_name",
                                            TreeDialogKind::Delete { .. } => "",
                                        };
                                        let input_id = Id::new("pyrust_tree_dialog_input");
                                        let out = egui::Frame::none()
                                            .fill(INPUT_BG)
                                            .stroke(Stroke::new(1.0_f32, INPUT_BORDER))
                                            .rounding(Rounding::same(4.0_f32))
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
                                                let end = stem_selection_len(original_name, *is_dir);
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

                                        if matches!(state.kind, TreeDialogKind::NewPythonFile { .. })
                                            && display_error.is_none()
                                            && !state.input.trim().is_empty()
                                        {
                                            let preview = resolved_python_name(&state.input);
                                            ui.label(
                                                egui::RichText::new(format!("Will create: {preview}"))
                                                    .small()
                                                    .color(TEXT_MUTED),
                                            );
                                        }
                                    }

                                    if let Some(err) = &display_error {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(err)
                                                    .small()
                                                    .color(ERROR_COLOR),
                                            )
                                            .wrap(),
                                        );
                                    }
                                });
                        },
                    );

                    draw_h_divider(ui, modal_w);

                    // Footer
                    ui.allocate_ui_with_layout(
                        egui::vec2(modal_w, FOOTER_HEIGHT),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.add_space(12.0_f32);
                            let can_confirm = is_delete || validation.is_ok();
                            let btn_fill = if is_delete { DANGER_RED } else { ACCENT_BLUE };
                            let btn = egui::Button::new(
                                egui::RichText::new(confirm_label)
                                    .color(if can_confirm {
                                        Color32::WHITE
                                    } else {
                                        TEXT_MUTED
                                    })
                                    .strong(),
                            )
                            .fill(if can_confirm {
                                btn_fill
                            } else {
                                Color32::from_rgb(56, 59, 66)
                            })
                            .min_size(egui::vec2(82.0_f32, 26.0_f32));

                            if ui.add_enabled(can_confirm, btn).clicked() {
                                trigger_confirm = true;
                            }
                            ui.add_space(8.0_f32);
                            if ui
                                .add(
                                    egui::Button::new("Cancel")
                                        .min_size(egui::vec2(72.0_f32, 26.0_f32)),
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
            TreeDialogKind::NewPythonFile { parent_dir }
            | TreeDialogKind::NewFile { parent_dir } => match validation {
                Ok(name) => {
                    action = TreeDialogAction::ConfirmCreateFile {
                        parent_dir: parent_dir.clone(),
                        name,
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

fn draw_h_divider(ui: &mut egui::Ui, width: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, DIVIDER_THICKNESS), Sense::hover());
    ui.painter().rect_filled(rect, Rounding::ZERO, DIVIDER_COLOR);
}

fn short_dir_label(dir: &Path) -> String {
    let s = dir.display().to_string();
    if s.chars().count() > 54 {
        let tail: String = s.chars().rev().take(51).collect::<Vec<_>>().into_iter().rev().collect();
        format!("...{tail}")
    } else {
        s
    }
}
