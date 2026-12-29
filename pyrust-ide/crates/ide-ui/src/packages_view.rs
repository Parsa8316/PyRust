use egui::{
    Align, Color32, FontId, Id, Key, Layout, Margin, Order, Pos2, Rect, RichText, Rounding, Sense,
    Stroke,
};
use ide_runtime::{normalize_package_name, InstalledPackage, PythonInterpreter, TerminalLineKind};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const MODAL_BG: Color32 = Color32::from_rgb(43, 45, 48);
const MODAL_BORDER: Color32 = Color32::from_rgb(67, 69, 74);
const DIVIDER_COLOR: Color32 = Color32::from_rgb(57, 59, 64);
const INPUT_BG: Color32 = Color32::from_rgb(30, 31, 34);
const INPUT_BORDER: Color32 = Color32::from_rgb(76, 82, 94);
const SELECTED_BG: Color32 = Color32::from_rgb(46, 67, 110);
const HOVER_BG: Color32 = Color32::from_rgb(40, 43, 49);
const ACCENT_BLUE: Color32 = Color32::from_rgb(53, 116, 240);
const DANGER_RED: Color32 = Color32::from_rgb(212, 72, 68);
const WARN_BG: Color32 = Color32::from_rgb(58, 48, 30);
const WARN_BORDER: Color32 = Color32::from_rgb(138, 108, 52);
const WARN_TEXT: Color32 = Color32::from_rgb(236, 194, 106);
const VENV_BG: Color32 = Color32::from_rgb(34, 58, 44);
const VENV_TEXT: Color32 = Color32::from_rgb(118, 204, 140);
const TEXT_BRIGHT: Color32 = Color32::from_rgb(228, 232, 238);
const TEXT_MUTED: Color32 = Color32::from_rgb(148, 154, 166);
const ERROR_COLOR: Color32 = Color32::from_rgb(240, 118, 112);
const MAX_PKG_LOG_LINES: usize = 2_000;

#[derive(Debug, Clone)]
pub struct PackageLogEntry {
    pub kind: TerminalLineKind,
    pub text: String,
}

pub struct PackagesPanelState {
    pub loaded_for: Option<PathBuf>,
    pub loading: bool,
    pub checking_outdated: bool,
    pub packages: Vec<InstalledPackage>,
    pub list_error: Option<String>,
    pub outdated_error: Option<String>,
    pub filter_text: String,
    pub install_input: String,
    pub use_uv: bool,
    pub selected_package: Option<String>,
    pub log_lines: Vec<PackageLogEntry>,
    pub last_feedback: Option<(bool, String)>,
}

impl PackagesPanelState {
    pub fn new(uv_available: bool) -> Self {
        Self {
            loaded_for: None,
            loading: false,
            checking_outdated: false,
            packages: Vec::new(),
            list_error: None,
            outdated_error: None,
            filter_text: String::new(),
            install_input: String::new(),
            use_uv: uv_available,
            selected_package: None,
            log_lines: Vec::new(),
            last_feedback: None,
        }
    }

    pub fn push_log(&mut self, kind: TerminalLineKind, text: String) {
        if self.log_lines.len() >= MAX_PKG_LOG_LINES {
            self.log_lines.remove(0);
        }
        self.log_lines.push(PackageLogEntry { kind, text });
    }

    pub fn invalidate_for_interpreter_change(&mut self) {
        self.loaded_for = None;
        self.loading = false;
        self.checking_outdated = false;
        self.packages.clear();
        self.list_error = None;
        self.outdated_error = None;
        self.selected_package = None;
    }

    pub fn apply_listed(
        &mut self,
        python_path: PathBuf,
        result: Result<Vec<InstalledPackage>, String>,
    ) {
        self.loading = false;
        self.loaded_for = Some(python_path);
        match result {
            Ok(list) => {
                self.list_error = None;
                self.packages = list;
                if let Some(ref sel) = self.selected_package {
                    if !self.packages.iter().any(|p| &p.name == sel) {
                        self.selected_package = None;
                    }
                }
            }
            Err(err) => {
                self.packages.clear();
                self.list_error = Some(err);
            }
        }
    }

    pub fn apply_outdated(&mut self, result: Result<HashMap<String, String>, String>) {
        self.checking_outdated = false;
        match result {
            Ok(map) => {
                self.outdated_error = None;
                let mut outdated_count = 0usize;
                for pkg in &mut self.packages {
                    let key = normalize_package_name(&pkg.name);
                    pkg.latest_version = map.get(&key).cloned();
                    if pkg.latest_version.is_some() {
                        outdated_count += 1;
                    }
                }
                self.last_feedback = Some((
                    true,
                    if outdated_count == 0 {
                        "All installed packages are up to date.".to_owned()
                    } else {
                        format!("{outdated_count} outdated package(s) found.")
                    },
                ));
            }
            Err(err) => {
                self.outdated_error = Some(err.clone());
                self.last_feedback = Some((false, err));
            }
        }
    }

    pub fn loaded_count(&self) -> usize {
        self.packages.len()
    }
}

#[derive(Debug, Clone)]
pub enum PackagesViewAction {
    None,
    EnsureLoaded,
    Refresh,
    CheckOutdated,
    InstallSpecs { raw: String, upgrade: bool },
    UpgradePackage(String),
    RequestUninstall(Vec<String>),
    InstallRequirements(PathBuf),
    RequestExportRequirements(PathBuf),
    StopOperation,
    CreateVenv,
    ClearLog,
}

#[derive(Debug, Clone)]
pub enum PackagesConfirmKind {
    Uninstall { packages: Vec<String> },
    OverwriteRequirements { output_path: PathBuf },
}

pub struct PackagesConfirmState {
    pub kind: PackagesConfirmKind,
    just_opened: bool,
}

impl PackagesConfirmState {
    pub fn uninstall(packages: Vec<String>) -> Self {
        Self {
            kind: PackagesConfirmKind::Uninstall { packages },
            just_opened: true,
        }
    }

    pub fn overwrite_requirements(output_path: PathBuf) -> Self {
        Self {
            kind: PackagesConfirmKind::OverwriteRequirements { output_path },
            just_opened: true,
        }
    }
}

pub enum PackagesConfirmAction {
    None,
    Cancel,
    ConfirmUninstall(Vec<String>),
    ConfirmOverwriteRequirements(PathBuf),
}

#[allow(clippy::too_many_arguments)]
pub fn show_packages_view(
    ui: &mut egui::Ui,
    state: &mut PackagesPanelState,
    active_interpreter: Option<&PythonInterpreter>,
    has_workspace_venv: bool,
    workspace_root: &Path,
    uv_path: Option<&Path>,
    operation_running: bool,
    creating_venv: bool,
    modal_open: bool,
) -> PackagesViewAction {
    let mut action = PackagesViewAction::None;

    let Some(interp) = active_interpreter else {
        ui.add_space(12.0_f32);
        ui.label(RichText::new("No Python interpreter selected.").weak());
        return action;
    };

    // Lazy load only when the Packages tab is actually rendered.
    if !state.loading && state.loaded_for.as_deref() != Some(interp.path.as_path()) {
        return PackagesViewAction::EnsureLoaded;
    }

    let total_w = ui.available_width().max(320.0_f32);
    let is_venv = interp.is_virtual_env();
    let req_path = workspace_root.join("requirements.txt");
    let has_req_file = req_path.is_file();

    // 1. Top environment badge & actions bar
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0_f32;
        let (badge_bg, badge_fg) = if is_venv {
            (VENV_BG, VENV_TEXT)
        } else {
            (WARN_BG, WARN_TEXT)
        };
        egui::Frame::none()
            .fill(badge_bg)
            .rounding(Rounding::same(3.0_f32))
            .inner_margin(Margin::symmetric(6.0_f32, 2.0_f32))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(interp.short_label())
                        .small()
                        .strong()
                        .color(badge_fg),
                );
            });
        ui.label(
            RichText::new(if state.loading {
                "Loading...".to_owned()
            } else {
                format!("{} packages", state.packages.len())
            })
            .small()
            .color(TEXT_MUTED),
        );

        ui.separator();

        let uv_tooltip = match uv_path {
            Some(p) => format!("Use uv ({})", p.display()),
            None => "uv not found on PATH; using python -m pip".to_owned(),
        };
        ui.add_enabled(
            !modal_open && uv_path.is_some(),
            egui::Checkbox::new(&mut state.use_uv, "Use uv"),
        )
        .on_hover_text(uv_tooltip);

        if ui
            .add_enabled(
                !modal_open && !operation_running && has_req_file,
                egui::Button::new("Install requirements.txt").small(),
            )
            .on_hover_text("Install packages from workspace requirements.txt")
            .clicked()
        {
            action = PackagesViewAction::InstallRequirements(req_path.clone());
        }

        if ui
            .add_enabled(
                !modal_open && !operation_running,
                egui::Button::new("Export requirements.txt").small(),
            )
            .on_hover_text("Freeze installed packages into workspace requirements.txt")
            .clicked()
        {
            action = PackagesViewAction::RequestExportRequirements(req_path.clone());
        }

        if ui
            .add_enabled(
                !modal_open && !operation_running && !state.checking_outdated,
                egui::Button::new(if state.checking_outdated {
                    "Checking..."
                } else {
                    "Check Outdated"
                })
                .small(),
            )
            .on_hover_text("Check for newer versions online (on demand)")
            .clicked()
        {
            action = PackagesViewAction::CheckOutdated;
        }

        if ui
            .add_enabled(
                !modal_open && !state.loading,
                egui::Button::new("Refresh").small(),
            )
            .clicked()
        {
            action = PackagesViewAction::Refresh;
        }
    });

    // Optional warning banner when targeting System Python
    if !is_venv {
        ui.add_space(4.0_f32);
        egui::Frame::none()
            .fill(WARN_BG)
            .stroke(Stroke::new(1.0_f32, WARN_BORDER))
            .rounding(Rounding::same(3.0_f32))
            .inner_margin(Margin::symmetric(8.0_f32, 4.0_f32))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(
                            "Using System Python -- consider creating a workspace .venv before installing packages.",
                        )
                        .small()
                        .color(WARN_TEXT),
                    );
                    if !has_workspace_venv {
                        let btn_text = if creating_venv {
                            "Creating .venv..."
                        } else {
                            "+ Create .venv"
                        };
                        if ui
                            .add_enabled(
                                !modal_open && !creating_venv,
                                egui::Button::new(btn_text).small(),
                            )
                            .clicked()
                        {
                            action = PackagesViewAction::CreateVenv;
                        }
                    }
                });
            });
    }

    // 2. Quick Install Bar
    ui.add_space(5.0_f32);
    ui.allocate_ui_with_layout(
        egui::vec2(total_w, 26.0_f32),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 6.0_f32;
            let btns_w = if operation_running { 235.0_f32 } else { 145.0_f32 };
            let input_w = (total_w - btns_w).clamp(130.0_f32, 520.0_f32);
            let input_id = Id::new("pyrust_packages_install_input");

            egui::Frame::none()
                .fill(INPUT_BG)
                .stroke(Stroke::new(1.0_f32, INPUT_BORDER))
                .rounding(Rounding::same(3.0_f32))
                .inner_margin(Margin::symmetric(6.0_f32, 3.0_f32))
                .show(ui, |ui| {
                    let resp = ui.add_enabled(
                        !modal_open && !operation_running,
                        egui::TextEdit::singleline(&mut state.install_input)
                            .id(input_id)
                            .frame(false)
                            .hint_text("Install package(s), e.g. requests, django>=5.0, pydantic...")
                            .desired_width(input_w),
                    );
                    if resp.lost_focus()
                        && !modal_open
                        && !operation_running
                        && ui.input(|i| i.key_pressed(Key::Enter))
                        && !state.install_input.trim().is_empty()
                    {
                        action = PackagesViewAction::InstallSpecs {
                            raw: state.install_input.clone(),
                            upgrade: false,
                        };
                    }
                });

            let can_install =
                !modal_open && !operation_running && !state.install_input.trim().is_empty();
            if ui
                .add_enabled(
                    can_install,
                    egui::Button::new(
                        RichText::new("Install").small().color(if can_install {
                            Color32::WHITE
                        } else {
                            TEXT_MUTED
                        }),
                    )
                    .fill(if can_install {
                        ACCENT_BLUE
                    } else {
                        Color32::from_rgb(56, 59, 66)
                    }),
                )
                .clicked()
            {
                action = PackagesViewAction::InstallSpecs {
                    raw: state.install_input.clone(),
                    upgrade: false,
                };
            }
            if ui
                .add_enabled(can_install, egui::Button::new("Upgrade").small())
                .clicked()
            {
                action = PackagesViewAction::InstallSpecs {
                    raw: state.install_input.clone(),
                    upgrade: true,
                };
            }
            if operation_running {
                if ui
                    .add_enabled(
                        !modal_open,
                        egui::Button::new(RichText::new("Stop").small().color(ERROR_COLOR)),
                    )
                    .clicked()
                {
                    action = PackagesViewAction::StopOperation;
                }
                ui.label(RichText::new("Working...").small().color(WARN_TEXT));
            }
        },
    );

    if let Some((ok, msg)) = &state.last_feedback {
        ui.add_space(3.0_f32);
        let color = if *ok { VENV_TEXT } else { ERROR_COLOR };
        ui.add(egui::Label::new(RichText::new(msg).small().color(color)).wrap());
    } else if let Some(err) = &state.list_error {
        ui.add_space(3.0_f32);
        ui.add(egui::Label::new(RichText::new(err).small().color(ERROR_COLOR)).wrap());
    }

    ui.add_space(4.0_f32);
    ui.separator();

    // 3. Strictly bounded 2-pane body (Left: Installed Packages ~62%, Right: Details + Output Log ~38%)
    let body_h = ui.available_height().max(100.0_f32);
    let divider_w = 1.0_f32;
    let gap = 12.0_f32;
    let left_w = ((total_w - divider_w - gap) * 0.62_f32).max(200.0_f32);
    let right_w = (total_w - left_w - divider_w - gap).max(150.0_f32);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0_f32;

        // Left pane
        ui.allocate_ui_with_layout(
            egui::vec2(left_w, body_h),
            Layout::top_down(Align::Min),
            |ui| {
                ui.set_max_width(left_w);
                egui::Frame::none()
                    .fill(INPUT_BG)
                    .stroke(Stroke::new(1.0_f32, INPUT_BORDER))
                    .rounding(Rounding::same(3.0_f32))
                    .inner_margin(Margin::symmetric(6.0_f32, 3.0_f32))
                    .show(ui, |ui| {
                        ui.add_enabled(
                            !modal_open,
                            egui::TextEdit::singleline(&mut state.filter_text)
                                .frame(false)
                                .hint_text("Filter installed packages...")
                                .desired_width(f32::INFINITY),
                        );
                    });
                ui.add_space(4.0_f32);

                let needle = state.filter_text.trim().to_ascii_lowercase();
                egui::ScrollArea::vertical()
                    .id_salt("packages_list_scroll")
                    .auto_shrink([false, false])
                    .enable_scrolling(!modal_open)
                    .show(ui, |ui| {
                        let visible: Vec<InstalledPackage> = state
                            .packages
                            .iter()
                            .filter(|p| {
                                needle.is_empty()
                                    || p.name.to_ascii_lowercase().contains(&needle)
                                    || p.summary.to_ascii_lowercase().contains(&needle)
                            })
                            .cloned()
                            .collect();

                        if visible.is_empty() {
                            ui.label(
                                RichText::new(if state.loading {
                                    "Loading installed packages..."
                                } else if state.packages.is_empty() {
                                    "No packages installed in this environment."
                                } else {
                                    "No packages match filter."
                                })
                                .weak(),
                            );
                            return;
                        }

                        for pkg in &visible {
                            let is_selected = state.selected_package.as_deref() == Some(pkg.name.as_str());
                            let row_w = ui.available_width().max(160.0_f32);
                            let (row_rect, row_resp) = ui.allocate_exact_size(
                                egui::vec2(row_w, 22.0_f32),
                                if modal_open {
                                    Sense::hover()
                                } else {
                                    Sense::click()
                                },
                            );
                            if is_selected {
                                ui.painter()
                                    .rect_filled(row_rect, Rounding::same(2.0_f32), SELECTED_BG);
                            } else if !modal_open && row_resp.hovered() {
                                ui.painter()
                                    .rect_filled(row_rect, Rounding::same(2.0_f32), HOVER_BG);
                            }

                            let right_reserve = if pkg.latest_version.is_some() {
                                84.0_f32
                            } else {
                                42.0_f32
                            };
                            let text_clip = Rect::from_min_max(
                                row_rect.min,
                                Pos2::new(
                                    (row_rect.right() - right_reserve).max(row_rect.left() + 80.0_f32),
                                    row_rect.bottom(),
                                ),
                            );
                            let mut painter = ui.painter().with_clip_rect(text_clip);
                            let name_galley = painter.layout_no_wrap(
                                pkg.name.clone(),
                                FontId::proportional(12.5_f32),
                                TEXT_BRIGHT,
                            );
                            let name_w = name_galley.size().x;
                            painter.galley(
                                Pos2::new(
                                    row_rect.left() + 6.0_f32,
                                    row_rect.center().y - name_galley.size().y * 0.5_f32,
                                ),
                                name_galley,
                                TEXT_BRIGHT,
                            );

                            let mut x = row_rect.left() + 6.0_f32 + name_w + 8.0_f32;
                            if pkg.is_editable {
                                let ed_galley = painter.layout_no_wrap(
                                    "[editable]".to_owned(),
                                    FontId::monospace(10.5_f32),
                                    TEXT_MUTED,
                                );
                                let ew = ed_galley.size().x;
                                painter.galley(
                                    Pos2::new(x, row_rect.center().y - ed_galley.size().y * 0.5_f32),
                                    ed_galley,
                                    TEXT_MUTED,
                                );
                                x += ew + 6.0_f32;
                            }

                            let ver_galley = painter.layout_no_wrap(
                                pkg.version.clone(),
                                FontId::monospace(11.5_f32),
                                TEXT_MUTED,
                            );
                            let vw = ver_galley.size().x;
                            painter.galley(
                                Pos2::new(x, row_rect.center().y - ver_galley.size().y * 0.5_f32),
                                ver_galley,
                                TEXT_MUTED,
                            );
                            x += vw + 6.0_f32;

                            if let Some(latest) = &pkg.latest_version {
                                painter.text(
                                    Pos2::new(x, row_rect.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    format!("-> {latest}"),
                                    FontId::monospace(11.0_f32),
                                    WARN_TEXT,
                                );
                            }
                            let _ = &mut painter;

                            // Row actions on right side
                            let mut btn_clicked = false;
                            let del_rect = Rect::from_min_max(
                                Pos2::new(row_rect.right() - 36.0_f32, row_rect.top() + 2.0_f32),
                                Pos2::new(row_rect.right() - 4.0_f32, row_rect.bottom() - 2.0_f32),
                            );
                            let mut del_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(del_rect)
                                    .layout(Layout::centered_and_justified(
                                        egui::Direction::LeftToRight,
                                    )),
                            );
                            if del_ui
                                .add_enabled(!modal_open && !operation_running, egui::Button::new("Del").small())
                                .on_hover_text("Uninstall package")
                                .clicked()
                            {
                                action = PackagesViewAction::RequestUninstall(vec![pkg.name.clone()]);
                                btn_clicked = true;
                            }

                            if pkg.latest_version.is_some() {
                                let up_rect = Rect::from_min_max(
                                    Pos2::new(row_rect.right() - 74.0_f32, row_rect.top() + 2.0_f32),
                                    Pos2::new(row_rect.right() - 40.0_f32, row_rect.bottom() - 2.0_f32),
                                );
                                let mut up_ui = ui.new_child(
                                    egui::UiBuilder::new()
                                        .max_rect(up_rect)
                                        .layout(Layout::centered_and_justified(
                                            egui::Direction::LeftToRight,
                                        )),
                                );
                                if up_ui
                                    .add_enabled(!modal_open && !operation_running, egui::Button::new("Up").small())
                                    .on_hover_text("Upgrade package to latest version")
                                    .clicked()
                                {
                                    action = PackagesViewAction::UpgradePackage(pkg.name.clone());
                                    btn_clicked = true;
                                }
                            }

                            if !btn_clicked && !modal_open && row_resp.clicked() {
                                state.selected_package = Some(pkg.name.clone());
                            }
                        }
                    });
            },
        );

        // Vertical divider
        let (div_rect, _) = ui.allocate_exact_size(egui::vec2(divider_w, body_h), Sense::hover());
        ui.painter().rect_filled(div_rect, Rounding::ZERO, DIVIDER_COLOR);

        // Right pane: Package details + Output log
        ui.allocate_ui_with_layout(
            egui::vec2(right_w, body_h),
            Layout::top_down(Align::Min),
            |ui| {
                ui.set_max_width(right_w);

                let selected = state
                    .selected_package
                    .as_deref()
                    .and_then(|name| state.packages.iter().find(|p| p.name == name))
                    .cloned();

                egui::Frame::none()
                    .fill(Color32::from_rgb(35, 37, 41))
                    .stroke(Stroke::new(1.0_f32, DIVIDER_COLOR))
                    .rounding(Rounding::same(4.0_f32))
                    .inner_margin(Margin::same(8.0_f32))
                    .show(ui, |ui| {
                        ui.set_min_width(right_w - 18.0_f32);
                        if let Some(pkg) = selected {
                            ui.label(RichText::new(&pkg.name).strong().color(TEXT_BRIGHT));
                            let ver_line = match &pkg.latest_version {
                                Some(latest) => format!("Version: {} -> {latest}", pkg.version),
                                None => format!("Version: {}", pkg.version),
                            };
                            ui.label(RichText::new(ver_line).monospace().small().color(TEXT_MUTED));
                            if !pkg.summary.is_empty() {
                                ui.add_space(3.0_f32);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&pkg.summary).small().color(TEXT_BRIGHT),
                                    )
                                    .wrap(),
                                );
                            }
                            ui.add_space(4.0_f32);
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(
                                        !modal_open && !operation_running,
                                        egui::Button::new("Upgrade").small(),
                                    )
                                    .clicked()
                                {
                                    action = PackagesViewAction::UpgradePackage(pkg.name.clone());
                                }
                                if ui
                                    .add_enabled(
                                        !modal_open && !operation_running,
                                        egui::Button::new(
                                            RichText::new("Uninstall").small().color(ERROR_COLOR),
                                        ),
                                    )
                                    .clicked()
                                {
                                    action =
                                        PackagesViewAction::RequestUninstall(vec![pkg.name.clone()]);
                                }
                            });
                        } else {
                            ui.label(
                                RichText::new("Select a package to inspect details and summary.")
                                    .small()
                                    .weak(),
                            );
                        }
                    });

                ui.add_space(6.0_f32);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Output Log").small().strong().color(TEXT_MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add_enabled(!modal_open, egui::Button::new("Clear").small())
                            .clicked()
                        {
                            action = PackagesViewAction::ClearLog;
                        }
                    });
                });
                ui.separator();

                egui::ScrollArea::vertical()
                    .id_salt("packages_log_scroll")
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .enable_scrolling(!modal_open)
                    .show(ui, |ui| {
                        if state.log_lines.is_empty() {
                            ui.label(RichText::new("No package operations yet.").small().weak());
                            return;
                        }
                        for entry in &state.log_lines {
                            let color = match entry.kind {
                                TerminalLineKind::System => Color32::from_rgb(106, 176, 245),
                                TerminalLineKind::Stdout => Color32::from_rgb(210, 214, 222),
                                TerminalLineKind::Stderr => ERROR_COLOR,
                            };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&entry.text).monospace().small().color(color),
                                )
                                .wrap(),
                            );
                        }
                    });
            },
        );
    });

    action
}

pub fn show_packages_confirm_modal(
    ctx: &egui::Context,
    state: &mut PackagesConfirmState,
) -> PackagesConfirmAction {
    let screen = ctx.screen_rect();
    let popup_open = ctx.memory(|m| m.any_popup_open());

    if !popup_open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        return PackagesConfirmAction::Cancel;
    }

    let modal_w = (screen.width() - 48.0_f32).clamp(360.0_f32, 460.0_f32);
    let modal_h = 172.0_f32;
    let card_rect = Rect::from_center_size(screen.center(), egui::vec2(modal_w, modal_h));
    let header_h = 38.0_f32;
    let footer_h = 44.0_f32;
    let body_h = (modal_h - header_h - footer_h - 2.0_f32).max(64.0_f32);

    let primary_pressed = ctx.input(|i| i.pointer.primary_pressed());
    let interact_pos = ctx.input(|i| i.pointer.interact_pos());
    if should_close_on_outside_click(state.just_opened, popup_open, primary_pressed, interact_pos, card_rect)
    {
        return PackagesConfirmAction::Cancel;
    }

    let (title, body, confirm_label, confirm_fill) = match &state.kind {
        PackagesConfirmKind::Uninstall { packages } => (
            "Uninstall Package",
            format!("Uninstall {} from the active interpreter?", packages.join(", ")),
            "Uninstall",
            DANGER_RED,
        ),
        PackagesConfirmKind::OverwriteRequirements { output_path } => (
            "Overwrite requirements.txt",
            format!(
                "'{}' already exists. Overwrite it with the frozen package list?",
                output_path.display()
            ),
            "Overwrite",
            ACCENT_BLUE,
        ),
    };

    let mut action = PackagesConfirmAction::None;

    // Single fullscreen `Order::Foreground` area keeps the backdrop behind the card
    // without calling `move_to_top`.
    egui::Area::new(Id::new("pyrust_packages_confirm_modal"))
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
                Id::new("pyrust_packages_confirm_backdrop_sink"),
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
                                RichText::new(title)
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
                                    action = PackagesConfirmAction::Cancel;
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
                                    ui.add(
                                        egui::Label::new(RichText::new(body).color(TEXT_BRIGHT))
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
                                        RichText::new(confirm_label).color(Color32::WHITE).strong(),
                                    )
                                    .fill(confirm_fill)
                                    .min_size(egui::vec2(92.0_f32, 26.0_f32)),
                                )
                                .clicked()
                            {
                                action = match &state.kind {
                                    PackagesConfirmKind::Uninstall { packages } => {
                                        PackagesConfirmAction::ConfirmUninstall(packages.clone())
                                    }
                                    PackagesConfirmKind::OverwriteRequirements { output_path } => {
                                        PackagesConfirmAction::ConfirmOverwriteRequirements(
                                            output_path.clone(),
                                        )
                                    }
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
                                action = PackagesConfirmAction::Cancel;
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

fn draw_h_divider(ui: &mut egui::Ui, width: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 1.0_f32), Sense::hover());
    ui.painter().rect_filled(rect, Rounding::ZERO, DIVIDER_COLOR);
}
