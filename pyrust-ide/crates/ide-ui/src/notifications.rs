use crate::icons::close_icon_button;
use crate::theme::{ui_font_size, IdeTheme};
use crate::ui_kit::{ghost_button_colored, primary_button, subtle_button};
use egui::{
    Align, Align2, Color32, FontId, Id, Layout, Margin, Order, Pos2, Rect, RichText, Rounding,
    Stroke,
};

pub const MAX_VISIBLE_TOASTS: usize = 3;
const TOAST_WIDTH: f32 = 360.0;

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
    /// and enforcing `MAX_VISIBLE_TOASTS` by dropping the oldest notification if full.
    pub fn push(
        &mut self,
        kind: NotificationKind,
        title: impl Into<String>,
        message: impl Into<String>,
        actions: Vec<NotificationAction>,
    ) -> u64 {
        let title = title.into();
        let message = message.into();

        // Deduplicate recurring singleton notification kinds (`StarPrompt` / `Update`).
        if matches!(kind, NotificationKind::StarPrompt | NotificationKind::Update) {
            if let Some(existing) = self.items.iter_mut().find(|n| n.kind == kind) {
                existing.title = title;
                existing.message = message;
                existing.actions = actions;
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
        });
        while self.items.len() > MAX_VISIBLE_TOASTS {
            self.items.remove(0);
        }
        id
    }

    pub fn dismiss(&mut self, id: u64) {
        self.items.retain(|n| n.id != id);
    }

    #[cfg(test)]
    pub fn visible(&self) -> &[NotificationItem] {
        &self.items
    }

    /// Renders stacked bottom-right toasts without stealing focus or scheduling timers.
    /// Hidden while any modal dialog is open so modals stay 100% unobstructed.
    pub fn show_toasts(
        &self,
        ctx: &egui::Context,
        theme: &IdeTheme,
        status_bar_height: f32,
        modal_open: bool,
    ) -> Option<TriggeredNotification> {
        if self.items.is_empty() || modal_open {
            return None;
        }

        let ui_fs = ui_font_size(ctx);
        let mut triggered: Option<TriggeredNotification> = None;
        let offset = egui::vec2(-14.0_f32, -(status_bar_height + 12.0_f32));

        egui::Area::new(Id::new("pyrust_notifications_area"))
            .order(Order::Foreground)
            .anchor(Align2::RIGHT_BOTTOM, offset)
            .interactable(true)
            .show(ctx, |ui| {
                ui.set_max_width(TOAST_WIDTH);
                ui.with_layout(Layout::bottom_up(Align::Max), |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0_f32;
                    for item in self.items.iter().rev() {
                        if let Some(ev) = render_toast_card(ui, item, theme, ui_fs) {
                            triggered = Some(ev);
                        }
                    }
                });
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
        .inner_margin(Margin {
            left: 15.0_f32,
            right: 12.0_f32,
            top: 10.0_f32,
            bottom: 10.0_f32,
        })
        .show(ui, |ui| {
            ui.set_width((TOAST_WIDTH - 27.0_f32).max(240.0_f32));
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(&item.title)
                        .font(FontId::proportional(ui_fs))
                        .strong()
                        .color(theme.text_primary),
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
            });

            ui.add_space(3.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(&item.message)
                        .font(FontId::proportional((ui_fs - 1.0_f32).max(11.5_f32)))
                        .color(theme.text_muted),
                )
                .wrap(),
            );

            if !item.actions.is_empty() {
                ui.add_space(9.0_f32);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    // Iterate reversed so actions keep natural left-to-right visual order.
                    for act in item.actions.iter().rev() {
                        let resp = if act.primary {
                            primary_button(ui, theme, &act.label, true, egui::Vec2::ZERO)
                        } else if act.ghost {
                            ghost_button_colored(ui, theme, &act.label, Some(theme.text_muted), true)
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
                });
            }
        });

    // Crisp colored left accent strip painted cleanly inside the card bounds.
    let card_rect = frame_resp.response.rect;
    let strip = Rect::from_min_max(
        Pos2::new(card_rect.left() + 1.0_f32, card_rect.top() + 6.0_f32),
        Pos2::new(card_rect.left() + 4.0_f32, card_rect.bottom() - 6.0_f32),
    );
    ui.painter().rect_filled(strip, Rounding::same(2.0_f32), accent);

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

        // Pushing a 4th drops the oldest (`star1`).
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
}
