use egui::{
    Align, Align2, Color32, FontId, Id, Key, Layout, Margin, Order, Pos2, Rect, Rounding, Sense,
    Stroke,
};
use ide_runtime::{
    base_interpreters, validate_project_config, NewProjectConfig, ProjectEnvSetup, ProjectTemplate,
    PythonInterpreter,
};
use std::path::PathBuf;

const MODAL_BG: Color32 = Color32::from_rgb(43, 45, 48);
const SIDEBAR_BG: Color32 = Color32::from_rgb(35, 37, 41);
const MODAL_BORDER: Color32 = Color32::from_rgb(67, 69, 74);
const DIVIDER_COLOR: Color32 = Color32::from_rgb(57, 59, 64);
const INPUT_BG: Color32 = Color32::from_rgb(30, 31, 34);
const INPUT_BORDER: Color32 = Color32::from_rgb(76, 82, 94);
const SELECTED_BG: Color32 = Color32::from_rgb(46, 67, 110);
const SELECTED_BORDER: Color32 = Color32::from_rgb(86, 168, 245);
const HOVER_BG: Color32 = Color32::from_rgb(48, 51, 58);
const ACCENT_BLUE: Color32 = Color32::from_rgb(53, 116, 240);
const TEXT_BRIGHT: Color32 = Color32::from_rgb(228, 232, 238);
const TEXT_MUTED: Color32 = Color32::from_rgb(148, 154, 166);
const ERROR_COLOR: Color32 = Color32::from_rgb(240, 118, 112);

const HEADER_HEIGHT: f32 = 42.0;
const FOOTER_HEIGHT: f32 = 48.0;
const SIDEBAR_WIDTH: f32 = 195.0;
const DIVIDER_THICKNESS: f32 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvMode {
    NewVenv,
    Existing,
}

pub struct NewProjectState {
    pub name: String,
    pub location: String,
    pub template: ProjectTemplate,
    pub include_drf: bool,
    pub env_mode: EnvMode,
    pub selected_base_idx: usize,
    pub selected_existing_idx: usize,
    pub install_packages: bool,
    pub use_uv: bool,
    pub creating: bool,
    pub step_text: String,
    pub error_text: Option<String>,
    just_opened: bool,
    focus_name: bool,
}

impl NewProjectState {
    pub fn new(default_parent: PathBuf, uv_available: bool) -> Self {
        Self {
            name: "my_project".to_owned(),
            location: default_parent.display().to_string(),
            template: ProjectTemplate::PurePython,
            include_drf: false,
            env_mode: EnvMode::NewVenv,
            selected_base_idx: 0,
            selected_existing_idx: 0,
            install_packages: false,
            use_uv: uv_available,
            creating: false,
            step_text: String::new(),
            error_text: None,
            just_opened: true,
            focus_name: true,
        }
    }

    pub fn set_template(&mut self, next: ProjectTemplate) {
        let adjusted = match next {
            ProjectTemplate::Django { .. } => ProjectTemplate::Django {
                include_drf: self.include_drf,
            },
            other => other,
        };
        if std::mem::discriminant(&self.template) != std::mem::discriminant(&adjusted) {
            self.template = adjusted;
            self.install_packages = adjusted.default_install_packages();
            self.error_text = None;
        }
    }

    pub fn current_template(&self) -> ProjectTemplate {
        match self.template {
            ProjectTemplate::Django { .. } => ProjectTemplate::Django {
                include_drf: self.include_drf,
            },
            other => other,
        }
    }
}

pub enum NewProjectAction {
    None,
    Close,
    BrowseLocation,
    BrowseInterpreter,
    Create(NewProjectConfig),
}

fn should_close_on_outside_click(
    creating: bool,
    just_opened: bool,
    popup_open: bool,
    primary_pressed: bool,
    interact_pos: Option<Pos2>,
    card_rect: Rect,
) -> bool {
    if creating || just_opened || popup_open || !primary_pressed {
        return false;
    }
    interact_pos.is_some_and(|pos| !card_rect.contains(pos))
}

pub fn show_new_project_modal(
    ctx: &egui::Context,
    state: &mut NewProjectState,
    interpreters: &[PythonInterpreter],
    uv_available: bool,
) -> NewProjectAction {
    let screen = ctx.screen_rect();
    let bases = base_interpreters(interpreters);

    if !bases.is_empty() && state.selected_base_idx >= bases.len() {
        state.selected_base_idx = 0;
    }
    if !interpreters.is_empty() && state.selected_existing_idx >= interpreters.len() {
        state.selected_existing_idx = 0;
    }

    let popup_open = ctx.memory(|m| m.any_popup_open());
    let escape = !popup_open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
    if escape && !state.creating {
        return NewProjectAction::Close;
    }

    let modal_w = (screen.width() - 48.0_f32).clamp(560.0_f32, 780.0_f32);
    let modal_h = (screen.height() - 48.0_f32).clamp(440.0_f32, 560.0_f32);
    let card_rect = Rect::from_center_size(screen.center(), egui::vec2(modal_w, modal_h));
    let body_h = (modal_h - HEADER_HEIGHT - FOOTER_HEIGHT - DIVIDER_THICKNESS * 2.0_f32)
        .max(200.0_f32);
    let form_w = (modal_w - SIDEBAR_WIDTH - DIVIDER_THICKNESS).max(280.0_f32);

    let primary_pressed = ctx.input(|i| i.pointer.primary_pressed());
    let interact_pos = ctx.input(|i| i.pointer.interact_pos());
    if should_close_on_outside_click(
        state.creating,
        state.just_opened,
        popup_open,
        primary_pressed,
        interact_pos,
        card_rect,
    ) {
        return NewProjectAction::Close;
    }

    let current_cfg = build_config(state, &bases, interpreters, uv_available);
    let validation_err = current_cfg
        .as_ref()
        .map_or_else(
            || Err("No Python interpreter available. Use Browse...".to_owned()),
            validate_project_config,
        )
        .err();

    let mut action = NewProjectAction::None;
    let modal_area_id = Id::new("pyrust_new_project_modal");
    let modal_layer_id = egui::LayerId::new(Order::Foreground, modal_area_id);

    // Single fullscreen `Order::Foreground` area paints the backdrop behind the card so
    // the backdrop can never cover the modal, and we never call `move_to_top` on the modal
    // so child ComboBox popups and tooltips always render above it.
    egui::Area::new(modal_area_id)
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
            // Swallow pointer events on the dimmed backdrop behind the card.
            ui.interact(
                screen,
                Id::new("pyrust_new_project_backdrop_sink"),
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
                .rounding(Rounding::same(8.0_f32))
                .shadow(egui::epaint::Shadow {
                    offset: egui::vec2(0.0_f32, 12.0_f32),
                    blur: 28.0_f32,
                    spread: 0.0_f32,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, 160),
                })
                .inner_margin(Margin::same(0.0_f32))
                .show(&mut card_ui, |ui| {
                    ui.set_min_size(egui::vec2(modal_w, modal_h));
                    ui.set_max_size(egui::vec2(modal_w, modal_h));
                    ui.spacing_mut().item_spacing = egui::vec2(0.0_f32, 0.0_f32);

                    ui.allocate_ui_with_layout(
                        egui::vec2(modal_w, modal_h),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(0.0_f32, 0.0_f32);

                            // ── Row 1: Header Bar (~42 px) ──────────────────────────────────────
                            ui.allocate_ui_with_layout(
                                egui::vec2(modal_w, HEADER_HEIGHT),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.add_space(16.0_f32);
                                    ui.label(
                                        egui::RichText::new("New Project")
                                            .size(16.0_f32)
                                            .strong()
                                            .color(TEXT_BRIGHT),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.add_space(12.0_f32);
                                        if ui
                                            .add_enabled(
                                                !state.creating,
                                                egui::Button::new(
                                                    egui::RichText::new("X")
                                                        .size(13.0_f32)
                                                        .color(TEXT_MUTED),
                                                )
                                                .frame(false)
                                                .min_size(egui::vec2(26.0_f32, 26.0_f32)),
                                            )
                                            .clicked()
                                        {
                                            action = NewProjectAction::Close;
                                        }
                                    });
                                },
                            );

                            // Horizontal divider below header
                            let (hdiv_rect, _) = ui.allocate_exact_size(
                                egui::vec2(modal_w, DIVIDER_THICKNESS),
                                Sense::hover(),
                            );
                            ui.painter().rect_filled(hdiv_rect, Rounding::ZERO, DIVIDER_COLOR);

                            // ── Row 2: Strictly Bounded 2-Column Body ───────────────────────────
                            ui.allocate_ui_with_layout(
                                egui::vec2(modal_w, body_h),
                                Layout::left_to_right(Align::Min),
                                |ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(0.0_f32, 0.0_f32);

                                    // Left Sidebar (explicit top-down vertical column)
                                    let (sidebar_bg_rect, _) = ui.allocate_exact_size(
                                        egui::vec2(SIDEBAR_WIDTH, body_h),
                                        Sense::hover(),
                                    );
                                    ui.painter().rect_filled(
                                        sidebar_bg_rect,
                                        Rounding::ZERO,
                                        SIDEBAR_BG,
                                    );
                                    let sidebar_inner = sidebar_bg_rect.shrink(10.0_f32);
                                    let mut sidebar_ui = ui.new_child(
                                        egui::UiBuilder::new()
                                            .max_rect(sidebar_inner)
                                            .layout(Layout::top_down(Align::Min)),
                                    );
                                    render_template_sidebar(&mut sidebar_ui, state);

                                    // Vertical 1px divider
                                    let (vdiv_rect, _) = ui.allocate_exact_size(
                                        egui::vec2(DIVIDER_THICKNESS, body_h),
                                        Sense::hover(),
                                    );
                                    ui.painter().rect_filled(
                                        vdiv_rect,
                                        Rounding::ZERO,
                                        DIVIDER_COLOR,
                                    );

                                    // Right Form Pane (explicit top-down vertical column)
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(form_w, body_h),
                                        Layout::top_down(Align::Min),
                                        |ui| {
                                            render_form_pane(
                                                ui,
                                                state,
                                                form_w,
                                                modal_layer_id,
                                                &bases,
                                                interpreters,
                                                uv_available,
                                                validation_err.as_deref(),
                                                &mut action,
                                            );
                                        },
                                    );
                                },
                            );

                            // Horizontal divider above footer
                            let (fdiv_rect, _) = ui.allocate_exact_size(
                                egui::vec2(modal_w, DIVIDER_THICKNESS),
                                Sense::hover(),
                            );
                            ui.painter().rect_filled(fdiv_rect, Rounding::ZERO, DIVIDER_COLOR);

                            // ── Row 3: Footer Bar (~48 px, pinned to modal bottom) ──────────────
                            ui.allocate_ui_with_layout(
                                egui::vec2(modal_w, FOOTER_HEIGHT),
                                Layout::right_to_left(Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0_f32;
                                    ui.add_space(16.0_f32);

                                    let can_create = !state.creating
                                        && validation_err.is_none()
                                        && current_cfg.is_some();
                                    let create_btn = egui::Button::new(
                                        egui::RichText::new("Create")
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(if can_create {
                                        ACCENT_BLUE
                                    } else {
                                        Color32::from_rgb(65, 70, 80)
                                    })
                                    .rounding(Rounding::same(4.0_f32))
                                    .min_size(egui::vec2(84.0_f32, 28.0_f32));
                                    if ui.add_enabled(can_create, create_btn).clicked() {
                                        if let Some(cfg) = current_cfg {
                                            state.error_text = None;
                                            action = NewProjectAction::Create(cfg);
                                        }
                                    }

                                    let cancel_btn = egui::Button::new(
                                        egui::RichText::new("Cancel").color(TEXT_BRIGHT),
                                    )
                                    .rounding(Rounding::same(4.0_f32))
                                    .min_size(egui::vec2(76.0_f32, 28.0_f32));
                                    if ui.add_enabled(!state.creating, cancel_btn).clicked() {
                                        action = NewProjectAction::Close;
                                    }
                                },
                            );
                        },
                    );
                });
        });

    state.just_opened = false;

    action
}

fn render_template_sidebar(ui: &mut egui::Ui, state: &mut NewProjectState) {
    let templates = [
        (ProjectTemplate::PurePython, "Script & pyproject"),
        (
            ProjectTemplate::Django {
                include_drf: state.include_drf,
            },
            "Web + optional DRF",
        ),
        (ProjectTemplate::FastApi, "API + Uvicorn"),
        (ProjectTemplate::Flask, "Micro web app"),
        (ProjectTemplate::DataScience, "Jupyter .ipynb"),
    ];

    egui::ScrollArea::vertical()
        .id_salt("np_templates_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_enabled_ui(!state.creating, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(0.0_f32, 6.0_f32);
                let card_w = ui.available_width();
                for (tmpl, subtitle) in templates {
                    let active =
                        std::mem::discriminant(&state.template) == std::mem::discriminant(&tmpl);
                    let (rect, resp) =
                        ui.allocate_exact_size(egui::vec2(card_w, 48.0_f32), Sense::click());

                    if active {
                        ui.painter()
                            .rect_filled(rect, Rounding::same(5.0_f32), SELECTED_BG);
                        ui.painter().rect_stroke(
                            rect,
                            Rounding::same(5.0_f32),
                            Stroke::new(1.0_f32, SELECTED_BORDER),
                        );
                    } else if resp.hovered() {
                        ui.painter()
                            .rect_filled(rect, Rounding::same(5.0_f32), HOVER_BG);
                    }

                    ui.painter().text(
                        Pos2::new(rect.left() + 10.0_f32, rect.top() + 16.0_f32),
                        Align2::LEFT_CENTER,
                        tmpl.display_name(),
                        FontId::proportional(13.5_f32),
                        TEXT_BRIGHT,
                    );
                    ui.painter().text(
                        Pos2::new(rect.left() + 10.0_f32, rect.top() + 33.0_f32),
                        Align2::LEFT_CENTER,
                        subtitle,
                        FontId::proportional(11.0_f32),
                        TEXT_MUTED,
                    );

                    if resp.clicked() {
                        state.set_template(tmpl);
                    }
                }
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn render_form_pane(
    ui: &mut egui::Ui,
    state: &mut NewProjectState,
    form_w: f32,
    modal_layer_id: egui::LayerId,
    bases: &[PythonInterpreter],
    interpreters: &[PythonInterpreter],
    uv_available: bool,
    validation_err: Option<&str>,
    action: &mut NewProjectAction,
) {
    let inner_pad_x = 18.0_f32;
    let inner_pad_y = 14.0_f32;
    let inner_w = (form_w - inner_pad_x * 2.0_f32).max(220.0_f32);

    egui::ScrollArea::vertical()
        .id_salt("np_form_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::none()
                .inner_margin(Margin::symmetric(inner_pad_x, inner_pad_y))
                .show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 8.0_f32);

                        // Template heading + wrapped description
                        ui.label(
                            egui::RichText::new(state.current_template().display_name())
                                .size(15.0_f32)
                                .strong()
                                .color(TEXT_BRIGHT),
                        );
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(state.current_template().description())
                                    .small()
                                    .color(TEXT_MUTED),
                            )
                            .wrap(),
                        );
                        ui.add_space(2.0_f32);

                        ui.add_enabled_ui(!state.creating, |ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 6.0_f32);

                            // Project Name
                            ui.label(egui::RichText::new("Project Name").color(TEXT_BRIGHT));
                            egui::Frame::none()
                                .fill(INPUT_BG)
                                .stroke(Stroke::new(1.0_f32, INPUT_BORDER))
                                .rounding(Rounding::same(4.0_f32))
                                .inner_margin(Margin::symmetric(8.0_f32, 5.0_f32))
                                .show(ui, |ui| {
                                    ui.set_width((inner_w - 18.0_f32).max(120.0_f32));
                                    let resp = ui.add(
                                        egui::TextEdit::singleline(&mut state.name)
                                            .desired_width(f32::INFINITY)
                                            .frame(false)
                                            .font(FontId::monospace(13.0_f32)),
                                    );
                                    if state.focus_name {
                                        resp.request_focus();
                                        state.focus_name = false;
                                    }
                                });

                            ui.add_space(2.0_f32);

                            // Location + Browse...
                            ui.label(egui::RichText::new("Location").color(TEXT_BRIGHT));
                            let browse_btn_w = 78.0_f32;
                            let loc_input_outer_w = (inner_w - browse_btn_w - 8.0_f32).max(140.0_f32);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0_f32;
                                egui::Frame::none()
                                    .fill(INPUT_BG)
                                    .stroke(Stroke::new(1.0_f32, INPUT_BORDER))
                                    .rounding(Rounding::same(4.0_f32))
                                    .inner_margin(Margin::symmetric(8.0_f32, 5.0_f32))
                                    .show(ui, |ui| {
                                        ui.set_width((loc_input_outer_w - 18.0_f32).max(120.0_f32));
                                        ui.add(
                                            egui::TextEdit::singleline(&mut state.location)
                                                .desired_width(f32::INFINITY)
                                                .frame(false)
                                                .font(FontId::monospace(12.5_f32)),
                                        );
                                    });
                                if ui
                                    .add_sized(
                                        egui::vec2(browse_btn_w, 27.0_f32),
                                        egui::Button::new("Browse..."),
                                    )
                                    .clicked()
                                {
                                    *action = NewProjectAction::BrowseLocation;
                                }
                            });

                            let target_preview =
                                PathBuf::from(&state.location).join(state.name.trim());
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(format!(
                                        "Will create: {}",
                                        target_preview.display()
                                    ))
                                    .small()
                                    .monospace()
                                    .color(TEXT_MUTED),
                                )
                                .wrap(),
                            );

                            // Template-specific options
                            if matches!(state.template, ProjectTemplate::Django { .. }) {
                                ui.add_space(2.0_f32);
                                ui.checkbox(
                                    &mut state.include_drf,
                                    "Include Django REST Framework (DRF)",
                                );
                            }

                            ui.add_space(4.0_f32);
                            ui.separator();
                            ui.add_space(4.0_f32);

                            // Python Environment section
                            ui.label(
                                egui::RichText::new("Python Environment")
                                    .size(13.5_f32)
                                    .strong()
                                    .color(TEXT_BRIGHT),
                            );
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 16.0_f32;
                                ui.radio_value(
                                    &mut state.env_mode,
                                    EnvMode::NewVenv,
                                    "New .venv in project",
                                );
                                ui.radio_value(
                                    &mut state.env_mode,
                                    EnvMode::Existing,
                                    "Existing interpreter",
                                );
                            });

                            let list = match state.env_mode {
                                EnvMode::NewVenv => bases,
                                EnvMode::Existing => interpreters,
                            };
                            let sel_idx = match state.env_mode {
                                EnvMode::NewVenv => &mut state.selected_base_idx,
                                EnvMode::Existing => &mut state.selected_existing_idx,
                            };
                            let selected_text = list
                                .get(*sel_idx)
                                .map(|i| i.short_label())
                                .unwrap_or_else(|| "No interpreter found".to_owned());

                            let combo_w = (inner_w - browse_btn_w - 8.0_f32).max(160.0_f32);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0_f32;
                                // Pin the ComboBox popup as a sublayer of the modal so reopening
                                // the modal never leaves the popup ordered behind it.
                                let combo_popup_id =
                                    ui.make_persistent_id("new_proj_interp_combo").with("popup");
                                let combo_popup_layer =
                                    egui::LayerId::new(Order::Foreground, combo_popup_id);
                                ui.memory_mut(|m| {
                                    m.areas_mut()
                                        .set_sublayer(modal_layer_id, combo_popup_layer);
                                });
                                egui::ComboBox::from_id_salt("new_proj_interp_combo")
                                    .selected_text(selected_text)
                                    .width(combo_w)
                                    .show_ui(ui, |ui| {
                                        for (idx, interp) in list.iter().enumerate() {
                                            ui.selectable_value(
                                                sel_idx,
                                                idx,
                                                interp.full_label(),
                                            );
                                        }
                                    });
                                if ui
                                    .add_sized(
                                        egui::vec2(browse_btn_w, 24.0_f32),
                                        egui::Button::new("Browse..."),
                                    )
                                    .clicked()
                                {
                                    *action = NewProjectAction::BrowseInterpreter;
                                }
                            });

                            ui.add_space(2.0_f32);
                            let has_pkgs =
                                !state.current_template().packages_to_install().is_empty();
                            ui.add_enabled(
                                has_pkgs,
                                egui::Checkbox::new(
                                    &mut state.install_packages,
                                    "Install framework packages now",
                                ),
                            );
                            if uv_available && state.env_mode == EnvMode::NewVenv {
                                ui.checkbox(&mut state.use_uv, "Use uv (faster)");
                            }
                        });

                        // Inline validation or runtime error banner
                        if let Some(err) = state.error_text.as_deref().or(validation_err) {
                            ui.add_space(4.0_f32);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(err).small().color(ERROR_COLOR),
                                )
                                .wrap(),
                            );
                        }

                        // Live progress while creating
                        if state.creating {
                            ui.add_space(4.0_f32);
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&state.step_text)
                                            .small()
                                            .color(Color32::from_rgb(138, 178, 232)),
                                    )
                                    .wrap(),
                                );
                            });
                        }
                    });
                });
        });
}

fn build_config(
    state: &NewProjectState,
    bases: &[PythonInterpreter],
    all_interpreters: &[PythonInterpreter],
    uv_available: bool,
) -> Option<NewProjectConfig> {
    let env_setup = match state.env_mode {
        EnvMode::NewVenv => {
            let base = bases.get(state.selected_base_idx)?;
            ProjectEnvSetup::CreateNewVenv {
                base_python: base.path.clone(),
                use_uv_if_available: uv_available && state.use_uv,
            }
        }
        EnvMode::Existing => {
            let interp = all_interpreters.get(state.selected_existing_idx)?;
            ProjectEnvSetup::UseExistingInterpreter(interp.path.clone())
        }
    };
    Some(NewProjectConfig {
        name: state.name.clone(),
        parent_dir: PathBuf::from(&state.location),
        template: state.current_template(),
        env_setup,
        install_packages: state.install_packages,
    })
}

#[cfg(test)]
mod tests {
    use super::should_close_on_outside_click;
    use egui::{Pos2, Rect};

    #[test]
    fn outside_click_respects_card_bounds_popup_creating_and_opening_frame() {
        let card = Rect::from_min_max(Pos2::new(200.0, 120.0), Pos2::new(980.0, 680.0));
        let inside = Pos2::new(400.0, 300.0);
        let outside = Pos2::new(50.0, 300.0);

        assert!(!should_close_on_outside_click(
            true,
            false,
            false,
            true,
            Some(outside),
            card
        ));
        assert!(!should_close_on_outside_click(
            false,
            true,
            false,
            true,
            Some(outside),
            card
        ));
        assert!(!should_close_on_outside_click(
            false,
            false,
            true,
            true,
            Some(outside),
            card
        ));
        assert!(!should_close_on_outside_click(
            false,
            false,
            false,
            false,
            Some(outside),
            card
        ));
        assert!(!should_close_on_outside_click(
            false,
            false,
            false,
            true,
            Some(inside),
            card
        ));
        assert!(should_close_on_outside_click(
            false,
            false,
            false,
            true,
            Some(outside),
            card
        ));
    }
}
