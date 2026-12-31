use crate::icons::close_icon_button;
use crate::theme::{ui_font_size, DiscoveredFont, IdeTheme};
use crate::ui_kit::{danger_button, primary_button, subtle_button, subtle_button_sized};
use egui::{
    Align, Color32, CursorIcon, FontId, Id, Key, Layout, Margin, Order, Pos2, Rect, RichText,
    Rounding, Sense, Stroke,
};
use ide_core::{
    AutoSaveMode, CustomFontInfo, CustomThemeFile, FileLabelDisplayMode, IconPackMeta, IdeSettings,
    LocaleTable, NotificationAutoDismiss, PyreflyStatus, ThemeId, UiLanguage, WelcomeTabMode,
    MAX_SCROLL_SPEED, MIN_SCROLL_SPEED, PYREFLY_URL,
};
use std::path::PathBuf;

const HEADER_HEIGHT: f32 = 46.0;
const FOOTER_HEIGHT: f32 = 52.0;
const SIDEBAR_WIDTH: f32 = 185.0;
const DIVIDER_THICKNESS: f32 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsCategory {
    Appearance,
    Editor,
    PythonTools,
    LanguagePacks,
    Notifications,
    Keymap,
}

impl SettingsCategory {
    const ALL: &[SettingsCategory] = &[
        Self::Appearance,
        Self::Editor,
        Self::PythonTools,
        Self::LanguagePacks,
        Self::Notifications,
        Self::Keymap,
    ];

    fn label<'a>(self, locale: &'a LocaleTable) -> &'a str {
        match self {
            Self::Appearance => locale.get("settings.cat.appearance"),
            Self::Editor => locale.get("settings.cat.editor"),
            Self::PythonTools => locale.get("settings.cat.python_tools"),
            Self::LanguagePacks => locale.get("settings.cat.language_packs"),
            Self::Notifications => locale.get("settings.cat.notifications"),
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
    pub checking_updates: bool,
    pub pyrefly_status: &'a PyreflyStatus,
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
    BrowsePyreflyPath,
    OpenUrl(String),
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
    CheckForUpdates,
    PreviewNotification,
    OpenAbout,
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
    KeymapEntry { category: "Navigation", action: "Go to File", shortcut: "Ctrl+P / Ctrl+Shift+N" },
    KeymapEntry { category: "Navigation", action: "Go to Workspace Symbol", shortcut: "Ctrl+Shift+O" },
    KeymapEntry { category: "Navigation", action: "File Structure", shortcut: "Ctrl+F12" },
    KeymapEntry { category: "Navigation", action: "Go to Line", shortcut: "Ctrl+G" },
    KeymapEntry { category: "Navigation", action: "Go to Definition", shortcut: "F12 / Ctrl+Click" },
    KeymapEntry { category: "Navigation", action: "Find in Files", shortcut: "Ctrl+Shift+F" },
    KeymapEntry { category: "Navigation", action: "Replace in Files", shortcut: "Ctrl+Shift+R" },
    KeymapEntry { category: "Editing", action: "Save Active File", shortcut: "Ctrl+S" },
    KeymapEntry { category: "Editing", action: "Find / Replace in File", shortcut: "Ctrl+F / Ctrl+H" },
    KeymapEntry { category: "Editing", action: "Trigger Autocomplete", shortcut: "Ctrl+Space" },
    KeymapEntry { category: "Editing", action: "Undo / Redo", shortcut: "Ctrl+Z / Ctrl+Y" },
    KeymapEntry { category: "Editing", action: "Duplicate Line / Selection", shortcut: "Ctrl+D" },
    KeymapEntry { category: "Editing", action: "Toggle Line Comment", shortcut: "Ctrl+/" },
    KeymapEntry { category: "Editing", action: "Move Line Up / Down", shortcut: "Alt+Shift+Up / Down" },
    KeymapEntry { category: "Editing", action: "Indent / Unindent", shortcut: "Tab / Shift+Tab" },
    KeymapEntry { category: "Editing", action: "Zoom Editor Font", shortcut: "Ctrl+Wheel / Ctrl++ / - / 0" },
    KeymapEntry { category: "Editing", action: "Fold Region at Cursor", shortcut: "Ctrl+Shift+[" },
    KeymapEntry { category: "Editing", action: "Unfold Region at Cursor", shortcut: "Ctrl+Shift+]" },
    KeymapEntry { category: "Editing", action: "Fold All Regions", shortcut: "Ctrl+Alt+[" },
    KeymapEntry { category: "Editing", action: "Unfold All Regions", shortcut: "Ctrl+Alt+]" },
    KeymapEntry { category: "Run & Debug", action: "Run Active File / Resume", shortcut: "F5" },
    KeymapEntry { category: "Run & Debug", action: "Debug Active Target", shortcut: "Shift+F9" },
    KeymapEntry { category: "Run & Debug", action: "Toggle Breakpoint", shortcut: "F9 / Click Gutter" },
    KeymapEntry { category: "Run & Debug", action: "Step Over / Step Into / Step Out", shortcut: "F8 / F7 / Shift+F8" },
    KeymapEntry { category: "Run & Debug", action: "Stop Debugger", shortcut: "Ctrl+F2" },
    KeymapEntry { category: "Run & Debug", action: "Run Notebook Cell", shortcut: "Shift+Enter" },
    KeymapEntry { category: "Panels & Windows", action: "Settings", shortcut: "Ctrl+," },
    KeymapEntry { category: "Panels & Windows", action: "New Project Wizard", shortcut: "Ctrl+Alt+N" },
    KeymapEntry { category: "Panels & Windows", action: "Open Embedded Terminal", shortcut: "Alt+F12" },
    KeymapEntry { category: "Panels & Windows", action: "Toggle Bottom Panel", shortcut: "Ctrl+J" },
    KeymapEntry { category: "Panels & Windows", action: "Toggle Editor Panel", shortcut: "Ctrl+Shift+J" },
    KeymapEntry { category: "Panels & Windows", action: "Close Active Editor Tab", shortcut: "Ctrl+W" },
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
    let ui_fs = ui_font_size(ctx);
    let screen_rect = ctx.screen_rect();
    let modal_w = (screen_rect.width() - 64.0_f32).clamp(680.0_f32, 880.0_f32);
    let modal_h = (screen_rect.height() - 64.0_f32).clamp(480.0_f32, 640.0_f32);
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
            let backdrop_alpha = if theme.is_light { 105 } else { 150 };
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

            ui.painter().rect_filled(
                card_rect.translate(egui::vec2(0.0_f32, 6.0_f32)),
                Rounding::same(10.0_f32),
                Color32::from_rgba_unmultiplied(0, 0, 0, if theme.is_light { 45 } else { 120 }),
            );
            ui.painter()
                .rect_filled(card_rect, Rounding::same(8.0_f32), theme.card_bg);
            ui.painter().rect_stroke(
                card_rect,
                Rounding::same(8.0_f32),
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

                    // Top Header Bar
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
                                .inner_margin(Margin::symmetric(18.0_f32, 0.0_f32))
                                .show(ui, |ui| {
                                    ui.set_min_height(HEADER_HEIGHT);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(locale.get("settings.title"))
                                                .font(FontId::proportional(ui_fs + 4.0_f32))
                                                .strong()
                                                .color(theme.text_primary),
                                        );
                                        ui.add_space(4.0_f32);
                                        egui::Frame::none()
                                            .fill(theme.panel_bg)
                                            .stroke(Stroke::new(1.0_f32, theme.divider))
                                            .rounding(Rounding::same(4.0_f32))
                                            .inner_margin(Margin::symmetric(6.0_f32, 1.5_f32))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new("Ctrl+,")
                                                        .font(FontId::monospace(
                                                            (ui_fs - 2.0_f32).max(11.0_f32),
                                                        ))
                                                        .color(theme.text_muted),
                                                );
                                            });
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

                    // Middle 2-Column Body
                    let body_top = div_y + DIVIDER_THICKNESS;
                    let body_h = (inner_rect.height() - HEADER_HEIGHT - FOOTER_HEIGHT - 2.0_f32)
                        .max(180.0_f32);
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

                                // Left Sidebar with pill items & left accent bar
                                ui.allocate_ui_with_layout(
                                    egui::vec2(SIDEBAR_WIDTH, body_h),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        egui::Frame::none()
                                            .fill(theme.panel_bg)
                                            .inner_margin(Margin::symmetric(10.0_f32, 12.0_f32))
                                            .show(ui, |ui| {
                                                ui.set_min_size(egui::vec2(
                                                    SIDEBAR_WIDTH - 20.0_f32,
                                                    body_h - 24.0_f32,
                                                ));
                                                ui.set_max_width(SIDEBAR_WIDTH - 20.0_f32);
                                                for cat in SettingsCategory::ALL {
                                                    let selected = state.category == *cat;
                                                    let row_h = (ui_fs + 18.0_f32).max(32.0_f32);
                                                    let row_size =
                                                        egui::vec2(ui.available_width(), row_h);
                                                    let (row_rect, resp) =
                                                        ui.allocate_exact_size(row_size, Sense::click());
                                                    let resp = if resp.hovered() {
                                                        resp.on_hover_cursor(CursorIcon::PointingHand)
                                                    } else {
                                                        resp
                                                    };
                                                    let bg = if selected {
                                                        if theme.is_light {
                                                            Color32::from_rgba_unmultiplied(
                                                                theme.accent.r(),
                                                                theme.accent.g(),
                                                                theme.accent.b(),
                                                                28,
                                                            )
                                                        } else {
                                                            Color32::from_rgba_unmultiplied(
                                                                theme.accent.r(),
                                                                theme.accent.g(),
                                                                theme.accent.b(),
                                                                42,
                                                            )
                                                        }
                                                    } else if resp.hovered() {
                                                        theme.hover_bg
                                                    } else {
                                                        Color32::TRANSPARENT
                                                    };
                                                    ui.painter().rect_filled(
                                                        row_rect,
                                                        Rounding::same(6.0_f32),
                                                        bg,
                                                    );
                                                    if selected {
                                                        let bar = Rect::from_min_max(
                                                            Pos2::new(
                                                                row_rect.left() + 2.0_f32,
                                                                row_rect.top() + 7.0_f32,
                                                            ),
                                                            Pos2::new(
                                                                row_rect.left() + 5.0_f32,
                                                                row_rect.bottom() - 7.0_f32,
                                                            ),
                                                        );
                                                        ui.painter().rect_filled(
                                                            bar,
                                                            Rounding::same(2.0_f32),
                                                            theme.accent,
                                                        );
                                                    }
                                                    ui.painter().text(
                                                        Pos2::new(
                                                            row_rect.left() + 14.0_f32,
                                                            row_rect.center().y,
                                                        ),
                                                        egui::Align2::LEFT_CENTER,
                                                        cat.label(locale),
                                                        FontId::proportional(
                                                            (ui_fs - 0.5_f32).max(12.0_f32),
                                                        ),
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
                                                    ui.add_space(6.0_f32);
                                                }
                                                ui.with_layout(
                                                    Layout::bottom_up(Align::Min),
                                                    |ui| {
                                                        if subtle_button_sized(
                                                            ui,
                                                            theme,
                                                            locale.get("settings.about_btn"),
                                                            true,
                                                            egui::vec2(ui.available_width(), 28.0_f32),
                                                        )
                                                        .clicked()
                                                        {
                                                            action = SettingsModalAction::OpenAbout;
                                                        }
                                                    },
                                                );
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

                                // Right Form Pane
                                let form_w =
                                    (inner_rect.width() - SIDEBAR_WIDTH - DIVIDER_THICKNESS)
                                        .max(300.0_f32);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(form_w, body_h),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        egui::Frame::none()
                                            .inner_margin(Margin::symmetric(20.0_f32, 16.0_f32))
                                            .show(ui, |ui| {
                                                let inner_w = (form_w - 40.0_f32).max(240.0_f32);
                                                ui.set_max_width(inner_w);
                                                egui::ScrollArea::vertical()
                                                    .id_salt("settings_form_scroll")
                                                    .auto_shrink([false, false])
                                                    .show(ui, |ui| {
                                                        ui.set_max_width(inner_w - 8.0_f32);
                                                        match state.category {
                                                            SettingsCategory::Appearance => {
                                                                let (c, act) = render_appearance_tab(
                                                                    ui,
                                                                    &mut state.draft,
                                                                    theme,
                                                                    ui_fs,
                                                                    available_fonts,
                                                                    packs,
                                                                );
                                                                changed |= c;
                                                                if !matches!(
                                                                    act,
                                                                    SettingsModalAction::None
                                                                ) {
                                                                    action = act;
                                                                }
                                                            }
                                                            SettingsCategory::Editor => {
                                                                changed |= render_editor_tab(
                                                                    ui,
                                                                    &mut state.draft,
                                                                    theme,
                                                                    ui_fs,
                                                                    locale,
                                                                );
                                                            }
                                                            SettingsCategory::PythonTools => {
                                                                let (c, act) =
                                                                    render_python_tools_tab(
                                                                        ui,
                                                                        state,
                                                                        theme,
                                                                        ui_fs,
                                                                        config_dir,
                                                                        packs,
                                                                    );
                                                                changed |= c;
                                                                if !matches!(
                                                                    act,
                                                                    SettingsModalAction::None
                                                                ) {
                                                                    action = act;
                                                                }
                                                            }
                                                            SettingsCategory::LanguagePacks => {
                                                                let (c, act) =
                                                                    render_language_packs_tab(
                                                                        ui,
                                                                        &mut state.draft,
                                                                        theme,
                                                                        ui_fs,
                                                                        packs,
                                                                    );
                                                                changed |= c;
                                                                if !matches!(
                                                                    act,
                                                                    SettingsModalAction::None
                                                                ) {
                                                                    action = act;
                                                                }
                                                            }
                                                            SettingsCategory::Notifications => {
                                                                let (c, act) =
                                                                    render_notifications_tab(
                                                                        ui,
                                                                        &mut state.draft,
                                                                        theme,
                                                                        ui_fs,
                                                                        locale,
                                                                        packs.checking_updates,
                                                                    );
                                                                changed |= c;
                                                                if !matches!(
                                                                    act,
                                                                    SettingsModalAction::None
                                                                ) {
                                                                    action = act;
                                                                }
                                                            }
                                                            SettingsCategory::Keymap => {
                                                                render_keymap_tab(
                                                                    ui,
                                                                    &mut state.keymap_filter,
                                                                    theme,
                                                                    ui_fs,
                                                                );
                                                            }
                                                        }
                                                        ui.add_space(6.0_f32);
                                                    });
                                            });
                                    },
                                );
                            });
                        },
                    );

                    // Bottom Footer Bar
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
                                .inner_margin(Margin::symmetric(18.0_f32, 0.0_f32))
                                .show(ui, |ui| {
                                    ui.set_min_height(FOOTER_HEIGHT - 1.0_f32);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(locale.get("settings.preview_note"))
                                                .font(FontId::proportional(
                                                    (ui_fs - 1.0_f32).max(11.5_f32),
                                                ))
                                                .color(theme.text_muted),
                                        );
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if primary_button(
                                                ui,
                                                theme,
                                                locale.get("settings.save_close"),
                                                true,
                                                egui::vec2(114.0_f32, 30.0_f32),
                                            )
                                            .clicked()
                                            {
                                                action = SettingsModalAction::SaveAndClose;
                                            }
                                            ui.add_space(8.0_f32);
                                            if subtle_button_sized(
                                                ui,
                                                theme,
                                                locale.get("settings.cancel"),
                                                true,
                                                egui::vec2(82.0_f32, 30.0_f32),
                                            )
                                            .clicked()
                                            {
                                                action = SettingsModalAction::CancelRestore;
                                            }
                                        });
                                    });
                                });
                        },
                    );
                },
            );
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

// ============================================================================
// Reusable Grouped Section Card & Two-Column Setting Row Helpers
// ============================================================================

fn card_surface_fill(theme: &IdeTheme) -> Color32 {
    if theme.is_light {
        Color32::from_rgba_unmultiplied(24, 32, 48, 6)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 6)
    }
}

fn setting_card(
    ui: &mut egui::Ui,
    theme: &IdeTheme,
    ui_fs: f32,
    title: &str,
    subtitle: Option<&str>,
    header_right: impl FnOnce(&mut egui::Ui),
    body: impl FnOnce(&mut egui::Ui),
) {
    let outer_w = ui.available_width().max(260.0_f32);
    egui::Frame::none()
        .fill(card_surface_fill(theme))
        .stroke(Stroke::new(1.0_f32, theme.border))
        .rounding(Rounding::same(8.0_f32))
        .inner_margin(Margin::same(14.0_f32))
        .show(ui, |ui| {
            ui.set_width((outer_w - 28.0_f32).max(200.0_f32));
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(title)
                            .font(FontId::proportional(ui_fs + 1.0_f32))
                            .strong()
                            .color(theme.text_primary),
                    );
                    if let Some(sub) = subtitle {
                        ui.add_space(1.0_f32);
                        ui.add(
                            egui::Label::new(
                                RichText::new(sub)
                                    .font(FontId::proportional((ui_fs - 1.0_f32).max(11.5_f32)))
                                    .color(theme.text_muted),
                            )
                            .wrap(),
                        );
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    header_right(ui);
                });
            });
            ui.add_space(10.0_f32);
            body(ui);
        });
    ui.add_space(12.0_f32);
}

fn row_hairline(ui: &mut egui::Ui, theme: &IdeTheme) {
    ui.add_space(7.0_f32);
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 1.0_f32), Sense::hover());
    let color = Color32::from_rgba_unmultiplied(
        theme.divider.r(),
        theme.divider.g(),
        theme.divider.b(),
        if theme.is_light { 160 } else { 120 },
    );
    ui.painter().line_segment(
        [
            Pos2::new(rect.left(), rect.center().y),
            Pos2::new(rect.right(), rect.center().y),
        ],
        Stroke::new(1.0_f32, color),
    );
    ui.add_space(7.0_f32);
}

fn setting_row(
    ui: &mut egui::Ui,
    theme: &IdeTheme,
    ui_fs: f32,
    label: &str,
    description: Option<&str>,
    control_reserve: f32,
    control: impl FnOnce(&mut egui::Ui),
) {
    let total_w = ui.available_width().max(240.0_f32);
    let reserve = control_reserve.clamp(44.0_f32, total_w * 0.58_f32);
    let label_w = (total_w - reserve - 14.0_f32).max(120.0_f32);
    let right_w = (total_w - label_w - 14.0_f32).max(44.0_f32);

    ui.allocate_ui_with_layout(
        egui::vec2(total_w, 0.0_f32),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_width(total_w);
            ui.set_max_width(total_w);
            ui.spacing_mut().item_spacing.x = 14.0_f32;
            ui.allocate_ui_with_layout(
                egui::vec2(label_w, 0.0_f32),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_min_width(label_w);
                    ui.set_max_width(label_w);
                    ui.label(
                        RichText::new(label)
                            .font(FontId::proportional(ui_fs))
                            .color(theme.text_primary),
                    );
                    if let Some(desc) = description {
                        ui.add(
                            egui::Label::new(
                                RichText::new(desc)
                                    .font(FontId::proportional((ui_fs - 1.2_f32).max(11.5_f32)))
                                    .color(theme.text_muted),
                            )
                            .wrap(),
                        );
                    }
                },
            );
            ui.allocate_ui_with_layout(
                egui::vec2(right_w, 0.0_f32),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.set_min_width(right_w);
                    ui.set_max_width(right_w);
                    control(ui);
                },
            );
        },
    );
}

fn render_feedback_banner(ui: &mut egui::Ui, packs: &SettingsPacksView<'_>, ui_fs: f32) {
    if let Some((ok, msg)) = packs.pack_feedback {
        let fg = if ok {
            Color32::from_rgb(106, 196, 120)
        } else {
            Color32::from_rgb(240, 118, 112)
        };
        ui.add(
            egui::Label::new(
                RichText::new(msg)
                    .font(FontId::proportional((ui_fs - 0.5_f32).max(11.5_f32)))
                    .color(fg),
            )
            .wrap(),
        );
        ui.add_space(8.0_f32);
    }
}

fn render_pill_toggle(
    ui: &mut egui::Ui,
    theme: &IdeTheme,
    ui_fs: f32,
    label: &str,
    active: bool,
) -> egui::Response {
    let font = FontId::proportional((ui_fs - 0.8_f32).max(11.5_f32));
    let fg = if active {
        Color32::WHITE
    } else {
        theme.text_primary
    };
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, fg);
    let desired = egui::vec2(galley.size().x + 20.0_f32, (galley.size().y + 10.0_f32).max(26.0_f32));
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let resp = if resp.hovered() {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    };
    let fill = if active {
        theme.accent
    } else if resp.hovered() {
        theme.hover_bg
    } else {
        theme.panel_bg
    };
    let stroke = if active {
        Stroke::new(1.0_f32, theme.accent)
    } else {
        Stroke::new(1.0_f32, theme.border)
    };
    ui.painter().rect_filled(rect, Rounding::same(6.0_f32), fill);
    ui.painter().rect_stroke(rect, Rounding::same(6.0_f32), stroke);
    ui.painter().galley(
        Pos2::new(
            rect.center().x - galley.size().x * 0.5_f32,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        fg,
    );
    resp
}

// ============================================================================
// Appearance & Theme Tab
// ============================================================================

fn render_appearance_tab(
    ui: &mut egui::Ui,
    draft: &mut IdeSettings,
    theme: &IdeTheme,
    ui_fs: f32,
    available_fonts: &[DiscoveredFont],
    packs: &SettingsPacksView<'_>,
) -> (bool, SettingsModalAction) {
    let mut changed = false;
    let mut action = SettingsModalAction::None;
    let locale = packs.locale;

    render_feedback_banner(ui, packs, ui_fs);

    // Card 1: Theme Swatch Grid (NO redundant Theme ComboBox)
    let active_custom_name = draft.custom_theme_name.clone();
    setting_card(
        ui,
        theme,
        ui_fs,
        locale.get("settings.theme"),
        Some("Choose a built-in palette or import a custom JSON theme."),
        |ui| {
            ui.spacing_mut().item_spacing.x = 6.0_f32;
            if let Some(ref ct_name) = active_custom_name {
                if danger_button(ui, theme, "Delete", true, egui::Vec2::ZERO).clicked() {
                    action = SettingsModalAction::DeleteCustomTheme(ct_name.clone());
                }
            }
            if subtle_button(ui, theme, "Export Template").clicked() {
                action = SettingsModalAction::ExportThemeTemplate;
            }
            if subtle_button(ui, theme, "Import (.json)").clicked() {
                action = SettingsModalAction::ImportTheme;
            }
        },
        |ui| {
            struct ThemeTile<'a> {
                name: &'a str,
                builtin: Option<ThemeId>,
                custom: Option<&'a str>,
                swatches: [Color32; 4],
            }
            let mut tiles: Vec<ThemeTile<'_>> = ThemeId::ALL
                .iter()
                .map(|&tid| {
                    let p = IdeTheme::from_id(tid);
                    ThemeTile {
                        name: tid.display_name(),
                        builtin: Some(tid),
                        custom: None,
                        swatches: [p.editor_bg, p.syn_keyword, p.syn_string, p.syn_function],
                    }
                })
                .collect();
            for ct in packs.custom_themes {
                let p = IdeTheme::from_custom(ct);
                tiles.push(ThemeTile {
                    name: ct.name.as_str(),
                    builtin: None,
                    custom: Some(ct.name.as_str()),
                    swatches: [p.editor_bg, p.syn_keyword, p.syn_string, p.syn_function],
                });
            }

            let cols = if ui.available_width() >= 520.0_f32 { 3 } else { 2 };
            let gap = 8.0_f32;
            let tile_w = ((ui.available_width() - gap * (cols as f32 - 1.0_f32)) / cols as f32)
                .max(150.0_f32);
            let tile_h = 56.0_f32;

            for row in tiles.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for tile in row {
                        let selected = match (tile.builtin, tile.custom) {
                            (Some(tid), None) => {
                                draft.custom_theme_name.is_none() && draft.theme == tid
                            }
                            (None, Some(cname)) => {
                                draft.custom_theme_name.as_deref() == Some(cname)
                            }
                            _ => false,
                        };
                        let (rect, resp) =
                            ui.allocate_exact_size(egui::vec2(tile_w, tile_h), Sense::click());
                        let resp = if resp.hovered() {
                            resp.on_hover_cursor(CursorIcon::PointingHand)
                        } else {
                            resp
                        };
                        let bg = if selected {
                            theme.selected_bg
                        } else if resp.hovered() {
                            theme.hover_bg
                        } else {
                            theme.panel_bg
                        };
                        let stroke = if selected {
                            Stroke::new(1.6_f32, theme.accent)
                        } else {
                            Stroke::new(1.0_f32, theme.border)
                        };
                        ui.painter().rect_filled(rect, Rounding::same(6.0_f32), bg);
                        ui.painter().rect_stroke(rect, Rounding::same(6.0_f32), stroke);

                        // Swatches row on top
                        let sw_y = rect.top() + 18.0_f32;
                        for (i, sw) in tile.swatches.iter().enumerate() {
                            let sw_rect = Rect::from_min_size(
                                Pos2::new(rect.left() + 12.0_f32 + i as f32 * 19.0_f32, sw_y - 7.0_f32),
                                egui::vec2(15.0_f32, 13.0_f32),
                            );
                            ui.painter()
                                .rect_filled(sw_rect, Rounding::same(2.5_f32), *sw);
                            ui.painter().rect_stroke(
                                sw_rect,
                                Rounding::same(2.5_f32),
                                Stroke::new(
                                    0.6_f32,
                                    Color32::from_rgba_unmultiplied(128, 128, 128, 95),
                                ),
                            );
                        }
                        if tile.custom.is_some() {
                            ui.painter().text(
                                Pos2::new(rect.right() - 10.0_f32, sw_y),
                                egui::Align2::RIGHT_CENTER,
                                "Custom",
                                FontId::proportional((ui_fs - 2.5_f32).max(11.0_f32)),
                                theme.text_muted,
                            );
                        }
                        ui.painter().text(
                            Pos2::new(rect.left() + 12.0_f32, rect.bottom() - 14.0_f32),
                            egui::Align2::LEFT_CENTER,
                            tile.name,
                            FontId::proportional((ui_fs - 0.8_f32).max(11.5_f32)),
                            theme.text_primary,
                        );

                        if resp.clicked() && !selected {
                            if let Some(tid) = tile.builtin {
                                draft.theme = tid;
                                draft.custom_theme_name = None;
                            } else if let Some(cname) = tile.custom {
                                draft.custom_theme_name = Some(cname.to_owned());
                            }
                            changed = true;
                        }
                    }
                });
                ui.add_space(gap);
            }
        },
    );

    // Card 2: Typography
    let custom_font_selected = packs
        .custom_fonts
        .iter()
        .find(|f| f.name == draft.editor_font_family || f.file_name == draft.editor_font_family)
        .map(|f| f.name.clone());
    let mut header_font_action = SettingsModalAction::None;
    setting_card(
        ui,
        theme,
        ui_fs,
        locale.get("settings.typography"),
        Some("Adjust interface chrome, code editor, and terminal text sizes."),
        |ui| {
            ui.spacing_mut().item_spacing.x = 6.0_f32;
            if let Some(ref cf_name) = custom_font_selected {
                if danger_button(ui, theme, "Delete", true, egui::Vec2::ZERO).clicked() {
                    header_font_action = SettingsModalAction::DeleteCustomFont(cf_name.clone());
                }
            }
            if subtle_button(ui, theme, "Import Font...").clicked() {
                header_font_action = SettingsModalAction::ImportFont;
            }
        },
        |ui| {
            let prev_font = draft.editor_font_family.clone();
            let custom_font_label = packs
                .custom_fonts
                .iter()
                .find(|f| {
                    f.name == draft.editor_font_family || f.file_name == draft.editor_font_family
                })
                .map(|f| format!("{} [Custom]", f.name));
            let font_display = custom_font_label.unwrap_or_else(|| draft.editor_font_family.clone());

            setting_row(
                ui,
                theme,
                ui_fs,
                "Coding font",
                Some("Monospace typeface used in editor and terminal."),
                240.0_f32,
                |ui| {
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
                },
            );
            if draft.editor_font_family != prev_font {
                changed = true;
            }

            row_hairline(ui, theme);
            setting_row(
                ui,
                theme,
                ui_fs,
                "Interface font size",
                Some("Menus, dialogs, Help, About, and tool windows."),
                240.0_f32,
                |ui| {
                    changed |= ui
                        .add(
                            egui::Slider::new(&mut draft.ui_font_size, 11.0_f32..=20.0_f32)
                                .step_by(0.5)
                                .suffix(" px"),
                        )
                        .changed();
                },
            );

            row_hairline(ui, theme);
            setting_row(
                ui,
                theme,
                ui_fs,
                "Editor font size",
                Some("Zoom quickly with Ctrl+Wheel or Ctrl++ / -."),
                240.0_f32,
                |ui| {
                    changed |= ui
                        .add(
                            egui::Slider::new(&mut draft.editor_font_size, 10.0_f32..=28.0_f32)
                                .step_by(0.5)
                                .suffix(" px"),
                        )
                        .changed();
                },
            );

            row_hairline(ui, theme);
            setting_row(
                ui,
                theme,
                ui_fs,
                "Terminal font size",
                Some("Embedded PowerShell / CMD / shell text size."),
                240.0_f32,
                |ui| {
                    changed |= ui
                        .add(
                            egui::Slider::new(&mut draft.terminal_font_size, 10.0_f32..=24.0_f32)
                                .step_by(0.5)
                                .suffix(" px"),
                        )
                        .changed();
                },
            );

            row_hairline(ui, theme);
            setting_row(
                ui,
                theme,
                ui_fs,
                "Editor line height",
                Some("Vertical line spacing multiplier."),
                240.0_f32,
                |ui| {
                    changed |= ui
                        .add(
                            egui::Slider::new(&mut draft.line_height_multiplier, 1.2_f32..=1.9_f32)
                                .step_by(0.02),
                        )
                        .changed();
                },
            );
        },
    );
    if !matches!(header_font_action, SettingsModalAction::None) {
        action = header_font_action;
    }

    // Card 3: Icons & Workspace
    let active_pack_meta = packs.icon_packs.iter().find(|p| p.name == draft.icon_pack);
    setting_card(
        ui,
        theme,
        ui_fs,
        "Icons & Workspace",
        Some("Customize file icons, tree badges, and empty-editor Welcome screen."),
        |ui| {
            ui.spacing_mut().item_spacing.x = 6.0_f32;
            if let Some(meta) = active_pack_meta {
                if danger_button(ui, theme, "Delete", true, egui::Vec2::ZERO).clicked() {
                    action = SettingsModalAction::DeleteIconPack(meta.name.clone());
                }
            }
            if subtle_button(ui, theme, "Import Folder").clicked() {
                action = SettingsModalAction::ImportIconPackFolder;
            }
            if subtle_button(ui, theme, "Import .zip").clicked() {
                action = SettingsModalAction::ImportIconPackZip;
            }
        },
        |ui| {
            let prev_pack = draft.icon_pack.clone();
            let pack_display = match active_pack_meta {
                Some(meta) => format!("{} ({} icons)", meta.name, meta.icon_count),
                None => "Built-in (Vector)".to_owned(),
            };
            let license_note = active_pack_meta.map(|m| format!("License: {}", m.license));
            setting_row(
                ui,
                theme,
                ui_fs,
                locale.get("settings.icon_pack"),
                license_note.as_deref(),
                260.0_f32,
                |ui| {
                    egui::ComboBox::from_id_salt("settings_icon_pack_combo")
                        .selected_text(pack_display)
                        .width(240.0_f32)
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
                },
            );
            if draft.icon_pack != prev_pack {
                changed = true;
            }

            row_hairline(ui, theme);
            let prev_mode = draft.file_label_display;
            setting_row(
                ui,
                theme,
                ui_fs,
                "Project tree file badges",
                Some("Choose icons, type tags, or clean names."),
                260.0_f32,
                |ui| {
                    egui::ComboBox::from_id_salt("settings_file_label_display")
                        .selected_text(draft.file_label_display.display_name())
                        .width(240.0_f32)
                        .show_ui(ui, |ui| {
                            for &mode in FileLabelDisplayMode::ALL {
                                ui.selectable_value(
                                    &mut draft.file_label_display,
                                    mode,
                                    mode.display_name(),
                                );
                            }
                        });
                },
            );
            if draft.file_label_display != prev_mode {
                changed = true;
            }

            row_hairline(ui, theme);
            let prev_welcome = draft.welcome_tab_mode;
            setting_row(
                ui,
                theme,
                ui_fs,
                "Empty editor / Welcome tab",
                Some("Shown when no editor tabs are open."),
                280.0_f32,
                |ui| {
                    egui::ComboBox::from_id_salt("settings_welcome_tab_mode")
                        .selected_text(draft.welcome_tab_mode.display_name())
                        .width(270.0_f32)
                        .show_ui(ui, |ui| {
                            for &mode in WelcomeTabMode::ALL {
                                ui.selectable_value(
                                    &mut draft.welcome_tab_mode,
                                    mode,
                                    mode.display_name(),
                                );
                            }
                        });
                },
            );
            if draft.welcome_tab_mode != prev_welcome {
                changed = true;
            }
        },
    );

    (changed, action)
}

// ============================================================================
// Editor Tab
// ============================================================================

fn render_editor_tab(
    ui: &mut egui::Ui,
    draft: &mut IdeSettings,
    theme: &IdeTheme,
    ui_fs: f32,
    locale: &LocaleTable,
) -> bool {
    let mut changed = false;

    setting_card(
        ui,
        theme,
        ui_fs,
        "Editing Behavior",
        Some("Indentation, guides, visual highlights, and caret preferences."),
        |_| {},
        |ui| {
            setting_row(
                ui,
                theme,
                ui_fs,
                "Tab width",
                Some("Spaces inserted for Tab and indent guides."),
                220.0_f32,
                |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    // Right-to-left order: place `4 spaces` first so visual order is `2 spaces | 4 spaces` flush right.
                    if render_pill_toggle(ui, theme, ui_fs, "4 spaces", draft.tab_size == 4).clicked()
                        && draft.tab_size != 4
                    {
                        draft.tab_size = 4;
                        changed = true;
                    }
                    if render_pill_toggle(ui, theme, ui_fs, "2 spaces", draft.tab_size == 2).clicked()
                        && draft.tab_size != 2
                    {
                        draft.tab_size = 2;
                        changed = true;
                    }
                },
            );

            row_hairline(ui, theme);
            setting_row(
                ui,
                theme,
                ui_fs,
                locale.get("settings.editor.scroll_speed"),
                Some(locale.get("settings.editor.scroll_speed_desc")),
                240.0_f32,
                |ui| {
                    changed |= ui
                        .add(
                            egui::Slider::new(
                                &mut draft.scroll_speed,
                                MIN_SCROLL_SPEED..=MAX_SCROLL_SPEED,
                            )
                            .step_by(0.05)
                            .min_decimals(1)
                            .max_decimals(2)
                            .suffix("x"),
                        )
                        .changed();
                },
            );

            row_hairline(ui, theme);
            setting_row(
                ui,
                theme,
                ui_fs,
                "Auto-close brackets and quotes",
                Some("Insert matching closing pairs while typing."),
                56.0_f32,
                |ui| {
                    changed |= ui.checkbox(&mut draft.auto_close_pairs, "").changed();
                },
            );

            row_hairline(ui, theme);
            setting_row(
                ui,
                theme,
                ui_fs,
                "Indent guides",
                Some("Subtle vertical guides aligned to tab width."),
                56.0_f32,
                |ui| {
                    changed |= ui.checkbox(&mut draft.show_indent_guides, "").changed();
                },
            );

            row_hairline(ui, theme);
            setting_row(
                ui,
                theme,
                ui_fs,
                "Occurrence highlights",
                Some("Subtly tint matching identifiers when 2+ appear."),
                56.0_f32,
                |ui| {
                    changed |= ui
                        .checkbox(&mut draft.show_occurrence_highlights, "")
                        .changed();
                },
            );

            row_hairline(ui, theme);
            setting_row(
                ui,
                theme,
                ui_fs,
                "Git gutter diff bars",
                Some("Show added, modified, and deleted line markers."),
                56.0_f32,
                |ui| {
                    changed |= ui.checkbox(&mut draft.show_gutter_git_diff, "").changed();
                },
            );

            row_hairline(ui, theme);
            setting_row(
                ui,
                theme,
                ui_fs,
                "Code folding",
                Some("Show fold chevrons for classes, defs, and blocks."),
                56.0_f32,
                |ui| {
                    changed |= ui.checkbox(&mut draft.show_code_folding, "").changed();
                },
            );

            row_hairline(ui, theme);
            setting_row(
                ui,
                theme,
                ui_fs,
                "Blink caret when focused",
                Some("Schedules zero repaints when window is unfocused."),
                56.0_f32,
                |ui| {
                    changed |= ui.checkbox(&mut draft.caret_blink, "").changed();
                },
            );
        },
    );

    setting_card(
        ui,
        theme,
        ui_fs,
        "Saving & Formatting",
        Some("Control automatic saving and trailing-whitespace cleanup."),
        |_| {},
        |ui| {
            let mode_label = match draft.auto_save {
                AutoSaveMode::Off => "Off",
                AutoSaveMode::OnFocusLost => "On Focus Lost",
                AutoSaveMode::AfterDelay { .. } => "After Delay",
            };
            let prev_mode = draft.auto_save;
            setting_row(
                ui,
                theme,
                ui_fs,
                "Auto-save",
                Some("After Delay schedules a timer only when a file is dirty."),
                220.0_f32,
                |ui| {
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
                },
            );
            if draft.auto_save != prev_mode {
                changed = true;
            }

            if let AutoSaveMode::AfterDelay { delay_ms } = &mut draft.auto_save {
                ui.add_space(8.0_f32);
                let mut ms = *delay_ms as f32;
                setting_row(
                    ui,
                    theme,
                    ui_fs,
                    "Auto-save delay",
                    Some("Idle wait after last edit before saving."),
                    240.0_f32,
                    |ui| {
                        if ui
                            .add(
                                egui::Slider::new(&mut ms, 500.0_f32..=5000.0_f32)
                                    .step_by(250.0)
                                    .suffix(" ms"),
                            )
                            .changed()
                        {
                            *delay_ms = ms.round() as u64;
                            changed = true;
                        }
                    },
                );
            }

            row_hairline(ui, theme);
            setting_row(
                ui,
                theme,
                ui_fs,
                "Trim trailing whitespace on save",
                Some("Remove extra spaces at the end of modified lines."),
                56.0_f32,
                |ui| {
                    changed |= ui
                        .checkbox(&mut draft.trim_trailing_whitespace_on_save, "")
                        .changed();
                },
            );

            row_hairline(ui, theme);
            setting_row(
                ui,
                theme,
                ui_fs,
                "Ensure single final newline on save",
                Some("POSIX-friendly trailing newline for saved files."),
                56.0_f32,
                |ui| {
                    changed |= ui
                        .checkbox(&mut draft.ensure_final_newline_on_save, "")
                        .changed();
                },
            );
        },
    );

    changed
}

// ============================================================================
// Language & Packs Tab
// ============================================================================

fn render_language_packs_tab(
    ui: &mut egui::Ui,
    draft: &mut IdeSettings,
    theme: &IdeTheme,
    ui_fs: f32,
    packs: &SettingsPacksView<'_>,
) -> (bool, SettingsModalAction) {
    let mut changed = false;
    let mut action = SettingsModalAction::None;
    let locale = packs.locale;

    render_feedback_banner(ui, packs, ui_fs);

    let mut open_packs_clicked = false;
    setting_card(
        ui,
        theme,
        ui_fs,
        locale.get("settings.language"),
        Some("Switch interface language and Persian font fallback support."),
        |ui| {
            if subtle_button(ui, theme, locale.get("settings.open_packs_folder")).clicked() {
                open_packs_clicked = true;
            }
        },
        |ui| {
            let prev_lang = draft.ui_language;
            setting_row(
                ui,
                theme,
                ui_fs,
                "Display language",
                None,
                220.0_f32,
                |ui| {
                    egui::ComboBox::from_id_salt("settings_ui_language_combo")
                        .selected_text(draft.ui_language.display_name())
                        .width(210.0_f32)
                        .show_ui(ui, |ui| {
                            for &lang in UiLanguage::ALL {
                                ui.selectable_value(
                                    &mut draft.ui_language,
                                    lang,
                                    lang.display_name(),
                                );
                            }
                        });
                },
            );
            if draft.ui_language != prev_lang {
                changed = true;
            }

            row_hairline(ui, theme);
            setting_row(
                ui,
                theme,
                ui_fs,
                "Persian font fallback",
                Some("Prefer Vazirmatn-Regular.ttf, then OS Persian fonts."),
                56.0_f32,
                |ui| {
                    changed |= ui.checkbox(&mut draft.persian_font_enabled, "").changed();
                },
            );

            if draft.ui_language == UiLanguage::Persian {
                ui.add_space(8.0_f32);
                ui.add(
                    egui::Label::new(
                        RichText::new(locale.get("settings.rtl_note"))
                            .font(FontId::proportional((ui_fs - 1.0_f32).max(11.5_f32)))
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
                if packs.persian_downloading {
                    ui.spinner();
                }
            });
            if packs.persian_downloading {
                ui.add_space(4.0_f32);
                ui.label(
                    RichText::new("Fetching Vazirmatn-Regular.ttf via system curl...")
                        .font(FontId::proportional((ui_fs - 1.0_f32).max(11.5_f32)))
                        .color(theme.text_muted),
                );
            } else if let Some(status) = packs.persian_status {
                ui.add_space(4.0_f32);
                ui.add(
                    egui::Label::new(
                        RichText::new(status)
                            .font(FontId::proportional((ui_fs - 1.0_f32).max(11.5_f32)))
                            .color(theme.text_muted),
                    )
                    .wrap(),
                );
            }
        },
    );
    if open_packs_clicked {
        action = SettingsModalAction::OpenPacksFolder;
    }

    setting_card(
        ui,
        theme,
        ui_fs,
        "Installed User Packs",
        Some("Manage imported themes, coding fonts, and SVG icon packs."),
        |_| {},
        |ui| {
            ui.label(
                RichText::new(format!(
                    "Custom Themes: {}  |  Custom Fonts: {}  |  Icon Packs: {}",
                    packs.custom_themes.len(),
                    packs.custom_fonts.len(),
                    packs.icon_packs.len()
                ))
                .color(theme.text_primary),
            );
            ui.add_space(10.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                if subtle_button(ui, theme, "Import Theme (.json)").clicked() {
                    action = SettingsModalAction::ImportTheme;
                }
                if subtle_button(ui, theme, "Import Font (.ttf/.otf)").clicked() {
                    action = SettingsModalAction::ImportFont;
                }
                if subtle_button(ui, theme, "Import Icon Pack (.zip)").clicked() {
                    action = SettingsModalAction::ImportIconPackZip;
                }
                if subtle_button(ui, theme, "Import Folder").clicked() {
                    action = SettingsModalAction::ImportIconPackFolder;
                }
            });

            if !packs.icon_packs.is_empty() {
                ui.add_space(10.0_f32);
                for meta in packs.icon_packs {
                    egui::Frame::none()
                        .fill(theme.panel_bg)
                        .stroke(Stroke::new(1.0_f32, theme.divider))
                        .rounding(Rounding::same(6.0_f32))
                        .inner_margin(Margin::same(10.0_f32))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!("{} ({} icons)", meta.name, meta.icon_count))
                                    .strong()
                                    .color(theme.text_primary),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&meta.license)
                                        .font(FontId::proportional((ui_fs - 1.0_f32).max(11.5_f32)))
                                        .color(theme.text_muted),
                                )
                                .wrap(),
                            );
                        });
                    ui.add_space(6.0_f32);
                }
            }
        },
    );

    (changed, action)
}

// ============================================================================
// Python & Tools Tab
// ============================================================================

fn render_python_tools_tab(
    ui: &mut egui::Ui,
    state: &mut SettingsModalState,
    theme: &IdeTheme,
    ui_fs: f32,
    config_dir: &PathBuf,
    packs: &SettingsPacksView<'_>,
) -> (bool, SettingsModalAction) {
    let mut changed = false;
    let mut action = SettingsModalAction::None;
    let draft = &mut state.draft;
    let locale = packs.locale;

    setting_card(
        ui,
        theme,
        ui_fs,
        locale.get("settings.pyrefly.title"),
        Some(locale.get("settings.pyrefly.subtitle")),
        |_| {},
        |ui| {
            setting_row(
                ui,
                theme,
                ui_fs,
                locale.get("settings.pyrefly.enable"),
                Some(locale.get("settings.pyrefly.enable_desc")),
                56.0_f32,
                |ui| {
                    changed |= ui.checkbox(&mut draft.enable_pyrefly, "").changed();
                },
            );

            row_hairline(ui, theme);
            let (status_color, status_text) = match packs.pyrefly_status {
                PyreflyStatus::Active { path } => (
                    Color32::from_rgb(106, 196, 120),
                    format!(
                        "{}: {}",
                        locale.get("settings.pyrefly.status_active"),
                        path.display()
                    ),
                ),
                PyreflyStatus::Starting { path } => (
                    Color32::from_rgb(138, 178, 232),
                    format!(
                        "{}: {}",
                        locale.get("settings.pyrefly.status_starting"),
                        path.display()
                    ),
                ),
                PyreflyStatus::NotFound => (
                    theme.text_muted,
                    locale.get("settings.pyrefly.status_not_found").to_owned(),
                ),
                PyreflyStatus::Disabled => (
                    theme.text_muted,
                    locale.get("settings.pyrefly.status_disabled").to_owned(),
                ),
                PyreflyStatus::Failed { path, reason } => {
                    let prefix = match path {
                        Some(p) => format!(
                            "{} ({}): {reason}",
                            locale.get("settings.pyrefly.status_failed"),
                            p.display()
                        ),
                        None => format!(
                            "{}: {reason}",
                            locale.get("settings.pyrefly.status_failed")
                        ),
                    };
                    (Color32::from_rgb(240, 118, 112), prefix)
                }
            };
            ui.add(
                egui::Label::new(
                    RichText::new(status_text)
                        .font(FontId::monospace((ui_fs - 1.2_f32).max(11.0_f32)))
                        .color(status_color),
                )
                .wrap(),
            );

            row_hairline(ui, theme);
            ui.label(
                RichText::new(locale.get("settings.pyrefly.path_label")).color(theme.text_primary),
            );
            ui.add_space(4.0_f32);
            let mut path_text = draft.pyrefly_path.clone().unwrap_or_default();
            ui.horizontal(|ui| {
                let reserve = if draft.pyrefly_path.is_some() {
                    160.0_f32
                } else {
                    100.0_f32
                };
                let field_w = (ui.available_width() - reserve).max(140.0_f32);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut path_text)
                        .desired_width(field_w)
                        .hint_text(locale.get("settings.pyrefly.path_hint")),
                );
                if resp.changed() {
                    // Preserve spacing/quotes verbatim while editing; normalization runs on discovery/save.
                    draft.pyrefly_path = (!path_text.is_empty()).then_some(path_text);
                    changed = true;
                }
                if subtle_button(ui, theme, locale.get("settings.pyrefly.browse")).clicked() {
                    action = SettingsModalAction::BrowsePyreflyPath;
                }
                if draft.pyrefly_path.is_some()
                    && subtle_button(ui, theme, locale.get("settings.pyrefly.clear")).clicked()
                {
                    draft.pyrefly_path = None;
                    changed = true;
                }
            });

            ui.add_space(8.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0_f32;
                ui.label(
                    RichText::new(locale.get("settings.pyrefly.install_hint"))
                        .font(FontId::monospace((ui_fs - 1.5_f32).max(11.0_f32)))
                        .color(theme.text_muted),
                );
                if ui
                    .link(
                        RichText::new(PYREFLY_URL)
                            .font(FontId::monospace((ui_fs - 1.5_f32).max(11.0_f32)))
                            .color(theme.accent),
                    )
                    .clicked()
                {
                    action = SettingsModalAction::OpenUrl(PYREFLY_URL.to_owned());
                }
            });
        },
    );

    setting_card(
        ui,
        theme,
        ui_fs,
        "Python & Tools",
        Some("Configure terminal shell, package manager preference, and debugger."),
        |_| {},
        |ui| {
            let prev_shell = draft.preferred_shell.clone();
            const SHELL_CHOICES: &[&str] =
                &["Auto", "PowerShell 7", "PowerShell", "CMD", "Bash", "Zsh"];
            setting_row(
                ui,
                theme,
                ui_fs,
                "Preferred terminal shell",
                Some("Used when opening new embedded terminal tabs."),
                220.0_f32,
                |ui| {
                    egui::ComboBox::from_id_salt("settings_shell_combo")
                        .selected_text(&draft.preferred_shell)
                        .width(200.0_f32)
                        .show_ui(ui, |ui| {
                            for &choice in SHELL_CHOICES {
                                ui.selectable_value(
                                    &mut draft.preferred_shell,
                                    choice.to_owned(),
                                    choice,
                                );
                            }
                        });
                },
            );
            if draft.preferred_shell != prev_shell {
                changed = true;
            }

            row_hairline(ui, theme);
            setting_row(
                ui,
                theme,
                ui_fs,
                "Prefer uv when available",
                Some("Use uv for faster .venv creation and package installs."),
                56.0_f32,
                |ui| {
                    changed |= ui.checkbox(&mut draft.use_uv_when_available, "").changed();
                },
            );

            row_hairline(ui, theme);
            setting_row(
                ui,
                theme,
                ui_fs,
                "Debug user code only",
                Some("Skip stepping into stdlib and site-packages (Just My Code)."),
                56.0_f32,
                |ui| {
                    changed |= ui.checkbox(&mut draft.debug_just_my_code, "").changed();
                },
            );
        },
    );

    setting_card(
        ui,
        theme,
        ui_fs,
        "Startup & Projects",
        Some("Session restore and default directory for New Project Wizard."),
        |_| {},
        |ui| {
            setting_row(
                ui,
                theme,
                ui_fs,
                "Reopen last workspace on startup",
                None,
                56.0_f32,
                |ui| {
                    changed |= ui.checkbox(&mut draft.reopen_last_workspace, "").changed();
                },
            );

            row_hairline(ui, theme);
            setting_row(
                ui,
                theme,
                ui_fs,
                "Restore open editor tabs on startup",
                None,
                56.0_f32,
                |ui| {
                    changed |= ui.checkbox(&mut draft.restore_open_tabs, "").changed();
                },
            );

            row_hairline(ui, theme);
            ui.label(RichText::new("Default projects folder").color(theme.text_primary));
            ui.add_space(4.0_f32);
            let mut dir_text = draft
                .default_projects_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            ui.horizontal(|ui| {
                let reserve = if draft.default_projects_dir.is_some() {
                    160.0_f32
                } else {
                    100.0_f32
                };
                let field_w = (ui.available_width() - reserve).max(140.0_f32);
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
                if draft.default_projects_dir.is_some()
                    && subtle_button(ui, theme, "Clear").clicked()
                {
                    draft.default_projects_dir = None;
                    changed = true;
                }
            });
        },
    );

    setting_card(
        ui,
        theme,
        ui_fs,
        "Configuration Files",
        Some("Inspect persisted settings.json / session.json or reset defaults."),
        |_| {},
        |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(format!("Config folder: {}", config_dir.display()))
                        .font(FontId::monospace((ui_fs - 1.5_f32).max(11.0_f32)))
                        .color(theme.text_muted),
                )
                .wrap(),
            );
            ui.add_space(10.0_f32);
            ui.horizontal(|ui| {
                if subtle_button(ui, theme, "Open Config Folder").clicked() {
                    action = SettingsModalAction::OpenConfigFolder;
                }
                ui.add_space(8.0_f32);
                if !state.confirm_reset {
                    if danger_button(ui, theme, "Reset to Defaults", true, egui::Vec2::ZERO)
                        .clicked()
                    {
                        state.confirm_reset = true;
                    }
                } else {
                    ui.label(
                        RichText::new("Reset all settings?")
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
        },
    );

    (changed, action)
}

// ============================================================================
// Notifications Tab
// ============================================================================

fn render_notifications_tab(
    ui: &mut egui::Ui,
    draft: &mut IdeSettings,
    theme: &IdeTheme,
    ui_fs: f32,
    locale: &LocaleTable,
    checking_updates: bool,
) -> (bool, SettingsModalAction) {
    let mut changed = false;
    let mut action = SettingsModalAction::None;

    setting_card(
        ui,
        theme,
        ui_fs,
        "In-App Notifications",
        Some("Control non-intrusive bottom-right toast notifications."),
        |_| {},
        |ui| {
            setting_row(
                ui,
                theme,
                ui_fs,
                "Enable in-app notifications",
                Some("Master toggle for update and tip notifications."),
                56.0_f32,
                |ui| {
                    changed |= ui.checkbox(&mut draft.notifications_enabled, "").changed();
                },
            );

            row_hairline(ui, theme);
            let master_on = draft.notifications_enabled;
            setting_row(
                ui,
                theme,
                ui_fs,
                "Notify when a new update is available",
                Some("Runs one lightweight background check on startup (silent if offline)."),
                56.0_f32,
                |ui| {
                    changed |= ui
                        .add_enabled(master_on, egui::Checkbox::new(&mut draft.notify_updates, ""))
                        .changed();
                },
            );

            row_hairline(ui, theme);
            setting_row(
                ui,
                theme,
                ui_fs,
                "Show \"Star on GitHub\" suggestion",
                Some("Gently invites you to star PyRust once per session until dismissed."),
                56.0_f32,
                |ui| {
                    changed |= ui
                        .add_enabled(
                            master_on,
                            egui::Checkbox::new(&mut draft.notify_star_prompt, ""),
                        )
                        .changed();
                },
            );

            row_hairline(ui, theme);
            let prev_dismiss = draft.notification_auto_dismiss;
            let selected_lbl = if locale.language() == UiLanguage::Persian {
                locale.get(draft.notification_auto_dismiss.locale_key())
            } else {
                draft.notification_auto_dismiss.label()
            };
            setting_row(
                ui,
                theme,
                ui_fs,
                locale.get("settings.notif.auto_dismiss"),
                Some("Automatically hide notifications after a delay, or keep them until clicked."),
                220.0_f32,
                |ui| {
                    ui.add_enabled_ui(master_on, |ui| {
                        egui::ComboBox::from_id_salt("settings_notif_auto_dismiss")
                            .selected_text(selected_lbl)
                            .width(190.0_f32)
                            .show_ui(ui, |ui| {
                                for &opt in NotificationAutoDismiss::ALL {
                                    let opt_lbl = if locale.language() == UiLanguage::Persian {
                                        locale.get(opt.locale_key())
                                    } else {
                                        opt.label()
                                    };
                                    ui.selectable_value(
                                        &mut draft.notification_auto_dismiss,
                                        opt,
                                        opt_lbl,
                                    );
                                }
                            });
                    });
                },
            );
            if draft.notification_auto_dismiss != prev_dismiss {
                changed = true;
            }
        },
    );

    setting_card(
        ui,
        theme,
        ui_fs,
        "Quick Actions",
        Some("Test notification toasts or check GitHub releases on demand."),
        |_| {},
        |ui| {
            setting_row(
                ui,
                theme,
                ui_fs,
                "Check for updates now",
                Some("Queries the latest PyRust release tag on GitHub."),
                140.0_f32,
                |ui| {
                    let lbl = if checking_updates {
                        "Checking..."
                    } else {
                        "Check Now"
                    };
                    if subtle_button_sized(ui, theme, lbl, !checking_updates, egui::Vec2::ZERO)
                        .clicked()
                    {
                        action = SettingsModalAction::CheckForUpdates;
                    }
                },
            );

            row_hairline(ui, theme);
            setting_row(
                ui,
                theme,
                ui_fs,
                "Preview notification toast",
                Some("Queues the Star on GitHub toast (visible once Settings closes)."),
                140.0_f32,
                |ui| {
                    if subtle_button(ui, theme, "Show Preview").clicked() {
                        action = SettingsModalAction::PreviewNotification;
                    }
                },
            );
        },
    );

    (changed, action)
}

// ============================================================================
// Keymap Tab
// ============================================================================

fn render_keymap_tab(
    ui: &mut egui::Ui,
    filter: &mut String,
    theme: &IdeTheme,
    ui_fs: f32,
) {
    setting_card(
        ui,
        theme,
        ui_fs,
        "Keyboard Shortcuts",
        Some("Search built-in navigation, editing, debug, and panel bindings."),
        |_| {},
        |ui| {
            ui.add(
                egui::TextEdit::singleline(filter)
                    .desired_width(f32::INFINITY)
                    .hint_text("Filter actions or shortcuts..."),
            );
        },
    );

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
        setting_card(
            ui,
            theme,
            ui_fs,
            section,
            None,
            |_| {},
            |ui| {
                for (i, entry) in rows.iter().enumerate() {
                    if i > 0 {
                        row_hairline(ui, theme);
                    }
                    let row_w = ui.available_width().max(240.0_f32);
                    ui.allocate_ui_with_layout(
                        egui::vec2(row_w, (ui_fs + 10.0_f32).max(24.0_f32)),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.label(
                                RichText::new(entry.action)
                                    .font(FontId::proportional(ui_fs))
                                    .color(theme.text_primary),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                egui::Frame::none()
                                    .fill(theme.panel_bg)
                                    .stroke(Stroke::new(1.0_f32, theme.border))
                                    .rounding(Rounding::same(4.0_f32))
                                    .inner_margin(Margin::symmetric(7.0_f32, 2.0_f32))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(entry.shortcut)
                                                .font(FontId::monospace(
                                                    (ui_fs - 1.5_f32).max(11.0_f32),
                                                ))
                                                .color(theme.text_muted),
                                        );
                                    });
                            });
                        },
                    );
                }
            },
        );
    }

    if !any_shown {
        ui.label(
            RichText::new("No shortcuts match the current filter.")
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
