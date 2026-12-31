use crate::icons::close_icon_button;
use crate::theme::{ui_font_size, IdeTheme};
use crate::ui_kit::{primary_button, segmented_tab, subtle_button, subtle_button_sized};
use crate::welcome_view::paint_pyrust_emblem;
use egui::{Align, Color32, FontId, Id, Key, Layout, Margin, Order, Rect, RichText, Rounding, Sense, Stroke};
use ide_core::{
    IconPackMeta, APP_NAME, APP_VERSION, AUTHOR_GITHUB_HANDLE, AUTHOR_GITHUB_URL, AUTHOR_NAME,
    COPY4AI_AUTHOR, COPY4AI_LICENSE_SUMMARY, COPY4AI_NAME, COPY4AI_URL, PROJECT_GITHUB_URL,
    PYREFLY_AUTHOR, PYREFLY_LICENSE_SUMMARY, PYREFLY_NAME, PYREFLY_REPO_URL, PYREFLY_URL,
};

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
    let ui_fs = ui_font_size(ctx);
    let modal_w = (screen.width() - 48.0_f32).clamp(400.0_f32, 560.0_f32);
    let modal_h = (screen.height() - 48.0_f32).clamp(290.0_f32, 410.0_f32);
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
                                        .font(FontId::proportional(ui_fs + 3.0_f32))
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
                                        .strong()
                                        .color(theme.accent),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(*desc)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AboutTab {
    AboutUs,
    Licenses,
}

pub struct AboutLicensesState {
    pub active_tab: AboutTab,
    just_opened: bool,
}

impl AboutLicensesState {
    pub fn open() -> Self {
        Self {
            active_tab: AboutTab::AboutUs,
            just_opened: true,
        }
    }
}

pub enum AboutLicensesAction {
    None,
    Close,
    OpenUrl(String),
    CheckForUpdates,
}

pub fn show_about_licenses_modal(
    ctx: &egui::Context,
    state: &mut AboutLicensesState,
    installed_packs: &[IconPackMeta],
    checking_updates: bool,
    theme: &IdeTheme,
) -> AboutLicensesAction {
    let screen = ctx.screen_rect();
    let ui_fs = ui_font_size(ctx);
    let modal_w = (screen.width() - 48.0_f32).clamp(480.0_f32, 700.0_f32);
    let modal_h = (screen.height() - 48.0_f32).clamp(380.0_f32, 560.0_f32);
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
                card_rect.translate(egui::vec2(0.0_f32, 6.0_f32)),
                Rounding::same(10.0_f32),
                Color32::from_rgba_unmultiplied(0, 0, 0, if theme.is_light { 45 } else { 115 }),
            );
            ui.painter()
                .rect_filled(card_rect, Rounding::same(8.0_f32), theme.card_bg);
            ui.painter().rect_stroke(
                card_rect,
                Rounding::same(8.0_f32),
                Stroke::new(1.0_f32, theme.border),
            );

            let inner = card_rect.shrink(1.0_f32);
            ui.allocate_new_ui(
                egui::UiBuilder::new()
                    .max_rect(inner)
                    .layout(Layout::top_down(Align::Min)),
                |ui| {
                    egui::Frame::none()
                        .inner_margin(Margin::symmetric(18.0_f32, 14.0_f32))
                        .show(ui, |ui| {
                            let content_w = (inner.width() - 36.0_f32).max(260.0_f32);
                            ui.set_max_width(content_w);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("About {APP_NAME}"))
                                        .font(FontId::proportional(ui_fs + 3.5_f32))
                                        .strong()
                                        .color(theme.text_primary),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if close_icon_button(ui, theme).clicked() {
                                        action = AboutLicensesAction::Close;
                                    }
                                });
                            });
                            ui.add_space(6.0_f32);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0_f32;
                                if segmented_tab(
                                    ui,
                                    theme,
                                    "About Us",
                                    state.active_tab == AboutTab::AboutUs,
                                )
                                .clicked()
                                {
                                    state.active_tab = AboutTab::AboutUs;
                                }
                                if segmented_tab(
                                    ui,
                                    theme,
                                    "Open-Source Licenses",
                                    state.active_tab == AboutTab::Licenses,
                                )
                                .clicked()
                                {
                                    state.active_tab = AboutTab::Licenses;
                                }
                            });
                            ui.separator();

                            let scroll_h = (inner.height() - 142.0_f32).max(140.0_f32);
                            egui::ScrollArea::vertical()
                                .id_salt(("about_modal_scroll", state.active_tab as u8))
                                .max_height(scroll_h)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.set_max_width(content_w - 8.0_f32);
                                    match state.active_tab {
                                        AboutTab::AboutUs => {
                                            ui.add_space(10.0_f32);
                                            ui.horizontal(|ui| {
                                                let (emblem_rect, _) = ui.allocate_exact_size(
                                                    egui::vec2(64.0_f32, 64.0_f32),
                                                    Sense::hover(),
                                                );
                                                paint_pyrust_emblem(ui.painter(), emblem_rect, theme);
                                                ui.add_space(12.0_f32);
                                                ui.vertical(|ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.label(
                                                            RichText::new(APP_NAME)
                                                                .font(FontId::proportional(
                                                                    ui_fs + 7.0_f32,
                                                                ))
                                                                .strong()
                                                                .color(theme.text_primary),
                                                        );
                                                        ui.add_space(4.0_f32);
                                                        egui::Frame::none()
                                                            .fill(theme.panel_bg)
                                                            .stroke(Stroke::new(
                                                                1.0_f32,
                                                                theme.border,
                                                            ))
                                                            .rounding(Rounding::same(5.0_f32))
                                                            .inner_margin(Margin::symmetric(
                                                                7.0_f32, 2.0_f32,
                                                            ))
                                                            .show(ui, |ui| {
                                                                ui.label(
                                                                    RichText::new(format!(
                                                                        "v{APP_VERSION}"
                                                                    ))
                                                                    .font(FontId::monospace(
                                                                        (ui_fs - 1.5_f32)
                                                                            .max(11.0_f32),
                                                                    ))
                                                                    .color(theme.accent),
                                                                );
                                                            });
                                                    });
                                                    ui.add_space(3.0_f32);
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(
                                                                "Lightweight, native Rust Python IDE built for speed, low memory, and zero idle CPU.",
                                                            )
                                                            .color(theme.text_muted),
                                                        )
                                                        .wrap(),
                                                    );
                                                });
                                            });

                                            ui.add_space(16.0_f32);
                                            let card_fill = if theme.is_light {
                                                Color32::from_rgba_unmultiplied(24, 32, 48, 6)
                                            } else {
                                                Color32::from_rgba_unmultiplied(255, 255, 255, 6)
                                            };
                                            egui::Frame::none()
                                                .fill(card_fill)
                                                .stroke(Stroke::new(1.0_f32, theme.border))
                                                .rounding(Rounding::same(8.0_f32))
                                                .inner_margin(Margin::same(14.0_f32))
                                                .show(ui, |ui| {
                                                    ui.set_width(
                                                        (content_w - 38.0_f32).max(200.0_f32),
                                                    );
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "Created by {AUTHOR_NAME} (@{AUTHOR_GITHUB_HANDLE})"
                                                        ))
                                                        .font(FontId::proportional(
                                                            ui_fs + 0.5_f32,
                                                        ))
                                                        .strong()
                                                        .color(theme.text_primary),
                                                    );
                                                    ui.add_space(6.0_f32);
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(
                                                                "Thank you for using PyRust IDE! Follow development, share feedback or bug reports, and support the project by starring PyRust on GitHub.",
                                                            )
                                                            .color(theme.text_muted),
                                                        )
                                                        .wrap(),
                                                    );
                                                    ui.add_space(10.0_f32);
                                                    ui.label(
                                                        RichText::new(PROJECT_GITHUB_URL)
                                                            .font(FontId::monospace(
                                                                (ui_fs - 1.0_f32).max(11.5_f32),
                                                            ))
                                                            .color(theme.accent),
                                                    );
                                                });

                                            ui.add_space(16.0_f32);
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing =
                                                    egui::vec2(8.0_f32, 8.0_f32);
                                                if primary_button(
                                                    ui,
                                                    theme,
                                                    "Star PyRust on GitHub",
                                                    true,
                                                    egui::vec2(0.0_f32, 30.0_f32),
                                                )
                                                .clicked()
                                                {
                                                    action = AboutLicensesAction::OpenUrl(
                                                        PROJECT_GITHUB_URL.to_owned(),
                                                    );
                                                }
                                                if subtle_button(
                                                    ui,
                                                    theme,
                                                    format!(
                                                        "Author's GitHub (@{AUTHOR_GITHUB_HANDLE})"
                                                    ),
                                                )
                                                .clicked()
                                                {
                                                    action = AboutLicensesAction::OpenUrl(
                                                        AUTHOR_GITHUB_URL.to_owned(),
                                                    );
                                                }
                                                let upd_label = if checking_updates {
                                                    "Checking..."
                                                } else {
                                                    "Check for Updates"
                                                };
                                                if subtle_button_sized(
                                                    ui,
                                                    theme,
                                                    upd_label,
                                                    !checking_updates,
                                                    egui::Vec2::ZERO,
                                                )
                                                .clicked()
                                                {
                                                    action = AboutLicensesAction::CheckForUpdates;
                                                }
                                            });
                                        }
                                        AboutTab::Licenses => {
                                            ui.add_space(6.0_f32);
                                            ui.label(
                                                RichText::new(format!(
                                                    "{APP_NAME} v{APP_VERSION}"
                                                ))
                                                .strong()
                                                .color(theme.text_primary),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(
                                                        "Native Rust Python IDE built with eframe/egui, tree-sitter, ropey, gix, ripgrep crates, portable-pty, zip, and resvg.",
                                                    )
                                                    .color(theme.text_muted),
                                                )
                                                .wrap(),
                                            );
                                            ui.add_space(10.0_f32);

                                            ui.label(
                                                RichText::new("Core Open-Source Components")
                                                    .strong()
                                                    .color(theme.accent),
                                            );
                                            ui.add_space(3.0_f32);
                                            for line in [
                                                "egui / eframe 0.29 (MIT OR Apache-2.0)  |  egui_dock 0.14 (MIT)",
                                                "tree-sitter 0.24 / tree-sitter-python 0.23 (MIT)",
                                                "resvg 0.45 / usvg / tiny-skia (Apache-2.0 OR MIT)",
                                                "zip 9.10 pure-Rust deflate (MIT)",
                                                "Vazirmatn Font (optional download): SIL OFL 1.1 - Saber Rastikerdar",
                                            ] {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(line)
                                                            .color(theme.text_primary),
                                                    )
                                                    .wrap(),
                                                );
                                            }

                                            ui.add_space(12.0_f32);
                                            ui.label(
                                                RichText::new("Feature Acknowledgements")
                                                    .strong()
                                                    .color(theme.accent),
                                            );
                                            ui.add_space(3.0_f32);
                                            egui::Frame::none()
                                                .fill(theme.panel_bg)
                                                .stroke(Stroke::new(1.0_f32, theme.divider))
                                                .rounding(Rounding::same(5.0_f32))
                                                .inner_margin(Margin::same(10.0_f32))
                                                .show(ui, |ui| {
                                                    ui.set_width(
                                                        (content_w - 28.0_f32).max(160.0_f32),
                                                    );
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "{COPY4AI_NAME} — by {COPY4AI_AUTHOR}"
                                                        ))
                                                        .strong()
                                                        .color(theme.text_primary),
                                                    );
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(format!(
                                                                "Workflow inspiration for PyRust's clean-room native Rust \"Copy for AI\" command. Original project license: {COPY4AI_LICENSE_SUMMARY}. No GPL source code is copied."
                                                            ))
                                                            .color(theme.text_muted),
                                                        )
                                                        .wrap(),
                                                    );
                                                    ui.add_space(4.0_f32);
                                                    if ui
                                                        .link(
                                                            RichText::new(COPY4AI_URL)
                                                                .font(FontId::monospace(
                                                                    (ui_fs - 1.0_f32).max(11.5_f32),
                                                                ))
                                                                .color(theme.accent),
                                                        )
                                                        .clicked()
                                                    {
                                                        action = AboutLicensesAction::OpenUrl(
                                                            COPY4AI_URL.to_owned(),
                                                        );
                                                    }
                                                });

                                            ui.add_space(6.0_f32);
                                            egui::Frame::none()
                                                .fill(theme.panel_bg)
                                                .stroke(Stroke::new(1.0_f32, theme.divider))
                                                .rounding(Rounding::same(5.0_f32))
                                                .inner_margin(Margin::same(10.0_f32))
                                                .show(ui, |ui| {
                                                    ui.set_width(
                                                        (content_w - 28.0_f32).max(160.0_f32),
                                                    );
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "{PYREFLY_NAME} — by {PYREFLY_AUTHOR}"
                                                        ))
                                                        .strong()
                                                        .color(theme.text_primary),
                                                    );
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(format!(
                                                                "Optional auto-detected external Python LSP backend (type checking, completions, diagnostics, Go to Definition). License: {PYREFLY_LICENSE_SUMMARY}. Not bundled; falls back to built-in ide-python."
                                                            ))
                                                            .color(theme.text_muted),
                                                        )
                                                        .wrap(),
                                                    );
                                                    ui.add_space(4.0_f32);
                                                    ui.horizontal_wrapped(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 12.0_f32;
                                                        if ui
                                                            .link(
                                                                RichText::new(PYREFLY_URL)
                                                                    .font(FontId::monospace(
                                                                        (ui_fs - 1.0_f32)
                                                                            .max(11.5_f32),
                                                                    ))
                                                                    .color(theme.accent),
                                                            )
                                                            .clicked()
                                                        {
                                                            action = AboutLicensesAction::OpenUrl(
                                                                PYREFLY_URL.to_owned(),
                                                            );
                                                        }
                                                        if ui
                                                            .link(
                                                                RichText::new(PYREFLY_REPO_URL)
                                                                    .font(FontId::monospace(
                                                                        (ui_fs - 1.0_f32)
                                                                            .max(11.5_f32),
                                                                    ))
                                                                    .color(theme.accent),
                                                            )
                                                            .clicked()
                                                        {
                                                            action = AboutLicensesAction::OpenUrl(
                                                                PYREFLY_REPO_URL.to_owned(),
                                                            );
                                                        }
                                                    });
                                                });

                                            ui.add_space(12.0_f32);
                                            ui.label(
                                                RichText::new("Imported Icon Packs")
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
                                                        .color(theme.text_muted),
                                                    )
                                                    .wrap(),
                                                );
                                                ui.add_space(4.0_f32);
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(
                                                            "Tip: Import vscode-icons-master.zip in Settings -> Appearance & Theme. Attribution for vscode-icons: CC BY-SA 4.0 (icons) / MIT (code) - Copyright The vscode-icons Contributors.",
                                                        )
                                                        .font(FontId::proportional(
                                                            (ui_fs - 1.0_f32).max(11.5_f32),
                                                        ))
                                                        .color(theme.text_muted),
                                                    )
                                                    .wrap(),
                                                );
                                            } else {
                                                for pack in installed_packs {
                                                    egui::Frame::none()
                                                        .fill(theme.panel_bg)
                                                        .stroke(Stroke::new(
                                                            1.0_f32,
                                                            theme.divider,
                                                        ))
                                                        .rounding(Rounding::same(5.0_f32))
                                                        .inner_margin(Margin::same(10.0_f32))
                                                        .show(ui, |ui| {
                                                            ui.set_width(
                                                                (content_w - 28.0_f32)
                                                                    .max(160.0_f32),
                                                            );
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
                                                                        .color(theme.text_muted),
                                                                )
                                                                .wrap(),
                                                            );
                                                            if !pack.source_url.is_empty() {
                                                                ui.add(
                                                                    egui::Label::new(
                                                                        RichText::new(
                                                                            &pack.source_url,
                                                                        )
                                                                        .font(FontId::monospace(
                                                                            (ui_fs - 1.0_f32)
                                                                                .max(11.5_f32),
                                                                        ))
                                                                        .color(theme.accent),
                                                                    )
                                                                    .wrap(),
                                                                );
                                                            }
                                                            if let Some(ref preview) =
                                                                pack.license_text_preview
                                                            {
                                                                ui.add_space(4.0_f32);
                                                                ui.collapsing(
                                                                    "View LICENSE text",
                                                                    |ui| {
                                                                        ui.add(
                                                                            egui::Label::new(
                                                                                RichText::new(
                                                                                    preview,
                                                                                )
                                                                                .font(
                                                                                    FontId::monospace(
                                                                                        (ui_fs
                                                                                            - 1.5_f32)
                                                                                            .max(11.0_f32),
                                                                                    ),
                                                                                )
                                                                                .color(
                                                                                    theme.text_muted,
                                                                                ),
                                                                            )
                                                                            .wrap(),
                                                                        );
                                                                    },
                                                                );
                                                            }
                                                        });
                                                    ui.add_space(6.0_f32);
                                                }
                                            }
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
