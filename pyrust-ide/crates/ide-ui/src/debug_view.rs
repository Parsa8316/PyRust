use crate::theme::IdeTheme;
use crate::ui_kit::{
    danger_button, ghost_button_colored, segmented_tab, subtle_button_sized, toolbar_divider,
};
use egui::{Align, Color32, FontId, Id, Key, Layout, Margin, RichText, Rounding, Sense, Stroke};
use ide_debug::{
    DebugEngine, DebugState, OutputCategory, ScopeItem, StackFrameItem, VariableItem,
};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;

const TOOLBAR_BG: Color32 = Color32::from_rgb(38, 40, 44);
const PANEL_BG: Color32 = Color32::from_rgb(30, 31, 34);
const DIVIDER: Color32 = Color32::from_rgb(57, 59, 64);
const INPUT_BG: Color32 = Color32::from_rgb(30, 31, 34);
const INPUT_BORDER: Color32 = Color32::from_rgb(76, 82, 94);
const SELECTED_BG: Color32 = Color32::from_rgb(46, 67, 110);
const HOVER_BG: Color32 = Color32::from_rgb(40, 43, 49);
const TEXT_BRIGHT: Color32 = Color32::from_rgb(228, 232, 238);
const TEXT_MUTED: Color32 = Color32::from_rgb(148, 154, 166);
const NAME_COLOR: Color32 = Color32::from_rgb(179, 146, 240);
const VAL_COLOR: Color32 = Color32::from_rgb(118, 204, 140);
const WARN_COLOR: Color32 = Color32::from_rgb(236, 194, 106);
const ERR_COLOR: Color32 = Color32::from_rgb(240, 118, 112);
const ENGINE_BADGE_BG: Color32 = Color32::from_rgb(38, 52, 72);
const ENGINE_BADGE_FG: Color32 = Color32::from_rgb(124, 196, 255);
const MAX_CONSOLE_LINES: usize = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugLeftTab {
    Frames,
    Breakpoints,
}

#[derive(Debug, Clone)]
pub struct DebugConsoleEntry {
    pub category: OutputCategory,
    pub text: String,
}

pub struct DebugPanelState {
    pub engine: Option<DebugEngine>,
    pub state: DebugState,
    pub frames: Vec<StackFrameItem>,
    pub selected_frame_id: Option<i64>,
    pub scopes: Vec<ScopeItem>,
    pub vars_by_ref: HashMap<i64, Vec<VariableItem>>,
    pub expanded_vars: HashSet<i64>,
    pub collapsed_scopes: HashSet<String>,
    pub left_tab: DebugLeftTab,
    pub eval_input: String,
    pub watch_history: Vec<(String, Result<String, String>)>,
    pub console_lines: VecDeque<DebugConsoleEntry>,
    pub last_error: Option<String>,
}

impl Default for DebugPanelState {
    fn default() -> Self {
        Self {
            engine: None,
            state: DebugState::Idle,
            frames: Vec::new(),
            selected_frame_id: None,
            scopes: Vec::new(),
            vars_by_ref: HashMap::new(),
            expanded_vars: HashSet::new(),
            collapsed_scopes: HashSet::new(),
            left_tab: DebugLeftTab::Frames,
            eval_input: String::new(),
            watch_history: Vec::new(),
            console_lines: VecDeque::new(),
            last_error: None,
        }
    }
}

impl DebugPanelState {
    pub fn is_active(&self) -> bool {
        matches!(
            self.state,
            DebugState::Starting | DebugState::Running | DebugState::Paused { .. }
        )
    }

    pub fn is_paused(&self) -> bool {
        matches!(self.state, DebugState::Paused { .. })
    }

    pub fn paused_location(&self) -> Option<(&PathBuf, usize)> {
        match &self.state {
            DebugState::Paused {
                file: Some(f),
                line: Some(l),
                ..
            } => Some((f, *l)),
            _ => None,
        }
    }

    pub fn reset_for_new_session(&mut self) {
        self.frames.clear();
        self.selected_frame_id = None;
        self.scopes.clear();
        self.vars_by_ref.clear();
        self.expanded_vars.clear();
        self.console_lines.clear();
        self.watch_history.clear();
        self.last_error = None;
        self.state = DebugState::Starting;
    }

    pub fn on_state_changed(&mut self, next: DebugState) {
        match &next {
            DebugState::Running | DebugState::Terminated | DebugState::Idle => {
                self.vars_by_ref.clear();
                self.expanded_vars.clear();
                self.scopes.clear();
                if !matches!(next, DebugState::Running) {
                    self.frames.clear();
                    self.selected_frame_id = None;
                }
            }
            DebugState::Paused { .. } | DebugState::Starting => {}
        }
        self.state = next;
    }

    pub fn push_output(&mut self, category: OutputCategory, text: String) {
        if self.console_lines.len() >= MAX_CONSOLE_LINES {
            self.console_lines.pop_front();
        }
        self.console_lines.push_back(DebugConsoleEntry { category, text });
    }
}

#[derive(Debug, Clone)]
pub enum DebugViewAction {
    None,
    Continue,
    StepOver,
    StepInto,
    StepOut,
    Restart,
    Stop,
    SelectFrame(StackFrameItem),
    ExpandVariable(i64),
    Evaluate(String),
    JumpToBreakpoint { path: PathBuf, line: usize },
    RemoveBreakpoint { path: PathBuf, line: usize },
    ClearAllBreakpoints,
    ClearConsole,
    InstallDebugpy,
}

pub fn show_debug_view(
    ui: &mut egui::Ui,
    state: &mut DebugPanelState,
    breakpoints: &HashMap<PathBuf, BTreeSet<usize>>,
    modal_open: bool,
    theme: &IdeTheme,
) -> DebugViewAction {
    let mut action = DebugViewAction::None;
    let is_active = state.is_active();
    let is_paused = state.is_paused();
    let total_w = ui.available_width().max(320.0_f32);

    // ── Toolbar ────────────────────────────────────────────────────────────────
    egui::Frame::none()
        .fill(TOOLBAR_BG)
        .inner_margin(Margin::symmetric(6.0_f32, 3.0_f32))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 3.0_f32);
                if ghost_button_colored(ui, theme, "Continue (F5)", None, !modal_open && is_paused)
                    .clicked()
                {
                    action = DebugViewAction::Continue;
                }
                if ghost_button_colored(ui, theme, "Step Over (F8)", None, !modal_open && is_paused)
                    .clicked()
                {
                    action = DebugViewAction::StepOver;
                }
                if ghost_button_colored(ui, theme, "Step Into (F7)", None, !modal_open && is_paused)
                    .clicked()
                {
                    action = DebugViewAction::StepInto;
                }
                if ghost_button_colored(
                    ui,
                    theme,
                    "Step Out (Shift+F8)",
                    None,
                    !modal_open && is_paused,
                )
                .clicked()
                {
                    action = DebugViewAction::StepOut;
                }
                if ghost_button_colored(ui, theme, "Restart", None, !modal_open).clicked() {
                    action = DebugViewAction::Restart;
                }
                if danger_button(
                    ui,
                    theme,
                    "Stop",
                    !modal_open && is_active,
                    egui::Vec2::ZERO,
                )
                .clicked()
                {
                    action = DebugViewAction::Stop;
                }

                toolbar_divider(ui, theme);

                let status_label = match &state.state {
                    DebugState::Idle => ("Idle".to_owned(), TEXT_MUTED),
                    DebugState::Starting => ("Starting...".to_owned(), WARN_COLOR),
                    DebugState::Running => ("Running".to_owned(), VAL_COLOR),
                    DebugState::Paused {
                        reason, file, line, ..
                    } => {
                        let loc = match (file, line) {
                            (Some(p), Some(l)) => format!(
                                "{}:{l}",
                                p.file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_default()
                            ),
                            (_, Some(l)) => format!("line {l}"),
                            _ => "paused".to_owned(),
                        };
                        (format!("Paused: {loc} ({reason})"), WARN_COLOR)
                    }
                    DebugState::Terminated => ("Terminated".to_owned(), TEXT_MUTED),
                };
                ui.label(RichText::new(status_label.0).small().color(status_label.1));

                if let Some(engine) = state.engine {
                    egui::Frame::none()
                        .fill(ENGINE_BADGE_BG)
                        .rounding(Rounding::same(3.0_f32))
                        .inner_margin(Margin::symmetric(5.0_f32, 1.0_f32))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!("Engine: {}", engine.label()))
                                    .small()
                                    .color(ENGINE_BADGE_FG),
                            );
                        });
                    if engine == DebugEngine::BuiltinBdb
                        && subtle_button_sized(
                            ui,
                            theme,
                            "Install debugpy",
                            !modal_open,
                            egui::Vec2::ZERO,
                        )
                        .on_hover_text("Install debugpy for faster native debugging")
                        .clicked()
                    {
                        action = DebugViewAction::InstallDebugpy;
                    }
                }
            });
        });

    if let Some(ref err) = state.last_error {
        ui.label(RichText::new(err).small().color(ERR_COLOR));
    }

    let (div_rect, _) = ui.allocate_exact_size(egui::vec2(total_w, 1.0_f32), Sense::hover());
    ui.painter().rect_filled(div_rect, Rounding::ZERO, DIVIDER);

    // ── Strictly Bounded 3-Column Body ─────────────────────────────────────────
    let body_h = ui.available_height().max(90.0_f32);
    let usable_w = (total_w - 16.0_f32).max(300.0_f32);
    let left_w = (usable_w * 0.28_f32).max(110.0_f32);
    let mid_w = (usable_w * 0.40_f32).max(130.0_f32);
    let right_w = (usable_w - left_w - mid_w).max(110.0_f32);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0_f32;

        // 1. Left Pane: Frames | Breakpoints
        ui.allocate_ui_with_layout(
            egui::vec2(left_w, body_h),
            Layout::top_down(Align::Min),
            |ui| {
                ui.set_max_width(left_w);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0_f32;
                    if segmented_tab(ui, theme, "Frames", state.left_tab == DebugLeftTab::Frames)
                        .clicked()
                    {
                        state.left_tab = DebugLeftTab::Frames;
                    }
                    let bp_count: usize = breakpoints.values().map(BTreeSet::len).sum();
                    let bp_label = if bp_count > 0 {
                        format!("Breakpoints ({bp_count})")
                    } else {
                        "Breakpoints".to_owned()
                    };
                    if segmented_tab(
                        ui,
                        theme,
                        bp_label,
                        state.left_tab == DebugLeftTab::Breakpoints,
                    )
                    .clicked()
                    {
                        state.left_tab = DebugLeftTab::Breakpoints;
                    }
                });
                ui.separator();

                match state.left_tab {
                    DebugLeftTab::Frames => {
                        egui::ScrollArea::vertical()
                            .id_salt("debug_frames_scroll")
                            .auto_shrink([false, false])
                            .enable_scrolling(!modal_open)
                            .show(ui, |ui| {
                                if state.frames.is_empty() {
                                    ui.label(RichText::new("No active stack frames.").small().weak());
                                    return;
                                }
                                for frame in &state.frames {
                                    let is_sel = state.selected_frame_id == Some(frame.id);
                                    let file_short = frame
                                        .file
                                        .as_ref()
                                        .and_then(|p| p.file_name())
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_default();
                                    let label = format!("{}  {}:{}", frame.name, file_short, frame.line);
                                    let (rect, resp) = ui.allocate_exact_size(
                                        egui::vec2(ui.available_width().max(90.0_f32), 20.0_f32),
                                        if modal_open {
                                            Sense::hover()
                                        } else {
                                            Sense::click()
                                        },
                                    );
                                    if is_sel {
                                        ui.painter().rect_filled(rect, Rounding::same(2.0_f32), SELECTED_BG);
                                    } else if !modal_open && resp.hovered() {
                                        ui.painter().rect_filled(rect, Rounding::same(2.0_f32), HOVER_BG);
                                    }
                                    let ui_fs = crate::theme::ui_font_size(ui.ctx());
                                    ui.painter().with_clip_rect(rect).text(
                                        egui::Pos2::new(rect.left() + 6.0_f32, rect.center().y),
                                        egui::Align2::LEFT_CENTER,
                                        label,
                                        FontId::monospace((ui_fs - 1.5_f32).max(11.5_f32)),
                                        TEXT_BRIGHT,
                                    );
                                    if !modal_open && resp.clicked() {
                                        state.selected_frame_id = Some(frame.id);
                                        action = DebugViewAction::SelectFrame(frame.clone());
                                    }
                                }
                            });
                    }
                    DebugLeftTab::Breakpoints => {
                        let has_any = breakpoints.values().any(|s| !s.is_empty());
                        if has_any
                            && ghost_button_colored(ui, theme, "Clear All", None, !modal_open)
                                .clicked()
                        {
                            action = DebugViewAction::ClearAllBreakpoints;
                        }
                        egui::ScrollArea::vertical()
                            .id_salt("debug_breakpoints_scroll")
                            .auto_shrink([false, false])
                            .enable_scrolling(!modal_open)
                            .show(ui, |ui| {
                                if !has_any {
                                    ui.label(
                                        RichText::new("Click gutter or press F9 to toggle breakpoints.")
                                            .small()
                                            .weak(),
                                    );
                                    return;
                                }
                                let mut entries: Vec<(PathBuf, usize)> = breakpoints
                                    .iter()
                                    .flat_map(|(p, lines)| lines.iter().map(move |&l| (p.clone(), l)))
                                    .collect();
                                entries.sort();
                                for (path, line) in entries {
                                    let file_short = path
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_else(|| path.display().to_string());
                                    ui.horizontal(|ui| {
                                        if ui
                                            .add_enabled(
                                                !modal_open,
                                                egui::Button::new(
                                                    RichText::new(format!("{file_short}:{line}"))
                                                        .monospace()
                                                        .small()
                                                        .color(TEXT_BRIGHT),
                                                )
                                                .frame(false),
                                            )
                                            .clicked()
                                        {
                                            action = DebugViewAction::JumpToBreakpoint {
                                                path: path.clone(),
                                                line,
                                            };
                                        }
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if ui
                                                .add_enabled(
                                                    !modal_open,
                                                    egui::Button::new(RichText::new("X").small().color(ERR_COLOR))
                                                        .frame(false),
                                                )
                                                .clicked()
                                            {
                                                action = DebugViewAction::RemoveBreakpoint {
                                                    path: path.clone(),
                                                    line,
                                                };
                                            }
                                        });
                                    });
                                }
                            });
                    }
                }
            },
        );

        let (d1, _) = ui.allocate_exact_size(egui::vec2(1.0_f32, body_h), Sense::hover());
        ui.painter().rect_filled(d1, Rounding::ZERO, DIVIDER);

        // 2. Middle Pane: Variables & Watch
        ui.allocate_ui_with_layout(
            egui::vec2(mid_w, body_h),
            Layout::top_down(Align::Min),
            |ui| {
                ui.set_max_width(mid_w);
                ui.label(RichText::new("Variables & Watch").small().strong().color(TEXT_MUTED));
                ui.separator();

                let vars_h = (body_h - 56.0_f32).max(40.0_f32);
                ui.allocate_ui_with_layout(
                    egui::vec2(mid_w, vars_h),
                    Layout::top_down(Align::Min),
                    |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("debug_vars_scroll")
                            .auto_shrink([false, false])
                            .enable_scrolling(!modal_open)
                            .show(ui, |ui| {
                                if state.scopes.is_empty() && state.watch_history.is_empty() {
                                    ui.label(
                                        RichText::new("Variables appear when paused at a breakpoint.")
                                            .small()
                                            .weak(),
                                    );
                                    return;
                                }
                                let scopes = state.scopes.clone();
                                for scope in scopes {
                                    let collapsed = state.collapsed_scopes.contains(&scope.name);
                                    let chevron = if collapsed { ">" } else { "v" };
                                    if ui
                                        .add_enabled(
                                            !modal_open,
                                            egui::Button::new(
                                                RichText::new(format!("{chevron} {}", scope.name))
                                                    .small()
                                                    .strong()
                                                    .color(TEXT_BRIGHT),
                                            )
                                            .frame(false),
                                        )
                                        .clicked()
                                    {
                                        if !state.collapsed_scopes.remove(&scope.name) {
                                            state.collapsed_scopes.insert(scope.name.clone());
                                        }
                                    }
                                    if !collapsed {
                                        if let Some(vars) =
                                            state.vars_by_ref.get(&scope.variables_reference).cloned()
                                        {
                                            render_var_tree(
                                                ui,
                                                state,
                                                &vars,
                                                1,
                                                modal_open,
                                                &mut action,
                                            );
                                        }
                                    }
                                }

                                if !state.watch_history.is_empty() {
                                    ui.separator();
                                    ui.label(
                                        RichText::new("Evaluated").small().strong().color(TEXT_MUTED),
                                    );
                                    for (expr, res) in &state.watch_history {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new(format!("{expr} ="))
                                                    .monospace()
                                                    .small()
                                                    .color(NAME_COLOR),
                                            );
                                            match res {
                                                Ok(v) => ui.label(
                                                    RichText::new(v)
                                                        .monospace()
                                                        .small()
                                                        .color(VAL_COLOR),
                                                ),
                                                Err(e) => ui.label(
                                                    RichText::new(e)
                                                        .monospace()
                                                        .small()
                                                        .color(ERR_COLOR),
                                                ),
                                            };
                                        });
                                    }
                                }
                            });
                    },
                );

                // Bottom Evaluate input
                let eval_id = Id::new("pyrust_debug_eval_input");
                egui::Frame::none()
                    .fill(INPUT_BG)
                    .stroke(Stroke::new(1.0_f32, INPUT_BORDER))
                    .rounding(Rounding::same(3.0_f32))
                    .inner_margin(Margin::symmetric(6.0_f32, 3.0_f32))
                    .show(ui, |ui| {
                        let resp = ui.add_enabled(
                            !modal_open && is_paused,
                            egui::TextEdit::singleline(&mut state.eval_input)
                                .id(eval_id)
                                .frame(false)
                                .hint_text("Evaluate expression (Enter)...")
                                .desired_width(f32::INFINITY),
                        );
                        if resp.lost_focus()
                            && !modal_open
                            && is_paused
                            && ui.input(|i| i.key_pressed(Key::Enter))
                            && !state.eval_input.trim().is_empty()
                        {
                            let expr = state.eval_input.trim().to_owned();
                            state.eval_input.clear();
                            action = DebugViewAction::Evaluate(expr);
                            ui.memory_mut(|m| m.request_focus(eval_id));
                        }
                    });
            },
        );

        let (d2, _) = ui.allocate_exact_size(egui::vec2(1.0_f32, body_h), Sense::hover());
        ui.painter().rect_filled(d2, Rounding::ZERO, DIVIDER);

        // 3. Right Pane: Console
        ui.allocate_ui_with_layout(
            egui::vec2(right_w, body_h),
            Layout::top_down(Align::Min),
            |ui| {
                ui.set_max_width(right_w);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Console").small().strong().color(TEXT_MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ghost_button_colored(ui, theme, "Clear", None, !modal_open).clicked() {
                            action = DebugViewAction::ClearConsole;
                        }
                    });
                });
                ui.separator();

                egui::Frame::none().fill(PANEL_BG).show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("debug_console_scroll")
                        .auto_shrink([false, false])
                        .stick_to_bottom(true)
                        .enable_scrolling(!modal_open)
                        .show(ui, |ui| {
                            if state.console_lines.is_empty() {
                                ui.label(RichText::new("Debug output appears here.").small().weak());
                                return;
                            }
                            for entry in &state.console_lines {
                                let color = match entry.category {
                                    OutputCategory::Stdout => Color32::from_rgb(210, 214, 222),
                                    OutputCategory::Stderr => ERR_COLOR,
                                    OutputCategory::Console => ENGINE_BADGE_FG,
                                };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&entry.text)
                                            .monospace()
                                            .small()
                                            .color(color),
                                    )
                                    .wrap(),
                                );
                            }
                        });
                });
            },
        );
    });

    action
}

fn render_var_tree(
    ui: &mut egui::Ui,
    state: &mut DebugPanelState,
    vars: &[VariableItem],
    depth: usize,
    modal_open: bool,
    action: &mut DebugViewAction,
) {
    if depth > 6 {
        return;
    }
    let indent = depth as f32 * 12.0_f32;
    for var in vars {
        let expandable = var.variables_reference > 0;
        let is_expanded = expandable && state.expanded_vars.contains(&var.variables_reference);
        ui.horizontal_wrapped(|ui| {
            ui.add_space(indent);
            if expandable {
                let sym = if is_expanded { "v" } else { ">" };
                if ui
                    .add_enabled(
                        !modal_open,
                        egui::Button::new(RichText::new(sym).monospace().small().color(TEXT_MUTED))
                            .frame(false),
                    )
                    .clicked()
                {
                    if state.expanded_vars.remove(&var.variables_reference) {
                        // collapse only
                    } else {
                        state.expanded_vars.insert(var.variables_reference);
                        if !state.vars_by_ref.contains_key(&var.variables_reference) {
                            *action = DebugViewAction::ExpandVariable(var.variables_reference);
                        }
                    }
                }
            }
            ui.label(
                RichText::new(&var.name)
                    .monospace()
                    .small()
                    .color(NAME_COLOR),
            );
            if !var.var_type.is_empty() {
                ui.label(
                    RichText::new(format!("({})", var.var_type))
                        .monospace()
                        .small()
                        .color(TEXT_MUTED),
                );
            }
            ui.label(
                RichText::new(format!("= {}", var.value))
                    .monospace()
                    .small()
                    .color(VAL_COLOR),
            );
        });
        if is_expanded {
            if let Some(children) = state.vars_by_ref.get(&var.variables_reference).cloned() {
                render_var_tree(ui, state, &children, depth + 1, modal_open, action);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_console_caps_and_evicts_oldest() {
        let mut state = DebugPanelState::default();
        for i in 0..(MAX_CONSOLE_LINES + 50) {
            state.push_output(OutputCategory::Stdout, format!("line {i}"));
        }
        assert_eq!(state.console_lines.len(), MAX_CONSOLE_LINES);
        assert_eq!(state.console_lines.front().unwrap().text, "line 50");
        assert_eq!(
            state.console_lines.back().unwrap().text,
            format!("line {}", MAX_CONSOLE_LINES + 49)
        );
    }
}
