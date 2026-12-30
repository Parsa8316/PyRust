use crate::icons::close_icon_button_with_tooltip;
use crate::theme::IdeTheme;
use egui::{Align, Color32, FontId, Layout, Pos2, Rect, RichText, Rounding, Shape, Stroke};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WelcomeAction {
    None,
    OpenFolder,
    OpenFile,
    NewProject,
    CloseWelcome,
}

pub fn show_welcome_view(
    ui: &mut egui::Ui,
    theme: &IdeTheme,
    show_corner_close: bool,
    modal_open: bool,
) -> WelcomeAction {
    let mut action = WelcomeAction::None;
    let full_rect = ui.available_rect_before_wrap();
    ui.painter()
        .rect_filled(full_rect, Rounding::ZERO, theme.editor_bg);

    // Subtle top-right close button when tab header is hidden.
    if show_corner_close {
        let close_rect = Rect::from_min_size(
            Pos2::new(full_rect.right() - 38.0_f32, full_rect.top() + 10.0_f32),
            egui::vec2(26.0_f32, 24.0_f32),
        );
        ui.allocate_new_ui(
            egui::UiBuilder::new()
                .max_rect(close_rect)
                .layout(Layout::centered_and_justified(egui::Direction::TopDown)),
            |ui| {
                if !modal_open
                    && close_icon_button_with_tooltip(
                        ui,
                        egui::vec2(26.0_f32, 24.0_f32),
                        9.5_f32,
                        "Close Welcome tab",
                        theme,
                    )
                    .clicked()
                {
                    action = WelcomeAction::CloseWelcome;
                }
            },
        );
    }

    let card_w = (full_rect.width() - 48.0_f32).clamp(320.0_f32, 560.0_f32);
    let card_h = 310.0_f32;
    let card_rect = Rect::from_center_size(full_rect.center(), egui::vec2(card_w, card_h));

    ui.allocate_new_ui(
        egui::UiBuilder::new()
            .max_rect(card_rect)
            .layout(Layout::top_down(Align::Center)),
        |ui| {
            // Custom vector PyRust emblem (pure Painter primitives, Dark & Light aware).
            let (emblem_rect, _) =
                ui.allocate_exact_size(egui::vec2(68.0_f32, 68.0_f32), egui::Sense::hover());
            paint_pyrust_emblem(ui.painter(), emblem_rect, theme);

            ui.add_space(16.0_f32);
            ui.label(
                RichText::new("PyRust IDE")
                    .font(FontId::proportional(28.0_f32))
                    .strong()
                    .color(theme.text_primary),
            );
            ui.add_space(4.0_f32);
            ui.label(
                RichText::new(format!("v{}  -  Native Rust Python Environment", env!("CARGO_PKG_VERSION")))
                    .font(FontId::proportional(12.5_f32))
                    .color(theme.text_muted),
            );

            ui.add_space(18.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "A fast, native Rust-powered Python IDE designed for minimal RAM usage and zero idle CPU. Built-in smart indexing, Git integration, interactive terminal, package management, and DAP debugging.",
                    )
                    .font(FontId::proportional(13.0_f32))
                    .color(theme.text_muted),
                )
                .wrap(),
            );

            ui.add_space(26.0_f32);
            ui.horizontal(|ui| {
                let total_btn_w = 136.0_f32 + 12.0_f32 + 116.0_f32 + 12.0_f32 + 132.0_f32;
                let left_pad = ((ui.available_width() - total_btn_w) * 0.5_f32).max(0.0_f32);
                ui.add_space(left_pad);

                let open_folder_btn = egui::Button::new(
                    RichText::new("Open Folder...")
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(theme.accent)
                .stroke(Stroke::NONE)
                .rounding(Rounding::same(5.0_f32))
                .min_size(egui::vec2(136.0_f32, 34.0_f32));
                if ui.add_enabled(!modal_open, open_folder_btn).clicked() {
                    action = WelcomeAction::OpenFolder;
                }

                ui.add_space(12.0_f32);

                let open_file_btn = egui::Button::new(
                    RichText::new("Open File...").color(theme.text_primary),
                )
                .fill(theme.card_bg)
                .stroke(Stroke::new(1.0_f32, theme.border))
                .rounding(Rounding::same(5.0_f32))
                .min_size(egui::vec2(116.0_f32, 34.0_f32));
                if ui.add_enabled(!modal_open, open_file_btn).clicked() {
                    action = WelcomeAction::OpenFile;
                }

                ui.add_space(12.0_f32);

                let new_proj_btn = egui::Button::new(
                    RichText::new("New Project...").color(theme.text_primary),
                )
                .fill(theme.card_bg)
                .stroke(Stroke::new(1.0_f32, theme.border))
                .rounding(Rounding::same(5.0_f32))
                .min_size(egui::vec2(132.0_f32, 34.0_f32));
                if ui.add_enabled(!modal_open, new_proj_btn).clicked() {
                    action = WelcomeAction::NewProject;
                }
            });

            ui.add_space(28.0_f32);
            ui.label(
                RichText::new("Ctrl+P Quick Open  |  Ctrl+Shift+F Find in Files  |  Ctrl+, Settings")
                    .font(FontId::monospace(11.5_f32))
                    .color(Color32::from_rgba_unmultiplied(
                        theme.text_muted.r(),
                        theme.text_muted.g(),
                        theme.text_muted.b(),
                        175,
                    )),
            );
        },
    );

    action
}

fn paint_pyrust_emblem(painter: &egui::Painter, rect: Rect, theme: &IdeTheme) {
    let s = rect.width().min(rect.height());
    let r = Rect::from_center_size(rect.center(), egui::vec2(s, s));
    let px = |fx: f32, fy: f32| Pos2::new(r.left() + fx * s, r.top() + fy * s);

    let bg = if theme.is_light {
        Color32::from_rgb(236, 240, 248)
    } else {
        Color32::from_rgb(36, 40, 48)
    };
    let ring = if theme.is_light {
        Color32::from_rgb(196, 206, 224)
    } else {
        Color32::from_rgb(72, 82, 102)
    };
    painter.rect_filled(r, Rounding::same(16.0_f32), bg);
    painter.rect_stroke(r, Rounding::same(16.0_f32), Stroke::new(1.5_f32, ring));

    // Geometric Python + Rust gear motif
    let py_blue = Color32::from_rgb(76, 152, 232);
    let py_gold = Color32::from_rgb(236, 194, 72);
    let rust_orange = Color32::from_rgb(226, 118, 72);

    // Subtle Rust cog teeth around center
    let c = r.center();
    let rad = s * 0.34;
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::FRAC_PI_4;
        let p0 = Pos2::new(c.x + a.cos() * (rad - 2.0_f32), c.y + a.sin() * (rad - 2.0_f32));
        let p1 = Pos2::new(c.x + a.cos() * (rad + 4.0_f32), c.y + a.sin() * (rad + 4.0_f32));
        painter.line_segment([p0, p1], Stroke::new(3.0_f32, rust_orange));
    }
    painter.circle_stroke(c, rad, Stroke::new(2.2_f32, rust_orange));

    // Interlocking dual-tone Python blocks
    painter.rect_filled(
        Rect::from_min_max(px(0.30, 0.27), px(0.58, 0.49)),
        Rounding::same(4.0_f32),
        py_blue,
    );
    painter.rect_filled(
        Rect::from_min_max(px(0.42, 0.51), px(0.70, 0.73)),
        Rounding::same(4.0_f32),
        py_gold,
    );
    painter.add(Shape::convex_polygon(
        vec![px(0.24, 0.39), px(0.42, 0.39), px(0.42, 0.55), px(0.24, 0.55)],
        py_blue,
        Stroke::NONE,
    ));
    painter.add(Shape::convex_polygon(
        vec![px(0.58, 0.45), px(0.76, 0.45), px(0.76, 0.61), px(0.58, 0.61)],
        py_gold,
        Stroke::NONE,
    ));
    painter.circle_filled(px(0.38, 0.35), s * 0.032, bg);
    painter.circle_filled(px(0.62, 0.65), s * 0.032, bg);
}
