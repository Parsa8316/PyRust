use egui::{
    Color32, Id, Key, Margin, Order, Pos2, Rect, Rounding, Sense, Stroke,
};
use ide_runtime::{
    base_interpreters, validate_project_config, NewProjectConfig, ProjectEnvSetup, ProjectTemplate,
    PythonInterpreter,
};
use std::path::PathBuf;

const MODAL_BG: Color32 = Color32::from_rgb(43, 45, 48);
const SIDEBAR_BG: Color32 = Color32::from_rgb(35, 37, 41);
const MODAL_BORDER: Color32 = Color32::from_rgb(67, 69, 74);
const INPUT_BG: Color32 = Color32::from_rgb(30, 31, 34);
const SELECTED_BG: Color32 = Color32::from_rgb(46, 67, 110);
const TEXT_BRIGHT: Color32 = Color32::from_rgb(228, 232, 238);
const TEXT_MUTED: Color32 = Color32::from_rgb(148, 154, 166);
const ERROR_COLOR: Color32 = Color32::from_rgb(240, 118, 112);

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
    last_card_rect: Option<Rect>,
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
            last_card_rect: None,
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

    let escape = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
    if escape && !state.creating {
        return NewProjectAction::Close;
    }

    // Strict z-order: backdrop in `Order::Middle`, modal card forced to top of `Order::Foreground`.
    let mut raw_backdrop_clicked = false;
    egui::Area::new(Id::new("pyrust_new_project_backdrop"))
        .order(Order::Middle)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
            ui.painter().rect_filled(
                rect,
                Rounding::ZERO,
                Color32::from_rgba_unmultiplied(10, 12, 16, 150),
            );
            raw_backdrop_clicked = resp.clicked();
        });

    let interact_pos = ctx.input(|i| i.pointer.interact_pos());
    if !state.creating
        && !state.just_opened
        && raw_backdrop_clicked
        && interact_pos
            .zip(state.last_card_rect)
            .is_some_and(|(pos, card)| !card.contains(pos))
    {
        return NewProjectAction::Close;
    }

    let modal_width = (screen.width() - 48.0_f32).clamp(520.0_f32, 760.0_f32);
    let modal_x = screen.center().x - modal_width * 0.5_f32;
    let modal_y = (screen.top() + 56.0_f32)
        .min((screen.bottom() - 460.0_f32).max(screen.top() + 16.0_f32));

    let current_cfg = build_config(state, &bases, interpreters, uv_available);
    let validation_err = current_cfg
        .as_ref()
        .map_or_else(|| Err("No Python interpreter available. Use Browse...".to_owned()), validate_project_config)
        .err();

    let mut action = NewProjectAction::None;

    let area_resp = egui::Area::new(Id::new("pyrust_new_project_modal"))
        .order(Order::Foreground)
        .fixed_pos(Pos2::new(modal_x, modal_y))
        .show(ctx, |ui| {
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
                .show(ui, |ui| {
                    ui.set_width(modal_width);

                    // Header
                    egui::Frame::none()
                        .inner_margin(Margin::symmetric(16.0_f32, 12.0_f32))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new("New Project")
                                        .size(16.0_f32)
                                        .strong()
                                        .color(TEXT_BRIGHT),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .add_enabled(
                                                !state.creating,
                                                egui::Button::new("×").frame(false),
                                            )
                                            .clicked()
                                        {
                                            action = NewProjectAction::Close;
                                        }
                                    },
                                );
                            });
                        });

                    ui.separator();

                    // Two-column body: template sidebar + form pane
                    ui.horizontal_top(|ui| {
                        // Left sidebar: template list
                        egui::Frame::none()
                            .fill(SIDEBAR_BG)
                            .inner_margin(Margin::same(10.0_f32))
                            .show(ui, |ui| {
                                ui.set_width(185.0_f32);
                                ui.set_min_height(330.0_f32);
                                ui.add_enabled_ui(!state.creating, |ui| {
                                    ui.spacing_mut().item_spacing.y = 4.0_f32;
                                    for tmpl in [
                                        ProjectTemplate::PurePython,
                                        ProjectTemplate::Django {
                                            include_drf: state.include_drf,
                                        },
                                        ProjectTemplate::FastApi,
                                        ProjectTemplate::Flask,
                                        ProjectTemplate::DataScience,
                                    ] {
                                        let active = std::mem::discriminant(&state.template)
                                            == std::mem::discriminant(&tmpl);
                                        let fill = if active {
                                            SELECTED_BG
                                        } else {
                                            Color32::TRANSPARENT
                                        };
                                        let stroke = if active {
                                            Stroke::new(1.0_f32, Color32::from_rgb(86, 168, 245))
                                        } else {
                                            Stroke::NONE
                                        };
                                        let desired = egui::vec2(ui.available_width(), 44.0_f32);
                                        let (rect, resp) =
                                            ui.allocate_exact_size(desired, Sense::click());
                                        if active {
                                            ui.painter().rect_filled(
                                                rect,
                                                Rounding::same(5.0_f32),
                                                fill,
                                            );
                                            ui.painter().rect_stroke(
                                                rect,
                                                Rounding::same(5.0_f32),
                                                stroke,
                                            );
                                        } else if resp.hovered() {
                                            ui.painter().rect_filled(
                                                rect,
                                                Rounding::same(5.0_f32),
                                                Color32::from_rgb(48, 51, 58),
                                            );
                                        }
                                        ui.painter().text(
                                            Pos2::new(rect.left() + 10.0_f32, rect.top() + 14.0_f32),
                                            egui::Align2::LEFT_CENTER,
                                            tmpl.display_name(),
                                            egui::FontId::proportional(13.5_f32),
                                            TEXT_BRIGHT,
                                        );
                                        let tag = match tmpl {
                                            ProjectTemplate::PurePython => "Script & pyproject",
                                            ProjectTemplate::Django { .. } => "Web + optional DRF",
                                            ProjectTemplate::FastApi => "API + Uvicorn",
                                            ProjectTemplate::Flask => "Micro web app",
                                            ProjectTemplate::DataScience => "Jupyter .ipynb",
                                        };
                                        ui.painter().text(
                                            Pos2::new(rect.left() + 10.0_f32, rect.top() + 31.0_f32),
                                            egui::Align2::LEFT_CENTER,
                                            tag,
                                            egui::FontId::proportional(11.0_f32),
                                            TEXT_MUTED,
                                        );
                                        if resp.clicked() {
                                            state.set_template(tmpl);
                                        }
                                    }
                                });
                            });

                        // Right pane: configuration form
                        egui::Frame::none()
                            .inner_margin(Margin::symmetric(18.0_f32, 14.0_f32))
                            .show(ui, |ui| {
                                ui.set_width((modal_width - 241.0_f32).max(260.0_f32));
                                ui.spacing_mut().item_spacing.y = 9.0_f32;

                                ui.label(
                                    egui::RichText::new(state.current_template().description())
                                        .small()
                                        .color(TEXT_MUTED),
                                );

                                ui.add_enabled_ui(!state.creating, |ui| {
                                    // Project Name
                                    ui.label(egui::RichText::new("Project Name").color(TEXT_BRIGHT));
                                    egui::Frame::none()
                                        .fill(INPUT_BG)
                                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(76, 82, 94)))
                                        .rounding(Rounding::same(4.0_f32))
                                        .inner_margin(Margin::symmetric(8.0_f32, 5.0_f32))
                                        .show(ui, |ui| {
                                            let resp = ui.add(
                                                egui::TextEdit::singleline(&mut state.name)
                                                    .desired_width(f32::INFINITY)
                                                    .frame(false)
                                                    .font(egui::FontId::monospace(13.0_f32)),
                                            );
                                            if state.focus_name {
                                                resp.request_focus();
                                                state.focus_name = false;
                                            }
                                        });

                                    // Location
                                    ui.label(egui::RichText::new("Location").color(TEXT_BRIGHT));
                                    ui.horizontal(|ui| {
                                        egui::Frame::none()
                                            .fill(INPUT_BG)
                                            .stroke(Stroke::new(
                                                1.0_f32,
                                                Color32::from_rgb(76, 82, 94),
                                            ))
                                            .rounding(Rounding::same(4.0_f32))
                                            .inner_margin(Margin::symmetric(8.0_f32, 5.0_f32))
                                            .show(ui, |ui| {
                                                ui.add(
                                                    egui::TextEdit::singleline(&mut state.location)
                                                        .desired_width(
                                                            (ui.available_width() - 82.0_f32)
                                                                .max(120.0_f32),
                                                        )
                                                        .frame(false)
                                                        .font(egui::FontId::monospace(12.5_f32)),
                                                );
                                            });
                                        if ui.button("Browse...").clicked() {
                                            action = NewProjectAction::BrowseLocation;
                                        }
                                    });

                                    let preview_path = PathBuf::from(&state.location)
                                        .join(state.name.trim());
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "Target: {}",
                                            preview_path.display()
                                        ))
                                        .small()
                                        .monospace()
                                        .color(TEXT_MUTED),
                                    );

                                    // Template-specific options
                                    if matches!(state.template, ProjectTemplate::Django { .. }) {
                                        ui.checkbox(
                                            &mut state.include_drf,
                                            "Include Django REST Framework (DRF)",
                                        );
                                    }

                                    ui.separator();

                                    // Python Environment
                                    ui.label(
                                        egui::RichText::new("Python Environment")
                                            .strong()
                                            .color(TEXT_BRIGHT),
                                    );
                                    ui.horizontal(|ui| {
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

                                    ui.horizontal(|ui| {
                                        let list = match state.env_mode {
                                            EnvMode::NewVenv => &bases,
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
                                        egui::ComboBox::from_id_salt("new_proj_interp_combo")
                                            .selected_text(selected_text)
                                            .width((ui.available_width() - 90.0_f32).max(160.0_f32))
                                            .show_ui(ui, |ui| {
                                                for (idx, interp) in list.iter().enumerate() {
                                                    ui.selectable_value(
                                                        sel_idx,
                                                        idx,
                                                        interp.full_label(),
                                                    );
                                                }
                                            });
                                        if ui.button("Browse...").clicked() {
                                            action = NewProjectAction::BrowseInterpreter;
                                        }
                                    });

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
                                        ui.checkbox(&mut state.use_uv, "Use uv (detected)");
                                    }
                                });

                                // Validation / runtime error banner
                                if let Some(err) = state.error_text.as_deref().or(validation_err.as_deref()) {
                                    ui.label(
                                        egui::RichText::new(err).small().color(ERROR_COLOR),
                                    );
                                }

                                // Live progress while creating
                                if state.creating {
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        ui.label(
                                            egui::RichText::new(&state.step_text)
                                                .small()
                                                .color(Color32::from_rgb(138, 178, 232)),
                                        );
                                    });
                                }
                            });
                    });

                    ui.separator();

                    // Footer buttons
                    egui::Frame::none()
                        .inner_margin(Margin::symmetric(16.0_f32, 10.0_f32))
                        .show(ui, |ui| {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let can_create =
                                        !state.creating && validation_err.is_none() && current_cfg.is_some();
                                    let create_btn = egui::Button::new(
                                        egui::RichText::new("Create").color(Color32::WHITE),
                                    )
                                    .fill(if can_create {
                                        Color32::from_rgb(53, 116, 240)
                                    } else {
                                        Color32::from_rgb(65, 70, 80)
                                    });
                                    if ui.add_enabled(can_create, create_btn).clicked() {
                                        if let Some(cfg) = current_cfg {
                                            state.error_text = None;
                                            action = NewProjectAction::Create(cfg);
                                        }
                                    }
                                    if ui
                                        .add_enabled(!state.creating, egui::Button::new("Cancel"))
                                        .clicked()
                                    {
                                        action = NewProjectAction::Close;
                                    }
                                },
                            );
                        });
                })
                .response
                .rect
        });

    ctx.move_to_top(area_resp.response.layer_id);
    state.last_card_rect = Some(area_resp.inner);
    state.just_opened = false;

    action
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
