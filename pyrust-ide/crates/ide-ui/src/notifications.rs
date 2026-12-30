use crate::icons::close_icon_button;
use crate::theme::{ui_font_size, IdeTheme};
use crate::ui_kit::{
    ghost_button_colored, measure_ghost_button_width, measure_primary_button_width,
    measure_subtle_button_width, primary_button, subtle_button,
};
use egui::{
    Align, Align2, Color32, FontId, Id, Layout, Margin, Order, Pos2, Rect, RichText, Rounding,
    Stroke,
};
use ide_core::NotificationAutoDismiss;
use std::time::{Duration, Instant};

pub const MAX_VISIBLE_TOASTS: usize = 3;
const TOAST_WIDTH: f32 = 360.0;
const MIN_REPAINT_DELAY: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NotificationKind {
    #[allow(dead_code)]
    Info,
    Success,
    Warning,
    Update,
    StarPrompt,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationAction {
    pub id: String,
    pub label: String,
    pub primary: bool,
    pub ghost: bool,
}

impl NotificationAction {
    pub fn primary(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            primary: true,
            ghost: false,
        }
    }

    pub fn subtle(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            primary: false,
            ghost: false,
        }
    }

    pub fn ghost(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            primary: false,
            ghost: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationItem {
    pub id: u64,
    pub kind: NotificationKind,
    pub title: String,
    pub message: String,
    pub actions: Vec<NotificationAction>,
    pub created_at: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggeredNotification {
    pub id: u64,
    pub kind: NotificationKind,
    /// `None` when closed via the top-right `X` button.
    pub action_id: Option<String>,
}

#[derive(Default)]
pub struct NotificationManager {
    next_id: u64,
    items: Vec<NotificationItem>,
}

impl NotificationManager {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            items: Vec::new(),
        }
    }

    /// Pushes a toast notification, deduplicating active `StarPrompt` / `Update` entries
    /// (resetting their `created_at` so previews start a fresh countdown) and enforcing
    /// `MAX_VISIBLE_TOASTS`.
    pub fn push(
        &mut self,
        kind: NotificationKind,
        title: impl Into<String>,
        message: impl Into<String>,
        actions: Vec<NotificationAction>,
    ) -> u64 {
        self.push_at(kind, title, message, actions, Instant::now())
    }

    pub(crate) fn push_at(
        &mut self,
        kind: NotificationKind,
        title: impl Into<String>,
        message: impl Into<String>,
        actions: Vec<NotificationAction>,
        created_at: Instant,
    ) -> u64 {
        let title = title.into();
        let message = message.into();

        if matches!(kind, NotificationKind::StarPrompt | NotificationKind::Update) {
            if let Some(existing) = self.items.iter_mut().find(|n| n.kind == kind) {
                existing.title = title;
                existing.message = message;
                existing.actions = actions;
                existing.created_at = created_at;
                return existing.id;
            }
        } else if let Some(existing) = self
            .items
            .iter()
            .find(|n| n.kind == kind && n.title == title && n.message == message)
        {
            return existing.id;
        }

        let id = self.next_id.max(1);
        self.next_id = id.wrapping_add(1);
        self.items.push(NotificationItem {
            id,
            kind,
            title,
            message,
            actions,
            created_at,
        });
        while self.items.len() > MAX_VISIBLE_TOASTS {
            self.items.remove(0);
        }
        id
    }

    pub fn dismiss(&mut self, id: u64) {
        self.items.retain(|n| n.id != id);
    }

    /// Removes notifications older than `auto_dismiss.duration()` and returns the shortest
    /// remaining duration for a single one-shot repaint timer (`None` for `UntilClicked` or empty).
    pub fn prune_expired(
        &mut self,
        auto_dismiss: NotificationAutoDismiss,
        now: Instant,
    ) -> Option<Duration> {
        let limit = auto_dismiss.duration()?;
        self.items
            .retain(|item| now.saturating_duration_since(item.created_at) < limit);
        self.items
            .iter()
            .map(|item| limit.saturating_sub(now.saturating_duration_since(item.created_at)))
            .min()
    }

    #[cfg(test)]
    pub fn visible(&self) -> &[NotificationItem] {
        &self.items
    }

    /// Renders compact stacked bottom-right toasts using strict top-down layout
    /// (`.pivot(RIGHT_BOTTOM) + .fixed_pos(...)`, never `.anchor(RIGHT_BOTTOM)`).
    /// Schedules a single one-shot repaint only while a timed toast is visibly displayed
    /// (0% idle CPU when empty, dismissed, or set to `UntilClicked`).
    pub fn show_toasts(
        &mut self,
        ctx: &egui::Context,
        theme: &IdeTheme,
        status_bar_height: f32,
        auto_dismiss: NotificationAutoDismiss,
        modal_open: bool,
    ) -> Option<TriggeredNotification> {
        let now = Instant::now();
        let next_expiry = self.prune_expired(auto_dismiss, now);

        if self.items.is_empty() || modal_open {
            return None;
        }

        if let Some(remaining) = next_expiry {
            ctx.request_repaint_after(remaining.max(MIN_REPAINT_DELAY));
        }

        let screen_rect = ctx.screen_rect();
        let ui_fs = ui_font_size(ctx);
        let anchor_pos = Pos2::new(
            screen_rect.max.x - 14.0_f32,
            screen_rect.max.y - status_bar_height - 12.0_f32,
        );
        let mut triggered: Option<TriggeredNotification> = None;

        egui::Area::new(Id::new("pyrust_notifications_stack"))
            .order(Order::Foreground)
            .interactable(true)
            .pivot(Align2::RIGHT_BOTTOM)
            .fixed_pos(anchor_pos)
            .show(ctx, |ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(TOAST_WIDTH, 0.0_f32),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_min_width(TOAST_WIDTH);
                        ui.set_max_width(TOAST_WIDTH);
                        ui.spacing_mut().item_spacing.y = 0.0_f32;
                        for (idx, item) in self.items.iter().enumerate() {
                            if idx > 0 {
                                ui.add_space(8.0_f32);
                            }
                            if let Some(ev) = render_toast_card(ui, item, theme, ui_fs) {
                                triggered = Some(ev);
                            }
                        }
                    },
                );
            });

        triggered
    }
}

fn accent_for_kind(kind: NotificationKind, theme: &IdeTheme) -> Color32 {
    match kind {
        NotificationKind::Info | NotificationKind::Update => theme.accent,
        NotificationKind::Success => Color32::from_rgb(0x6A, 0xAB, 0x73),
        NotificationKind::Warning | NotificationKind::StarPrompt => {
            Color32::from_rgb(0xE5, 0xB5, 0x67)
        }
    }
}

fn render_toast_card(
    ui: &mut egui::Ui,
    item: &NotificationItem,
    theme: &IdeTheme,
    ui_fs: f32,
) -> Option<TriggeredNotification> {
    let mut result: Option<TriggeredNotification> = None;
    let accent = accent_for_kind(item.kind, theme);
    let inner_w = (TOAST_WIDTH - 28.0_f32).max(220.0_f32);

    let frame_resp = egui::Frame::none()
        .fill(theme.panel_bg)
        .stroke(Stroke::new(1.0_f32, theme.border))
        .rounding(Rounding::same(8.0_f32))
        .shadow(egui::epaint::Shadow {
            offset: egui::vec2(0.0_f32, 4.0_f32),
            blur: 14.0_f32,
            spread: 0.0_f32,
            color: Color32::from_rgba_unmultiplied(0, 0, 0, if theme.is_light { 38 } else { 115 }),
        })
        .inner_margin(Margin::symmetric(14.0_f32, 10.0_f32))
        .show(ui, |ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(inner_w, 0.0_f32),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_min_width(inner_w);
                    ui.set_max_width(inner_w);
                    ui.spacing_mut().item_spacing.y = 0.0_f32;

                    // Row 1 (Header): Title left + Close button pushed strictly flush top-right.
                    ui.allocate_ui_with_layout(
                        egui::vec2(inner_w, 24.0_f32),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_min_width(inner_w);
                            ui.set_max_width(inner_w);
                            let max_title_w = (inner_w - 34.0_f32).max(80.0_f32);
                            ui.add_sized(
                                [max_title_w, 24.0_f32],
                                egui::Label::new(
                                    RichText::new(&item.title)
                                        .font(FontId::proportional(ui_fs))
                                        .strong()
                                        .color(theme.text_primary),
                                )
                                .truncate(),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if close_icon_button(ui, theme).clicked() {
                                    result = Some(TriggeredNotification {
                                        id: item.id,
                                        kind: item.kind,
                                        action_id: None,
                                    });
                                }
                            });
                        },
                    );

                    // Row 2 (Message): Wrapped muted description directly beneath header.
                    ui.add_space(4.0_f32);
                    ui.add(
                        egui::Label::new(
                            RichText::new(&item.message)
                                .font(FontId::proportional((ui_fs - 1.0_f32).max(11.5_f32)))
                                .color(theme.text_muted),
                        )
                        .wrap(),
                    );

                    // Row 3 (Actions): Pixel-accurately centered horizontal row on frame 1.
                    if !item.actions.is_empty() {
                        let gap = 6.0_f32;
                        let total_buttons_w: f32 = item
                            .actions
                            .iter()
                            .map(|act| {
                                if act.primary {
                                    measure_primary_button_width(ui, &act.label)
                                } else if act.ghost {
                                    measure_ghost_button_width(ui, &act.label)
                                } else {
                                    measure_subtle_button_width(ui, &act.label)
                                }
                            })
                            .sum::<f32>()
                            + gap * item.actions.len().saturating_sub(1) as f32;
                        let lead_space = ((inner_w - total_buttons_w) * 0.5_f32).max(0.0_f32);

                        ui.add_space(8.0_f32);
                        ui.allocate_ui_with_layout(
                            egui::vec2(inner_w, 28.0_f32),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.set_min_width(inner_w);
                                ui.set_max_width(inner_w);
                                ui.spacing_mut().item_spacing.x = 0.0_f32;
                                ui.add_space(lead_space);
                                for (idx, act) in item.actions.iter().enumerate() {
                                    if idx > 0 {
                                        ui.add_space(gap);
                                    }
                                    let resp = if act.primary {
                                        primary_button(
                                            ui,
                                            theme,
                                            &act.label,
                                            true,
                                            egui::Vec2::ZERO,
                                        )
                                    } else if act.ghost {
                                        ghost_button_colored(
                                            ui,
                                            theme,
                                            &act.label,
                                            Some(theme.text_muted),
                                            true,
                                        )
                                    } else {
                                        subtle_button(ui, theme, &act.label)
                                    };
                                    if resp.clicked() {
                                        result = Some(TriggeredNotification {
                                            id: item.id,
                                            kind: item.kind,
                                            action_id: Some(act.id.clone()),
                                        });
                                    }
                                }
                            },
                        );
                    }
                },
            );
        });

    // Post-paint the 3px left accent strip after layout so it never affects height.
    let card_rect = frame_resp.response.rect;
    let strip = Rect::from_min_max(
        Pos2::new(card_rect.left() + 1.0_f32, card_rect.top() + 7.0_f32),
        Pos2::new(card_rect.left() + 4.0_f32, card_rect.bottom() - 7.0_f32),
    );
    ui.painter().rect_filled(strip, Rounding::same(1.5_f32), accent);

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_deduplicates_singleton_kinds_caps_at_three_and_dismisses() {
        let mut mgr = NotificationManager::new();

        let star1 = mgr.push(
            NotificationKind::StarPrompt,
            "Enjoying PyRust IDE?",
            "First",
            vec![],
        );
        let star2 = mgr.push(
            NotificationKind::StarPrompt,
            "Enjoying PyRust IDE?",
            "Updated",
            vec![],
        );
        assert_eq!(star1, star2);
        assert_eq!(mgr.visible().len(), 1);
        assert_eq!(mgr.visible()[0].message, "Updated");

        let u1 = mgr.push(NotificationKind::Update, "Update v0.2.0", "A", vec![]);
        let u2 = mgr.push(NotificationKind::Update, "Update v0.3.0", "B", vec![]);
        assert_eq!(u1, u2);
        assert_eq!(mgr.visible().len(), 2);

        let info1 = mgr.push(NotificationKind::Info, "Info 1", "msg1", vec![]);
        assert_eq!(mgr.visible().len(), 3);

        let info2 = mgr.push(NotificationKind::Success, "Done", "msg2", vec![]);
        assert_eq!(mgr.visible().len(), MAX_VISIBLE_TOASTS);
        assert!(mgr.visible().iter().all(|n| n.id != star1));
        assert!(mgr.visible().iter().any(|n| n.id == u1));
        assert!(mgr.visible().iter().any(|n| n.id == info1));
        assert!(mgr.visible().iter().any(|n| n.id == info2));

        mgr.dismiss(info1);
        assert_eq!(mgr.visible().len(), 2);
        assert!(mgr.visible().iter().all(|n| n.id != info1));
    }

    #[test]
    fn auto_dismiss_prunes_expired_toasts_and_respects_until_clicked() {
        let base = Instant::now();
        let six_secs_later = base + Duration::from_secs(6);
        let mut mgr = NotificationManager::new();
        mgr.push_at(NotificationKind::StarPrompt, "Star", "msg", vec![], base);

        // UntilClicked never prunes and returns None (zero timers).
        assert_eq!(
            mgr.prune_expired(NotificationAutoDismiss::UntilClicked, six_secs_later),
            None
        );
        assert_eq!(mgr.visible().len(), 1);

        // Seconds10 retains the 6s-old toast and schedules ~4s one-shot repaint.
        let rem = mgr
            .prune_expired(NotificationAutoDismiss::Seconds10, six_secs_later)
            .expect("expected remaining duration");
        assert_eq!(mgr.visible().len(), 1);
        assert_eq!(rem, Duration::from_secs(4));

        // Seconds5 prunes the 6s-old toast and returns None (0% idle CPU).
        assert_eq!(
            mgr.prune_expired(NotificationAutoDismiss::Seconds5, six_secs_later),
            None
        );
        assert!(mgr.visible().is_empty());
    }
}
