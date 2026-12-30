use crate::theme::IdeTheme;
use egui::{Color32, CursorIcon, FontId, RichText, Rounding, Stroke, Vec2};

const TOOLBAR_PAD: Vec2 = Vec2::new(8.0_f32, 3.5_f32);
const PRIMARY_PAD: Vec2 = Vec2::new(12.0_f32, 5.0_f32);

fn button_font(ui: &egui::Ui, delta: f32) -> FontId {
    let base = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Button)
        .map(|f| f.size)
        .unwrap_or(14.0_f32);
    FontId::proportional((base + delta).max(11.0_f32))
}

pub fn measure_ghost_button_width(ui: &egui::Ui, text: &str) -> f32 {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), button_font(ui, -1.0_f32), Color32::WHITE);
    galley.size().x + TOOLBAR_PAD.x * 2.0_f32
}

pub fn measure_subtle_button_width(ui: &egui::Ui, text: &str) -> f32 {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), button_font(ui, -0.5_f32), Color32::WHITE);
    galley.size().x + PRIMARY_PAD.x * 2.0_f32
}

pub fn measure_primary_button_width(ui: &egui::Ui, text: &str) -> f32 {
    measure_subtle_button_width(ui, text)
}

fn blend_towards(base: Color32, target: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0_f32, 1.0_f32);
    let mix = |a: u8, b: u8| -> u8 {
        ((a as f32) * (1.0_f32 - t) + (b as f32) * t)
            .round()
            .clamp(0.0_f32, 255.0_f32) as u8
    };
    Color32::from_rgb(
        mix(base.r(), target.r()),
        mix(base.g(), target.g()),
        mix(base.b(), target.b()),
    )
}

fn hover_tint(theme: &IdeTheme, alpha: u8) -> Color32 {
    if theme.is_light {
        Color32::from_rgba_unmultiplied(24, 32, 48, alpha)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, alpha)
    }
}

fn subtle_fill(theme: &IdeTheme, hovered: bool, pressed: bool) -> Color32 {
    if theme.is_light {
        if pressed {
            Color32::from_rgba_unmultiplied(24, 32, 48, 28)
        } else if hovered {
            Color32::from_rgba_unmultiplied(24, 32, 48, 16)
        } else {
            Color32::from_rgb(246, 247, 249)
        }
    } else if pressed {
        Color32::from_rgba_unmultiplied(255, 255, 255, 28)
    } else if hovered {
        Color32::from_rgba_unmultiplied(255, 255, 255, 18)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 9)
    }
}

fn danger_base(theme: &IdeTheme) -> Color32 {
    if theme.is_light {
        Color32::from_rgb(198, 56, 54)
    } else {
        Color32::from_rgb(212, 72, 68)
    }
}

/// Airy, borderless toolbar button: transparent at rest, soft rounded tint on hover.
pub fn ghost_button(ui: &mut egui::Ui, theme: &IdeTheme, text: impl Into<String>) -> egui::Response {
    ghost_button_colored(ui, theme, text, None, true)
}

/// Airy toolbar button with optional custom label color and explicit enabled state.
pub fn ghost_button_colored(
    ui: &mut egui::Ui,
    theme: &IdeTheme,
    text: impl Into<String>,
    color: Option<Color32>,
    enabled: bool,
) -> egui::Response {
    let text = text.into();
    let fg = if !enabled {
        Color32::from_rgba_unmultiplied(
            theme.text_muted.r(),
            theme.text_muted.g(),
            theme.text_muted.b(),
            130,
        )
    } else {
        color.unwrap_or(theme.text_primary)
    };
    let font = button_font(ui, -1.0_f32);
    let galley = ui.painter().layout_no_wrap(text, font, fg);
    let desired = egui::vec2(
        galley.size().x + TOOLBAR_PAD.x * 2.0_f32,
        (galley.size().y + TOOLBAR_PAD.y * 2.0_f32).max(23.0_f32),
    );
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(desired, sense);
    let resp = if enabled && resp.hovered() {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    };
    if enabled {
        if resp.is_pointer_button_down_on() {
            ui.painter()
                .rect_filled(rect, Rounding::same(5.0_f32), hover_tint(theme, 28));
        } else if resp.hovered() {
            ui.painter()
                .rect_filled(rect, Rounding::same(5.0_f32), hover_tint(theme, 18));
        }
    }
    let text_pos = egui::Pos2::new(
        rect.center().x - galley.size().x * 0.5_f32,
        rect.center().y - galley.size().y * 0.5_f32,
    );
    ui.painter().galley(text_pos, galley, fg);
    resp
}

/// Secondary button with a quiet translucent surface and crisp 1px border.
pub fn subtle_button(
    ui: &mut egui::Ui,
    theme: &IdeTheme,
    text: impl Into<String>,
) -> egui::Response {
    subtle_button_sized(ui, theme, text, true, Vec2::ZERO)
}

pub fn subtle_button_sized(
    ui: &mut egui::Ui,
    theme: &IdeTheme,
    text: impl Into<String>,
    enabled: bool,
    min_size: Vec2,
) -> egui::Response {
    let text = text.into();
    let fg = if enabled {
        theme.text_primary
    } else {
        Color32::from_rgba_unmultiplied(
            theme.text_muted.r(),
            theme.text_muted.g(),
            theme.text_muted.b(),
            130,
        )
    };
    let font = button_font(ui, -0.5_f32);
    let galley = ui.painter().layout_no_wrap(text, font, fg);
    let desired = egui::vec2(
        (galley.size().x + PRIMARY_PAD.x * 2.0_f32).max(min_size.x),
        (galley.size().y + 9.0_f32).max(min_size.y.max(25.0_f32)),
    );
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(desired, sense);
    let resp = if enabled && resp.hovered() {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    };
    let (fill, stroke_col) = if !enabled {
        (
            Color32::TRANSPARENT,
            Color32::from_rgba_unmultiplied(theme.border.r(), theme.border.g(), theme.border.b(), 90),
        )
    } else {
        let hovered = resp.hovered();
        let pressed = resp.is_pointer_button_down_on();
        let border = if hovered || pressed {
            blend_towards(theme.border, theme.text_muted, 0.45_f32)
        } else {
            theme.border
        };
        (subtle_fill(theme, hovered, pressed), border)
    };
    ui.painter()
        .rect_filled(rect, Rounding::same(5.0_f32), fill);
    ui.painter().rect_stroke(
        rect.shrink(0.5_f32),
        Rounding::same(5.0_f32),
        Stroke::new(1.0_f32, stroke_col),
    );
    let text_pos = egui::Pos2::new(
        rect.center().x - galley.size().x * 0.5_f32,
        rect.center().y - galley.size().y * 0.5_f32,
    );
    ui.painter().galley(text_pos, galley, fg);
    resp
}

/// Accent primary button (`theme.accent`) with subtle hover brighten and crisp white label.
pub fn primary_button(
    ui: &mut egui::Ui,
    theme: &IdeTheme,
    text: impl Into<String>,
    enabled: bool,
    min_size: Vec2,
) -> egui::Response {
    let text = text.into();
    let fg = if enabled {
        Color32::WHITE
    } else {
        Color32::from_rgba_unmultiplied(
            theme.text_muted.r(),
            theme.text_muted.g(),
            theme.text_muted.b(),
            150,
        )
    };
    let font = button_font(ui, -0.5_f32);
    let galley = ui.painter().layout_no_wrap(text, font, fg);
    let desired = egui::vec2(
        (galley.size().x + PRIMARY_PAD.x * 2.0_f32).max(min_size.x),
        (galley.size().y + PRIMARY_PAD.y * 2.0_f32).max(min_size.y.max(26.0_f32)),
    );
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(desired, sense);
    let resp = if enabled && resp.hovered() {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    };
    let fill = if !enabled {
        Color32::from_rgba_unmultiplied(theme.border.r(), theme.border.g(), theme.border.b(), 65)
    } else if resp.is_pointer_button_down_on() {
        blend_towards(theme.accent, Color32::BLACK, 0.14_f32)
    } else if resp.hovered() {
        blend_towards(theme.accent, Color32::WHITE, 0.14_f32)
    } else {
        theme.accent
    };
    ui.painter()
        .rect_filled(rect, Rounding::same(6.0_f32), fill);
    if !enabled {
        ui.painter().rect_stroke(
            rect.shrink(0.5_f32),
            Rounding::same(6.0_f32),
            Stroke::new(
                1.0_f32,
                Color32::from_rgba_unmultiplied(
                    theme.border.r(),
                    theme.border.g(),
                    theme.border.b(),
                    100,
                ),
            ),
        );
    }
    let text_pos = egui::Pos2::new(
        rect.center().x - galley.size().x * 0.5_f32,
        rect.center().y - galley.size().y * 0.5_f32,
    );
    ui.painter().galley(text_pos, galley, fg);
    resp
}

/// Muted crimson button turning crisp red on hover (for Stop, Delete, Uninstall, Discard).
pub fn danger_button(
    ui: &mut egui::Ui,
    theme: &IdeTheme,
    text: impl Into<String>,
    enabled: bool,
    min_size: Vec2,
) -> egui::Response {
    danger_button_inner(ui, theme, text.into(), enabled, min_size, false)
}

/// Solid crimson danger button for modal confirmations (e.g., Uninstall / Delete confirmation).
pub fn danger_solid_button(
    ui: &mut egui::Ui,
    theme: &IdeTheme,
    text: impl Into<String>,
    enabled: bool,
    min_size: Vec2,
) -> egui::Response {
    danger_button_inner(ui, theme, text.into(), enabled, min_size, true)
}

fn danger_button_inner(
    ui: &mut egui::Ui,
    theme: &IdeTheme,
    text: String,
    enabled: bool,
    min_size: Vec2,
    solid: bool,
) -> egui::Response {
    let base = danger_base(theme);
    let fg_idle = if solid {
        Color32::WHITE
    } else if theme.is_light {
        Color32::from_rgb(176, 42, 40)
    } else {
        Color32::from_rgb(240, 126, 120)
    };
    let fg_disabled = Color32::from_rgba_unmultiplied(
        theme.text_muted.r(),
        theme.text_muted.g(),
        theme.text_muted.b(),
        130,
    );
    let desired_font = button_font(ui, -0.5_f32);
    let tmp_galley = ui
        .painter()
        .layout_no_wrap(text.clone(), desired_font.clone(), fg_idle);
    let pad_x = if solid { PRIMARY_PAD.x } else { TOOLBAR_PAD.x };
    let desired = egui::vec2(
        (tmp_galley.size().x + pad_x * 2.0_f32).max(min_size.x),
        (tmp_galley.size().y + 8.0_f32).max(min_size.y.max(23.0_f32)),
    );
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(desired, sense);
    let resp = if enabled && resp.hovered() {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    };
    let hovered = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    let (fill, stroke_col, fg) = if !enabled {
        (
            Color32::TRANSPARENT,
            Color32::from_rgba_unmultiplied(theme.border.r(), theme.border.g(), theme.border.b(), 80),
            fg_disabled,
        )
    } else if solid || pressed {
        let f = if pressed {
            blend_towards(base, Color32::BLACK, 0.16_f32)
        } else if hovered {
            blend_towards(base, Color32::WHITE, 0.10_f32)
        } else {
            base
        };
        (f, f, Color32::WHITE)
    } else if hovered {
        (
            Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 220),
            base,
            Color32::WHITE,
        )
    } else {
        (
            Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 26),
            Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 105),
            fg_idle,
        )
    };
    let rounding = if solid { 6.0_f32 } else { 5.0_f32 };
    ui.painter()
        .rect_filled(rect, Rounding::same(rounding), fill);
    ui.painter().rect_stroke(
        rect.shrink(0.5_f32),
        Rounding::same(rounding),
        Stroke::new(1.0_f32, stroke_col),
    );
    let galley = ui.painter().layout_no_wrap(text, desired_font, fg);
    let text_pos = egui::Pos2::new(
        rect.center().x - galley.size().x * 0.5_f32,
        rect.center().y - galley.size().y * 0.5_f32,
    );
    ui.painter().galley(text_pos, galley, fg);
    resp
}

/// Sleek JetBrains-style segmented view tab with recessed pill and subtle accent underline.
pub fn segmented_tab(
    ui: &mut egui::Ui,
    theme: &IdeTheme,
    label: impl Into<String>,
    active: bool,
) -> egui::Response {
    let text = label.into();
    let fg = if active {
        theme.text_primary
    } else {
        theme.text_muted
    };
    let font = button_font(ui, -0.8_f32);
    let galley = ui.painter().layout_no_wrap(text, font, fg);
    let desired = egui::vec2(
        galley.size().x + 18.0_f32,
        (galley.size().y + 8.0_f32).max(24.0_f32),
    );
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    if active {
        ui.painter()
            .rect_filled(rect, Rounding::same(5.0_f32), hover_tint(theme, if theme.is_light { 16 } else { 18 }));
        let line_y = rect.bottom() - 1.0_f32;
        ui.painter().line_segment(
            [
                egui::Pos2::new(rect.left() + 6.0_f32, line_y),
                egui::Pos2::new(rect.right() - 6.0_f32, line_y),
            ],
            Stroke::new(2.0_f32, theme.accent),
        );
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(rect, Rounding::same(5.0_f32), hover_tint(theme, 12));
    }
    let text_pos = egui::Pos2::new(
        rect.center().x - galley.size().x * 0.5_f32,
        rect.center().y - galley.size().y * 0.5_f32 - if active { 0.5_f32 } else { 0.0_f32 },
    );
    ui.painter().galley(text_pos, galley, fg);
    resp
}

/// Small vertical divider matching toolbar height for airy visual grouping.
pub fn toolbar_divider(ui: &mut egui::Ui, theme: &IdeTheme) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(7.0_f32, 18.0_f32), egui::Sense::hover());
    ui.painter().line_segment(
        [
            egui::Pos2::new(rect.center().x, rect.top() + 2.0_f32),
            egui::Pos2::new(rect.center().x, rect.bottom() - 2.0_f32),
        ],
        Stroke::new(1.0_f32, theme.divider),
    );
}

#[allow(dead_code)]
pub fn accent_badge_text(text: &str, color: Color32) -> RichText {
    RichText::new(text).small().strong().color(color)
}
