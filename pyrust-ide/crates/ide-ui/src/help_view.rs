use crate::icons::close_icon_button;
use crate::theme::IdeTheme;
use crate::ui_kit::primary_button;
use egui::{Align, Color32, FontId, Id, Key, Layout, Margin, Order, Rect, RichText, Rounding, Sense, Stroke};
use ide_core::IconPackMeta;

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
                                    "Ctrl+J / Ctrl+Shift+J",
                                    "Collapse or restore the bottom panel / top editor panel.",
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
                                if primary_button(
                                    ui,
                                    theme,
                                    "Got it",
                                    true,
                                    egui::vec2(76.0_f32, 26.0_f32),
                                )
                                .clicked()
                                {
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

pub struct AboutLicensesState {
    just_opened: bool,
}

impl AboutLicensesState {
    pub fn open() -> Self {
        Self { just_opened: true }
    }
}

pub enum AboutLicensesAction {
    None,
    Close,
}

pub fn show_about_licenses_modal(
    ctx: &egui::Context,
    state: &mut AboutLicensesState,
    installed_packs: &[IconPackMeta],
    theme: &IdeTheme,
) -> AboutLicensesAction {
    let screen = ctx.screen_rect();
    let modal_w = (screen.width() - 48.0_f32).clamp(420.0_f32, 640.0_f32);
    let modal_h = (screen.height() - 48.0_f32).clamp(320.0_f32, 520.0_f32);
    let card_rect = Rect::from_center_size(screen.center(), egui::vec2(modal_w, modal_h));

    let just_opened = state.just_opened;
    state.just_opened = false;

    if !just_opened && ctx.input(|i| i.key_pressed(Key::Escape)) {
        return AboutLicensesAction::Close;
    }

    let (primary_pressed, interact_pos) =
        ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.interact_pos()));

    let mut action = AboutLicensesAction::None;

    // Single fullscreen Order::Foreground Area without move_to_top.
    egui::Area::new(Id::new("pyrust_about_licenses_modal"))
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
                Id::new("pyrust_about_licenses_backdrop_sink"),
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
                            let content_w = (inner.width() - 32.0_f32).max(240.0_f32);
                            ui.set_max_width(content_w);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("About PyRust IDE & Licenses")
                                        .font(FontId::proportional(15.5_f32))
                                        .strong()
                                        .color(theme.text_primary),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if close_icon_button(ui, theme).clicked() {
                                        action = AboutLicensesAction::Close;
                                    }
                                });
                            });
                            ui.separator();

                            let scroll_h = (inner.height() - 104.0_f32).max(120.0_f32);
                            egui::ScrollArea::vertical()
                                .id_salt("about_licenses_scroll")
                                .max_height(scroll_h)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.set_max_width(content_w - 8.0_f32);
                                    ui.label(
                                        RichText::new(format!(
                                            "PyRust IDE v{}",
                                            env!("CARGO_PKG_VERSION")
                                        ))
                                        .strong()
                                        .color(theme.text_primary),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(
                                                "Native Rust Python IDE built with eframe/egui, tree-sitter, ropey, gix, ripgrep crates, portable-pty, zip, and resvg.",
                                            )
                                            .small()
                                            .color(theme.text_muted),
                                        )
                                        .wrap(),
                                    );
                                    ui.add_space(10.0_f32);

                                    ui.label(
                                        RichText::new("Core Open-Source Components")
                                            .small()
                                            .strong()
                                            .color(theme.accent),
                                    );
                                    ui.add_space(3.0_f32);
                                    for line in [
                                        "egui / eframe 0.29 (MIT OR Apache-2.0)  |  egui_dock 0.14 (MIT)",
                                        "tree-sitter 0.24 / tree-sitter-python 0.23 (MIT)",
                                        "resvg 0.45 / usvg / tiny-skia (Apache-2.0 OR MIT)",
                                        "zip 9.10 pure-Rust deflate (MIT)",
                                        "Vazirmatn Font (optional download): SIL OFL 1.1 -- Saber Rastikerdar",
                                    ] {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(line)
                                                    .small()
                                                    .color(theme.text_primary),
                                            )
                                            .wrap(),
                                        );
                                    }

                                    ui.add_space(12.0_f32);
                                    ui.label(
                                        RichText::new("Imported Icon Packs")
                                            .small()
                                            .strong()
                                            .color(theme.accent),
                                    );
                                    ui.add_space(4.0_f32);
                                    if installed_packs.is_empty() {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(
                                                    "No external icon packs imported yet. Using built-in vector icons.",
                                                )
                                                .small()
                                                .color(theme.text_muted),
                                            )
                                            .wrap(),
                                        );
                                        ui.add_space(4.0_f32);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(
                                                    "Tip: Import vscode-icons-master.zip in Settings -> Appearance & Theme. Attribution for vscode-icons: CC BY-SA 4.0 (icons) / MIT (code) -- Copyright The vscode-icons Contributors.",
                                                )
                                                .small()
                                                .color(theme.text_muted),
                                            )
                                            .wrap(),
                                        );
                                    } else {
                                        for pack in installed_packs {
                                            egui::Frame::none()
                                                .fill(theme.panel_bg)
                                                .stroke(Stroke::new(1.0_f32, theme.divider))
                                                .rounding(Rounding::same(5.0_f32))
                                                .inner_margin(Margin::same(8.0_f32))
                                                .show(ui, |ui| {
                                                    ui.set_width((content_w - 28.0_f32).max(160.0_f32));
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "{}  ({} icons)",
                                                            pack.name, pack.icon_count
                                                        ))
                                                        .strong()
                                                        .color(theme.text_primary),
                                                    );
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(&pack.license)
                                                                .small()
                                                                .color(theme.text_muted),
                                                        )
                                                        .wrap(),
                                                    );
                                                    if !pack.source_url.is_empty() {
                                                        ui.add(
                                                            egui::Label::new(
                                                                RichText::new(&pack.source_url)
                                                                    .small()
                                                                    .monospace()
                                                                    .color(theme.accent),
                                                            )
                                                            .wrap(),
                                                        );
                                                    }
                                                    if let Some(ref preview) =
                                                        pack.license_text_preview
                                                    {
                                                        ui.add_space(4.0_f32);
                                                        ui.collapsing("View LICENSE text", |ui| {
                                                            ui.add(
                                                                egui::Label::new(
                                                                    RichText::new(preview)
                                                                        .small()
                                                                        .monospace()
                                                                        .color(theme.text_muted),
                                                                )
                                                                .wrap(),
                                                            );
                                                        });
                                                    }
                                                });
                                            ui.add_space(6.0_f32);
                                        }
                                    }
                                });

                            ui.add_space(8.0_f32);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if primary_button(
                                    ui,
                                    theme,
                                    "Close",
                                    true,
                                    egui::vec2(76.0_f32, 26.0_f32),
                                )
                                .clicked()
                                {
                                    action = AboutLicensesAction::Close;
                                }
                            });
                        });
                },
            );
        });

    if matches!(action, AboutLicensesAction::None)
        && !just_opened
        && primary_pressed
        && interact_pos.is_some_and(|p| !card_rect.contains(p))
    {
        return AboutLicensesAction::Close;
    }

    action
}
