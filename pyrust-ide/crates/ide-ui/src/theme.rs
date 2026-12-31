use egui::{Color32, FontData, FontDefinitions, FontFamily, Stroke, Visuals};
use ide_core::{parse_hex_color, CustomFontInfo, CustomThemeFile, ThemeId, VAZIRMATN_FILENAME};
use ide_editor::HighlightKind;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct DiscoveredFont {
    pub display_name: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct IdeTheme {
    pub is_light: bool,

    // Chrome & cards
    pub chrome_bg: Color32,
    pub panel_bg: Color32,
    pub card_bg: Color32,
    pub input_bg: Color32,
    pub border: Color32,
    pub divider: Color32,
    pub hover_bg: Color32,
    pub selected_bg: Color32,
    pub text_primary: Color32,
    pub text_muted: Color32,
    pub accent: Color32,

    // Editor
    pub editor_bg: Color32,
    pub cell_bg: Color32,
    pub gutter_bg: Color32,
    pub gutter_divider: Color32,
    pub active_line_bg: Color32,
    pub active_line_num: Color32,
    pub inactive_line_num: Color32,
    pub selection_bg: Color32,
    pub occurrence_bg: Color32,
    pub occurrence_stroke: Color32,
    pub bracket_bg: Color32,
    pub bracket_stroke: Color32,
    pub indent_guide: Color32,
    pub indent_guide_active: Color32,
    pub caret: Color32,
    pub caret_unfocused: Color32,
    pub breakpoint_dot: Color32,
    pub debug_paused_bg: Color32,
    pub debug_arrow: Color32,
    pub git_added: Color32,
    pub git_modified: Color32,
    pub git_deleted: Color32,
    pub fold_chevron: Color32,
    pub fold_chevron_hover: Color32,
    pub fold_pill_bg: Color32,
    pub fold_pill_border: Color32,
    pub fold_pill_text: Color32,

    // Python syntax
    pub syn_plain: Color32,
    pub syn_keyword: Color32,
    pub syn_string: Color32,
    pub syn_comment: Color32,
    pub syn_number: Color32,
    pub syn_function: Color32,
    pub syn_builtin: Color32,
    pub syn_type: Color32,
    pub syn_parameter: Color32,
    pub syn_constant: Color32,
    pub syn_decorator: Color32,

    // Terminal
    pub term_bg: Color32,
    pub term_fg: Color32,
    pub term_cursor: Color32,
    pub term_ansi: [Color32; 16],
}

impl IdeTheme {
    pub fn from_id(id: ThemeId) -> Self {
        match id {
            ThemeId::JetBrainsDark => Self::jetbrains_dark(),
            ThemeId::OneDarkPro => Self::one_dark_pro(),
            ThemeId::NordDark => Self::nord_dark(),
            ThemeId::TokyoNight => Self::tokyo_night(),
            ThemeId::JetBrainsLight => Self::jetbrains_light(),
        }
    }

    pub fn from_custom(custom: &CustomThemeFile) -> Self {
        let mut base = if custom.is_light {
            Self::jetbrains_light()
        } else {
            Self::jetbrains_dark()
        };
        let c = &custom.colors;
        let apply = |field: &mut Color32, hex: &str| {
            if let Ok([r, g, b, a]) = parse_hex_color(hex) {
                *field = if a == 255 {
                    Color32::from_rgb(r, g, b)
                } else {
                    Color32::from_rgba_unmultiplied(r, g, b, a)
                };
            }
        };
        base.is_light = custom.is_light;
        apply(&mut base.chrome_bg, &c.chrome_bg);
        apply(&mut base.panel_bg, &c.panel_bg);
        apply(&mut base.card_bg, &c.card_bg);
        apply(&mut base.input_bg, &c.input_bg);
        apply(&mut base.border, &c.border);
        apply(&mut base.divider, &c.divider);
        apply(&mut base.hover_bg, &c.hover_bg);
        apply(&mut base.selected_bg, &c.selected_bg);
        apply(&mut base.text_primary, &c.text_primary);
        apply(&mut base.text_muted, &c.text_muted);
        apply(&mut base.accent, &c.accent);
        apply(&mut base.editor_bg, &c.editor_bg);
        apply(&mut base.cell_bg, &c.cell_bg);
        apply(&mut base.gutter_bg, &c.gutter_bg);
        apply(&mut base.gutter_divider, &c.gutter_divider);
        apply(&mut base.active_line_bg, &c.active_line_bg);
        apply(&mut base.active_line_num, &c.active_line_num);
        apply(&mut base.inactive_line_num, &c.inactive_line_num);
        apply(&mut base.selection_bg, &c.selection_bg);
        apply(&mut base.caret, &c.caret);
        base.caret_unfocused = Color32::from_rgba_unmultiplied(
            base.caret.r(),
            base.caret.g(),
            base.caret.b(),
            90,
        );
        apply(&mut base.syn_plain, &c.syn_plain);
        apply(&mut base.syn_keyword, &c.syn_keyword);
        apply(&mut base.syn_string, &c.syn_string);
        apply(&mut base.syn_comment, &c.syn_comment);
        apply(&mut base.syn_number, &c.syn_number);
        apply(&mut base.syn_function, &c.syn_function);
        apply(&mut base.syn_builtin, &c.syn_builtin);
        apply(&mut base.syn_type, &c.syn_type);
        apply(&mut base.syn_parameter, &c.syn_parameter);
        apply(&mut base.syn_constant, &c.syn_constant);
        apply(&mut base.syn_decorator, &c.syn_decorator);
        apply(&mut base.term_bg, &c.term_bg);
        apply(&mut base.term_fg, &c.term_fg);
        apply(&mut base.term_cursor, &c.term_cursor);
        base
    }

    pub fn to_custom_file(&self, name: &str) -> CustomThemeFile {
        use ide_core::{format_hex_color, CustomThemeColors};
        let hex = |c: Color32| format_hex_color([c.r(), c.g(), c.b(), c.a()]);
        CustomThemeFile {
            name: name.to_owned(),
            is_light: self.is_light,
            colors: CustomThemeColors {
                chrome_bg: hex(self.chrome_bg),
                panel_bg: hex(self.panel_bg),
                card_bg: hex(self.card_bg),
                input_bg: hex(self.input_bg),
                border: hex(self.border),
                divider: hex(self.divider),
                hover_bg: hex(self.hover_bg),
                selected_bg: hex(self.selected_bg),
                text_primary: hex(self.text_primary),
                text_muted: hex(self.text_muted),
                accent: hex(self.accent),
                editor_bg: hex(self.editor_bg),
                cell_bg: hex(self.cell_bg),
                gutter_bg: hex(self.gutter_bg),
                gutter_divider: hex(self.gutter_divider),
                active_line_bg: hex(self.active_line_bg),
                active_line_num: hex(self.active_line_num),
                inactive_line_num: hex(self.inactive_line_num),
                selection_bg: hex(self.selection_bg),
                caret: hex(self.caret),
                syn_plain: hex(self.syn_plain),
                syn_keyword: hex(self.syn_keyword),
                syn_string: hex(self.syn_string),
                syn_comment: hex(self.syn_comment),
                syn_number: hex(self.syn_number),
                syn_function: hex(self.syn_function),
                syn_builtin: hex(self.syn_builtin),
                syn_type: hex(self.syn_type),
                syn_parameter: hex(self.syn_parameter),
                syn_constant: hex(self.syn_constant),
                syn_decorator: hex(self.syn_decorator),
                term_bg: hex(self.term_bg),
                term_fg: hex(self.term_fg),
                term_cursor: hex(self.term_cursor),
            },
        }
    }

    pub fn highlight_color(&self, kind: HighlightKind) -> Color32 {
        match kind {
            HighlightKind::Plain | HighlightKind::Variable | HighlightKind::Operator => {
                self.syn_plain
            }
            HighlightKind::Keyword | HighlightKind::Escape => self.syn_keyword,
            HighlightKind::String => self.syn_string,
            HighlightKind::Comment => self.syn_comment,
            HighlightKind::Number => self.syn_number,
            HighlightKind::Function => self.syn_function,
            HighlightKind::Builtin => self.syn_builtin,
            HighlightKind::Type => self.syn_type,
            HighlightKind::Parameter => self.syn_parameter,
            HighlightKind::Constant | HighlightKind::Property => self.syn_constant,
            HighlightKind::Decorator => self.syn_decorator,
        }
    }

    fn jetbrains_dark() -> Self {
        Self {
            is_light: false,
            chrome_bg: Color32::from_rgb(43, 45, 48),
            panel_bg: Color32::from_rgb(35, 37, 41),
            card_bg: Color32::from_rgb(43, 45, 48),
            input_bg: Color32::from_rgb(30, 31, 34),
            border: Color32::from_rgb(67, 69, 74),
            divider: Color32::from_rgb(57, 59, 64),
            hover_bg: Color32::from_rgb(48, 51, 58),
            selected_bg: Color32::from_rgb(46, 67, 110),
            text_primary: Color32::from_rgb(228, 232, 238),
            text_muted: Color32::from_rgb(148, 154, 166),
            accent: Color32::from_rgb(53, 116, 240),
            editor_bg: Color32::from_rgb(30, 31, 34),
            cell_bg: Color32::from_rgb(24, 25, 29),
            gutter_bg: Color32::from_rgb(30, 31, 34),
            gutter_divider: Color32::from_rgb(48, 50, 56),
            active_line_bg: Color32::from_rgb(38, 40, 46),
            active_line_num: Color32::from_rgb(198, 202, 210),
            inactive_line_num: Color32::from_rgb(92, 96, 106),
            selection_bg: Color32::from_rgba_unmultiplied(33, 66, 131, 190),
            occurrence_bg: Color32::from_rgba_unmultiplied(62, 85, 74, 95),
            occurrence_stroke: Color32::from_rgba_unmultiplied(92, 130, 108, 120),
            bracket_bg: Color32::from_rgba_unmultiplied(120, 130, 148, 45),
            bracket_stroke: Color32::from_rgb(95, 108, 128),
            indent_guide: Color32::from_rgba_unmultiplied(255, 255, 255, 16),
            indent_guide_active: Color32::from_rgba_unmultiplied(255, 255, 255, 42),
            caret: Color32::from_rgb(206, 208, 214),
            caret_unfocused: Color32::from_rgba_unmultiplied(206, 208, 214, 90),
            breakpoint_dot: Color32::from_rgb(229, 83, 75),
            debug_paused_bg: Color32::from_rgba_unmultiplied(46, 86, 138, 125),
            debug_arrow: Color32::from_rgb(245, 200, 66),
            git_added: Color32::from_rgb(84, 145, 89),
            git_modified: Color32::from_rgb(55, 111, 168),
            git_deleted: Color32::from_rgb(199, 84, 80),
            fold_chevron: Color32::from_rgb(104, 108, 120),
            fold_chevron_hover: Color32::from_rgb(206, 210, 220),
            fold_pill_bg: Color32::from_rgba_unmultiplied(64, 68, 76, 170),
            fold_pill_border: Color32::from_rgb(92, 98, 110),
            fold_pill_text: Color32::from_rgb(176, 182, 194),
            syn_plain: Color32::from_rgb(188, 190, 196),
            syn_keyword: Color32::from_rgb(207, 142, 109),
            syn_string: Color32::from_rgb(106, 171, 115),
            syn_comment: Color32::from_rgb(122, 126, 133),
            syn_number: Color32::from_rgb(42, 172, 184),
            syn_function: Color32::from_rgb(86, 168, 245),
            syn_builtin: Color32::from_rgb(136, 136, 198),
            syn_type: Color32::from_rgb(78, 201, 176),
            syn_parameter: Color32::from_rgb(218, 178, 115),
            syn_constant: Color32::from_rgb(199, 125, 187),
            syn_decorator: Color32::from_rgb(179, 174, 96),
            term_bg: Color32::from_rgb(27, 28, 31),
            term_fg: Color32::from_rgb(206, 210, 218),
            term_cursor: Color32::from_rgb(210, 214, 222),
            term_ansi: dark_ansi_palette(),
        }
    }

    fn one_dark_pro() -> Self {
        Self {
            is_light: false,
            chrome_bg: Color32::from_rgb(33, 37, 43),
            panel_bg: Color32::from_rgb(29, 32, 38),
            card_bg: Color32::from_rgb(40, 44, 52),
            input_bg: Color32::from_rgb(27, 29, 35),
            border: Color32::from_rgb(62, 68, 81),
            divider: Color32::from_rgb(52, 57, 68),
            hover_bg: Color32::from_rgb(44, 49, 60),
            selected_bg: Color32::from_rgb(52, 74, 110),
            text_primary: Color32::from_rgb(215, 220, 228),
            text_muted: Color32::from_rgb(132, 140, 156),
            accent: Color32::from_rgb(97, 175, 239),
            editor_bg: Color32::from_rgb(40, 44, 52),
            cell_bg: Color32::from_rgb(33, 37, 43),
            gutter_bg: Color32::from_rgb(40, 44, 52),
            gutter_divider: Color32::from_rgb(56, 62, 74),
            active_line_bg: Color32::from_rgb(46, 51, 61),
            active_line_num: Color32::from_rgb(198, 204, 216),
            inactive_line_num: Color32::from_rgb(92, 99, 112),
            selection_bg: Color32::from_rgba_unmultiplied(62, 68, 81, 210),
            occurrence_bg: Color32::from_rgba_unmultiplied(82, 108, 92, 90),
            occurrence_stroke: Color32::from_rgba_unmultiplied(110, 148, 126, 120),
            bracket_bg: Color32::from_rgba_unmultiplied(120, 136, 160, 45),
            bracket_stroke: Color32::from_rgb(112, 128, 152),
            indent_guide: Color32::from_rgba_unmultiplied(255, 255, 255, 18),
            indent_guide_active: Color32::from_rgba_unmultiplied(255, 255, 255, 46),
            caret: Color32::from_rgb(82, 139, 255),
            caret_unfocused: Color32::from_rgba_unmultiplied(82, 139, 255, 100),
            breakpoint_dot: Color32::from_rgb(224, 108, 117),
            debug_paused_bg: Color32::from_rgba_unmultiplied(56, 98, 150, 125),
            debug_arrow: Color32::from_rgb(229, 192, 123),
            git_added: Color32::from_rgb(152, 195, 121),
            git_modified: Color32::from_rgb(97, 175, 239),
            git_deleted: Color32::from_rgb(224, 108, 117),
            fold_chevron: Color32::from_rgb(106, 112, 128),
            fold_chevron_hover: Color32::from_rgb(206, 212, 224),
            fold_pill_bg: Color32::from_rgba_unmultiplied(68, 74, 88, 170),
            fold_pill_border: Color32::from_rgb(98, 106, 124),
            fold_pill_text: Color32::from_rgb(184, 192, 206),
            syn_plain: Color32::from_rgb(171, 178, 191),
            syn_keyword: Color32::from_rgb(198, 120, 221),
            syn_string: Color32::from_rgb(152, 195, 121),
            syn_comment: Color32::from_rgb(92, 99, 112),
            syn_number: Color32::from_rgb(209, 154, 102),
            syn_function: Color32::from_rgb(97, 175, 239),
            syn_builtin: Color32::from_rgb(86, 182, 194),
            syn_type: Color32::from_rgb(229, 192, 123),
            syn_parameter: Color32::from_rgb(224, 108, 117),
            syn_constant: Color32::from_rgb(209, 154, 102),
            syn_decorator: Color32::from_rgb(86, 182, 194),
            term_bg: Color32::from_rgb(33, 37, 43),
            term_fg: Color32::from_rgb(171, 178, 191),
            term_cursor: Color32::from_rgb(82, 139, 255),
            term_ansi: dark_ansi_palette(),
        }
    }

    fn nord_dark() -> Self {
        Self {
            is_light: false,
            chrome_bg: Color32::from_rgb(41, 46, 57),
            panel_bg: Color32::from_rgb(38, 43, 53),
            card_bg: Color32::from_rgb(46, 52, 64),
            input_bg: Color32::from_rgb(36, 41, 51),
            border: Color32::from_rgb(67, 76, 94),
            divider: Color32::from_rgb(59, 66, 82),
            hover_bg: Color32::from_rgb(59, 66, 82),
            selected_bg: Color32::from_rgb(67, 94, 126),
            text_primary: Color32::from_rgb(229, 233, 240),
            text_muted: Color32::from_rgb(143, 155, 176),
            accent: Color32::from_rgb(136, 192, 208),
            editor_bg: Color32::from_rgb(46, 52, 64),
            cell_bg: Color32::from_rgb(40, 45, 56),
            gutter_bg: Color32::from_rgb(46, 52, 64),
            gutter_divider: Color32::from_rgb(59, 66, 82),
            active_line_bg: Color32::from_rgb(54, 61, 75),
            active_line_num: Color32::from_rgb(216, 222, 233),
            inactive_line_num: Color32::from_rgb(97, 110, 136),
            selection_bg: Color32::from_rgba_unmultiplied(67, 76, 94, 210),
            occurrence_bg: Color32::from_rgba_unmultiplied(94, 129, 172, 75),
            occurrence_stroke: Color32::from_rgba_unmultiplied(136, 192, 208, 120),
            bracket_bg: Color32::from_rgba_unmultiplied(136, 192, 208, 40),
            bracket_stroke: Color32::from_rgb(129, 161, 193),
            indent_guide: Color32::from_rgba_unmultiplied(216, 222, 233, 16),
            indent_guide_active: Color32::from_rgba_unmultiplied(216, 222, 233, 44),
            caret: Color32::from_rgb(216, 222, 233),
            caret_unfocused: Color32::from_rgba_unmultiplied(216, 222, 233, 90),
            breakpoint_dot: Color32::from_rgb(191, 97, 106),
            debug_paused_bg: Color32::from_rgba_unmultiplied(94, 129, 172, 115),
            debug_arrow: Color32::from_rgb(235, 203, 139),
            git_added: Color32::from_rgb(163, 190, 140),
            git_modified: Color32::from_rgb(129, 161, 193),
            git_deleted: Color32::from_rgb(191, 97, 106),
            fold_chevron: Color32::from_rgb(108, 120, 144),
            fold_chevron_hover: Color32::from_rgb(216, 222, 233),
            fold_pill_bg: Color32::from_rgba_unmultiplied(67, 76, 94, 190),
            fold_pill_border: Color32::from_rgb(106, 120, 146),
            fold_pill_text: Color32::from_rgb(210, 218, 230),
            syn_plain: Color32::from_rgb(216, 222, 233),
            syn_keyword: Color32::from_rgb(129, 161, 193),
            syn_string: Color32::from_rgb(163, 190, 140),
            syn_comment: Color32::from_rgb(108, 120, 144),
            syn_number: Color32::from_rgb(180, 142, 173),
            syn_function: Color32::from_rgb(136, 192, 208),
            syn_builtin: Color32::from_rgb(143, 188, 187),
            syn_type: Color32::from_rgb(143, 188, 187),
            syn_parameter: Color32::from_rgb(235, 203, 139),
            syn_constant: Color32::from_rgb(180, 142, 173),
            syn_decorator: Color32::from_rgb(208, 135, 112),
            term_bg: Color32::from_rgb(41, 46, 57),
            term_fg: Color32::from_rgb(216, 222, 233),
            term_cursor: Color32::from_rgb(136, 192, 208),
            term_ansi: dark_ansi_palette(),
        }
    }

    fn tokyo_night() -> Self {
        Self {
            is_light: false,
            chrome_bg: Color32::from_rgb(22, 22, 30),
            panel_bg: Color32::from_rgb(20, 20, 28),
            card_bg: Color32::from_rgb(26, 27, 38),
            input_bg: Color32::from_rgb(18, 19, 27),
            border: Color32::from_rgb(56, 62, 92),
            divider: Color32::from_rgb(41, 46, 66),
            hover_bg: Color32::from_rgb(36, 40, 59),
            selected_bg: Color32::from_rgb(46, 60, 100),
            text_primary: Color32::from_rgb(192, 202, 245),
            text_muted: Color32::from_rgb(122, 132, 172),
            accent: Color32::from_rgb(122, 162, 247),
            editor_bg: Color32::from_rgb(26, 27, 38),
            cell_bg: Color32::from_rgb(22, 22, 30),
            gutter_bg: Color32::from_rgb(26, 27, 38),
            gutter_divider: Color32::from_rgb(41, 46, 66),
            active_line_bg: Color32::from_rgb(34, 37, 54),
            active_line_num: Color32::from_rgb(169, 177, 214),
            inactive_line_num: Color32::from_rgb(86, 95, 137),
            selection_bg: Color32::from_rgba_unmultiplied(51, 70, 124, 195),
            occurrence_bg: Color32::from_rgba_unmultiplied(68, 92, 118, 88),
            occurrence_stroke: Color32::from_rgba_unmultiplied(125, 207, 255, 110),
            bracket_bg: Color32::from_rgba_unmultiplied(122, 162, 247, 42),
            bracket_stroke: Color32::from_rgb(122, 162, 247),
            indent_guide: Color32::from_rgba_unmultiplied(192, 202, 245, 16),
            indent_guide_active: Color32::from_rgba_unmultiplied(122, 162, 247, 50),
            caret: Color32::from_rgb(192, 202, 245),
            caret_unfocused: Color32::from_rgba_unmultiplied(192, 202, 245, 90),
            breakpoint_dot: Color32::from_rgb(247, 118, 142),
            debug_paused_bg: Color32::from_rgba_unmultiplied(61, 89, 161, 125),
            debug_arrow: Color32::from_rgb(224, 175, 104),
            git_added: Color32::from_rgb(158, 206, 106),
            git_modified: Color32::from_rgb(122, 162, 247),
            git_deleted: Color32::from_rgb(247, 118, 142),
            fold_chevron: Color32::from_rgb(96, 106, 148),
            fold_chevron_hover: Color32::from_rgb(192, 202, 245),
            fold_pill_bg: Color32::from_rgba_unmultiplied(56, 62, 92, 185),
            fold_pill_border: Color32::from_rgb(92, 104, 148),
            fold_pill_text: Color32::from_rgb(182, 192, 232),
            syn_plain: Color32::from_rgb(192, 202, 245),
            syn_keyword: Color32::from_rgb(187, 154, 247),
            syn_string: Color32::from_rgb(158, 206, 106),
            syn_comment: Color32::from_rgb(86, 95, 137),
            syn_number: Color32::from_rgb(255, 158, 100),
            syn_function: Color32::from_rgb(122, 162, 247),
            syn_builtin: Color32::from_rgb(125, 207, 255),
            syn_type: Color32::from_rgb(42, 195, 222),
            syn_parameter: Color32::from_rgb(224, 175, 104),
            syn_constant: Color32::from_rgb(255, 158, 100),
            syn_decorator: Color32::from_rgb(125, 207, 255),
            term_bg: Color32::from_rgb(22, 22, 30),
            term_fg: Color32::from_rgb(192, 202, 245),
            term_cursor: Color32::from_rgb(122, 162, 247),
            term_ansi: dark_ansi_palette(),
        }
    }

    fn jetbrains_light() -> Self {
        Self {
            is_light: true,
            chrome_bg: Color32::from_rgb(242, 243, 245),
            panel_bg: Color32::from_rgb(235, 237, 240),
            card_bg: Color32::from_rgb(255, 255, 255),
            input_bg: Color32::from_rgb(255, 255, 255),
            border: Color32::from_rgb(204, 208, 214),
            divider: Color32::from_rgb(218, 221, 227),
            hover_bg: Color32::from_rgb(229, 232, 238),
            selected_bg: Color32::from_rgb(212, 226, 255),
            text_primary: Color32::from_rgb(28, 30, 34),
            text_muted: Color32::from_rgb(104, 110, 122),
            accent: Color32::from_rgb(53, 116, 240),
            editor_bg: Color32::from_rgb(255, 255, 255),
            cell_bg: Color32::from_rgb(247, 248, 250),
            gutter_bg: Color32::from_rgb(247, 248, 250),
            gutter_divider: Color32::from_rgb(224, 227, 232),
            active_line_bg: Color32::from_rgb(245, 248, 255),
            active_line_num: Color32::from_rgb(40, 44, 52),
            inactive_line_num: Color32::from_rgb(154, 160, 170),
            selection_bg: Color32::from_rgba_unmultiplied(166, 210, 255, 160),
            occurrence_bg: Color32::from_rgba_unmultiplied(210, 234, 218, 175),
            occurrence_stroke: Color32::from_rgba_unmultiplied(112, 168, 132, 150),
            bracket_bg: Color32::from_rgba_unmultiplied(180, 198, 222, 85),
            bracket_stroke: Color32::from_rgb(130, 148, 172),
            indent_guide: Color32::from_rgba_unmultiplied(0, 0, 0, 18),
            indent_guide_active: Color32::from_rgba_unmultiplied(0, 0, 0, 50),
            caret: Color32::from_rgb(24, 28, 36),
            caret_unfocused: Color32::from_rgba_unmultiplied(24, 28, 36, 90),
            breakpoint_dot: Color32::from_rgb(214, 58, 54),
            debug_paused_bg: Color32::from_rgba_unmultiplied(192, 220, 255, 155),
            debug_arrow: Color32::from_rgb(214, 158, 22),
            git_added: Color32::from_rgb(46, 138, 62),
            git_modified: Color32::from_rgb(46, 106, 204),
            git_deleted: Color32::from_rgb(198, 62, 58),
            fold_chevron: Color32::from_rgb(138, 144, 156),
            fold_chevron_hover: Color32::from_rgb(44, 48, 56),
            fold_pill_bg: Color32::from_rgba_unmultiplied(226, 230, 238, 220),
            fold_pill_border: Color32::from_rgb(178, 184, 196),
            fold_pill_text: Color32::from_rgb(84, 90, 102),
            syn_plain: Color32::from_rgb(28, 30, 34),
            syn_keyword: Color32::from_rgb(0, 51, 179),
            syn_string: Color32::from_rgb(6, 125, 23),
            syn_comment: Color32::from_rgb(122, 128, 138),
            syn_number: Color32::from_rgb(23, 80, 235),
            syn_function: Color32::from_rgb(0, 98, 122),
            syn_builtin: Color32::from_rgb(102, 51, 153),
            syn_type: Color32::from_rgb(0, 118, 110),
            syn_parameter: Color32::from_rgb(138, 92, 0),
            syn_constant: Color32::from_rgb(135, 16, 148),
            syn_decorator: Color32::from_rgb(138, 124, 0),
            term_bg: Color32::from_rgb(248, 249, 251),
            term_fg: Color32::from_rgb(28, 30, 34),
            term_cursor: Color32::from_rgb(53, 116, 240),
            term_ansi: light_ansi_palette(),
        }
    }
}

fn dark_ansi_palette() -> [Color32; 16] {
    [
        Color32::from_rgb(38, 40, 44),
        Color32::from_rgb(224, 108, 117),
        Color32::from_rgb(106, 196, 120),
        Color32::from_rgb(229, 192, 123),
        Color32::from_rgb(86, 168, 245),
        Color32::from_rgb(179, 146, 240),
        Color32::from_rgb(86, 182, 194),
        Color32::from_rgb(188, 192, 200),
        Color32::from_rgb(112, 118, 130),
        Color32::from_rgb(240, 126, 122),
        Color32::from_rgb(136, 214, 148),
        Color32::from_rgb(245, 212, 145),
        Color32::from_rgb(118, 190, 255),
        Color32::from_rgb(206, 176, 255),
        Color32::from_rgb(112, 214, 224),
        Color32::from_rgb(236, 239, 244),
    ]
}

fn light_ansi_palette() -> [Color32; 16] {
    [
        Color32::from_rgb(28, 30, 34),
        Color32::from_rgb(186, 46, 46),
        Color32::from_rgb(28, 126, 44),
        Color32::from_rgb(158, 112, 0),
        Color32::from_rgb(26, 92, 196),
        Color32::from_rgb(122, 46, 168),
        Color32::from_rgb(0, 118, 136),
        Color32::from_rgb(108, 114, 126),
        Color32::from_rgb(92, 98, 110),
        Color32::from_rgb(214, 62, 62),
        Color32::from_rgb(38, 148, 56),
        Color32::from_rgb(182, 130, 0),
        Color32::from_rgb(40, 110, 224),
        Color32::from_rgb(142, 66, 196),
        Color32::from_rgb(0, 138, 158),
        Color32::from_rgb(24, 28, 34),
    ]
}

pub fn ui_font_size(ctx: &egui::Context) -> f32 {
    ctx.style()
        .text_styles
        .get(&egui::TextStyle::Body)
        .map(|f| f.size)
        .unwrap_or(14.0_f32)
}

pub fn apply_theme_to_egui(ctx: &egui::Context, theme: &IdeTheme, ui_font_size: f32) {
    let ui_font_size = ui_font_size.clamp(11.0_f32, 20.0_f32);
    let mut visuals = if theme.is_light {
        Visuals::light()
    } else {
        Visuals::dark()
    };
    visuals.panel_fill = theme.chrome_bg;
    visuals.window_fill = theme.card_bg;
    visuals.extreme_bg_color = theme.input_bg;
    visuals.faint_bg_color = theme.active_line_bg;
    visuals.selection.bg_fill = theme.selected_bg;
    visuals.selection.stroke = Stroke::new(1.0_f32, theme.accent);

    let rounding = egui::Rounding::same(5.0_f32);
    let subtle_border = Color32::from_rgba_unmultiplied(
        theme.border.r(),
        theme.border.g(),
        theme.border.b(),
        if theme.is_light { 165 } else { 125 },
    );
    let subtle_hover_fill = if theme.is_light {
        Color32::from_rgba_unmultiplied(24, 32, 48, 16)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 18)
    };
    let subtle_active_fill = if theme.is_light {
        Color32::from_rgba_unmultiplied(24, 32, 48, 28)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 28)
    };
    let subtle_idle_fill = if theme.is_light {
        Color32::from_rgb(246, 247, 249)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 8)
    };

    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, theme.divider);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, theme.text_primary);
    visuals.widgets.noninteractive.rounding = rounding;

    visuals.widgets.inactive.weak_bg_fill = subtle_idle_fill;
    visuals.widgets.inactive.bg_fill = subtle_idle_fill;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, subtle_border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, theme.text_primary);
    visuals.widgets.inactive.rounding = rounding;

    visuals.widgets.hovered.weak_bg_fill = subtle_hover_fill;
    visuals.widgets.hovered.bg_fill = theme.hover_bg;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, theme.border);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, theme.text_primary);
    visuals.widgets.hovered.rounding = rounding;
    visuals.widgets.hovered.expansion = 0.0_f32;

    visuals.widgets.active.weak_bg_fill = subtle_active_fill;
    visuals.widgets.active.bg_fill = theme.selected_bg;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, theme.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, theme.text_primary);
    visuals.widgets.active.rounding = rounding;
    visuals.widgets.active.expansion = 0.0_f32;

    visuals.widgets.open.weak_bg_fill = subtle_hover_fill;
    visuals.widgets.open.bg_fill = theme.hover_bg;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, theme.accent);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, theme.text_primary);
    visuals.widgets.open.rounding = rounding;

    visuals.window_rounding = egui::Rounding::same(6.0_f32);
    visuals.menu_rounding = egui::Rounding::same(6.0_f32);
    visuals.popup_shadow = egui::epaint::Shadow {
        offset: egui::vec2(0.0_f32, 6.0_f32),
        blur: 16.0_f32,
        spread: 0.0_f32,
        color: Color32::from_rgba_unmultiplied(0, 0, 0, if theme.is_light { 36 } else { 115 }),
    };

    ctx.set_visuals(visuals);
    ctx.style_mut(|style| {
        style.text_styles.insert(
            egui::TextStyle::Body,
            egui::FontId::proportional(ui_font_size),
        );
        style.text_styles.insert(
            egui::TextStyle::Button,
            egui::FontId::proportional(ui_font_size),
        );
        style.text_styles.insert(
            egui::TextStyle::Small,
            egui::FontId::proportional((ui_font_size - 1.5_f32).max(11.0_f32)),
        );
        style.text_styles.insert(
            egui::TextStyle::Heading,
            egui::FontId::proportional(ui_font_size + 4.5_f32),
        );
        style.text_styles.insert(
            egui::TextStyle::Monospace,
            egui::FontId::monospace((ui_font_size - 0.5_f32).max(11.0_f32)),
        );
        style.spacing.button_padding = egui::vec2(8.0_f32, 4.0_f32);
        style.spacing.combo_height = 240.0_f32;
        style.spacing.interact_size.y = (ui_font_size + 8.0_f32).max(22.0_f32);
        style.spacing.menu_margin = egui::Margin::same(6.0_f32);
    });
}

pub fn discover_system_coding_fonts() -> Vec<DiscoveredFont> {
    const CANDIDATES: &[(&str, &str)] = &[
        ("JetBrains Mono", "JetBrainsMono-Regular.ttf"),
        ("Cascadia Mono", "CascadiaMono.ttf"),
        ("Cascadia Code", "CascadiaCode.ttf"),
        ("Consolas", "consola.ttf"),
        ("Fira Code", "FiraCode-Regular.ttf"),
        ("DejaVu Sans Mono", "DejaVuSansMono.ttf"),
    ];

    let mut dirs = Vec::new();
    #[cfg(target_os = "windows")]
    {
        dirs.push(PathBuf::from(r"C:\Windows\Fonts"));
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local).join(r"Microsoft\Windows\Fonts"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        dirs.push(PathBuf::from("/Library/Fonts"));
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join("Library/Fonts"));
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        dirs.push(PathBuf::from("/usr/share/fonts"));
        dirs.push(PathBuf::from("/usr/local/share/fonts"));
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join(".local/share/fonts"));
            dirs.push(PathBuf::from(home).join(".fonts"));
        }
    }

    let mut found = Vec::new();
    for (display_name, file_name) in CANDIDATES {
        if let Some(path) = find_font_file(&dirs, file_name) {
            found.push(DiscoveredFont {
                display_name: (*display_name).to_owned(),
                path,
            });
        }
    }
    found
}

fn find_font_file(dirs: &[PathBuf], file_name: &str) -> Option<PathBuf> {
    for dir in dirs {
        let direct = dir.join(file_name);
        if direct.is_file() {
            return Some(direct);
        }
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    let nested = p.join(file_name);
                    if nested.is_file() {
                        return Some(nested);
                    }
                }
            }
        }
    }
    None
}

pub fn find_persian_fallback_font(custom_fonts: &[CustomFontInfo]) -> Option<PathBuf> {
    // Prefer downloaded/imported Vazirmatn font first.
    if let Some(exact) = custom_fonts
        .iter()
        .find(|f| f.file_name.eq_ignore_ascii_case(VAZIRMATN_FILENAME))
    {
        return Some(exact.path.clone());
    }
    if let Some(vazir) = custom_fonts
        .iter()
        .find(|f| f.name.to_ascii_lowercase().contains("vazir"))
    {
        return Some(vazir.path.clone());
    }

    let mut dirs = Vec::new();
    #[cfg(target_os = "windows")]
    {
        dirs.push(PathBuf::from(r"C:\Windows\Fonts"));
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local).join(r"Microsoft\Windows\Fonts"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        dirs.push(PathBuf::from("/Library/Fonts"));
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join("Library/Fonts"));
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        dirs.push(PathBuf::from("/usr/share/fonts"));
        dirs.push(PathBuf::from("/usr/local/share/fonts"));
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join(".local/share/fonts"));
            dirs.push(PathBuf::from(home).join(".fonts"));
        }
    }

    for candidate in [
        "Vazirmatn-Regular.ttf",
        "tahoma.ttf",
        "segoeui.ttf",
        "arial.ttf",
        "DejaVuSans.ttf",
        "NotoSansArabic-Regular.ttf",
    ] {
        if let Some(p) = find_font_file(&dirs, candidate) {
            return Some(p);
        }
    }
    None
}

pub fn apply_editor_font(
    ctx: &egui::Context,
    font_choice: &str,
    available_fonts: &[DiscoveredFont],
    custom_fonts: &[CustomFontInfo],
    persian_fallback_enabled: bool,
) {
    let mut fonts = FontDefinitions::default();
    if font_choice != "Built-in" {
        let selected_custom = custom_fonts
            .iter()
            .find(|f| f.name == font_choice || f.file_name == font_choice);
        let selected_system = if font_choice == "Auto" {
            available_fonts.first()
        } else {
            available_fonts
                .iter()
                .find(|f| f.display_name == font_choice)
                .or_else(|| available_fonts.first())
        };

        if let Some(custom) = selected_custom {
            if let Ok(bytes) = fs::read(&custom.path) {
                let key = format!("custom:{}", custom.name);
                fonts.font_data.insert(key.clone(), FontData::from_owned(bytes));
                fonts
                    .families
                    .entry(FontFamily::Monospace)
                    .or_default()
                    .insert(0, key);
            }
        } else if let Some(font) = selected_system {
            if let Ok(bytes) = fs::read(&font.path) {
                let key = font.display_name.clone();
                fonts.font_data.insert(key.clone(), FontData::from_owned(bytes));
                fonts
                    .families
                    .entry(FontFamily::Monospace)
                    .or_default()
                    .insert(0, key);
            }
        }
    }

    // Append Persian/Arabic glyph fallback at the END of both families so Latin/monospace
    // metrics stay intact while Persian filenames, UI labels, and comments remain readable.
    if persian_fallback_enabled {
        if let Some(fa_path) = find_persian_fallback_font(custom_fonts) {
            if let Ok(bytes) = fs::read(&fa_path) {
                let key = "pyrust_persian_fallback".to_owned();
                fonts.font_data.insert(key.clone(), FontData::from_owned(bytes));
                fonts
                    .families
                    .entry(FontFamily::Proportional)
                    .or_default()
                    .push(key.clone());
                fonts
                    .families
                    .entry(FontFamily::Monospace)
                    .or_default()
                    .push(key);
            }
        }
    }
    ctx.set_fonts(fonts);
}

pub type TitleBarThemeKey = (bool, Color32, Color32);

pub(crate) fn title_bar_theme_key(theme: &IdeTheme) -> TitleBarThemeKey {
    (!theme.is_light, theme.chrome_bg, theme.text_primary)
}

/// Converts an RGB `Color32` to Win32 `COLORREF` format (`0x00BBGGRR`, NOT `0x00RRGGBB`).
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
pub(crate) const fn color32_to_colorref(color: Color32) -> u32 {
    (color.r() as u32) | ((color.g() as u32) << 8) | ((color.b() as u32) << 16)
}

#[cfg(target_os = "windows")]
pub fn apply_windows_title_bar_theme(
    handle_result: Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError>,
    theme: &IdeTheme,
) -> Option<TitleBarThemeKey> {
    use raw_window_handle::RawWindowHandle;
    use std::ffi::c_void;
    use std::mem::size_of;

    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_CAPTION_COLOR: u32 = 35;
    const DWMWA_TEXT_COLOR: u32 = 36;

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: isize,
            dw_attribute: u32,
            pv_attribute: *const c_void,
            cb_attribute: u32,
        ) -> i32;
    }

    let handle = handle_result.ok()?;
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return None;
    };
    let hwnd = win32.hwnd.get();
    let key = title_bar_theme_key(theme);
    let dark_mode_flag: i32 = i32::from(key.0);
    let caption_colorref: u32 = color32_to_colorref(key.1);
    let text_colorref: u32 = color32_to_colorref(key.2);

    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_mode_flag as *const i32).cast::<c_void>(),
            size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&caption_colorref as *const u32).cast::<c_void>(),
            size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR,
            (&text_colorref as *const u32).cast::<c_void>(),
            size_of::<u32>() as u32,
        );
    }

    Some(key)
}

#[cfg(test)]
mod tests {
    use super::{color32_to_colorref, title_bar_theme_key, IdeTheme};
    use egui::Color32;
    use ide_core::ThemeId;

    #[test]
    fn color32_converts_to_win32_bgr_colorref() {
        assert_eq!(color32_to_colorref(Color32::from_rgb(0x11, 0x22, 0x33)), 0x0033_2211);
        assert_eq!(color32_to_colorref(Color32::from_rgb(0xFF, 0x00, 0x00)), 0x0000_00FF);
        assert_eq!(color32_to_colorref(Color32::from_rgb(0x00, 0x00, 0xFF)), 0x00FF_0000);
        assert_eq!(color32_to_colorref(Color32::from_rgb(0x2B, 0x2D, 0x30)), 0x0030_2D2B);

        let dark = IdeTheme::from_id(ThemeId::JetBrainsDark);
        assert_eq!(
            title_bar_theme_key(&dark),
            (true, dark.chrome_bg, dark.text_primary)
        );
        let light = IdeTheme::from_id(ThemeId::JetBrainsLight);
        assert_eq!(
            title_bar_theme_key(&light),
            (false, light.chrome_bg, light.text_primary)
        );
    }
}
