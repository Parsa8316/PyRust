use crate::icons::close_icon_button_compact;
use crate::theme::IdeTheme;
use crate::ui_kit::{
    danger_button, ghost_button, ghost_button_colored, primary_button, segmented_tab,
    subtle_button, subtle_button_sized, toolbar_divider,
};
use egui::{Align, Color32, FontId, Layout, Margin, Pos2, Rect, RichText, Rounding, Sense, Stroke};
use ide_core::{DiffLineKind, FileDiff, GitChangeKind, GitFileStatus, GitSnapshot};
use std::path::PathBuf;

const BG_DARK: Color32 = Color32::from_rgb(30, 31, 34);
const PANEL_BG: Color32 = Color32::from_rgb(36, 38, 42);
const DIVIDER: Color32 = Color32::from_rgb(55, 58, 64);
const SELECTED_BG: Color32 = Color32::from_rgb(46, 67, 110);
const HOVER_BG: Color32 = Color32::from_rgb(48, 51, 58);
const TEXT_BRIGHT: Color32 = Color32::from_rgb(225, 228, 234);
const TEXT_MUTED: Color32 = Color32::from_rgb(142, 148, 160);
const DIFF_ADD_BG: Color32 = Color32::from_rgb(30, 54, 38);
const DIFF_REM_BG: Color32 = Color32::from_rgb(58, 33, 37);
const DIFF_ADD_TEXT: Color32 = Color32::from_rgb(152, 212, 160);
const DIFF_REM_TEXT: Color32 = Color32::from_rgb(240, 152, 148);
const DIFF_HUNK_TEXT: Color32 = Color32::from_rgb(108, 182, 255);
const COLOR_MODIFIED: Color32 = Color32::from_rgb(86, 168, 245);
const COLOR_ADDED: Color32 = Color32::from_rgb(106, 171, 115);
const COLOR_DELETED: Color32 = Color32::from_rgb(199, 84, 80);
const COLOR_RENAMED: Color32 = Color32::from_rgb(179, 146, 240);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitSubView {
    Changes,
    Log,
}

pub struct GitPanelState {
    pub sub_view: GitSubView,
    pub selected_file: Option<(String, bool)>,
    pub active_diff: Option<FileDiff>,
    pub commit_message: String,
    pub amend: bool,
    pub stage_all: bool,
    pub new_branch_open: bool,
    pub new_branch_name: String,
    pub confirm_discard: Option<(String, bool)>,
    pub busy_status: Option<String>,
    pub last_feedback: Option<(bool, String)>,
}

impl Default for GitPanelState {
    fn default() -> Self {
        Self {
            sub_view: GitSubView::Changes,
            selected_file: None,
            active_diff: None,
            commit_message: String::new(),
            amend: false,
            stage_all: false,
            new_branch_open: false,
            new_branch_name: String::new(),
            confirm_discard: None,
            busy_status: None,
            last_feedback: None,
        }
    }
}

impl GitPanelState {
    pub fn reset_for_workspace(&mut self) {
        self.selected_file = None;
        self.active_diff = None;
        self.confirm_discard = None;
        self.new_branch_open = false;
        self.new_branch_name.clear();
        self.busy_status = None;
        self.last_feedback = None;
        self.amend = false;
        self.stage_all = false;
    }

    pub fn apply_diff(&mut self, rel_path: String, staged: bool, diff: FileDiff) {
        if self
            .selected_file
            .as_ref()
            .is_some_and(|(sel_path, sel_staged)| sel_path == &rel_path && *sel_staged == staged)
        {
            self.active_diff = Some(diff);
        }
    }

    pub fn sync_selection_with_snapshot(&mut self, snapshot: &GitSnapshot) {
        let still_exists = self.selected_file.as_ref().is_some_and(|(path, staged)| {
            snapshot.statuses.iter().any(|s| {
                s.rel_path == *path && if *staged { s.staged.is_some() } else { s.unstaged.is_some() }
            })
        });
        if !still_exists {
            self.selected_file = None;
            self.active_diff = None;
        }
        if self
            .confirm_discard
            .as_ref()
            .is_some_and(|(path, _)| !snapshot.statuses.iter().any(|s| s.rel_path == *path && s.unstaged.is_some()))
        {
            self.confirm_discard = None;
        }
    }
}

#[derive(Debug)]
pub enum GitViewAction {
    None,
    InitRepo,
    Refresh,
    Stage(Vec<String>),
    StageAll,
    Unstage(Vec<String>),
    UnstageAll,
    Discard {
        rel_path: String,
        is_untracked: bool,
    },
    Commit {
        message: String,
        amend: bool,
        stage_all: bool,
    },
    CommitAndPush {
        message: String,
        amend: bool,
        stage_all: bool,
    },
    Fetch,
    Pull,
    Push,
    Sync,
    StashPush,
    StashPop,
    OpenPublishModal,
    OpenAddRemoteModal,
    OpenInBrowser(String),
    SwitchBranch(String),
    CreateBranch(String),
    SelectDiff {
        rel_path: String,
        staged: bool,
    },
    OpenFile(PathBuf),
}

pub fn git_status_color(kind: GitChangeKind) -> Color32 {
    match kind {
        GitChangeKind::Added | GitChangeKind::Untracked => COLOR_ADDED,
        GitChangeKind::Modified => COLOR_MODIFIED,
        GitChangeKind::Deleted => COLOR_DELETED,
        GitChangeKind::Renamed => COLOR_RENAMED,
    }
}

pub fn show_git_view(
    ui: &mut egui::Ui,
    state: &mut GitPanelState,
    snapshot: Option<&GitSnapshot>,
    theme: &IdeTheme,
) -> GitViewAction {
    let mut action = GitViewAction::None;
    let is_busy = state.busy_status.is_some();

    let Some(snap) = snapshot else {
        ui.centered_and_justified(|ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(18.0_f32);
                ui.label(
                    RichText::new("No Git repository detected in this workspace")
                        .color(TEXT_MUTED)
                        .size(13.5_f32),
                );
                ui.add_space(10.0_f32);
                let init_btn = primary_button(
                    ui,
                    theme,
                    "Initialize Git Repository",
                    !is_busy,
                    egui::vec2(190.0_f32, 30.0_f32),
                );
                if init_btn.clicked() {
                    action = GitViewAction::InitRepo;
                }
                if let Some((ok, msg)) = &state.last_feedback {
                    ui.add_space(8.0_f32);
                    let color = if *ok { COLOR_ADDED } else { COLOR_DELETED };
                    ui.label(RichText::new(msg).small().color(color));
                }
            });
        });
        return action;
    };

    // ── Compact Wrapped Toolbar (zero horizontal overflow) ──────────────────────
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
        let current_branch = snap
            .summary
            .branch_name
            .as_deref()
            .unwrap_or("HEAD (unborn)");
        let mut selected_branch = current_branch.to_owned();
        ui.add_enabled_ui(!is_busy, |ui| {
            egui::ComboBox::from_id_salt("git_branch_selector")
                .selected_text(format!("branch: {current_branch}"))
                .width(142.0_f32)
                .show_ui(ui, |ui| {
                    for branch in &snap.summary.local_branches {
                        if ui
                            .selectable_value(&mut selected_branch, branch.clone(), branch)
                            .clicked()
                            && branch != current_branch
                        {
                            action = GitViewAction::SwitchBranch(branch.clone());
                        }
                    }
                });

            if subtle_button(
                ui,
                theme,
                if state.new_branch_open {
                    "Cancel"
                } else {
                    "+ Branch"
                },
            )
            .clicked()
            {
                state.new_branch_open = !state.new_branch_open;
                state.new_branch_name.clear();
            }
            if state.new_branch_open {
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut state.new_branch_name)
                        .desired_width(110.0_f32)
                        .hint_text("new-branch"),
                );
                let create_clicked = primary_button(
                    ui,
                    theme,
                    "Create",
                    !state.new_branch_name.trim().is_empty(),
                    egui::Vec2::ZERO,
                )
                .clicked();
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (create_clicked || enter) && !state.new_branch_name.trim().is_empty() {
                    action = GitViewAction::CreateBranch(state.new_branch_name.trim().to_owned());
                    state.new_branch_open = false;
                    state.new_branch_name.clear();
                }
            }
        });

        toolbar_divider(ui, theme);

        let changes_active = state.sub_view == GitSubView::Changes;
        let log_active = state.sub_view == GitSubView::Log;
        if segmented_tab(
            ui,
            theme,
            format!("Changes ({})", snap.total_changes()),
            changes_active,
        )
        .clicked()
        {
            state.sub_view = GitSubView::Changes;
        }
        if segmented_tab(ui, theme, "Log", log_active).clicked() {
            state.sub_view = GitSubView::Log;
        }

        toolbar_divider(ui, theme);

        // Remote / Publish / Stash controls
        ui.add_enabled_ui(!is_busy, |ui| {
            if snap.summary.remote_url.is_some() {
                if ghost_button(ui, theme, "Fetch").clicked() {
                    action = GitViewAction::Fetch;
                }
                let pull_label = if snap.summary.behind > 0 {
                    format!("Pull -{}", snap.summary.behind)
                } else {
                    "Pull".to_owned()
                };
                if ghost_button(ui, theme, pull_label).clicked() {
                    action = GitViewAction::Pull;
                }
                let push_label = if snap.summary.ahead > 0 {
                    format!("Push +{}", snap.summary.ahead)
                } else {
                    "Push".to_owned()
                };
                if ghost_button(ui, theme, push_label).clicked() {
                    action = GitViewAction::Push;
                }
                let sync_label = if snap.summary.ahead > 0 || snap.summary.behind > 0 {
                    format!("Sync +{}/-{}", snap.summary.ahead, snap.summary.behind)
                } else {
                    "Sync".to_owned()
                };
                if ghost_button(ui, theme, sync_label).clicked() {
                    action = GitViewAction::Sync;
                }
                if let Some(ref gh_url) = snap.summary.github_web_url {
                    if ghost_button_colored(ui, theme, "GitHub", Some(theme.accent), true)
                        .on_hover_text(gh_url.as_str())
                        .clicked()
                    {
                        action = GitViewAction::OpenInBrowser(gh_url.clone());
                    }
                }
            } else {
                if primary_button(ui, theme, "Publish to GitHub...", !is_busy, egui::Vec2::ZERO)
                    .clicked()
                {
                    action = GitViewAction::OpenPublishModal;
                }
                if subtle_button(ui, theme, "+ Remote...").clicked() {
                    action = GitViewAction::OpenAddRemoteModal;
                }
            }

            toolbar_divider(ui, theme);

            if ghost_button(ui, theme, "Stash").clicked() {
                action = GitViewAction::StashPush;
            }
            let pop_label = if snap.summary.stash_count > 0 {
                format!("Pop ({})", snap.summary.stash_count)
            } else {
                "Pop".to_owned()
            };
            if ghost_button_colored(ui, theme, pop_label, None, snap.summary.stash_count > 0)
                .clicked()
            {
                action = GitViewAction::StashPop;
            }
            if ghost_button(ui, theme, "Refresh").clicked() {
                action = GitViewAction::Refresh;
            }
        });

        if let Some(ref busy_msg) = state.busy_status {
            ui.spinner();
            ui.label(
                RichText::new(busy_msg)
                    .small()
                    .color(Color32::from_rgb(138, 178, 232)),
            );
        }
    });

    // Dismissible action feedback banner
    let mut clear_feedback = false;
    if let Some((ok, ref msg)) = state.last_feedback {
        let (bg, fg) = if ok {
            (Color32::from_rgb(30, 48, 36), COLOR_ADDED)
        } else {
            (Color32::from_rgb(56, 32, 34), COLOR_DELETED)
        };
        egui::Frame::none()
            .fill(bg)
            .inner_margin(Margin::symmetric(8.0_f32, 3.0_f32))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(msg).small().color(fg));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if close_icon_button_compact(ui, "Dismiss", theme).clicked() {
                            clear_feedback = true;
                        }
                    });
                });
            });
    }
    if clear_feedback {
        state.last_feedback = None;
    }

    ui.separator();

    match state.sub_view {
        GitSubView::Changes => render_changes_view(ui, state, snap, theme, is_busy, &mut action),
        GitSubView::Log => render_log_view(ui, snap),
    }

    action
}

fn render_changes_view(
    ui: &mut egui::Ui,
    state: &mut GitPanelState,
    snap: &GitSnapshot,
    theme: &IdeTheme,
    is_busy: bool,
    action: &mut GitViewAction,
) {
    let body_rect = ui.available_rect_before_wrap();
    let total_w = body_rect.width().max(260.0_f32);
    let body_h = body_rect.height().max(90.0_f32);
    let left_w = (total_w * 0.35_f32)
        .clamp(240.0_f32, 380.0_f32)
        .min((total_w - 140.0_f32).max(170.0_f32));
    let divider_w = 1.0_f32;
    let right_w = (total_w - left_w - divider_w).max(120.0_f32);

    ui.allocate_space(egui::vec2(total_w, body_h));

    let left_rect = Rect::from_min_size(body_rect.min, egui::vec2(left_w, body_h));
    let div_rect = Rect::from_min_size(
        Pos2::new(left_rect.right(), body_rect.top()),
        egui::vec2(divider_w, body_h),
    );
    let right_rect = Rect::from_min_size(
        Pos2::new(div_rect.right(), body_rect.top()),
        egui::vec2(right_w, body_h),
    );

    ui.painter().rect_filled(left_rect, Rounding::ZERO, PANEL_BG);
    ui.painter().rect_filled(div_rect, Rounding::ZERO, DIVIDER);
    ui.painter().rect_filled(right_rect, Rounding::ZERO, BG_DARK);

    // ── Left pane: Staged + Unstaged lists + pinned Commit box ──────────────────
    let commit_box_h = 108.0_f32.min(body_h * 0.55_f32).max(76.0_f32);
    let list_h = (body_h - commit_box_h - 1.0_f32).max(32.0_f32);
    let list_rect = Rect::from_min_size(left_rect.min, egui::vec2(left_w, list_h));
    let commit_div_rect = Rect::from_min_size(
        Pos2::new(left_rect.left(), list_rect.bottom()),
        egui::vec2(left_w, 1.0_f32),
    );
    let commit_rect = Rect::from_min_size(
        Pos2::new(left_rect.left(), commit_div_rect.bottom()),
        egui::vec2(left_w, commit_box_h),
    );
    ui.painter().rect_filled(commit_div_rect, Rounding::ZERO, DIVIDER);

    let staged: Vec<&GitFileStatus> = snap.statuses.iter().filter(|s| s.staged.is_some()).collect();
    let unstaged: Vec<&GitFileStatus> = snap.statuses.iter().filter(|s| s.unstaged.is_some()).collect();

    let mut list_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(list_rect.shrink(6.0_f32))
            .layout(Layout::top_down(Align::Min)),
    );
    egui::ScrollArea::vertical()
        .id_salt("git_changes_list_scroll")
        .auto_shrink([false, false])
        .show(&mut list_ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0_f32;

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("Staged ({})", staged.len()))
                        .strong()
                        .small()
                        .color(TEXT_BRIGHT),
                );
                if !staged.is_empty() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ghost_button_colored(ui, theme, "Unstage All", None, !is_busy).clicked() {
                            *action = GitViewAction::UnstageAll;
                        }
                    });
                }
            });
            for status in &staged {
                let kind = status.staged.unwrap_or(GitChangeKind::Modified);
                let is_sel = state.selected_file.as_ref().is_some_and(|(p, st)| *st && p == &status.rel_path);
                render_status_row(ui, status, kind, true, is_sel, state, theme, is_busy, action);
            }

            ui.add_space(6.0_f32);

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("Changes ({})", unstaged.len()))
                        .strong()
                        .small()
                        .color(TEXT_BRIGHT),
                );
                if !unstaged.is_empty() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ghost_button_colored(ui, theme, "Stage All", None, !is_busy).clicked() {
                            *action = GitViewAction::StageAll;
                        }
                    });
                }
            });
            if unstaged.is_empty() && staged.is_empty() {
                ui.label(RichText::new("Working tree clean.").small().color(TEXT_MUTED));
            }
            for status in &unstaged {
                let kind = status.unstaged.unwrap_or(GitChangeKind::Modified);
                let is_sel = state.selected_file.as_ref().is_some_and(|(p, st)| !*st && p == &status.rel_path);
                render_status_row(ui, status, kind, false, is_sel, state, theme, is_busy, action);
            }
        });

    // Commit box pinned at bottom of left pane
    let mut commit_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(commit_rect.shrink(6.0_f32))
            .layout(Layout::top_down(Align::Min)),
    );
    commit_ui.spacing_mut().item_spacing.y = 4.0_f32;
    let msg_h = (commit_box_h - 60.0_f32).max(24.0_f32);
    egui::Frame::none()
        .fill(BG_DARK)
        .stroke(Stroke::new(1.0_f32, DIVIDER))
        .rounding(Rounding::same(3.0_f32))
        .inner_margin(Margin::symmetric(6.0_f32, 4.0_f32))
        .show(&mut commit_ui, |ui| {
            ui.set_width((left_w - 26.0_f32).max(100.0_f32));
            egui::ScrollArea::vertical()
                .id_salt("git_commit_msg_scroll")
                .max_height(msg_h)
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut state.commit_message)
                            .desired_width(f32::INFINITY)
                            .desired_rows(2)
                            .frame(false)
                            .hint_text("Commit message..."),
                    );
                });
        });

    commit_ui.add_enabled_ui(!is_busy, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0_f32;
            ui.checkbox(&mut state.amend, "Amend");
            ui.checkbox(&mut state.stage_all, "Stage all")
                .on_hover_text("Automatically stage all changes if nothing is staged");
        });

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0_f32;
            let has_something = snap.has_staged_changes()
                || snap.has_unstaged_changes()
                || (state.amend && snap.summary.has_commits);
            let can_commit = has_something && !state.commit_message.trim().is_empty();
            let auto_stage = state.stage_all
                || (!snap.has_staged_changes() && snap.has_unstaged_changes());

            if primary_button(ui, theme, "Commit", can_commit, egui::vec2(72.0_f32, 24.0_f32))
                .clicked()
            {
                *action = GitViewAction::Commit {
                    message: state.commit_message.clone(),
                    amend: state.amend,
                    stage_all: auto_stage,
                };
            }

            let has_remote = snap.summary.remote_url.is_some();
            let cp_tooltip = if has_remote {
                "Commit and immediately push to remote"
            } else {
                "No remote configured - use Publish to GitHub"
            };
            if has_remote {
                if subtle_button_sized(
                    ui,
                    theme,
                    "Commit & Push",
                    can_commit,
                    egui::vec2(96.0_f32, 24.0_f32),
                )
                .on_hover_text(cp_tooltip)
                .clicked()
                {
                    *action = GitViewAction::CommitAndPush {
                        message: state.commit_message.clone(),
                        amend: state.amend,
                        stage_all: auto_stage,
                    };
                }
            } else if subtle_button_sized(
                ui,
                theme,
                "Commit & Push",
                true,
                egui::vec2(96.0_f32, 24.0_f32),
            )
            .on_hover_text(cp_tooltip)
            .clicked()
            {
                *action = GitViewAction::OpenPublishModal;
            }
        });
    });

    // ── Right pane: Visual Diff Viewer ──────────────────────────────────────────
    let mut right_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(right_rect.shrink(6.0_f32))
            .layout(Layout::top_down(Align::Min)),
    );
    render_diff_pane(&mut right_ui, state, snap, theme, action);
}

#[allow(clippy::too_many_arguments)]
fn render_status_row(
    ui: &mut egui::Ui,
    status: &GitFileStatus,
    kind: GitChangeKind,
    staged: bool,
    is_selected: bool,
    state: &mut GitPanelState,
    theme: &IdeTheme,
    is_busy: bool,
    action: &mut GitViewAction,
) {
    let badge_color = git_status_color(kind);
    let row_w = ui.available_width();
    let row_h = 22.0_f32;
    let (row_rect, row_resp) = ui.allocate_exact_size(egui::vec2(row_w, row_h), Sense::click());

    if is_selected {
        ui.painter()
            .rect_filled(row_rect, Rounding::same(3.0_f32), SELECTED_BG);
    } else if row_resp.hovered() {
        ui.painter()
            .rect_filled(row_rect, Rounding::same(3.0_f32), HOVER_BG);
    }

    let mut row_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(row_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    row_ui.add_space(4.0_f32);
    row_ui.label(
        RichText::new(kind.badge())
            .monospace()
            .small()
            .strong()
            .color(badge_color),
    );
    row_ui.add_space(4.0_f32);

    let name_max_w = (row_w - if staged { 58.0_f32 } else { 116.0_f32 }).max(60.0_f32);
    let file_label = row_ui.add_sized(
        egui::vec2(name_max_w, row_h),
        egui::SelectableLabel::new(false, RichText::new(&status.rel_path).small().color(badge_color)),
    );
    if file_label.clicked() || row_resp.clicked() {
        state.selected_file = Some((status.rel_path.clone(), staged));
        state.active_diff = None;
        *action = GitViewAction::SelectDiff {
            rel_path: status.rel_path.clone(),
            staged,
        };
    }

    row_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 2.0_f32;
        if ghost_button(ui, theme, "Open")
            .on_hover_text("Open file in editor")
            .clicked()
            && status.abs_path.exists()
        {
            *action = GitViewAction::OpenFile(status.abs_path.clone());
        }
        ui.add_enabled_ui(!is_busy, |ui| {
            if staged {
                if ghost_button_colored(ui, theme, "-", None, !is_busy)
                    .on_hover_text("Unstage")
                    .clicked()
                {
                    *action = GitViewAction::Unstage(vec![status.rel_path.clone()]);
                }
            } else {
                if danger_button(ui, theme, "Undo", !is_busy, egui::vec2(38.0_f32, 20.0_f32))
                    .on_hover_text("Discard changes")
                    .clicked()
                {
                    state.confirm_discard =
                        Some((status.rel_path.clone(), kind == GitChangeKind::Untracked));
                }
                if ghost_button_colored(ui, theme, "+", None, !is_busy)
                    .on_hover_text("Stage")
                    .clicked()
                {
                    *action = GitViewAction::Stage(vec![status.rel_path.clone()]);
                }
            }
        });
    });

    if !staged {
        let confirming = state
            .confirm_discard
            .as_ref()
            .is_some_and(|(p, _)| p == &status.rel_path);
        if confirming {
            let is_untracked = kind == GitChangeKind::Untracked;
            let prompt = if is_untracked {
                "Delete untracked file?"
            } else {
                "Discard local changes?"
            };
            ui.horizontal(|ui| {
                ui.add_space(16.0_f32);
                ui.label(RichText::new(prompt).small().color(COLOR_DELETED));
                if danger_button(ui, theme, "Discard", !is_busy, egui::Vec2::ZERO).clicked() {
                    *action = GitViewAction::Discard {
                        rel_path: status.rel_path.clone(),
                        is_untracked,
                    };
                    state.confirm_discard = None;
                }
                if subtle_button(ui, theme, "Cancel").clicked() {
                    state.confirm_discard = None;
                }
            });
        }
    }
}

fn render_diff_pane(
    ui: &mut egui::Ui,
    state: &GitPanelState,
    snap: &GitSnapshot,
    theme: &IdeTheme,
    action: &mut GitViewAction,
) {
    let Some((ref rel_path, staged)) = state.selected_file else {
        ui.centered_and_justified(|ui| {
            ui.label(
                RichText::new("Select a changed file to inspect its diff.")
                    .small()
                    .color(TEXT_MUTED),
            );
        });
        return;
    };

    ui.horizontal(|ui| {
        let side = if staged { "[Staged]" } else { "[Unstaged]" };
        ui.label(RichText::new(rel_path).monospace().strong().color(TEXT_BRIGHT));
        ui.label(RichText::new(side).small().color(TEXT_MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let abs = snap.summary.repo_root.join(rel_path);
            if abs.exists() && subtle_button(ui, theme, "Open File").clicked() {
                *action = GitViewAction::OpenFile(abs);
            }
        });
    });
    ui.separator();

    let Some(ref diff) = state.active_diff else {
        ui.label(RichText::new("Loading diff...").small().color(TEXT_MUTED));
        return;
    };

    if diff.is_binary {
        ui.label(RichText::new("Binary file diff not shown.").small().color(TEXT_MUTED));
        return;
    }
    if diff.too_large {
        ui.label(RichText::new("File exceeds 4 MB diff limit.").small().color(TEXT_MUTED));
        return;
    }
    if diff.hunks.is_empty() {
        ui.label(RichText::new("No text differences.").small().color(TEXT_MUTED));
        return;
    }

    let font = FontId::monospace(12.5_f32);
    egui::ScrollArea::both()
        .id_salt("git_diff_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0_f32;
            let min_row_w = ui.available_width();
            for hunk in &diff.hunks {
                let (h_rect, _) =
                    ui.allocate_exact_size(egui::vec2(min_row_w, 20.0_f32), Sense::hover());
                ui.painter().rect_filled(
                    h_rect,
                    Rounding::ZERO,
                    Color32::from_rgb(35, 42, 54),
                );
                ui.painter().text(
                    Pos2::new(h_rect.left() + 8.0_f32, h_rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    &hunk.header,
                    font.clone(),
                    DIFF_HUNK_TEXT,
                );

                for line in &hunk.lines {
                    let (bg, fg, prefix) = match line.kind {
                        DiffLineKind::Context => (BG_DARK, TEXT_BRIGHT, " "),
                        DiffLineKind::Added => (DIFF_ADD_BG, DIFF_ADD_TEXT, "+"),
                        DiffLineKind::Removed => (DIFF_REM_BG, DIFF_REM_TEXT, "-"),
                    };
                    let old_num = line
                        .old_line
                        .map_or_else(|| "    ".to_owned(), |n| format!("{n:>4}"));
                    let new_num = line
                        .new_line
                        .map_or_else(|| "    ".to_owned(), |n| format!("{n:>4}"));
                    let rendered = format!("{old_num} {new_num} {prefix} {}", line.text);
                    let galley = ui.painter().layout_no_wrap(rendered, font.clone(), fg);
                    let row_w = min_row_w.max(galley.size().x + 16.0_f32);
                    let row_h = (galley.size().y + 3.0_f32).max(17.0_f32);
                    let (l_rect, _) =
                        ui.allocate_exact_size(egui::vec2(row_w, row_h), Sense::hover());
                    ui.painter().rect_filled(l_rect, Rounding::ZERO, bg);
                    ui.painter().galley(
                        Pos2::new(l_rect.left() + 6.0_f32, l_rect.center().y - galley.size().y * 0.5_f32),
                        galley,
                        fg,
                    );
                }
            }
            if diff.truncated {
                ui.add_space(6.0_f32);
                ui.label(
                    RichText::new("...diff output truncated")
                        .small()
                        .color(TEXT_MUTED),
                );
            }
        });
}

fn render_log_view(ui: &mut egui::Ui, snap: &GitSnapshot) {
    if snap.recent_commits.is_empty() {
        ui.label(RichText::new("No commits yet.").small().color(TEXT_MUTED));
        return;
    }

    egui::ScrollArea::vertical()
        .id_salt("git_log_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0_f32;
            for entry in &snap.recent_commits {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&entry.short_id)
                            .monospace()
                            .small()
                            .color(COLOR_MODIFIED),
                    );
                    ui.label(RichText::new(&entry.summary).small().color(TEXT_BRIGHT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(&entry.timestamp_str).small().color(TEXT_MUTED));
                        ui.label(RichText::new(&entry.author).small().color(TEXT_MUTED));
                    });
                });
                ui.separator();
            }
        });
}
