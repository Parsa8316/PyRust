use egui::{
    Align, Color32, FontId, Id, Key, Layout, Margin, Order, Pos2, Rect, Rounding, Sense,
    Stroke,
};
use ide_core::GhAuthStatus;
use ide_git::{sanitize_repo_name, validate_repo_name};

const MODAL_BG: Color32 = Color32::from_rgb(43, 45, 48);
const MODAL_BORDER: Color32 = Color32::from_rgb(67, 69, 74);
const DIVIDER_COLOR: Color32 = Color32::from_rgb(57, 59, 64);
const INPUT_BG: Color32 = Color32::from_rgb(30, 31, 34);
const INPUT_BORDER: Color32 = Color32::from_rgb(76, 82, 94);
const SELECTED_BG: Color32 = Color32::from_rgb(46, 67, 110);
const SELECTED_BORDER: Color32 = Color32::from_rgb(86, 168, 245);
const ACCENT_BLUE: Color32 = Color32::from_rgb(53, 116, 240);
const TEXT_BRIGHT: Color32 = Color32::from_rgb(228, 232, 238);
const TEXT_MUTED: Color32 = Color32::from_rgb(148, 154, 166);
const OK_GREEN: Color32 = Color32::from_rgb(106, 171, 115);
const ERROR_RED: Color32 = Color32::from_rgb(240, 118, 112);

const HEADER_HEIGHT: f32 = 42.0;
const FOOTER_HEIGHT: f32 = 48.0;
const DIVIDER_THICKNESS: f32 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitPublishTab {
    GitHubCli,
    ManualRemote,
}

pub struct GitPublishState {
    pub tab: GitPublishTab,
    pub gh_status: Option<GhAuthStatus>,
    pub checking_gh: bool,
    pub repo_name: String,
    pub description: String,
    pub is_private: bool,
    pub initial_commit_if_empty: bool,
    pub remote_name: String,
    pub remote_url: String,
    pub busy: bool,
    pub status_text: String,
    pub error_text: Option<String>,
    just_opened: bool,
    focus_input: bool,
}

impl GitPublishState {
    pub fn open(tab: GitPublishTab, workspace_folder_name: &str, existing_remote_name: Option<&str>, existing_remote_url: Option<&str>) -> Self {
        let prefill = sanitize_repo_name(workspace_folder_name);
        Self {
            tab,
            gh_status: None,
            checking_gh: true,
            repo_name: if prefill.is_empty() {
                "my-project".to_owned()
            } else {
                prefill
            },
            description: String::new(),
            is_private: true,
            initial_commit_if_empty: true,
            remote_name: existing_remote_name.unwrap_or("origin").to_owned(),
            remote_url: existing_remote_url.unwrap_or("").to_owned(),
            busy: false,
            status_text: String::new(),
            error_text: None,
            just_opened: true,
            focus_input: true,
        }
    }
}

pub enum GitPublishAction {
    None,
    Close,
    RecheckGh,
    Publish {
        repo_name: String,
        description: String,
        is_private: bool,
        initial_commit_if_empty: bool,
    },
    AddRemote {
        name: String,
        url: String,
    },
}

fn should_close_on_outside_click(
    busy: bool,
    just_opened: bool,
    popup_open: bool,
    primary_pressed: bool,
    interact_pos: Option<Pos2>,
    card_rect: Rect,
) -> bool {
    if busy || just_opened || popup_open || !primary_pressed {
        return false;
    }
    interact_pos.is_some_and(|pos| !card_rect.contains(pos))
}

pub fn show_git_publish_modal(
    ctx: &egui::Context,
    state: &mut GitPublishState,
    has_commits: bool,
) -> GitPublishAction {
    let screen = ctx.screen_rect();
    let popup_open = ctx.memory(|m| m.any_popup_open());
    let escape = !popup_open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
    if escape && !state.busy {
        return GitPublishAction::Close;
    }

    let modal_w = (screen.width() - 48.0_f32).clamp(440.0_f32, 560.0_f32);
    let modal_h = (screen.height() - 48.0_f32).clamp(340.0_f32, 430.0_f32);
    let card_rect = Rect::from_center_size(screen.center(), egui::vec2(modal_w, modal_h));
    let body_h = (modal_h - HEADER_HEIGHT - FOOTER_HEIGHT - DIVIDER_THICKNESS * 2.0_f32)
        .max(180.0_f32);

    let primary_pressed = ctx.input(|i| i.pointer.primary_pressed());
    let interact_pos = ctx.input(|i| i.pointer.interact_pos());
    if should_close_on_outside_click(
        state.busy,
        state.just_opened,
        popup_open,
        primary_pressed,
        interact_pos,
        card_rect,
    ) {
        return GitPublishAction::Close;
    }

    let mut action = GitPublishAction::None;
    let gh_authenticated = matches!(state.gh_status, Some(GhAuthStatus::Authenticated { .. }));
    let repo_name_err = validate_repo_name(&state.repo_name).err();
    let remote_err = if state.remote_name.trim().is_empty() {
        Some("Remote name cannot be empty.")
    } else if state.remote_url.trim().is_empty() {
        Some("Remote URL cannot be empty.")
    } else {
        None
    };

    // Single fullscreen `Order::Foreground` area paints the backdrop behind the card;
    // never call `move_to_top` so child popups and tooltips always render above the modal.
    egui::Area::new(Id::new("pyrust_git_publish_modal"))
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
                Id::new("pyrust_git_publish_backdrop_sink"),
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

                            // Header
                            ui.allocate_ui_with_layout(
                                egui::vec2(modal_w, HEADER_HEIGHT),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.add_space(16.0_f32);
                                    ui.label(
                                        egui::RichText::new("Publish / Remote Repository")
                                            .size(15.5_f32)
                                            .strong()
                                            .color(TEXT_BRIGHT),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.add_space(12.0_f32);
                                        if ui
                                            .add_enabled(
                                                !state.busy,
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
                                            action = GitPublishAction::Close;
                                        }
                                    });
                                },
                            );

                            let (hdiv, _) = ui.allocate_exact_size(
                                egui::vec2(modal_w, DIVIDER_THICKNESS),
                                Sense::hover(),
                            );
                            ui.painter().rect_filled(hdiv, Rounding::ZERO, DIVIDER_COLOR);

                            // Body
                            ui.allocate_ui_with_layout(
                                egui::vec2(modal_w, body_h),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    egui::ScrollArea::vertical()
                                        .id_salt("git_publish_body_scroll")
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            egui::Frame::none()
                                                .inner_margin(Margin::symmetric(18.0_f32, 14.0_f32))
                                                .show(ui, |ui| {
                                                    let inner_w = (modal_w - 36.0_f32).max(200.0_f32);
                                                    ui.set_width(inner_w);
                                                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 8.0_f32);

                                                    // Mode tabs
                                                    ui.add_enabled_ui(!state.busy, |ui| {
                                                        ui.horizontal(|ui| {
                                                            for (tab, label) in [
                                                                (
                                                                    GitPublishTab::GitHubCli,
                                                                    "Publish with GitHub CLI (gh)",
                                                                ),
                                                                (
                                                                    GitPublishTab::ManualRemote,
                                                                    "Add Remote URL Manually",
                                                                ),
                                                            ] {
                                                                let active = state.tab == tab;
                                                                let btn = egui::Button::new(
                                                                    egui::RichText::new(label)
                                                                        .small()
                                                                        .color(if active {
                                                                            TEXT_BRIGHT
                                                                        } else {
                                                                            TEXT_MUTED
                                                                        }),
                                                                )
                                                                .fill(if active {
                                                                    SELECTED_BG
                                                                } else {
                                                                    Color32::from_rgb(52, 55, 61)
                                                                })
                                                                .stroke(Stroke::new(
                                                                    1.0_f32,
                                                                    if active {
                                                                        SELECTED_BORDER
                                                                    } else {
                                                                        MODAL_BORDER
                                                                    },
                                                                ))
                                                                .rounding(Rounding::same(4.0_f32));
                                                                if ui.add(btn).clicked() {
                                                                    state.tab = tab;
                                                                    state.error_text = None;
                                                                }
                                                            }
                                                        });
                                                    });

                                                    match state.tab {
                                                        GitPublishTab::GitHubCli => {
                                                            render_gh_tab(
                                                                ui,
                                                                state,
                                                                inner_w,
                                                                has_commits,
                                                                repo_name_err.as_deref(),
                                                                &mut action,
                                                            );
                                                        }
                                                        GitPublishTab::ManualRemote => {
                                                            render_manual_tab(ui, state, inner_w);
                                                        }
                                                    }

                                                    if let Some(err) = &state.error_text {
                                                        ui.add(
                                                            egui::Label::new(
                                                                egui::RichText::new(err)
                                                                    .small()
                                                                    .color(ERROR_RED),
                                                            )
                                                            .wrap(),
                                                        );
                                                    }

                                                    if state.busy {
                                                        ui.horizontal(|ui| {
                                                            ui.spinner();
                                                            ui.add(
                                                                egui::Label::new(
                                                                    egui::RichText::new(&state.status_text)
                                                                        .small()
                                                                        .color(Color32::from_rgb(138, 178, 232)),
                                                                )
                                                                .wrap(),
                                                            );
                                                        });
                                                    }
                                                });
                                        });
                                },
                            );

                            let (fdiv, _) = ui.allocate_exact_size(
                                egui::vec2(modal_w, DIVIDER_THICKNESS),
                                Sense::hover(),
                            );
                            ui.painter().rect_filled(fdiv, Rounding::ZERO, DIVIDER_COLOR);

                            // Footer
                            ui.allocate_ui_with_layout(
                                egui::vec2(modal_w, FOOTER_HEIGHT),
                                Layout::right_to_left(Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0_f32;
                                    ui.add_space(16.0_f32);

                                    match state.tab {
                                        GitPublishTab::GitHubCli => {
                                            let can_publish = !state.busy
                                                && !state.checking_gh
                                                && gh_authenticated
                                                && repo_name_err.is_none();
                                            let btn = egui::Button::new(
                                                egui::RichText::new("Publish to GitHub")
                                                    .strong()
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(if can_publish {
                                                ACCENT_BLUE
                                            } else {
                                                Color32::from_rgb(65, 70, 80)
                                            })
                                            .rounding(Rounding::same(4.0_f32))
                                            .min_size(egui::vec2(138.0_f32, 28.0_f32));
                                            if ui.add_enabled(can_publish, btn).clicked() {
                                                state.error_text = None;
                                                action = GitPublishAction::Publish {
                                                    repo_name: state.repo_name.trim().to_owned(),
                                                    description: state.description.trim().to_owned(),
                                                    is_private: state.is_private,
                                                    initial_commit_if_empty: state
                                                        .initial_commit_if_empty,
                                                };
                                            }
                                        }
                                        GitPublishTab::ManualRemote => {
                                            let can_add = !state.busy && remote_err.is_none();
                                            let btn = egui::Button::new(
                                                egui::RichText::new("Add Remote")
                                                    .strong()
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(if can_add {
                                                ACCENT_BLUE
                                            } else {
                                                Color32::from_rgb(65, 70, 80)
                                            })
                                            .rounding(Rounding::same(4.0_f32))
                                            .min_size(egui::vec2(104.0_f32, 28.0_f32));
                                            if ui.add_enabled(can_add, btn).clicked() {
                                                state.error_text = None;
                                                action = GitPublishAction::AddRemote {
                                                    name: state.remote_name.trim().to_owned(),
                                                    url: state.remote_url.trim().to_owned(),
                                                };
                                            }
                                        }
                                    }

                                    let cancel = egui::Button::new(
                                        egui::RichText::new("Cancel").color(TEXT_BRIGHT),
                                    )
                                    .rounding(Rounding::same(4.0_f32))
                                    .min_size(egui::vec2(76.0_f32, 28.0_f32));
                                    if ui.add_enabled(!state.busy, cancel).clicked() {
                                        action = GitPublishAction::Close;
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

fn render_gh_tab(
    ui: &mut egui::Ui,
    state: &mut GitPublishState,
    inner_w: f32,
    has_commits: bool,
    repo_name_err: Option<&str>,
    action: &mut GitPublishAction,
) {
    // Auth status row
    ui.horizontal(|ui| {
        if state.checking_gh {
            ui.spinner();
            ui.label(
                egui::RichText::new("Checking GitHub CLI (gh) authentication...")
                    .small()
                    .color(TEXT_MUTED),
            );
        } else {
            match &state.gh_status {
                Some(GhAuthStatus::Authenticated { username }) => {
                    let who = username.as_deref().unwrap_or("authenticated user");
                    ui.label(
                        egui::RichText::new(format!("gh: Logged in as {who}"))
                            .small()
                            .strong()
                            .color(OK_GREEN),
                    );
                }
                Some(GhAuthStatus::NotLoggedIn(_)) | Some(GhAuthStatus::NotInstalled) | None => {
                    let headline = match &state.gh_status {
                        Some(GhAuthStatus::NotInstalled) => "GitHub CLI ('gh') is not installed.",
                        _ => "GitHub CLI is not logged in.",
                    };
                    ui.label(egui::RichText::new(headline).small().color(ERROR_RED));
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add_enabled(!state.busy, egui::Button::new("Recheck").small()).clicked() {
                    state.checking_gh = true;
                    *action = GitPublishAction::RecheckGh;
                }
            });
        }
    });

    if matches!(
        state.gh_status,
        Some(GhAuthStatus::NotLoggedIn(_)) | Some(GhAuthStatus::NotInstalled)
    ) {
        ui.add(
            egui::Label::new(
                egui::RichText::new(
                    "Install GitHub CLI and run 'gh auth login', or switch to Add Remote URL Manually.",
                )
                .small()
                .color(TEXT_MUTED),
            )
            .wrap(),
        );
    }

    ui.add_enabled_ui(!state.busy, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0_f32;
        ui.label(egui::RichText::new("Repository Name").color(TEXT_BRIGHT));
        boxed_input(ui, inner_w, &mut state.repo_name, "my-repo", state.focus_input);
        state.focus_input = false;
        if let Some(err) = repo_name_err {
            ui.label(egui::RichText::new(err).small().color(ERROR_RED));
        }

        ui.label(egui::RichText::new("Description (optional)").color(TEXT_BRIGHT));
        boxed_input(ui, inner_w, &mut state.description, "Short description...", false);

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0_f32;
            ui.radio_value(&mut state.is_private, true, "Private");
            ui.radio_value(&mut state.is_private, false, "Public");
        });

        ui.add_enabled(
            !has_commits,
            egui::Checkbox::new(
                &mut state.initial_commit_if_empty,
                "Create initial commit if repository has no commits yet",
            ),
        );
    });
}

fn render_manual_tab(ui: &mut egui::Ui, state: &mut GitPublishState, inner_w: f32) {
    ui.add_enabled_ui(!state.busy, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0_f32;
        ui.label(egui::RichText::new("Remote Name").color(TEXT_BRIGHT));
        boxed_input(ui, inner_w, &mut state.remote_name, "origin", false);

        ui.label(egui::RichText::new("Remote URL").color(TEXT_BRIGHT));
        boxed_input(
            ui,
            inner_w,
            &mut state.remote_url,
            "https://github.com/user/repo.git",
            state.focus_input,
        );
        state.focus_input = false;

        ui.add(
            egui::Label::new(
                egui::RichText::new(
                    "Supports HTTPS (https://github.com/user/repo.git) and SSH (git@github.com:user/repo.git).",
                )
                .small()
                .color(TEXT_MUTED),
            )
            .wrap(),
        );
    });
}

fn boxed_input(ui: &mut egui::Ui, inner_w: f32, value: &mut String, hint: &str, focus: bool) {
    egui::Frame::none()
        .fill(INPUT_BG)
        .stroke(Stroke::new(1.0_f32, INPUT_BORDER))
        .rounding(Rounding::same(4.0_f32))
        .inner_margin(Margin::symmetric(8.0_f32, 5.0_f32))
        .show(ui, |ui| {
            ui.set_width((inner_w - 18.0_f32).max(120.0_f32));
            let resp = ui.add(
                egui::TextEdit::singleline(value)
                    .desired_width(f32::INFINITY)
                    .frame(false)
                    .font(FontId::monospace(13.0_f32))
                    .hint_text(hint),
            );
            if focus {
                resp.request_focus();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::should_close_on_outside_click;
    use egui::{Pos2, Rect};

    #[test]
    fn publish_modal_outside_click_guards_busy_popup_and_opening_frame() {
        let card = Rect::from_min_max(Pos2::new(200.0, 140.0), Pos2::new(760.0, 560.0));
        let inside = Pos2::new(400.0, 300.0);
        let outside = Pos2::new(40.0, 300.0);

        assert!(!should_close_on_outside_click(true, false, false, true, Some(outside), card));
        assert!(!should_close_on_outside_click(false, true, false, true, Some(outside), card));
        assert!(!should_close_on_outside_click(false, false, true, true, Some(outside), card));
        assert!(!should_close_on_outside_click(false, false, false, false, Some(outside), card));
        assert!(!should_close_on_outside_click(false, false, false, true, Some(inside), card));
        assert!(should_close_on_outside_click(false, false, false, true, Some(outside), card));
    }
}
