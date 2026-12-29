use egui::text::{LayoutJob, TextFormat};
use egui::{
    Color32, CursorIcon, Event, EventFilter, FontId, Key, PointerButton, Pos2, Rect, RichText,
    Rounding, Sense, Stroke,
};
use ide_terminal::{
    build_activate_command, build_deactivate_command, detect_available_shells,
    CommandLineStatus, RepaintFn, ShellProfile, TermColor, TerminalCellStyle, TerminalEnvConfig,
    TerminalKey, TerminalSession, VenvTarget,
};
use std::sync::Arc;
use std::time::Duration;

const TERM_BG: Color32 = Color32::from_rgb(27, 28, 31);
const TOOLBAR_BG: Color32 = Color32::from_rgb(36, 38, 42);
const DIVIDER: Color32 = Color32::from_rgb(55, 58, 64);
const TAB_ACTIVE_BG: Color32 = Color32::from_rgb(46, 67, 110);
const TAB_IDLE_BG: Color32 = Color32::from_rgb(43, 45, 48);
const DEFAULT_FG: Color32 = Color32::from_rgb(212, 216, 224);
const CURSOR_FG: Color32 = Color32::from_rgb(27, 28, 31);
const CURSOR_BG: Color32 = Color32::from_rgb(206, 210, 218);
const ENV_BADGE_BG: Color32 = Color32::from_rgb(34, 62, 42);
const ENV_BADGE_FG: Color32 = Color32::from_rgb(122, 198, 134);
const ERROR_RED: Color32 = Color32::from_rgb(240, 118, 112);
const FOCUS_BORDER: Color32 = Color32::from_rgb(53, 116, 240);
const UNFOCUS_BORDER: Color32 = Color32::from_rgb(57, 59, 64);

const TERM_FONT_SIZE: f32 = 13.5;
const CARET_BLINK_SECS: f64 = 0.530;
const CANVAS_PAD_X: f32 = 6.0;
const CANVAS_PAD_Y: f32 = 4.0;

fn selection_fill() -> Color32 {
    Color32::from_rgba_unmultiplied(46, 92, 168, 140)
}

fn cursor_unfocused_color() -> Color32 {
    Color32::from_rgba_unmultiplied(206, 210, 218, 95)
}

#[derive(Debug, Clone, Copy)]
struct TermBlinkState {
    last_activity: f64,
    was_focused: bool,
    was_window_focused: bool,
}

pub struct TerminalTabSession {
    pub id: u64,
    pub title: String,
    pub session: TerminalSession,
    pub selection: Option<((usize, usize), (usize, usize))>,
    dragging: bool,
    venv_warning: Option<String>,
}

pub struct TerminalManager {
    shells: Vec<ShellProfile>,
    selected_shell_idx: usize,
    sessions: Vec<TerminalTabSession>,
    active_idx: usize,
    next_id: u64,
    initialized: bool,
    last_error: Option<String>,
    pending_focus: bool,
}

impl Default for TerminalManager {
    fn default() -> Self {
        let shells = detect_available_shells();
        Self {
            shells,
            selected_shell_idx: 0,
            sessions: Vec::new(),
            active_idx: 0,
            next_id: 1,
            initialized: false,
            last_error: None,
            pending_focus: false,
        }
    }
}

impl TerminalManager {
    pub fn ensure_initial_session(&mut self, env: TerminalEnvConfig, repaint: RepaintFn) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        if self.sessions.is_empty() {
            self.spawn_session(self.selected_shell_idx, env, repaint);
        }
    }

    pub fn request_focus(&mut self) {
        self.pending_focus = true;
    }

    pub fn spawn_session(
        &mut self,
        shell_idx: usize,
        env: TerminalEnvConfig,
        repaint: RepaintFn,
    ) {
        let Some(profile) = self
            .shells
            .get(shell_idx)
            .or_else(|| self.shells.first())
            .cloned()
        else {
            self.last_error = Some("No available shell found on this system.".to_owned());
            return;
        };
        match TerminalSession::spawn(&profile, &env, 24, 90, repaint) {
            Ok(session) => {
                let id = self.next_id;
                self.next_id += 1;
                let title = format!("{} {}", profile.label, id);
                self.sessions.push(TerminalTabSession {
                    id,
                    title,
                    session,
                    selection: None,
                    dragging: false,
                    venv_warning: None,
                });
                self.active_idx = self.sessions.len() - 1;
                self.last_error = None;
                self.pending_focus = true;
            }
            Err(err) => {
                self.last_error = Some(err);
            }
        }
    }

    pub fn close_session(&mut self, idx: usize) {
        if idx >= self.sessions.len() {
            return;
        }
        let mut removed = self.sessions.remove(idx);
        removed.session.kill();
        if self.sessions.is_empty() {
            self.active_idx = 0;
        } else if self.active_idx >= self.sessions.len() {
            self.active_idx = self.sessions.len() - 1;
        }
    }

    pub fn kill_all(&mut self) {
        for mut tab in self.sessions.drain(..) {
            tab.session.kill();
        }
        self.active_idx = 0;
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        modal_open: bool,
        env_factory: impl Fn() -> TerminalEnvConfig,
        active_venv: Option<&VenvTarget>,
        repaint: RepaintFn,
    ) {
        // Lazy spawn: only create the first PTY when the user actually views the Terminal tab.
        if !self.initialized {
            self.ensure_initial_session(env_factory(), Arc::clone(&repaint));
        }

        // ── Compact Multi-Session Top Toolbar ──────────────────────────────────
        let mut close_idx: Option<usize> = None;
        let mut spawn_requested = false;
        let mut clear_requested = false;
        let mut restart_requested = false;
        let mut toggle_venv_requested = false;

        let active_venv_on = self
            .sessions
            .get(self.active_idx)
            .is_some_and(|s| s.session.venv_active);
        let active_alive = self
            .sessions
            .get(self.active_idx)
            .is_some_and(|s| s.session.is_alive());

        egui::Frame::none()
            .fill(TOOLBAR_BG)
            .inner_margin(egui::Margin::symmetric(6.0_f32, 3.0_f32))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(4.0_f32, 3.0_f32);
                    for (idx, tab) in self.sessions.iter().enumerate() {
                        let is_active = idx == self.active_idx;
                        let bg = if is_active { TAB_ACTIVE_BG } else { TAB_IDLE_BG };
                        let suffix = if tab.session.is_alive() { "" } else { " [exited]" };
                        egui::Frame::none()
                            .fill(bg)
                            .rounding(Rounding::same(3.0_f32))
                            .inner_margin(egui::Margin::symmetric(6.0_f32, 2.0_f32))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0_f32;
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(format!("{}{}", tab.title, suffix))
                                                    .small()
                                                    .color(Color32::from_rgb(225, 228, 234)),
                                            )
                                            .frame(false),
                                        )
                                        .clicked()
                                    {
                                        self.active_idx = idx;
                                        self.pending_focus = true;
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("X")
                                                    .small()
                                                    .color(Color32::from_rgb(160, 166, 178)),
                                            )
                                            .frame(false),
                                        )
                                        .on_hover_text("Close terminal session")
                                        .clicked()
                                    {
                                        close_idx = Some(idx);
                                    }
                                });
                            });
                    }

                    ui.separator();

                    let selected_label = self
                        .shells
                        .get(self.selected_shell_idx)
                        .map(|s| s.label.as_str())
                        .unwrap_or("No shell");
                    egui::ComboBox::from_id_salt("term_shell_selector")
                        .selected_text(selected_label)
                        .width(108.0_f32)
                        .show_ui(ui, |ui| {
                            for (idx, profile) in self.shells.iter().enumerate() {
                                ui.selectable_value(
                                    &mut self.selected_shell_idx,
                                    idx,
                                    &profile.label,
                                );
                            }
                        });

                    if ui
                        .small_button("+")
                        .on_hover_text("New terminal session")
                        .clicked()
                    {
                        spawn_requested = true;
                    }

                    let venv_label = active_venv.map(VenvTarget::label);
                    if active_venv_on {
                        let active_tag = self
                            .sessions
                            .get(self.active_idx)
                            .and_then(|s| s.session.env_label())
                            .map(str::to_owned)
                            .or_else(|| venv_label.clone())
                            .unwrap_or_else(|| ".venv".to_owned());
                        egui::Frame::none()
                            .fill(ENV_BADGE_BG)
                            .rounding(Rounding::same(3.0_f32))
                            .inner_margin(egui::Margin::symmetric(5.0_f32, 1.0_f32))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!("[{active_tag} ON]"))
                                        .small()
                                        .monospace()
                                        .color(ENV_BADGE_FG),
                                );
                            });
                        if ui
                            .add_enabled(
                                !modal_open && active_alive,
                                egui::Button::new(
                                    RichText::new(format!("Deactivate {active_tag}"))
                                        .small()
                                        .color(Color32::from_rgb(240, 176, 108)),
                                ),
                            )
                            .on_hover_text("Deactivate virtual environment in this terminal")
                            .clicked()
                        {
                            toggle_venv_requested = true;
                        }
                    } else {
                        let can_activate = !modal_open && active_alive && active_venv.is_some();
                        let btn_label = match venv_label {
                            Some(ref lbl) => format!("Activate {lbl}"),
                            None => "Activate .venv".to_owned(),
                        };
                        let tooltip = if active_venv.is_some() {
                            "Activate virtual environment in this terminal"
                        } else {
                            "No virtual environment found -- select or create a .venv first"
                        };
                        if ui
                            .add_enabled(
                                can_activate,
                                egui::Button::new(
                                    RichText::new(btn_label)
                                        .small()
                                        .color(if can_activate {
                                            ENV_BADGE_FG
                                        } else {
                                            Color32::from_rgb(130, 136, 148)
                                        }),
                                ),
                            )
                            .on_hover_text(tooltip)
                            .clicked()
                        {
                            toggle_venv_requested = true;
                        }
                    }

                    if !self.sessions.is_empty() {
                        if ui.small_button("Clear").clicked() {
                            clear_requested = true;
                        }
                        if !active_alive && ui.small_button("Restart").clicked() {
                            restart_requested = true;
                        }
                    }
                });
            });

        if let Some(idx) = close_idx {
            self.close_session(idx);
        }
        if spawn_requested {
            self.spawn_session(self.selected_shell_idx, env_factory(), Arc::clone(&repaint));
        }
        if clear_requested {
            if let Some(tab) = self.sessions.get_mut(self.active_idx) {
                tab.session.clear_scrollback();
                tab.selection = None;
            }
        }
        if toggle_venv_requested {
            if let Some(tab) = self.sessions.get_mut(self.active_idx) {
                let status = tab.session.command_line_status();
                match status {
                    CommandLineStatus::Empty => {
                        let shell = tab.session.profile().kind;
                        if tab.session.venv_active {
                            let is_conda = tab
                                .session
                                .active_venv_root
                                .as_deref()
                                .zip(active_venv.map(VenvTarget::root))
                                .is_some_and(|(a, b)| {
                                    a == b && active_venv.is_some_and(VenvTarget::is_conda)
                                })
                                || tab
                                    .session
                                    .env_label()
                                    .is_some_and(|l| l.starts_with("conda:"));
                            let cmd = build_deactivate_command(shell, is_conda);
                            tab.session.send_command_line(cmd);
                            tab.session.set_venv_state(false, None, None);
                            tab.venv_warning = None;
                            self.pending_focus = true;
                        } else if let Some(target) = active_venv {
                            match build_activate_command(shell, target) {
                                Ok(cmd) => {
                                    tab.session.send_command_line(&cmd);
                                    tab.session.set_venv_state(
                                        true,
                                        Some(target.root().to_path_buf()),
                                        Some(target.label()),
                                    );
                                    tab.venv_warning = None;
                                    self.pending_focus = true;
                                }
                                Err(err) => {
                                    tab.venv_warning = Some(err);
                                }
                            }
                        }
                    }
                    CommandLineStatus::NotEmpty(_) => {
                        tab.venv_warning = Some(
                            "Cannot toggle virtual environment: command line must be empty first (clear or run your current command)."
                                .to_owned(),
                        );
                    }
                    CommandLineStatus::BusyOrRepl(_) => {
                        tab.venv_warning = Some(
                            "Exit the running program / REPL so the shell prompt is empty first."
                                .to_owned(),
                        );
                    }
                }
            }
        }
        if restart_requested {
            if let Some(tab) = self.sessions.get(self.active_idx) {
                let shell_idx = self
                    .shells
                    .iter()
                    .position(|s| s.kind == tab.session.profile().kind)
                    .unwrap_or(self.selected_shell_idx);
                let old_idx = self.active_idx;
                self.close_session(old_idx);
                self.spawn_session(shell_idx, env_factory(), Arc::clone(&repaint));
            }
        }

        // 1px horizontal divider
        let (div_rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width().max(1.0_f32), 1.0_f32),
            Sense::hover(),
        );
        ui.painter().rect_filled(div_rect, Rounding::ZERO, DIVIDER);

        // Inline warning banner when toggling venv on a non-empty or busy command line.
        let warning_opt = self.sessions.get_mut(self.active_idx).and_then(|tab| {
            if tab.venv_warning.is_some()
                && matches!(tab.session.command_line_status(), CommandLineStatus::Empty)
                && tab
                    .venv_warning
                    .as_deref()
                    .is_some_and(|w| w.starts_with("Cannot toggle") || w.starts_with("Exit the"))
            {
                tab.venv_warning = None;
            }
            tab.venv_warning.clone()
        });
        if let Some(warn_text) = warning_opt {
            egui::Frame::none()
                .fill(Color32::from_rgb(58, 48, 30))
                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(138, 108, 52)))
                .inner_margin(egui::Margin::symmetric(8.0_f32, 3.0_f32))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(warn_text)
                                    .small()
                                    .color(Color32::from_rgb(236, 194, 106)),
                            )
                            .wrap(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(egui::Button::new(RichText::new("X").small()).frame(false))
                                .clicked()
                            {
                                if let Some(tab) = self.sessions.get_mut(self.active_idx) {
                                    tab.venv_warning = None;
                                }
                            }
                        });
                    });
                });
        }

        if let Some(ref err) = self.last_error {
            ui.label(RichText::new(err).small().color(ERROR_RED));
        }

        let Some(tab) = self.sessions.get_mut(self.active_idx) else {
            ui.centered_and_justified(|ui| {
                if ui.button("+ New Terminal Session").clicked() {
                    self.spawn_session(self.selected_shell_idx, env_factory(), repaint);
                }
            });
            return;
        };

        if let Some(write_err) = tab.session.take_write_error() {
            self.last_error = Some(write_err);
        }

        render_terminal_canvas(ui, tab, modal_open, &mut self.pending_focus);
    }
}

fn render_terminal_canvas(
    ui: &mut egui::Ui,
    tab: &mut TerminalTabSession,
    modal_open: bool,
    pending_focus: &mut bool,
) {
    let available = ui.available_rect_before_wrap();
    let canvas_w = available.width().max(120.0_f32);
    let canvas_h = available.height().max(80.0_f32);
    let (_, canvas_rect) = ui.allocate_space(egui::vec2(canvas_w, canvas_h));
    // Bind `ui.interact` directly to `term_id` so clicking the canvas gives focus to the exact
    // same widget ID checked by `has_focus` and `set_focus_lock_filter` in egui 0.29.
    let term_id = ui.make_persistent_id(("pyrust_terminal_canvas", tab.id));
    let sense = if modal_open {
        Sense::hover()
    } else {
        Sense::click_and_drag()
    };
    let response = ui.interact(canvas_rect, term_id, sense);

    let pointer_pressed_inside =
        !modal_open && response.hovered() && ui.input(|i| i.pointer.primary_pressed());
    if !modal_open && (*pending_focus || response.clicked() || pointer_pressed_inside) {
        ui.memory_mut(|m| m.request_focus(term_id));
        *pending_focus = false;
    }

    let font_id = FontId::monospace(TERM_FONT_SIZE);
    let (char_w, row_h) = measure_cell_metrics(ui, &font_id);

    let usable_w = (canvas_w - CANVAS_PAD_X * 2.0_f32).max(char_w * 20.0_f32);
    let usable_h = (canvas_h - CANVAS_PAD_Y * 2.0_f32).max(row_h * 5.0_f32);
    let target_cols = (usable_w / char_w).floor().clamp(20.0_f32, 400.0_f32) as u16;
    let target_rows = (usable_h / row_h).floor().clamp(5.0_f32, 200.0_f32) as u16;
    tab.session.resize(target_rows, target_cols);

    // Handle pointer hover cursor, scrollback wheel, and text selection drag.
    let origin = Pos2::new(canvas_rect.left() + CANVAS_PAD_X, canvas_rect.top() + CANVAS_PAD_Y);
    let pos_to_cell = |pos: Pos2, rows: u16, cols: u16| -> (usize, usize) {
        let col = (((pos.x - origin.x) / char_w).floor().max(0.0_f32) as usize)
            .min(cols.saturating_sub(1) as usize);
        let row = (((pos.y - origin.y) / row_h).floor().max(0.0_f32) as usize)
            .min(rows.saturating_sub(1) as usize);
        (row, col)
    };

    if !modal_open && response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::Text);
        let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll_y.abs() > 0.5_f32 {
            let raw = (scroll_y / row_h).round() as isize;
            let lines = if raw == 0 {
                scroll_y.signum() as isize
            } else {
                raw
            };
            tab.session.scroll_by(lines);
            tab.selection = None;
        }
    }

    let snap = tab.session.snapshot();

    if pointer_pressed_inside {
        if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
            let cell = pos_to_cell(pos, snap.rows, snap.cols);
            tab.selection = Some((cell, cell));
            tab.dragging = true;
        }
    } else if !modal_open && response.dragged_by(PointerButton::Primary) && tab.dragging {
        if let Some(pos) = ui.input(|i| i.pointer.latest_pos()) {
            let end_cell = pos_to_cell(pos, snap.rows, snap.cols);
            if let Some((start, _)) = tab.selection {
                tab.selection = Some((start, end_cell));
            }
        }
    } else if !ui.input(|i| i.pointer.primary_down()) {
        tab.dragging = false;
        if let Some((a, b)) = tab.selection {
            if a == b {
                tab.selection = None;
            }
        }
    }

    let has_focus = !modal_open && ui.memory(|m| m.has_focus(term_id));
    if has_focus {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                term_id,
                EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            );
        });
    }

    // Handle keyboard & clipboard when focused and no modal is open.
    let mut key_activity = false;
    if has_focus {
        let events = ui.input(|i| i.events.clone());
        for ev in events {
            match ev {
                Event::Text(text) => {
                    if !text.is_empty() && !text.chars().all(char::is_control) {
                        tab.session.write_bytes(text.as_bytes());
                        tab.selection = None;
                        key_activity = true;
                    }
                }
                Event::Paste(text) => {
                    if !text.is_empty() {
                        tab.session.send_paste(&text);
                        tab.selection = None;
                        key_activity = true;
                    }
                }
                Event::Copy => {
                    if let Some(sel_text) = extract_selection_text(&snap.plain_lines, tab.selection)
                    {
                        ui.ctx().copy_text(sel_text);
                        tab.selection = None;
                    }
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    let cmd_or_ctrl = modifiers.ctrl || modifiers.command;
                    if key == Key::C && cmd_or_ctrl && modifiers.shift {
                        if let Some(sel_text) =
                            extract_selection_text(&snap.plain_lines, tab.selection)
                        {
                            ui.ctx().copy_text(sel_text);
                            tab.selection = None;
                        }
                        continue;
                    }
                    if key == Key::C && cmd_or_ctrl && !modifiers.shift {
                        if let Some(sel_text) =
                            extract_selection_text(&snap.plain_lines, tab.selection)
                        {
                            ui.ctx().copy_text(sel_text);
                            tab.selection = None;
                        } else {
                            tab.session.send_key(TerminalKey::CtrlChar(b'c'));
                            key_activity = true;
                        }
                        continue;
                    }
                    if key == Key::V && cmd_or_ctrl && modifiers.shift {
                        // Clipboard paste is delivered via `Event::Paste` (`Ctrl+V` / OS paste).
                        continue;
                    }
                    if cmd_or_ctrl && !modifiers.alt && !modifiers.shift {
                        if let Some(letter) = key_to_ctrl_letter(key) {
                            tab.session.send_key(TerminalKey::CtrlChar(letter));
                            tab.selection = None;
                            key_activity = true;
                            continue;
                        }
                    }

                    let mapped = match key {
                        Key::Enter => Some(TerminalKey::Enter),
                        Key::Backspace => Some(TerminalKey::Backspace),
                        Key::Tab if modifiers.shift => Some(TerminalKey::ShiftTab),
                        Key::Tab => Some(TerminalKey::Tab),
                        Key::Escape => Some(TerminalKey::Escape),
                        Key::ArrowUp => Some(TerminalKey::ArrowUp),
                        Key::ArrowDown => Some(TerminalKey::ArrowDown),
                        Key::ArrowRight => Some(TerminalKey::ArrowRight),
                        Key::ArrowLeft => Some(TerminalKey::ArrowLeft),
                        Key::Home => Some(TerminalKey::Home),
                        Key::End => Some(TerminalKey::End),
                        Key::Insert => Some(TerminalKey::Insert),
                        Key::Delete => Some(TerminalKey::Delete),
                        Key::PageUp => Some(TerminalKey::PageUp),
                        Key::PageDown => Some(TerminalKey::PageDown),
                        _ => None,
                    };
                    if let Some(tkey) = mapped {
                        tab.session.send_key(tkey);
                        tab.selection = None;
                        key_activity = true;
                    }
                }
                _ => {}
            }
        }
    }

    // ── Paint terminal grid (1 LayoutJob per row) ──────────────────────────────
    let painter = ui.painter_at(canvas_rect);
    painter.rect_filled(canvas_rect, Rounding::ZERO, TERM_BG);
    let border_color = if has_focus {
        FOCUS_BORDER
    } else {
        UNFOCUS_BORDER
    };
    painter.rect_stroke(
        canvas_rect.shrink(0.5_f32),
        Rounding::ZERO,
        Stroke::new(1.0_f32, border_color),
    );

    let sel_norm = tab.selection.map(normalize_selection);

    for (row_idx, spans) in snap.lines.iter().enumerate() {
        let y = origin.y + row_idx as f32 * row_h;

        // Paint non-default cell background rectangles in span batches.
        let mut col_cursor = 0usize;
        for span in spans {
            let char_count = span.text.chars().count();
            let (_, bg) = resolve_style_colors(span.style);
            if let Some(bg_color) = bg {
                let bg_rect = Rect::from_min_size(
                    Pos2::new(origin.x + col_cursor as f32 * char_w, y),
                    egui::vec2(char_count as f32 * char_w, row_h),
                );
                painter.rect_filled(bg_rect, Rounding::ZERO, bg_color);
            }
            col_cursor += char_count;
        }

        // Paint text selection highlight behind glyphs.
        if let Some(((sr, sc), (er, ec))) = sel_norm {
            if row_idx >= sr && row_idx <= er {
                let from_c = if row_idx == sr { sc } else { 0 };
                let to_c = if row_idx == er {
                    ec + 1
                } else {
                    snap.cols as usize
                };
                if to_c > from_c {
                    let sel_rect = Rect::from_min_size(
                        Pos2::new(origin.x + from_c as f32 * char_w, y),
                        egui::vec2((to_c - from_c) as f32 * char_w, row_h),
                    );
                    painter.rect_filled(sel_rect, Rounding::ZERO, selection_fill());
                }
            }
        }

        // Build ONE batched LayoutJob for the entire row.
        let mut job = LayoutJob::default();
        job.wrap.max_width = f32::INFINITY;
        for span in spans {
            let (fg, _) = resolve_style_colors(span.style);
            let underline = if span.style.underline {
                Stroke::new(1.0_f32, fg)
            } else {
                Stroke::NONE
            };
            job.append(
                &span.text,
                0.0_f32,
                TextFormat {
                    font_id: font_id.clone(),
                    color: fg,
                    underline,
                    ..Default::default()
                },
            );
        }
        let galley = ui.fonts(|f| f.layout_job(job));
        painter.galley(Pos2::new(origin.x, y), galley, DEFAULT_FG);
    }

    // Focused-only cursor blinking (~530 ms; zero repaints when unfocused or OS unfocused).
    let window_focused = ui.input(|i| i.focused);
    let show_cursor = tab.session.is_alive() && snap.scrollback_offset == 0;
    if let (true, Some((cur_r, cur_c))) = (show_cursor, snap.cursor) {
        let now = ui.input(|i| i.time);
        let prev = ui.ctx().data_mut(|d| d.get_temp::<TermBlinkState>(term_id));
        let focus_gained = prev.is_none_or(|p| !p.was_focused || !p.was_window_focused);
        let mut last_activity = prev.map_or(now, |p| p.last_activity);
        if has_focus && window_focused && (key_activity || focus_gained) {
            last_activity = now;
        }
        ui.ctx().data_mut(|d| {
            d.insert_temp(
                term_id,
                TermBlinkState {
                    last_activity,
                    was_focused: has_focus,
                    was_window_focused: window_focused,
                },
            );
        });

        let cursor_rect = Rect::from_min_size(
            Pos2::new(origin.x + cur_c as f32 * char_w, origin.y + cur_r as f32 * row_h),
            egui::vec2(char_w, row_h),
        );

        if has_focus && window_focused {
            let elapsed = (now - last_activity).max(0.0);
            let phase = (elapsed / CARET_BLINK_SECS) as u64;
            let visible = phase % 2 == 0;
            let wait_secs =
                (CARET_BLINK_SECS - (elapsed % CARET_BLINK_SECS)).clamp(0.016, CARET_BLINK_SECS);
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(wait_secs));

            if visible {
                painter.rect_filled(cursor_rect, Rounding::ZERO, CURSOR_BG);
                if let Some(ch) = snap
                    .plain_lines
                    .get(cur_r as usize)
                    .and_then(|l| l.chars().nth(cur_c as usize))
                {
                    if ch != ' ' {
                        painter.text(
                            cursor_rect.left_top(),
                            egui::Align2::LEFT_TOP,
                            ch.to_string(),
                            font_id,
                            CURSOR_FG,
                        );
                    }
                }
            }
        } else {
            // Unfocused canvas or unfocused OS window: draw static hollow cursor, zero repaints.
            painter.rect_stroke(
                cursor_rect,
                Rounding::ZERO,
                Stroke::new(1.0_f32, cursor_unfocused_color()),
            );
        }
    }

    if snap.scrollback_offset > 0 {
        let badge = format!("Scrollback: -{} lines", snap.scrollback_offset);
        painter.text(
            Pos2::new(canvas_rect.right() - 10.0_f32, canvas_rect.top() + 8.0_f32),
            egui::Align2::RIGHT_TOP,
            badge,
            FontId::proportional(11.0_f32),
            Color32::from_rgb(138, 178, 232),
        );
    }
}

fn measure_cell_metrics(ui: &egui::Ui, font_id: &FontId) -> (f32, f32) {
    let mut job = LayoutJob::simple("MMMMMMMMMM".to_owned(), font_id.clone(), Color32::WHITE, f32::INFINITY);
    job.wrap.max_width = f32::INFINITY;
    let galley = ui.fonts(|f| f.layout_job(job));
    let char_w = (galley.size().x / 10.0_f32).max(6.0_f32);
    let row_h = ui.fonts(|f| f.row_height(font_id)).max(13.0_f32);
    (char_w, row_h)
}

fn normalize_selection(
    (a, b): ((usize, usize), (usize, usize)),
) -> ((usize, usize), (usize, usize)) {
    if a <= b {
        (a, b)
    } else {
        (b, a)
    }
}

fn extract_selection_text(
    plain_lines: &[String],
    sel: Option<((usize, usize), (usize, usize))>,
) -> Option<String> {
    let (a, b) = sel?;
    if a == b {
        return None;
    }
    let ((sr, sc), (er, ec)) = normalize_selection((a, b));
    let mut out = Vec::new();
    for r in sr..=er {
        let Some(line) = plain_lines.get(r) else {
            continue;
        };
        let chars: Vec<char> = line.chars().collect();
        let from = if r == sr { sc.min(chars.len()) } else { 0 };
        let to = if r == er {
            (ec + 1).min(chars.len())
        } else {
            chars.len()
        };
        if from < to {
            out.push(chars[from..to].iter().collect::<String>());
        } else if r < er {
            out.push(String::new());
        }
    }
    let joined = out.join("\n");
    (!joined.is_empty()).then_some(joined)
}

fn key_to_ctrl_letter(key: Key) -> Option<u8> {
    match key {
        Key::A => Some(b'a'),
        Key::B => Some(b'b'),
        Key::D => Some(b'd'),
        Key::E => Some(b'e'),
        Key::F => Some(b'f'),
        Key::K => Some(b'k'),
        Key::L => Some(b'l'),
        Key::R => Some(b'r'),
        Key::U => Some(b'u'),
        Key::W => Some(b'w'),
        Key::Z => Some(b'z'),
        _ => None,
    }
}

fn resolve_style_colors(style: TerminalCellStyle) -> (Color32, Option<Color32>) {
    let raw_fg = map_term_color(style.fg, style.bold, true);
    let raw_bg = match style.bg {
        TermColor::Default => None,
        other => Some(map_term_color(other, false, false)),
    };
    if style.inverse {
        (raw_bg.unwrap_or(TERM_BG), Some(raw_fg))
    } else {
        (raw_fg, raw_bg)
    }
}

fn map_term_color(color: TermColor, bold: bool, is_fg: bool) -> Color32 {
    match color {
        TermColor::Default => {
            if is_fg {
                DEFAULT_FG
            } else {
                TERM_BG
            }
        }
        TermColor::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
        TermColor::Indexed(idx) => {
            let effective = if bold && is_fg && idx < 8 {
                idx + 8
            } else {
                idx
            };
            ansi_256_color(effective)
        }
    }
}

fn ansi_256_color(idx: u8) -> Color32 {
    // JetBrains New UI Dark inspired 16-color ANSI palette
    const ANSI_16: [(u8, u8, u8); 16] = [
        (30, 31, 34),    // 0 black
        (214, 96, 92),   // 1 red
        (106, 171, 115), // 2 green
        (206, 168, 86),  // 3 yellow
        (86, 168, 245),  // 4 blue
        (179, 146, 240), // 5 magenta
        (95, 191, 204),  // 6 cyan
        (194, 198, 206), // 7 white
        (108, 114, 126), // 8 bright black
        (240, 118, 112), // 9 bright red
        (134, 204, 142), // 10 bright green
        (232, 198, 112), // 11 bright yellow
        (124, 192, 255), // 12 bright blue
        (208, 178, 255), // 13 bright magenta
        (128, 222, 232), // 14 bright cyan
        (238, 241, 246), // 15 bright white
    ];
    if idx < 16 {
        let (r, g, b) = ANSI_16[idx as usize];
        return Color32::from_rgb(r, g, b);
    }
    if idx < 232 {
        let n = idx - 16;
        let ri = n / 36;
        let gi = (n % 36) / 6;
        let bi = n % 6;
        let comp = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
        return Color32::from_rgb(comp(ri), comp(gi), comp(bi));
    }
    let gray = 8 + (idx - 232) * 10;
    Color32::from_rgb(gray, gray, gray)
}
