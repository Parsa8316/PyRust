use crate::icons::close_icon_button;
use crate::theme::{DiscoveredFont, IdeTheme};
use crate::ui_kit::{danger_button, primary_button, subtle_button, subtle_button_sized};
use egui::{
    Align, Color32, FontId, Id, Key, Layout, Margin, Order, Pos2, Rect, RichText, Rounding, Sense,
    Stroke,
};
use ide_core::{
    AutoSaveMode, CustomFontInfo, CustomThemeFile, FileLabelDisplayMode, IconPackMeta, IdeSettings,
    LocaleTable, ThemeId, UiLanguage, WelcomeTabMode,
};
use std::path::PathBuf;

const HEADER_HEIGHT: f32 = 42.0;
const FOOTER_HEIGHT: f32 = 48.0;
const SIDEBAR_WIDTH: f32 = 190.0;
const DIVIDER_THICKNESS: f32 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsCategory {
    Appearance,
    Editor,
    PythonTools,
    LanguagePacks,
    Keymap,
}

impl SettingsCategory {
    const ALL: &[SettingsCategory] = &[
        Self::Appearance,
        Self::Editor,
        Self::PythonTools,
        Self::LanguagePacks,
        Self::Keymap,
    ];

    fn label<'a>(self, locale: &'a LocaleTable) -> &'a str {
        match self {
            Self::Appearance => locale.get("settings.cat.appearance"),
            Self::Editor => locale.get("settings.cat.editor"),
            Self::PythonTools => locale.get("settings.cat.python_tools"),
            Self::LanguagePacks => locale.get("settings.cat.language_packs"),
            Self::Keymap => locale.get("settings.cat.keymap"),
        }
    }
}

pub struct SettingsPacksView<'a> {
    pub custom_themes: &'a [CustomThemeFile],
    pub custom_fonts: &'a [CustomFontInfo],
    pub icon_packs: &'a [IconPackMeta],
    pub locale: &'a LocaleTable,
    pub persian_downloading: bool,
    pub persian_status: Option<&'a str>,
    pub pack_feedback: Option<(bool, &'a str)>,
}

pub struct SettingsModalState {
    pub original: IdeSettings,
    pub draft: IdeSettings,
    pub category: SettingsCategory,
    pub keymap_filter: String,
    pub confirm_reset: bool,
    just_opened: bool,
}

impl SettingsModalState {
    pub fn open(current: &IdeSettings) -> Self {
        Self::open_at_category(current, SettingsCategory::Appearance)
    }

    pub fn open_at_category(current: &IdeSettings, category: SettingsCategory) -> Self {
        Self {
            original: current.clone(),
            draft: current.clone(),
            category,
            keymap_filter: String::new(),
            confirm_reset: false,
            just_opened: true,
        }
    }
}

pub enum SettingsModalAction {
    None,
    LiveChanged,
    SaveAndClose,
    CancelRestore,
    BrowseDefaultProjectsDir,
    OpenConfigFolder,
    ImportTheme,
    ExportThemeTemplate,
    DeleteCustomTheme(String),
    ImportFont,
    DeleteCustomFont(String),
    ImportIconPackZip,
    ImportIconPackFolder,
    DeleteIconPack(String),
    DownloadPersianPack,
    OpenPacksFolder,
}

fn should_close_on_outside_click(
    just_opened: bool,
    popup_open: bool,
    primary_pressed: bool,
    interact_pos: Option<Pos2>,
    card_rect: Rect,
) -> bool {
    if just_opened || popup_open || !primary_pressed {
        return false;
    }
    interact_pos.is_some_and(|pos| !card_rect.contains(pos))
}

struct KeymapEntry {
    category: &'static str,
    action: &'static str,
    shortcut: &'static str,
}

const KEYMAP_ENTRIES: &[KeymapEntry] = &[
    KeymapEntry {
        category: "Navigation",
        action: "Go to File",
        shortcut: "Ctrl+P / Ctrl+Shift+N",
    },
    KeymapEntry {
        category: "Navigation",
        action: "Go to Workspace Symbol",
        shortcut: "Ctrl+Shift+O",
    },
    KeymapEntry {
        category: "Navigation",
        action: "File Structure",
        shortcut: "Ctrl+F12",
    },
    KeymapEntry {
        category: "Navigation",
        action: "Go to Line",
        shortcut: "Ctrl+G",
    },
    KeymapEntry {
        category: "Navigation",
        action: "Go to Definition",
        shortcut: "F12 / Ctrl+Click",
    },
    KeymapEntry {
        category: "Navigation",
        action: "Find in Files",
        shortcut: "Ctrl+Shift+F",
    },
    KeymapEntry {
        category: "Navigation",
        action: "Replace in Files",
        shortcut: "Ctrl+Shift+R",
    },
    KeymapEntry {
        category: "Editing",
        action: "Save Active File",
        shortcut: "Ctrl+S",
    },
    KeymapEntry {
        category: "Editing",
        action: "Find / Replace in File",
        shortcut: "Ctrl+F / Ctrl+H",
    },
    KeymapEntry {
        category: "Editing",
        action: "Trigger Autocomplete",
        shortcut: "Ctrl+Space",
    },
    KeymapEntry {
        category: "Editing",
        action: "Undo / Redo",
        shortcut: "Ctrl+Z / Ctrl+Y",
    },
    KeymapEntry {
        category: "Editing",
        action: "Duplicate Line / Selection",
        shortcut: "Ctrl+D",
    },
    KeymapEntry {
        category: "Editing",
        action: "Toggle Line Comment",
        shortcut: "Ctrl+/",
    },
    KeymapEntry {
        category: "Editing",
        action: "Move Line Up / Down",
        shortcut: "Alt+Shift+Up / Down",
    },
    KeymapEntry {
        category: "Editing",
        action: "Indent / Unindent",
        shortcut: "Tab / Shift+Tab",
    },
    KeymapEntry {
        category: "Editing",
        action: "Zoom Editor Font",
        shortcut: "Ctrl+Wheel / Ctrl++ / - / 0",
    },
    KeymapEntry {
        category: "Editing",
        action: "Fold Region at Cursor",
        shortcut: "Ctrl+Shift+[",
    },
    KeymapEntry {
        category: "Editing",
        action: "Unfold Region at Cursor",
        shortcut: "Ctrl+Shift+]",
    },
    KeymapEntry {
        category: "Editing",
        action: "Fold All Regions",
        shortcut: "Ctrl+Alt+[",
    },
    KeymapEntry {
        category: "Editing",
        action: "Unfold All Regions",
        shortcut: "Ctrl+Alt+]",
    },
    KeymapEntry {
        category: "Run & Debug",
        action: "Run Active File / Resume",
        shortcut: "F5",
    },
    KeymapEntry {
        category: "Run & Debug",
        action: "Debug Active Target",
        shortcut: "Shift+F9",
    },
    KeymapEntry {
        category: "Run & Debug",
        action: "Toggle Breakpoint",
        shortcut: "F9 / Click Gutter",
    },
    KeymapEntry {
        category: "Run & Debug",
        action: "Step Over / Step Into / Step Out",
        shortcut: "F8 / F7 / Shift+F8",
    },
    KeymapEntry {
        category: "Run & Debug",
        action: "Stop Debugger",
        shortcut: "Ctrl+F2",
    },
    KeymapEntry {
        category: "Run & Debug",
        action: "Run Notebook Cell",
        shortcut: "Shift+Enter",
    },
    KeymapEntry {
        category: "Panels & Windows",
        action: "Settings",
        shortcut: "Ctrl+,",
    },
    KeymapEntry {
        category: "Panels & Windows",
        action: "New Project Wizard",
        shortcut: "Ctrl+Alt+N",
    },
    KeymapEntry {
        category: "Panels & Windows",
        action: "Open Embedded Terminal",
        shortcut: "Alt+F12",
    },
    KeymapEntry {
        category: "Panels & Windows",
        action: "Toggle Bottom Panel",
        shortcut: "Ctrl+J",
    },
    KeymapEntry {
        category: "Panels & Windows",
        action: "Toggle Editor Panel",
        shortcut: "Ctrl+Shift+J",
    },
    KeymapEntry {
        category: "Panels & Windows",
        action: "Close Active Editor Tab",
        shortcut: "Ctrl+W",
    },
];

pub fn show_settings_modal(
    ctx: &egui::Context,
    state: &mut SettingsModalState,
    theme: &IdeTheme,
    available_fonts: &[DiscoveredFont],
    packs: &SettingsPacksView<'_>,
    config_dir: &PathBuf,
) -> SettingsModalAction {
    let locale = packs.locale;
    let screen_rect = ctx.screen_rect();
    let modal_w = (screen_rect.width() - 48.0_f32).clamp(560.0_f32, 820.0_f32);
    let modal_h = (screen_rect.height() - 48.0_f32).clamp(420.0_f32, 580.0_f32);
    let card_rect = Rect::from_center_size(screen_rect.center(), egui::vec2(modal_w, modal_h));

    let just_opened = state.just_opened;
    state.just_opened = false;

    let mut action = SettingsModalAction::None;
    let mut changed = false;

    let popup_open = ctx.memory(|m| m.any_popup_open());
    if !just_opened && !popup_open && ctx.input(|i| i.key_pressed(Key::Escape)) {
        return SettingsModalAction::CancelRestore;
    }

    let (primary_pressed, interact_pos) =
        ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.interact_pos()));

    // Single fullscreen Order::Foreground Area without move_to_top so ComboBox popups stay on top.
    egui::Area::new(Id::new("pyrust_settings_modal"))
        .order(Order::Foreground)
        .fixed_pos(screen_rect.min)
        .interactable(true)
        .show(ctx, |ui| {
            ui.set_min_size(screen_rect.size());
            ui.set_max_size(screen_rect.size());
            let backdrop_alpha = if theme.is_light { 110 } else { 145 };
            ui.painter().rect_filled(
                screen_rect,
                Rounding::ZERO,
                Color32::from_rgba_unmultiplied(0, 0, 0, backdrop_alpha),
            );
            ui.interact(
                screen_rect,
                Id::new("pyrust_settings_backdrop_sink"),
                Sense::click_and_drag(),
            );

            // Subtle shadow under modal card.
            ui.painter().rect_filled(
                card_rect.translate(egui::vec2(0.0_f32, 4.0_f32)),
                Rounding::same(8.0_f32),
                Color32::from_rgba_unmultiplied(0, 0, 0, if theme.is_light { 50 } else { 110 }),
            );
            ui.painter()
                .rect_filled(card_rect, Rounding::same(6.0_f32), theme.card_bg);
            ui.painter().rect_stroke(
                card_rect,
                Rounding::same(6.0_f32),
                Stroke::new(1.0_f32, theme.border),
            );

            let inner_rect = card_rect.shrink(1.0_f32);
            ui.allocate_new_ui(
                egui::UiBuilder::new()
                    .max_rect(inner_rect)
                    .layout(Layout::top_down(Align::Min)),
                |ui| {
                    ui.set_min_size(inner_rect.size());
                    ui.set_max_size(inner_rect.size());

                    // ── Top Header Bar ─────────────────────────────────────────────
                    let header_rect = Rect::from_min_size(
                        inner_rect.min,
                        egui::vec2(inner_rect.width(), HEADER_HEIGHT),
                    );
                    ui.allocate_new_ui(
                        egui::UiBuilder::new()
                            .max_rect(header_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                        |ui| {
                    egui::Frame::none()
                        .inner_margin(Margin::symmetric(14.0_f32, 0.0_f32))
                        .show(ui, |ui| {
                            ui.set_min_height(HEADER_HEIGHT);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(locale.get("settings.title"))
                                        .font(FontId::proportional(15.5_f32))
                                        .strong()
                                        .color(theme.text_primary),
                                );
                                ui.label(
                                    RichText::new("Ctrl+,")
                                        .small()
                                        .color(theme.text_muted),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if close_icon_button(ui, theme).clicked() {
                                        action = SettingsModalAction::CancelRestore;
                                    }
                                });
                            });
                        });
                    },
                );

                let div_y = inner_rect.top() + HEADER_HEIGHT;
                ui.painter().line_segment(
                    [
                        Pos2::new(inner_rect.left(), div_y),
                        Pos2::new(inner_rect.right(), div_y),
                    ],
                    Stroke::new(DIVIDER_THICKNESS, theme.divider),
                );

                // ── Middle 2-Column Body ───────────────────────────────────────
                let body_top = div_y + DIVIDER_THICKNESS;
                let body_h = (inner_rect.height() - HEADER_HEIGHT - FOOTER_HEIGHT - 2.0_f32)
                    .max(120.0_f32);
                let body_rect = Rect::from_min_size(
                    Pos2::new(inner_rect.left(), body_top),
                    egui::vec2(inner_rect.width(), body_h),
                );

                ui.allocate_new_ui(
                    egui::UiBuilder::new()
                        .max_rect(body_rect)
                        .layout(Layout::top_down(Align::Min)),
                    |ui| {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(0.0_f32, 0.0_f32);

                        // Left category sidebar
                        ui.allocate_ui_with_layout(
                            egui::vec2(SIDEBAR_WIDTH, body_h),
                            Layout::top_down(Align::Min),
                            |ui| {
                                egui::Frame::none()
                                    .fill(theme.panel_bg)
                                    .inner_margin(Margin::same(10.0_f32))
                                    .show(ui, |ui| {
                                        ui.set_min_size(egui::vec2(
                                            SIDEBAR_WIDTH - 20.0_f32,
                                            body_h - 20.0_f32,
                                        ));
                                        ui.set_max_width(SIDEBAR_WIDTH - 20.0_f32);
                                        for cat in SettingsCategory::ALL {
                                            let selected = state.category == *cat;
                                            let row_size =
                                                egui::vec2(ui.available_width(), 30.0_f32);
                                            let (row_rect, resp) =
                                                ui.allocate_exact_size(row_size, Sense::click());
                                            let bg = if selected {
                                                theme.selected_bg
                                            } else if resp.hovered() {
                                                theme.hover_bg
                                            } else {
                                                Color32::TRANSPARENT
                                            };
                                            ui.painter().rect_filled(
                                                row_rect,
                                                Rounding::same(4.0_f32),
                                                bg,
                                            );
                                            if selected {
                                                ui.painter().rect_stroke(
                                                    row_rect,
                                                    Rounding::same(4.0_f32),
                                                    Stroke::new(1.0_f32, theme.accent),
                                                );
                                            }
                                            ui.painter().text(
                                                Pos2::new(
                                                    row_rect.left() + 10.0_f32,
                                                    row_rect.center().y,
                                                ),
                                                egui::Align2::LEFT_CENTER,
                                                cat.label(locale),
                                                FontId::proportional(13.0_f32),
                                                if selected {
                                                    theme.text_primary
                                                } else {
                                                    theme.text_muted
                                                },
                                            );
                                            if resp.clicked() {
                                                state.category = *cat;
                                                state.confirm_reset = false;
                                            }
                                            ui.add_space(4.0_f32);
                                        }
                                    });
                            },
                        );

                        // Vertical divider
                        let (vdiv_rect, _) = ui.allocate_exact_size(
                            egui::vec2(DIVIDER_THICKNESS, body_h),
                            Sense::hover(),
                        );
                        ui.painter()
                            .rect_filled(vdiv_rect, Rounding::ZERO, theme.divider);

                        // Right form pane
                        let form_w =
                            (inner_rect.width() - SIDEBAR_WIDTH - DIVIDER_THICKNESS).max(200.0_f32);
                        ui.allocate_ui_with_layout(
                            egui::vec2(form_w, body_h),
                            Layout::top_down(Align::Min),
                            |ui| {
                                egui::Frame::none()
                                    .inner_margin(Margin::symmetric(18.0_f32, 14.0_f32))
                                    .show(ui, |ui| {
                                        ui.set_max_width(form_w - 36.0_f32);
                                        egui::ScrollArea::vertical()
                                            .id_salt("settings_form_scroll")
                                            .auto_shrink([false, false])
                                            .show(ui, |ui| {
                                                match state.category {
                                                    SettingsCategory::Appearance => {
                                                        let (c, act) = render_appearance_tab(
                                                            ui,
                                                            &mut state.draft,
                                                            theme,
                                                            available_fonts,
                                                            packs,
                                                        );
                                                        changed |= c;
                                                        if !matches!(act, SettingsModalAction::None)
                                                        {
                                                            action = act;
                                                        }
                                                    }
                                                    SettingsCategory::Editor => {
                                                        changed |= render_editor_tab(
                                                            ui,
                                                            &mut state.draft,
                                                            theme,
                                                        );
                                                    }
                                                    SettingsCategory::PythonTools => {
                                                        let (c, act) = render_python_tools_tab(
                                                            ui,
                                                            state,
                                                            theme,
                                                            config_dir,
                                                        );
                                                        changed |= c;
                                                        if !matches!(act, SettingsModalAction::None)
                                                        {
                                                            action = act;
                                                        }
                                                    }
                                                    SettingsCategory::LanguagePacks => {
                                                        let (c, act) = render_language_packs_tab(
                                                            ui,
                                                            &mut state.draft,
                                                            theme,
                                                            packs,
                                                        );
                                                        changed |= c;
                                                        if !matches!(act, SettingsModalAction::None)
                                                        {
                                                            action = act;
                                                        }
                                                    }
                                                    SettingsCategory::Keymap => {
                                                        render_keymap_tab(
                                                            ui,
                                                            &mut state.keymap_filter,
                                                            theme,
                                                        );
                                                    }
                                                }
                                            });
                                    });
                            },
                        );
                    });
                });

                // ── Bottom Footer Bar ──────────────────────────────────────────
                let footer_top = inner_rect.bottom() - FOOTER_HEIGHT;
                ui.painter().line_segment(
                    [
                        Pos2::new(inner_rect.left(), footer_top),
                        Pos2::new(inner_rect.right(), footer_top),
                    ],
                    Stroke::new(DIVIDER_THICKNESS, theme.divider),
                );
                let footer_rect = Rect::from_min_size(
                    Pos2::new(inner_rect.left(), footer_top + 1.0_f32),
                    egui::vec2(inner_rect.width(), FOOTER_HEIGHT - 1.0_f32),
                );
                ui.allocate_new_ui(
                    egui::UiBuilder::new()
                        .max_rect(footer_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                    egui::Frame::none()
                        .inner_margin(Margin::symmetric(14.0_f32, 0.0_f32))
                        .show(ui, |ui| {
                            ui.set_min_height(FOOTER_HEIGHT - 1.0_f32);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(locale.get("settings.preview_note"))
                                        .small()
                                        .color(theme.text_muted),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if primary_button(
                                        ui,
                                        theme,
                                        locale.get("settings.save_close"),
                                        true,
                                        egui::vec2(106.0_f32, 28.0_f32),
                                    )
                                    .clicked()
                                    {
                                        action = SettingsModalAction::SaveAndClose;
                                    }
                                    ui.add_space(6.0_f32);
                                    if subtle_button_sized(
                                        ui,
                                        theme,
                                        locale.get("settings.cancel"),
                                        true,
                                        egui::vec2(76.0_f32, 28.0_f32),
                                    )
                                    .clicked()
                                    {
                                        action = SettingsModalAction::CancelRestore;
                                    }
                                });
                            });
                        });
                });
            });
        });

    if matches!(action, SettingsModalAction::None)
        && should_close_on_outside_click(just_opened, popup_open, primary_pressed, interact_pos, card_rect)
    {
        return SettingsModalAction::CancelRestore;
    }

    if changed && matches!(action, SettingsModalAction::None) {
        return SettingsModalAction::LiveChanged;
    }
    action
}

fn render_section_heading(ui: &mut egui::Ui, title: &str, theme: &IdeTheme) {
    ui.label(
        RichText::new(title)
            .font(FontId::proportional(14.5_f32))
            .strong()
            .color(theme.text_primary),
    );
    ui.add_space(8.0_f32);
}

fn render_appearance_tab(
    ui: &mut egui::Ui,
    draft: &mut IdeSettings,
    theme: &IdeTheme,
    available_fonts: &[DiscoveredFont],
    packs: &SettingsPacksView<'_>,
) -> (bool, SettingsModalAction) {
    let mut changed = false;
    let mut action = SettingsModalAction::None;
    let locale = packs.locale;

    if let Some((ok, msg)) = packs.pack_feedback {
        let fg = if ok {
            Color32::from_rgb(106, 196, 120)
        } else {
            Color32::from_rgb(240, 118, 112)
        };
        ui.add(egui::Label::new(RichText::new(msg).small().color(fg)).wrap());
        ui.add_space(6.0_f32);
    }

    render_section_heading(ui, locale.get("settings.theme"), theme);

    let card_w = ((ui.available_width() - 16.0_f32) / 2.0_f32).max(175.0_f32);
    for pair in ThemeId::ALL.chunks(2) {
        ui.horizontal(|ui| {
            for &theme_id in pair {
                let preview = IdeTheme::from_id(theme_id);
                let selected = draft.custom_theme_name.is_none() && draft.theme == theme_id;
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(card_w, 50.0_f32), Sense::click());
                let bg = if selected {
                    theme.selected_bg
                } else if resp.hovered() {
                    theme.hover_bg
                } else {
                    theme.panel_bg
                };
                let stroke = if selected {
                    Stroke::new(1.5_f32, theme.accent)
                } else {
                    Stroke::new(1.0_f32, theme.border)
                };
                ui.painter().rect_filled(rect, Rounding::same(5.0_f32), bg);
                ui.painter().rect_stroke(rect, Rounding::same(5.0_f32), stroke);

                // Mini color swatches
                let sw_colors = [
                    preview.editor_bg,
                    preview.syn_keyword,
                    preview.syn_string,
                    preview.syn_function,
                ];
                let sw_y = rect.center().y;
                for (i, sw) in sw_colors.iter().enumerate() {
                    let sw_rect = Rect::from_center_size(
                        Pos2::new(rect.left() + 18.0_f32 + i as f32 * 14.0_f32, sw_y),
                        egui::vec2(11.0_f32, 18.0_f32),
                    );
                    ui.painter()
                        .rect_filled(sw_rect, Rounding::same(2.0_f32), *sw);
                    ui.painter().rect_stroke(
                        sw_rect,
                        Rounding::same(2.0_f32),
                        Stroke::new(0.6_f32, Color32::from_rgba_unmultiplied(128, 128, 128, 90)),
                    );
                }

                ui.painter().text(
                    Pos2::new(rect.left() + 74.0_f32, sw_y),
                    egui::Align2::LEFT_CENTER,
                    theme_id.display_name(),
                    FontId::proportional(13.0_f32),
                    theme.text_primary,
                );

                if resp.clicked() && (draft.custom_theme_name.is_some() || draft.theme != theme_id) {
                    draft.theme = theme_id;
                    draft.custom_theme_name = None;
                    changed = true;
                }
                ui.add_space(6.0_f32);
            }
        });
        ui.add_space(6.0_f32);
    }

    // Active / custom theme dropdown + import/export/delete controls
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0_f32;
        let selected_label = draft
            .custom_theme_name
            .as_deref()
            .map(|n| format!("{n} [Custom]"))
            .unwrap_or_else(|| draft.theme.display_name().to_owned());
        let prev_custom = draft.custom_theme_name.clone();
        let prev_builtin = draft.theme;
        egui::ComboBox::from_id_salt("settings_theme_combo")
            .selected_text(selected_label)
            .width(210.0_f32)
            .show_ui(ui, |ui| {
                for &tid in ThemeId::ALL {
                    let is_sel = draft.custom_theme_name.is_none() && draft.theme == tid;
                    if ui.selectable_label(is_sel, tid.display_name()).clicked() {
                        draft.theme = tid;
                        draft.custom_theme_name = None;
                    }
                }
                if !packs.custom_themes.is_empty() {
                    ui.separator();
                    for ct in packs.custom_themes {
                        let is_sel = draft.custom_theme_name.as_deref() == Some(ct.name.as_str());
                        if ui
                            .selectable_label(is_sel, format!("{} [Custom]", ct.name))
                            .clicked()
                        {
                            draft.custom_theme_name = Some(ct.name.clone());
                        }
                    }
                }
            });
        if draft.custom_theme_name != prev_custom || draft.theme != prev_builtin {
            changed = true;
        }
        if subtle_button(ui, theme, "Import Theme (.json)...").clicked() {
            action = SettingsModalAction::ImportTheme;
        }
        if subtle_button(ui, theme, "Export Template...").clicked() {
            action = SettingsModalAction::ExportThemeTemplate;
        }
        if let Some(ref ct_name) = draft.custom_theme_name {
            if danger_button(ui, theme, "Delete", true, egui::Vec2::ZERO).clicked() {
                action = SettingsModalAction::DeleteCustomTheme(ct_name.clone());
            }
        }
    });

    ui.add_space(10.0_f32);
    ui.separator();
    ui.add_space(10.0_f32);
    render_section_heading(ui, locale.get("settings.typography"), theme);

    ui.label(RichText::new("Editor coding font").color(theme.text_muted).small());
    let prev_font = draft.editor_font_family.clone();
    let custom_font_selected = packs
        .custom_fonts
        .iter()
        .find(|f| f.name == draft.editor_font_family || f.file_name == draft.editor_font_family)
        .map(|f| f.name.clone());
    let font_display = if let Some(ref cf) = custom_font_selected {
        format!("{cf} [Custom]")
    } else {
        draft.editor_font_family.clone()
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0_f32;
        egui::ComboBox::from_id_salt("settings_font_combo")
            .selected_text(font_display)
            .width(230.0_f32)
            .show_ui(ui, |ui| {
                ui.selectable_value(
                    &mut draft.editor_font_family,
                    "Auto".to_owned(),
                    "Auto (Best installed)",
                );
                for f in available_fonts {
                    ui.selectable_value(
                        &mut draft.editor_font_family,
                        f.display_name.clone(),
                        &f.display_name,
                    );
                }
                if !packs.custom_fonts.is_empty() {
                    ui.separator();
                    for cf in packs.custom_fonts {
                        ui.selectable_value(
                            &mut draft.editor_font_family,
                            cf.name.clone(),
                            format!("{} [Custom]", cf.name),
                        );
                    }
                }
                ui.separator();
                ui.selectable_value(
                    &mut draft.editor_font_family,
                    "Built-in".to_owned(),
                    "Built-in monospace",
                );
            });
        if subtle_button(ui, theme, "Import Font (.ttf/.otf)...").clicked() {
            action = SettingsModalAction::ImportFont;
        }
        if let Some(cf_name) = custom_font_selected {
            if danger_button(ui, theme, "Delete", true, egui::Vec2::ZERO).clicked() {
                action = SettingsModalAction::DeleteCustomFont(cf_name);
            }
        }
    });
    if draft.editor_font_family != prev_font {
        changed = true;
    }

    ui.add_space(10.0_f32);
    changed |= ui
        .add(
            egui::Slider::new(&mut draft.editor_font_size, 10.0_f32..=28.0_f32)
                .step_by(0.5)
                .text("Editor font size (px)"),
        )
        .changed();
    ui.add_space(6.0_f32);
    changed |= ui
        .add(
            egui::Slider::new(&mut draft.terminal_font_size, 10.0_f32..=24.0_f32)
                .step_by(0.5)
                .text("Terminal font size (px)"),
        )
        .changed();
    ui.add_space(6.0_f32);
    changed |= ui
        .add(
            egui::Slider::new(&mut draft.line_height_multiplier, 1.2_f32..=1.9_f32)
                .step_by(0.02)
                .text("Editor line height multiplier"),
        )
        .changed();

    ui.add_space(10.0_f32);
    ui.separator();
    ui.add_space(10.0_f32);
    render_section_heading(ui, locale.get("settings.icon_pack"), theme);

    let prev_pack = draft.icon_pack.clone();
    let active_pack_meta = packs
        .icon_packs
        .iter()
        .find(|p| p.name == draft.icon_pack);
    let pack_display = match active_pack_meta {
        Some(meta) => format!("{} ({} icons)", meta.name, meta.icon_count),
        None => "Built-in (Vector)".to_owned(),
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0_f32;
        egui::ComboBox::from_id_salt("settings_icon_pack_combo")
            .selected_text(pack_display)
            .width(220.0_f32)
            .show_ui(ui, |ui| {
                ui.selectable_value(
                    &mut draft.icon_pack,
                    "Built-in".to_owned(),
                    "Built-in (Vector)",
                );
                if !packs.icon_packs.is_empty() {
                    ui.separator();
                    for meta in packs.icon_packs {
                        ui.selectable_value(
                            &mut draft.icon_pack,
                            meta.name.clone(),
                            format!("{} ({} icons)", meta.name, meta.icon_count),
                        );
                    }
                }
            });
        if subtle_button(ui, theme, "Import Icon Pack (.zip)...").clicked() {
            action = SettingsModalAction::ImportIconPackZip;
        }
        if subtle_button(ui, theme, "Import Folder...").clicked() {
            action = SettingsModalAction::ImportIconPackFolder;
        }
        if let Some(meta) = active_pack_meta {
            if danger_button(ui, theme, "Delete", true, egui::Vec2::ZERO).clicked() {
                action = SettingsModalAction::DeleteIconPack(meta.name.clone());
            }
        }
    });
    if draft.icon_pack != prev_pack {
        changed = true;
    }
    if let Some(meta) = active_pack_meta {
        ui.add_space(3.0_f32);
        ui.add(
            egui::Label::new(
                RichText::new(format!("License: {}", meta.license))
                    .small()
                    .color(theme.text_muted),
            )
            .wrap(),
        );
    }

    ui.add_space(10.0_f32);
    ui.label(
        RichText::new("Project Tree File Badges")
            .color(theme.text_muted)
            .small(),
    );
    let prev_mode = draft.file_label_display;
    egui::ComboBox::from_id_salt("settings_file_label_display")
        .selected_text(draft.file_label_display.display_name())
        .width(240.0_f32)
        .show_ui(ui, |ui| {
            for &mode in FileLabelDisplayMode::ALL {
                ui.selectable_value(&mut draft.file_label_display, mode, mode.display_name());
            }
        });
    if draft.file_label_display != prev_mode {
        changed = true;
    }

    ui.add_space(10.0_f32);
    ui.label(
        RichText::new("Empty Editor / Welcome Tab")
            .color(theme.text_muted)
            .small(),
    );
    let prev_welcome = draft.welcome_tab_mode;
    egui::ComboBox::from_id_salt("settings_welcome_tab_mode")
        .selected_text(draft.welcome_tab_mode.display_name())
        .width(290.0_f32)
        .show_ui(ui, |ui| {
            for &mode in WelcomeTabMode::ALL {
                ui.selectable_value(&mut draft.welcome_tab_mode, mode, mode.display_name());
            }
        });
    if draft.welcome_tab_mode != prev_welcome {
        changed = true;
    }

    (changed, action)
}

fn render_language_packs_tab(
    ui: &mut egui::Ui,
    draft: &mut IdeSettings,
    theme: &IdeTheme,
    packs: &SettingsPacksView<'_>,
) -> (bool, SettingsModalAction) {
    let mut changed = false;
    let mut action = SettingsModalAction::None;
    let locale = packs.locale;

    if let Some((ok, msg)) = packs.pack_feedback {
        let fg = if ok {
            Color32::from_rgb(106, 196, 120)
        } else {
            Color32::from_rgb(240, 118, 112)
        };
        ui.add(egui::Label::new(RichText::new(msg).small().color(fg)).wrap());
        ui.add_space(6.0_f32);
    }

    render_section_heading(ui, locale.get("settings.language"), theme);
    let prev_lang = draft.ui_language;
    egui::ComboBox::from_id_salt("settings_ui_language_combo")
        .selected_text(draft.ui_language.display_name())
        .width(220.0_f32)
        .show_ui(ui, |ui| {
            for &lang in UiLanguage::ALL {
                ui.selectable_value(&mut draft.ui_language, lang, lang.display_name());
            }
        });
    if draft.ui_language != prev_lang {
        changed = true;
    }

    ui.add_space(8.0_f32);
    changed |= ui
        .checkbox(
            &mut draft.persian_font_enabled,
            "Enable Persian font fallback (Vazirmatn / OS fonts)",
        )
        .changed();

    if draft.ui_language == UiLanguage::Persian {
        ui.add_space(6.0_f32);
        ui.add(
            egui::Label::new(
                RichText::new(locale.get("settings.rtl_note"))
                    .small()
                    .color(Color32::from_rgb(236, 194, 106)),
            )
            .wrap(),
        );
    }

    ui.add_space(10.0_f32);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0_f32;
        let dl_label = if packs.persian_downloading {
            "Downloading Persian Pack..."
        } else {
            locale.get("settings.download_persian_pack")
        };
        if primary_button(
            ui,
            theme,
            dl_label,
            !packs.persian_downloading,
            egui::Vec2::ZERO,
        )
        .clicked()
        {
            action = SettingsModalAction::DownloadPersianPack;
        }
        if subtle_button(ui, theme, locale.get("settings.open_packs_folder")).clicked() {
            action = SettingsModalAction::OpenPacksFolder;
        }
    });
    if packs.persian_downloading {
        ui.add_space(4.0_f32);
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(
                RichText::new("Fetching Vazirmatn-Regular.ttf via system curl...")
                    .small()
                    .color(theme.text_muted),
            );
        });
    } else if let Some(status) = packs.persian_status {
        ui.add_space(4.0_f32);
        ui.add(
            egui::Label::new(RichText::new(status).small().color(theme.text_muted)).wrap(),
        );
    }

    ui.add_space(14.0_f32);
    ui.separator();
    ui.add_space(10.0_f32);
    render_section_heading(ui, "Installed User Packs", theme);

    ui.label(
        RichText::new(format!(
            "Custom Themes: {}  |  Custom Fonts: {}  |  Icon Packs: {}",
            packs.custom_themes.len(),
            packs.custom_fonts.len(),
            packs.icon_packs.len()
        ))
        .small()
        .color(theme.text_primary),
    );
    ui.add_space(8.0_f32);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0_f32;
        if subtle_button(ui, theme, "Import Theme (.json)...").clicked() {
            action = SettingsModalAction::ImportTheme;
        }
        if subtle_button(ui, theme, "Import Font (.ttf/.otf)...").clicked() {
            action = SettingsModalAction::ImportFont;
        }
        if subtle_button(ui, theme, "Import Icon Pack (.zip)...").clicked() {
            action = SettingsModalAction::ImportIconPackZip;
        }
        if subtle_button(ui, theme, "Import Folder...").clicked() {
            action = SettingsModalAction::ImportIconPackFolder;
        }
    });

    if !packs.icon_packs.is_empty() {
        ui.add_space(10.0_f32);
        for meta in packs.icon_packs {
            egui::Frame::none()
                .fill(theme.panel_bg)
                .stroke(Stroke::new(1.0_f32, theme.divider))
                .rounding(Rounding::same(5.0_f32))
                .inner_margin(Margin::same(8.0_f32))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(format!("{} ({} icons)", meta.name, meta.icon_count))
                            .small()
                            .strong()
                            .color(theme.text_primary),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(&meta.license)
                                .small()
                                .color(theme.text_muted),
                        )
                        .wrap(),
                    );
                });
            ui.add_space(4.0_f32);
        }
    }

    (changed, action)
}

fn render_editor_tab(
    ui: &mut egui::Ui,
    draft: &mut IdeSettings,
    theme: &IdeTheme,
) -> bool {
    let mut changed = false;
    render_section_heading(ui, "Editing Behavior", theme);

    ui.horizontal(|ui| {
        ui.label("Tab / indent width:");
        if ui.selectable_label(draft.tab_size == 2, "2 spaces").clicked() && draft.tab_size != 2 {
            draft.tab_size = 2;
            changed = true;
        }
        if ui.selectable_label(draft.tab_size == 4, "4 spaces").clicked() && draft.tab_size != 4 {
            draft.tab_size = 4;
            changed = true;
        }
    });
    ui.add_space(8.0_f32);
    changed |= ui
        .checkbox(&mut draft.auto_close_pairs, "Auto-close brackets and quotes")
        .changed();
    changed |= ui
        .checkbox(&mut draft.show_indent_guides, "Show indent guides")
        .changed();
    changed |= ui
        .checkbox(
            &mut draft.show_occurrence_highlights,
            "Highlight identifier occurrences under cursor",
        )
        .changed();
    changed |= ui
        .checkbox(
            &mut draft.show_gutter_git_diff,
            "Show Git diff markers in gutter",
        )
        .changed();
    changed |= ui
        .checkbox(&mut draft.show_code_folding, "Enable code folding")
        .changed();
    changed |= ui
        .checkbox(&mut draft.caret_blink, "Blink caret when focused")
        .changed();

    ui.add_space(12.0_f32);
    ui.separator();
    ui.add_space(10.0_f32);
    render_section_heading(ui, "Auto-Save & Formatting", theme);

    let mode_label = match draft.auto_save {
        AutoSaveMode::Off => "Off",
        AutoSaveMode::OnFocusLost => "On Focus Lost",
        AutoSaveMode::AfterDelay { .. } => "After Delay",
    };
    let prev_mode = draft.auto_save;
    egui::ComboBox::from_id_salt("settings_autosave_combo")
        .selected_text(mode_label)
        .width(200.0_f32)
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut draft.auto_save, AutoSaveMode::Off, "Off");
            ui.selectable_value(
                &mut draft.auto_save,
                AutoSaveMode::OnFocusLost,
                "On Focus Lost",
            );
            let current_delay = match draft.auto_save {
                AutoSaveMode::AfterDelay { delay_ms } => delay_ms,
                _ => 1500,
            };
            ui.selectable_value(
                &mut draft.auto_save,
                AutoSaveMode::AfterDelay {
                    delay_ms: current_delay,
                },
                "After Delay",
            );
        });
    if draft.auto_save != prev_mode {
        changed = true;
    }

    if let AutoSaveMode::AfterDelay { delay_ms } = &mut draft.auto_save {
        ui.add_space(6.0_f32);
        let mut ms = *delay_ms as f32;
        if ui
            .add(
                egui::Slider::new(&mut ms, 500.0_f32..=5000.0_f32)
                    .step_by(250.0)
                    .suffix(" ms")
                    .text("Auto-save delay"),
            )
            .changed()
        {
            *delay_ms = ms.round() as u64;
            changed = true;
        }
    }

    ui.add_space(8.0_f32);
    changed |= ui
        .checkbox(
            &mut draft.trim_trailing_whitespace_on_save,
            "Trim trailing whitespace on save",
        )
        .changed();
    changed |= ui
        .checkbox(
            &mut draft.ensure_final_newline_on_save,
            "Ensure single final newline on save",
        )
        .changed();

    ui.add_space(6.0_f32);
    ui.label(
        RichText::new("Zero-CPU note: After Delay schedules a repaint timer only while a saved file has unsaved edits.")
            .small()
            .color(theme.text_muted),
    );

    changed
}

fn render_python_tools_tab(
    ui: &mut egui::Ui,
    state: &mut SettingsModalState,
    theme: &IdeTheme,
    config_dir: &PathBuf,
) -> (bool, SettingsModalAction) {
    let mut changed = false;
    let mut action = SettingsModalAction::None;
    let draft = &mut state.draft;

    render_section_heading(ui, "Python & Tools", theme);

    ui.label(RichText::new("Preferred terminal shell").color(theme.text_muted).small());
    let prev_shell = draft.preferred_shell.clone();
    const SHELL_CHOICES: &[&str] = &["Auto", "PowerShell 7", "PowerShell", "CMD", "Bash", "Zsh"];
    egui::ComboBox::from_id_salt("settings_shell_combo")
        .selected_text(&draft.preferred_shell)
        .width(200.0_f32)
        .show_ui(ui, |ui| {
            for &choice in SHELL_CHOICES {
                ui.selectable_value(&mut draft.preferred_shell, choice.to_owned(), choice);
            }
        });
    if draft.preferred_shell != prev_shell {
        changed = true;
    }

    ui.add_space(8.0_f32);
    changed |= ui
        .checkbox(
            &mut draft.use_uv_when_available,
            "Prefer uv for virtual environments and packages when available",
        )
        .changed();
    changed |= ui
        .checkbox(
            &mut draft.debug_just_my_code,
            "Debug user code only (Just My Code)",
        )
        .changed();

    ui.add_space(12.0_f32);
    ui.separator();
    ui.add_space(10.0_f32);
    render_section_heading(ui, "Startup & Projects", theme);

    changed |= ui
        .checkbox(
            &mut draft.reopen_last_workspace,
            "Reopen last workspace on startup",
        )
        .changed();
    changed |= ui
        .checkbox(
            &mut draft.restore_open_tabs,
            "Restore open editor tabs on startup",
        )
        .changed();

    ui.add_space(8.0_f32);
    ui.label(RichText::new("Default projects folder").color(theme.text_muted).small());
    let mut dir_text = draft
        .default_projects_dir
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    ui.horizontal(|ui| {
        let field_w = (ui.available_width() - 148.0_f32).max(120.0_f32);
        let resp = ui.add(
            egui::TextEdit::singleline(&mut dir_text)
                .desired_width(field_w)
                .hint_text("Uses parent of current workspace"),
        );
        if resp.changed() {
            let trimmed = dir_text.trim();
            draft.default_projects_dir = if trimmed.is_empty() {
                None
            } else {
                Some(PathBuf::from(trimmed))
            };
            changed = true;
        }
        if subtle_button(ui, theme, "Browse...").clicked() {
            action = SettingsModalAction::BrowseDefaultProjectsDir;
        }
        if draft.default_projects_dir.is_some() && subtle_button(ui, theme, "Clear").clicked() {
            draft.default_projects_dir = None;
            changed = true;
        }
    });

    ui.add_space(14.0_f32);
    ui.separator();
    ui.add_space(10.0_f32);
    render_section_heading(ui, "Configuration Files", theme);

    ui.add(
        egui::Label::new(
            RichText::new(format!("Config folder: {}", config_dir.display()))
                .small()
                .color(theme.text_muted),
        )
        .wrap(),
    );
    ui.add_space(6.0_f32);
    ui.horizontal(|ui| {
        if subtle_button(ui, theme, "Open Config Folder").clicked() {
            action = SettingsModalAction::OpenConfigFolder;
        }
        ui.add_space(8.0_f32);
        if !state.confirm_reset {
            if danger_button(ui, theme, "Reset to Defaults", true, egui::Vec2::ZERO).clicked() {
                state.confirm_reset = true;
            }
        } else {
            ui.label(
                RichText::new("Reset all settings?")
                    .small()
                    .color(Color32::from_rgb(235, 168, 72)),
            );
            if danger_button(ui, theme, "Confirm Reset", true, egui::Vec2::ZERO).clicked() {
                state.draft = IdeSettings::default();
                state.confirm_reset = false;
                changed = true;
            }
            if subtle_button(ui, theme, "Cancel").clicked() {
                state.confirm_reset = false;
            }
        }
    });

    (changed, action)
}

fn render_keymap_tab(ui: &mut egui::Ui, filter: &mut String, theme: &IdeTheme) {
    render_section_heading(ui, "Keyboard Shortcuts", theme);
    ui.add(
        egui::TextEdit::singleline(filter)
            .desired_width(f32::INFINITY)
            .hint_text("Filter actions or shortcuts..."),
    );
    ui.add_space(10.0_f32);

    let needle = filter.trim().to_ascii_lowercase();
    let sections = ["Navigation", "Editing", "Run & Debug", "Panels & Windows"];
    let mut any_shown = false;

    for section in sections {
        let rows: Vec<&KeymapEntry> = KEYMAP_ENTRIES
            .iter()
            .filter(|e| e.category == section)
            .filter(|e| {
                needle.is_empty()
                    || e.action.to_ascii_lowercase().contains(&needle)
                    || e.shortcut.to_ascii_lowercase().contains(&needle)
                    || e.category.to_ascii_lowercase().contains(&needle)
            })
            .collect();
        if rows.is_empty() {
            continue;
        }
        any_shown = true;
        ui.label(
            RichText::new(section)
                .small()
                .strong()
                .color(theme.accent),
        );
        ui.add_space(4.0_f32);
        for entry in rows {
            let row_w = ui.available_width().max(240.0_f32);
            ui.allocate_ui_with_layout(
                egui::vec2(row_w, 22.0_f32),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(RichText::new(entry.action).color(theme.text_primary));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        egui::Frame::none()
                            .fill(theme.panel_bg)
                            .stroke(Stroke::new(1.0_f32, theme.border))
                            .rounding(Rounding::same(3.0_f32))
                            .inner_margin(Margin::symmetric(6.0_f32, 1.0_f32))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(entry.shortcut)
                                        .small()
                                        .monospace()
                                        .color(theme.text_muted),
                                );
                            });
                    });
                },
            );
            ui.add_space(2.0_f32);
        }
        ui.add_space(8.0_f32);
    }

    if !any_shown {
        ui.label(
            RichText::new("No shortcuts match the current filter.")
                .small()
                .color(theme.text_muted),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::should_close_on_outside_click;
    use egui::{Pos2, Rect};

    #[test]
    fn outside_click_guard_respects_opening_frame_and_popups() {
        let card = Rect::from_min_max(Pos2::new(100.0, 100.0), Pos2::new(600.0, 500.0));
        let outside = Some(Pos2::new(20.0, 20.0));
        let inside = Some(Pos2::new(250.0, 250.0));

        assert!(!should_close_on_outside_click(true, false, true, outside, card));
        assert!(!should_close_on_outside_click(false, true, true, outside, card));
        assert!(!should_close_on_outside_click(false, false, false, outside, card));
        assert!(!should_close_on_outside_click(false, false, true, inside, card));
        assert!(should_close_on_outside_click(false, false, true, outside, card));
    }
}
