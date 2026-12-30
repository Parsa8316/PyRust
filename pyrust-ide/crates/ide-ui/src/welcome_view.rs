use crate::icons::close_icon_button_with_tooltip;
use crate::theme::{ui_font_size, IdeTheme};
use crate::ui_kit::{primary_button, subtle_button_sized};
use egui::{
    Align, Color32, FontId, Id, Layout, Pos2, Rect, RichText, Rounding, TextureHandle,
    TextureOptions,
};
use ide_core::LocaleTable;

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
    locale: &LocaleTable,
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

            let ui_fs = ui_font_size(ui.ctx());
            ui.add_space(16.0_f32);
            ui.label(
                RichText::new(locale.get("welcome.title"))
                    .font(FontId::proportional((ui_fs * 2.0_f32).clamp(24.0_f32, 34.0_f32)))
                    .strong()
                    .color(theme.text_primary),
            );
            ui.add_space(4.0_f32);
            ui.label(
                RichText::new(format!("v{}  -  Native Rust Python Environment", env!("CARGO_PKG_VERSION")))
                    .font(FontId::proportional((ui_fs - 1.0_f32).max(11.5_f32)))
                    .color(theme.text_muted),
            );

            ui.add_space(18.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(locale.get("welcome.description"))
                        .font(FontId::proportional(ui_fs))
                        .color(theme.text_muted),
                )
                .wrap(),
            );

            ui.add_space(26.0_f32);
            ui.horizontal(|ui| {
                let total_btn_w = 136.0_f32 + 12.0_f32 + 116.0_f32 + 12.0_f32 + 132.0_f32;
                let left_pad = ((ui.available_width() - total_btn_w) * 0.5_f32).max(0.0_f32);
                ui.add_space(left_pad);

                if primary_button(
                    ui,
                    theme,
                    locale.get("welcome.open_folder"),
                    !modal_open,
                    egui::vec2(136.0_f32, 34.0_f32),
                )
                .clicked()
                {
                    action = WelcomeAction::OpenFolder;
                }

                ui.add_space(12.0_f32);

                if subtle_button_sized(
                    ui,
                    theme,
                    locale.get("welcome.open_file"),
                    !modal_open,
                    egui::vec2(116.0_f32, 34.0_f32),
                )
                .clicked()
                {
                    action = WelcomeAction::OpenFile;
                }

                ui.add_space(12.0_f32);

                if subtle_button_sized(
                    ui,
                    theme,
                    locale.get("welcome.new_project"),
                    !modal_open,
                    egui::vec2(132.0_f32, 34.0_f32),
                )
                .clicked()
                {
                    action = WelcomeAction::NewProject;
                }
            });

            ui.add_space(28.0_f32);
            ui.label(
                RichText::new(locale.get("welcome.shortcuts_hint"))
                    .font(FontId::monospace((ui_fs - 1.5_f32).max(11.5_f32)))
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

pub(crate) fn paint_pyrust_emblem(painter: &egui::Painter, rect: Rect, _theme: &IdeTheme) {
    let s = rect.width().min(rect.height());
    let draw_rect = Rect::from_center_size(rect.center(), egui::vec2(s, s));
    let ctx = painter.ctx();
    let cache_id = Id::new("pyrust_app_emblem_tex_128");
    let tex = ctx
        .data_mut(|d| d.get_temp::<TextureHandle>(cache_id))
        .or_else(|| {
            let img = crate::render_app_icon_color_image(128)?;
            let handle = ctx.load_texture("pyrust_app_emblem", img, TextureOptions::LINEAR);
            ctx.data_mut(|d| d.insert_temp(cache_id, handle.clone()));
            Some(handle)
        });
    if let Some(tex) = tex {
        painter.image(
            tex.id(),
            draw_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0_f32, 1.0_f32)),
            Color32::WHITE,
        );
    }
}
