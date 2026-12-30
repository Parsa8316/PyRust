use crate::icons::close_icon_button;
use crate::theme::IdeTheme;
use egui::{Align, Color32, FontId, Id, Key, Layout, Margin, Order, Rect, RichText, Rounding, Sense, Stroke};

pub struct PanelsHelpState {
    just_opened: bool,
}

impl PanelsHelpState {
    pub fn open() -> Self {
        Self { just_opened: true }
    }
}

pub enum PanelsHelpAction {
    None,
    Close,
}

pub fn show_panels_help_modal(
    ctx: &egui::Context,
    state: &mut PanelsHelpState,
    theme: &IdeTheme,
) -> PanelsHelpAction {
    let screen = ctx.screen_rect();
    let modal_w = (screen.width() - 48.0_f32).clamp(360.0_f32, 500.0_f32);
    let modal_h = (screen.height() - 48.0_f32).clamp(260.0_f32, 320.0_f32);
    let card_rect = Rect::from_center_size(screen.center(), egui::vec2(modal_w, modal_h));

    let just_opened = state.just_opened;
    state.just_opened = false;

    if !just_opened && ctx.input(|i| i.key_pressed(Key::Escape)) {
        return PanelsHelpAction::Close;
    }

    let (primary_pressed, interact_pos) =
        ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.interact_pos()));

    let mut action = PanelsHelpAction::None;

    // Single fullscreen Order::Foreground Area without move_to_top.
    egui::Area::new(Id::new("pyrust_panels_help_modal"))
        .order(Order::Foreground)
        .fixed_pos(screen.min)
        .interactable(true)
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            let alpha = if theme.is_light { 105 } else { 145 };
            ui.painter().rect_filled(
                screen,
                Rounding::ZERO,
                Color32::from_rgba_unmultiplied(0, 0, 0, alpha),
            );
            ui.interact(
                screen,
                Id::new("pyrust_panels_help_backdrop_sink"),
                Sense::click_and_drag(),
            );

            ui.painter().rect_filled(
                card_rect.translate(egui::vec2(0.0_f32, 4.0_f32)),
                Rounding::same(8.0_f32),
                Color32::from_rgba_unmultiplied(0, 0, 0, if theme.is_light { 48 } else { 110 }),
            );
            ui.painter()
                .rect_filled(card_rect, Rounding::same(6.0_f32), theme.card_bg);
            ui.painter().rect_stroke(
                card_rect,
                Rounding::same(6.0_f32),
                Stroke::new(1.0_f32, theme.border),
            );

            let inner = card_rect.shrink(1.0_f32);
            ui.allocate_new_ui(
                egui::UiBuilder::new()
                    .max_rect(inner)
                    .layout(Layout::top_down(Align::Min)),
                |ui| {
                    egui::Frame::none()
                        .inner_margin(Margin::symmetric(16.0_f32, 12.0_f32))
                        .show(ui, |ui| {
                            ui.set_max_width(inner.width() - 32.0_f32);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("How to Reopen Closed Panels")
                                        .font(FontId::proportional(15.0_f32))
                                        .strong()
                                        .color(theme.text_primary),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if close_icon_button(ui, theme).clicked() {
                                        action = PanelsHelpAction::Close;
                                    }
                                });
                            });
                            ui.separator();
                            ui.add_space(6.0_f32);

                            let rows: &[(&str, &str)] = &[
                                (
                                    "View -> Tool Windows",
                                    "Reopen or focus any tool panel (Project, Run, Debug, Terminal, Problems, Find, Git, Packages).",
                                ),
                                (
                                    "View -> Reset Default Layout",
                                    "Restore all default panels while keeping your open editor tabs.",
                                ),
                                (
                                    "Ctrl+J",
                                    "Collapse or restore the entire bottom panel.",
                                ),
                                (
                                    "Alt+F12 / Ctrl+Shift+F",
                                    "Jump straight to Terminal or Find in Files (auto-expands if collapsed).",
                                ),
                            ];

                            for (heading, desc) in rows {
                                ui.label(
                                    RichText::new(*heading)
                                        .small()
                                        .strong()
                                        .color(theme.accent),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(*desc)
                                            .small()
                                            .color(theme.text_primary),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(8.0_f32);
                            }

                            ui.add_space(4.0_f32);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let ok_btn = egui::Button::new(
                                    RichText::new("Got it").color(Color32::WHITE),
                                )
                                .fill(theme.accent)
                                .rounding(Rounding::same(4.0_f32))
                                .min_size(egui::vec2(76.0_f32, 26.0_f32));
                                if ui.add(ok_btn).clicked() {
                                    action = PanelsHelpAction::Close;
                                }
                            });
                        });
                },
            );
        });

    if matches!(action, PanelsHelpAction::None)
        && !just_opened
        && primary_pressed
        && interact_pos.is_some_and(|p| !card_rect.contains(p))
    {
        return PanelsHelpAction::Close;
    }

    action
}
