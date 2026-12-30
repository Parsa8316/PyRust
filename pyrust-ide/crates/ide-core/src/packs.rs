use crate::i18n::builtin_persian_locale_json;
use crate::settings::config_dir;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use zip::ZipArchive;

pub const VAZIRMATN_REGULAR_URL: &str =
    "https://raw.githubusercontent.com/rastikerdar/vazirmatn/v33.003/fonts/ttf/Vazirmatn-Regular.ttf";
pub const VAZIRMATN_FILENAME: &str = "Vazirmatn-Regular.ttf";
const MAX_ICON_ENTRY_BYTES: u64 = 2 * 1024 * 1024;
const MAX_META_FILE_BYTES: u64 = 512 * 1024;
const LICENSE_PREVIEW_MAX_CHARS: usize = 2_000;

const VSCODE_ICONS_LICENSE: &str =
    "CC BY-SA 4.0 (icons) / MIT (code) -- Copyright The vscode-icons Contributors";
const VSCODE_ICONS_URL: &str = "https://github.com/vscode-icons/vscode-icons";

pub fn packs_dir() -> PathBuf {
    config_dir().join("packs")
}

pub fn themes_dir() -> PathBuf {
    packs_dir().join("themes")
}

pub fn fonts_dir() -> PathBuf {
    packs_dir().join("fonts")
}

pub fn icons_dir() -> PathBuf {
    packs_dir().join("icons")
}

pub fn locales_dir() -> PathBuf {
    packs_dir().join("locales")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomThemeColors {
    pub chrome_bg: String,
    pub panel_bg: String,
    pub card_bg: String,
    pub input_bg: String,
    pub border: String,
    pub divider: String,
    pub hover_bg: String,
    pub selected_bg: String,
    pub text_primary: String,
    pub text_muted: String,
    pub accent: String,

    pub editor_bg: String,
    pub cell_bg: String,
    pub gutter_bg: String,
    pub gutter_divider: String,
    pub active_line_bg: String,
    pub active_line_num: String,
    pub inactive_line_num: String,
    pub selection_bg: String,
    pub caret: String,

    pub syn_plain: String,
    pub syn_keyword: String,
    pub syn_string: String,
    pub syn_comment: String,
    pub syn_number: String,
    pub syn_function: String,
    pub syn_builtin: String,
    pub syn_type: String,
    pub syn_parameter: String,
    pub syn_constant: String,
    pub syn_decorator: String,

    pub term_bg: String,
    pub term_fg: String,
    pub term_cursor: String,
}

impl Default for CustomThemeColors {
    fn default() -> Self {
        Self {
            chrome_bg: "#2B2D30".to_owned(),
            panel_bg: "#232529".to_owned(),
            card_bg: "#2B2D30".to_owned(),
            input_bg: "#1E1F22".to_owned(),
            border: "#43454A".to_owned(),
            divider: "#393B40".to_owned(),
            hover_bg: "#30333A".to_owned(),
            selected_bg: "#2E436E".to_owned(),
            text_primary: "#E4E8EE".to_owned(),
            text_muted: "#949AA6".to_owned(),
            accent: "#3574F0".to_owned(),
            editor_bg: "#1E1F22".to_owned(),
            cell_bg: "#18191D".to_owned(),
            gutter_bg: "#1E1F22".to_owned(),
            gutter_divider: "#303238".to_owned(),
            active_line_bg: "#26282E".to_owned(),
            active_line_num: "#C6CAD2".to_owned(),
            inactive_line_num: "#5C606A".to_owned(),
            selection_bg: "#214283BE".to_owned(),
            caret: "#CED0D6".to_owned(),
            syn_plain: "#BCBEC4".to_owned(),
            syn_keyword: "#CF8E6D".to_owned(),
            syn_string: "#6AAB73".to_owned(),
            syn_comment: "#7A7E85".to_owned(),
            syn_number: "#2AACB8".to_owned(),
            syn_function: "#56A8F5".to_owned(),
            syn_builtin: "#8888C6".to_owned(),
            syn_type: "#4EC9B0".to_owned(),
            syn_parameter: "#DAB273".to_owned(),
            syn_constant: "#C77DBB".to_owned(),
            syn_decorator: "#B3AE60".to_owned(),
            term_bg: "#1B1C1F".to_owned(),
            term_fg: "#CED2DA".to_owned(),
            term_cursor: "#D2D6DE".to_owned(),
        }
    }
}

impl CustomThemeColors {
    pub fn light_defaults() -> Self {
        Self {
            chrome_bg: "#F2F3F5".to_owned(),
            panel_bg: "#EBEDF0".to_owned(),
            card_bg: "#FFFFFF".to_owned(),
            input_bg: "#FFFFFF".to_owned(),
            border: "#CCD0D6".to_owned(),
            divider: "#DADDE3".to_owned(),
            hover_bg: "#E5E8EE".to_owned(),
            selected_bg: "#D4E2FF".to_owned(),
            text_primary: "#1C1E22".to_owned(),
            text_muted: "#686E7A".to_owned(),
            accent: "#3574F0".to_owned(),
            editor_bg: "#FFFFFF".to_owned(),
            cell_bg: "#F7F8FA".to_owned(),
            gutter_bg: "#F7F8FA".to_owned(),
            gutter_divider: "#E0E3E8".to_owned(),
            active_line_bg: "#F5F8FF".to_owned(),
            active_line_num: "#282C34".to_owned(),
            inactive_line_num: "#9AA0AA".to_owned(),
            selection_bg: "#A6D2FFA0".to_owned(),
            caret: "#181C24".to_owned(),
            syn_plain: "#1C1E22".to_owned(),
            syn_keyword: "#0033B3".to_owned(),
            syn_string: "#067D17".to_owned(),
            syn_comment: "#7A808A".to_owned(),
            syn_number: "#1750EB".to_owned(),
            syn_function: "#00627A".to_owned(),
            syn_builtin: "#663399".to_owned(),
            syn_type: "#00766E".to_owned(),
            syn_parameter: "#8A5C00".to_owned(),
            syn_constant: "#871094".to_owned(),
            syn_decorator: "#8A7C00".to_owned(),
            term_bg: "#F8F9FB".to_owned(),
            term_fg: "#1C1E22".to_owned(),
            term_cursor: "#3574F0".to_owned(),
        }
    }

    fn all_fields(&self) -> &[(&'static str, &str)] {
        // Not borrow-returning static list; validate inline in `validate()`.
        &[]
    }

    pub fn validate(&self) -> Result<(), String> {
        let _ = self.all_fields();
        let pairs: [(&str, &str); 34] = [
            ("chrome_bg", &self.chrome_bg),
            ("panel_bg", &self.panel_bg),
            ("card_bg", &self.card_bg),
            ("input_bg", &self.input_bg),
            ("border", &self.border),
            ("divider", &self.divider),
            ("hover_bg", &self.hover_bg),
            ("selected_bg", &self.selected_bg),
            ("text_primary", &self.text_primary),
            ("text_muted", &self.text_muted),
            ("accent", &self.accent),
            ("editor_bg", &self.editor_bg),
            ("cell_bg", &self.cell_bg),
            ("gutter_bg", &self.gutter_bg),
            ("gutter_divider", &self.gutter_divider),
            ("active_line_bg", &self.active_line_bg),
            ("active_line_num", &self.active_line_num),
            ("inactive_line_num", &self.inactive_line_num),
            ("selection_bg", &self.selection_bg),
            ("caret", &self.caret),
            ("syn_plain", &self.syn_plain),
            ("syn_keyword", &self.syn_keyword),
            ("syn_string", &self.syn_string),
            ("syn_comment", &self.syn_comment),
            ("syn_number", &self.syn_number),
            ("syn_function", &self.syn_function),
            ("syn_builtin", &self.syn_builtin),
            ("syn_type", &self.syn_type),
            ("syn_parameter", &self.syn_parameter),
            ("syn_constant", &self.syn_constant),
            ("syn_decorator", &self.syn_decorator),
            ("term_bg", &self.term_bg),
            ("term_fg", &self.term_fg),
            ("term_cursor", &self.term_cursor),
        ];
        for (field, hex) in pairs {
            parse_hex_color(hex)
                .map_err(|e| format!("Invalid color for '{field}' ({hex}): {e}"))?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomThemeFile {
    pub name: String,
    pub is_light: bool,
    pub colors: CustomThemeColors,
}

impl Default for CustomThemeFile {
    fn default() -> Self {
        Self {
            name: "Custom Theme".to_owned(),
            is_light: false,
            colors: CustomThemeColors::default(),
        }
    }
}

impl CustomThemeFile {
    pub fn id(&self) -> String {
        slugify_id(&self.name)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("Theme 'name' cannot be empty.".to_owned());
        }
        if slugify_id(&self.name).is_empty() {
            return Err("Theme 'name' must contain letters or digits.".to_owned());
        }
        self.colors.validate()
    }
}

/// Parses `#RRGGBB` or `#RRGGBBAA` into `[r, g, b, a]`.
pub fn parse_hex_color(hex: &str) -> Result<[u8; 4], String> {
    let stripped = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    match stripped.len() {
        6 => {
            let r = u8::from_str_radix(&stripped[0..2], 16)
                .map_err(|_| "expected hex digits".to_owned())?;
            let g = u8::from_str_radix(&stripped[2..4], 16)
                .map_err(|_| "expected hex digits".to_owned())?;
            let b = u8::from_str_radix(&stripped[4..6], 16)
                .map_err(|_| "expected hex digits".to_owned())?;
            Ok([r, g, b, 255])
        }
        8 => {
            let r = u8::from_str_radix(&stripped[0..2], 16)
                .map_err(|_| "expected hex digits".to_owned())?;
            let g = u8::from_str_radix(&stripped[2..4], 16)
                .map_err(|_| "expected hex digits".to_owned())?;
            let b = u8::from_str_radix(&stripped[4..6], 16)
                .map_err(|_| "expected hex digits".to_owned())?;
            let a = u8::from_str_radix(&stripped[6..8], 16)
                .map_err(|_| "expected hex digits".to_owned())?;
            Ok([r, g, b, a])
        }
        _ => Err("expected #RRGGBB or #RRGGBBAA".to_owned()),
    }
}

pub fn format_hex_color(rgba: [u8; 4]) -> String {
    if rgba[3] == 255 {
        format!("#{:02X}{:02X}{:02X}", rgba[0], rgba[1], rgba[2])
    } else {
        format!(
            "#{:02X}{:02X}{:02X}{:02X}",
            rgba[0], rgba[1], rgba[2], rgba[3]
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomFontInfo {
    pub name: String,
    pub file_name: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IconPackMeta {
    pub name: String,
    #[serde(default)]
    pub icon_count: usize,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub source_url: String,
    #[serde(skip)]
    pub dir: PathBuf,
    #[serde(skip)]
    pub icons_dir: PathBuf,
    #[serde(skip)]
    pub license_text_preview: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PersianPackResult {
    pub locale_path: PathBuf,
    pub font_path: Option<PathBuf>,
    pub font_error: Option<String>,
}

pub fn validate_and_import_theme(src_json: &Path) -> Result<CustomThemeFile, String> {
    validate_and_import_theme_in(&themes_dir(), src_json)
}

pub fn validate_and_import_theme_in(
    target_themes_dir: &Path,
    src_json: &Path,
) -> Result<CustomThemeFile, String> {
    let raw = fs::read_to_string(src_json)
        .map_err(|e| format!("Failed to read theme JSON '{}': {e}", src_json.display()))?;
    let mut parsed: CustomThemeFile = serde_json::from_str(&raw)
        .map_err(|e| format!("Invalid theme JSON format: {e}"))?;
    parsed.name = parsed.name.trim().to_owned();
    parsed.validate()?;
    fs::create_dir_all(target_themes_dir)
        .map_err(|e| format!("Failed to create themes directory: {e}"))?;
    let dest = target_themes_dir.join(format!("{}.json", parsed.id()));
    export_theme_json(&parsed, &dest)?;
    Ok(parsed)
}

pub fn export_theme_json(theme: &CustomThemeFile, dest: &Path) -> Result<(), String> {
    theme.validate()?;
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create destination folder: {e}"))?;
    }
    let json = serde_json::to_string_pretty(theme)
        .map_err(|e| format!("Failed to serialize theme JSON: {e}"))?;
    write_bytes_atomic(dest, json.as_bytes())
        .map_err(|e| format!("Failed to write theme JSON '{}': {e}", dest.display()))
}

pub fn list_custom_themes() -> Vec<CustomThemeFile> {
    list_custom_themes_in(&themes_dir())
}

pub fn list_custom_themes_in(dir: &Path) -> Vec<CustomThemeFile> {
    let mut themes = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return themes;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        {
            if let Ok(raw) = fs::read_to_string(&path) {
                if let Ok(theme) = serde_json::from_str::<CustomThemeFile>(&raw) {
                    if theme.validate().is_ok() {
                        themes.push(theme);
                    }
                }
            }
        }
    }
    themes.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    themes
}

pub fn delete_custom_theme(id: &str) -> Result<(), String> {
    delete_custom_theme_in(&themes_dir(), id)
}

pub fn delete_custom_theme_in(dir: &Path, id: &str) -> Result<(), String> {
    let safe_id = slugify_id(id);
    if safe_id.is_empty() {
        return Err("Invalid theme ID.".to_owned());
    }
    let direct = dir.join(format!("{safe_id}.json"));
    if direct.is_file() {
        return fs::remove_file(&direct)
            .map_err(|e| format!("Failed to delete theme '{safe_id}': {e}"));
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if let Ok(raw) = fs::read_to_string(&p) {
                if let Ok(theme) = serde_json::from_str::<CustomThemeFile>(&raw) {
                    if theme.name == id || theme.id() == safe_id {
                        return fs::remove_file(&p)
                            .map_err(|e| format!("Failed to delete theme '{id}': {e}"));
                    }
                }
            }
        }
    }
    Err(format!("Custom theme '{id}' not found."))
}

/// Validates TrueType (`.ttf`) or OpenType (`.otf`) header magic bytes.
pub fn validate_font_bytes(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 12 {
        return Err("Font file is too small or truncated.".to_owned());
    }
    let magic = &bytes[0..4];
    let ok = magic == [0x00, 0x01, 0x00, 0x00]
        || magic == b"OTTO"
        || magic == b"true"
        || magic == b"typ1"
        || magic == b"ttcf";
    if ok {
        Ok(())
    } else {
        Err("File is not a valid TrueType (.ttf) or OpenType (.otf) font.".to_owned())
    }
}

pub fn import_font_file(src: &Path) -> Result<PathBuf, String> {
    import_font_file_in(&fonts_dir(), src)
}

pub fn import_font_file_in(target_fonts_dir: &Path, src: &Path) -> Result<PathBuf, String> {
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if ext != "ttf" && ext != "otf" {
        return Err("Only .ttf and .otf font files are supported.".to_owned());
    }
    let bytes = fs::read(src)
        .map_err(|e| format!("Failed to read font file '{}': {e}", src.display()))?;
    validate_font_bytes(&bytes)?;
    let file_name = src
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "Font file has an invalid name.".to_owned())?;
    let safe_name = sanitize_simple_filename(file_name)?;
    fs::create_dir_all(target_fonts_dir)
        .map_err(|e| format!("Failed to create fonts directory: {e}"))?;
    let dest = target_fonts_dir.join(safe_name);
    write_bytes_atomic(&dest, &bytes)
        .map_err(|e| format!("Failed to copy font to '{}': {e}", dest.display()))?;
    Ok(dest)
}

pub fn list_custom_fonts() -> Vec<CustomFontInfo> {
    list_custom_fonts_in(&fonts_dir())
}

pub fn list_custom_fonts_in(dir: &Path) -> Vec<CustomFontInfo> {
    let mut fonts = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return fonts;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase());
        if !matches!(ext.as_deref(), Some("ttf" | "otf")) {
            continue;
        }
        let file_name = entry.file_name().to_string_lossy().into_owned();
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| file_name.clone());
        fonts.push(CustomFontInfo {
            name,
            file_name,
            path,
        });
    }
    fonts.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    fonts
}

pub fn delete_custom_font(name: &str) -> Result<(), String> {
    delete_custom_font_in(&fonts_dir(), name)
}

pub fn delete_custom_font_in(dir: &Path, name: &str) -> Result<(), String> {
    for info in list_custom_fonts_in(dir) {
        if info.name == name || info.file_name == name {
            return fs::remove_file(&info.path)
                .map_err(|e| format!("Failed to delete font '{name}': {e}"));
        }
    }
    Err(format!("Custom font '{name}' not found."))
}

/// Validates a zip entry path against Zip Slip (`..`, leading `/`, drive prefixes, null bytes).
pub fn safe_zip_entry_components(entry_name: &str) -> Option<Vec<String>> {
    if entry_name.is_empty() || entry_name.contains('\0') {
        return None;
    }
    if entry_name.starts_with('/') || entry_name.starts_with('\\') {
        return None;
    }
    let normalized = entry_name.replace('\\', "/");
    let mut parts = Vec::new();
    for comp in Path::new(&normalized).components() {
        match comp {
            Component::Normal(s) => {
                let text = s.to_str()?;
                if text.is_empty() || text.contains(':') {
                    return None;
                }
                parts.push(text.to_owned());
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!parts.is_empty()).then_some(parts)
}

pub fn import_icon_pack_zip(
    zip_path: &Path,
    pack_name: Option<&str>,
) -> Result<IconPackMeta, String> {
    import_icon_pack_zip_in(&icons_dir(), zip_path, pack_name)
}

pub fn import_icon_pack_zip_in(
    target_icons_root: &Path,
    zip_path: &Path,
    pack_name: Option<&str>,
) -> Result<IconPackMeta, String> {
    let raw_name = pack_name
        .map(str::to_owned)
        .or_else(|| {
            zip_path
                .file_stem()
                .map(|s| strip_archive_branch_suffix(&s.to_string_lossy()))
        })
        .unwrap_or_else(|| "custom-icons".to_owned());
    let name = sanitize_pack_name(&raw_name)?;

    let file = File::open(zip_path)
        .map_err(|e| format!("Failed to open icon pack zip '{}': {e}", zip_path.display()))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| format!("Failed to read zip archive '{}': {e}", zip_path.display()))?;

    fs::create_dir_all(target_icons_root)
        .map_err(|e| format!("Failed to create icons directory: {e}"))?;

    let staging = target_icons_root.join(format!(".tmp_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    let staging_icons = staging.join("icons");
    fs::create_dir_all(&staging_icons)
        .map_err(|e| format!("Failed to prepare icon pack staging directory: {e}"))?;

    let mut icon_count = 0usize;
    let mut looks_like_vscode_icons = zip_path
        .file_name()
        .is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().contains("vscode-icons"));
    let mut saw_license_text = String::new();

    for i in 0..archive.len() {
        let mut entry = match archive.by_index(i) {
            Ok(e) => e,
            Err(_) => continue,
        };
        if entry.is_dir() {
            continue;
        }
        let Ok(raw_entry_name) = entry.name() else {
            continue;
        };
        let raw_entry_name = raw_entry_name.into_owned();
        // Strictly reject Zip Slip / absolute / drive-prefixed entries.
        let Some(parts) = safe_zip_entry_components(&raw_entry_name) else {
            continue;
        };
        if parts
            .iter()
            .any(|p| p.to_ascii_lowercase().contains("vscode-icons"))
        {
            looks_like_vscode_icons = true;
        }
        let base_name = match parts.last() {
            Some(b) => b.clone(),
            None => continue,
        };
        let lower_base = base_name.to_ascii_lowercase();
        let inside_icons_dir = parts
            .iter()
            .rev()
            .skip(1)
            .any(|p| p.eq_ignore_ascii_case("icons"));
        let is_icon_ext = lower_base.ends_with(".svg") || lower_base.ends_with(".png");

        if is_icon_ext && (inside_icons_dir || parts.len() <= 2) {
            if entry.size() > MAX_ICON_ENTRY_BYTES {
                continue;
            }
            let mut buf = Vec::with_capacity(entry.size().min(MAX_ICON_ENTRY_BYTES) as usize);
            if entry
                .by_ref()
                .take(MAX_ICON_ENTRY_BYTES)
                .read_to_end(&mut buf)
                .is_ok()
                && !buf.is_empty()
            {
                let out_path = staging_icons.join(&base_name);
                if !out_path.exists() && fs::write(&out_path, &buf).is_ok() {
                    icon_count += 1;
                }
            }
            continue;
        }

        // Preserve top-level license / notice / readme files.
        let is_doc = matches!(
            lower_base.as_str(),
            "license" | "license.md" | "license.txt" | "notice" | "notice.txt" | "readme.md"
        );
        if is_doc && parts.len() <= 2 && entry.size() <= MAX_META_FILE_BYTES {
            let mut buf = Vec::new();
            if entry
                .by_ref()
                .take(MAX_META_FILE_BYTES)
                .read_to_end(&mut buf)
                .is_ok()
            {
                let out_path = staging.join(&base_name);
                if !out_path.exists() {
                    let _ = fs::write(&out_path, &buf);
                }
                if lower_base.starts_with("license") || lower_base.starts_with("notice") {
                    let text = String::from_utf8_lossy(&buf);
                    if saw_license_text.is_empty() {
                        saw_license_text = text.into_owned();
                    }
                    if saw_license_text.to_ascii_lowercase().contains("vscode-icons")
                        || saw_license_text.to_ascii_lowercase().contains("cc by-sa")
                    {
                        looks_like_vscode_icons = true;
                    }
                }
            }
        }
    }

    if icon_count == 0 {
        let _ = fs::remove_dir_all(&staging);
        return Err("No .svg or .png icons found inside the zip archive.".to_owned());
    }

    let (license, source_url) = if looks_like_vscode_icons {
        (VSCODE_ICONS_LICENSE.to_owned(), VSCODE_ICONS_URL.to_owned())
    } else if !saw_license_text.trim().is_empty() {
        let first_line = saw_license_text
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("See included LICENSE file")
            .to_owned();
        (first_line, String::new())
    } else {
        ("Custom icon pack (verify source license)".to_owned(), String::new())
    };

    let dest_dir = target_icons_root.join(&name);
    let mut meta = IconPackMeta {
        name: name.clone(),
        icon_count,
        license,
        source_url,
        dir: dest_dir.clone(),
        icons_dir: dest_dir.join("icons"),
        license_text_preview: preview_text(&saw_license_text),
    };
    let meta_json = serde_json::to_string_pretty(&meta)
        .map_err(|e| format!("Failed to serialize pack.json: {e}"))?;
    fs::write(staging.join("pack.json"), meta_json.as_bytes())
        .map_err(|e| format!("Failed to write pack.json: {e}"))?;

    if dest_dir.exists() {
        let _ = fs::remove_dir_all(&dest_dir);
    }
    fs::rename(&staging, &dest_dir).map_err(|e| {
        let _ = fs::remove_dir_all(&staging);
        format!("Failed to finalize icon pack '{name}': {e}")
    })?;
    meta.license_text_preview = read_license_preview(&meta.dir);
    Ok(meta)
}

pub fn import_icon_pack_folder(
    folder_path: &Path,
    pack_name: Option<&str>,
) -> Result<IconPackMeta, String> {
    import_icon_pack_folder_in(&icons_dir(), folder_path, pack_name)
}

pub fn import_icon_pack_folder_in(
    target_icons_root: &Path,
    folder_path: &Path,
    pack_name: Option<&str>,
) -> Result<IconPackMeta, String> {
    if !folder_path.is_dir() {
        return Err(format!(
            "Icon pack folder does not exist: {}",
            folder_path.display()
        ));
    }
    let raw_name = pack_name
        .map(str::to_owned)
        .or_else(|| {
            folder_path
                .file_name()
                .map(|s| strip_archive_branch_suffix(&s.to_string_lossy()))
        })
        .unwrap_or_else(|| "custom-icons".to_owned());
    let name = sanitize_pack_name(&raw_name)?;

    fs::create_dir_all(target_icons_root)
        .map_err(|e| format!("Failed to create icons directory: {e}"))?;

    let staging = target_icons_root.join(format!(".tmp_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    let staging_icons = staging.join("icons");
    fs::create_dir_all(&staging_icons)
        .map_err(|e| format!("Failed to prepare staging directory: {e}"))?;

    let src_icons = if folder_path.join("icons").is_dir() {
        folder_path.join("icons")
    } else {
        folder_path.to_path_buf()
    };

    let mut icon_count = 0usize;
    if let Ok(entries) = fs::read_dir(&src_icons) {
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let base = entry.file_name().to_string_lossy().into_owned();
            let lower = base.to_ascii_lowercase();
            if lower.ends_with(".svg") || lower.ends_with(".png") {
                if fs::copy(&p, staging_icons.join(&base)).is_ok() {
                    icon_count += 1;
                }
            }
        }
    }

    if icon_count == 0 {
        let _ = fs::remove_dir_all(&staging);
        return Err("No .svg or .png icons found in the selected folder.".to_owned());
    }

    let mut saw_license_text = String::new();
    let mut looks_like_vscode_icons = folder_path
        .file_name()
        .is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().contains("vscode-icons"));
    for candidate in [
        "LICENSE",
        "LICENSE.md",
        "LICENSE.txt",
        "NOTICE",
        "NOTICE.txt",
        "README.md",
    ] {
        let src_doc = folder_path.join(candidate);
        if src_doc.is_file() {
            let _ = fs::copy(&src_doc, staging.join(candidate));
            if candidate.starts_with("LICENSE") || candidate.starts_with("NOTICE") {
                if let Ok(text) = fs::read_to_string(&src_doc) {
                    if saw_license_text.is_empty() {
                        saw_license_text = text;
                    }
                    let lower = saw_license_text.to_ascii_lowercase();
                    if lower.contains("vscode-icons") || lower.contains("cc by-sa") {
                        looks_like_vscode_icons = true;
                    }
                }
            }
        }
    }

    let (license, source_url) = if looks_like_vscode_icons {
        (VSCODE_ICONS_LICENSE.to_owned(), VSCODE_ICONS_URL.to_owned())
    } else if !saw_license_text.trim().is_empty() {
        let first_line = saw_license_text
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("See included LICENSE file")
            .to_owned();
        (first_line, String::new())
    } else {
        ("Custom icon pack (verify source license)".to_owned(), String::new())
    };

    let dest_dir = target_icons_root.join(&name);
    let mut meta = IconPackMeta {
        name: name.clone(),
        icon_count,
        license,
        source_url,
        dir: dest_dir.clone(),
        icons_dir: dest_dir.join("icons"),
        license_text_preview: preview_text(&saw_license_text),
    };
    let meta_json = serde_json::to_string_pretty(&meta)
        .map_err(|e| format!("Failed to serialize pack.json: {e}"))?;
    fs::write(staging.join("pack.json"), meta_json.as_bytes())
        .map_err(|e| format!("Failed to write pack.json: {e}"))?;

    if dest_dir.exists() {
        let _ = fs::remove_dir_all(&dest_dir);
    }
    fs::rename(&staging, &dest_dir).map_err(|e| {
        let _ = fs::remove_dir_all(&staging);
        format!("Failed to finalize icon pack '{name}': {e}")
    })?;
    meta.license_text_preview = read_license_preview(&meta.dir);
    Ok(meta)
}

pub fn list_icon_packs() -> Vec<IconPackMeta> {
    list_icon_packs_in(&icons_dir())
}

pub fn list_icon_packs_in(root: &Path) -> Vec<IconPackMeta> {
    let mut packs = Vec::new();
    let Ok(entries) = fs::read_dir(root) else {
        return packs;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let dir_name = entry.file_name().to_string_lossy().into_owned();
        if dir_name.starts_with(".tmp_") {
            continue;
        }
        let icons_dir = dir.join("icons");
        if !icons_dir.is_dir() {
            continue;
        }
        let meta_path = dir.join("pack.json");
        let mut meta = fs::read_to_string(&meta_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<IconPackMeta>(&raw).ok())
            .unwrap_or_else(|| IconPackMeta {
                name: dir_name.clone(),
                icon_count: 0,
                license: "Custom icon pack (verify source license)".to_owned(),
                source_url: String::new(),
                dir: dir.clone(),
                icons_dir: icons_dir.clone(),
                license_text_preview: None,
            });
        meta.dir = dir.clone();
        meta.icons_dir = icons_dir;
        if meta.icon_count == 0 {
            meta.icon_count = fs::read_dir(&meta.icons_dir)
                .map(|rd| {
                    rd.flatten()
                        .filter(|e| {
                            let n = e.file_name().to_string_lossy().to_ascii_lowercase();
                            n.ends_with(".svg") || n.ends_with(".png")
                        })
                        .count()
                })
                .unwrap_or(0);
        }
        meta.license_text_preview = read_license_preview(&meta.dir);
        packs.push(meta);
    }
    packs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    packs
}

pub fn delete_icon_pack(name: &str) -> Result<(), String> {
    delete_icon_pack_in(&icons_dir(), name)
}

pub fn delete_icon_pack_in(root: &Path, name: &str) -> Result<(), String> {
    let safe = sanitize_pack_name(name)?;
    let target = root.join(&safe);
    if !target.is_dir() {
        return Err(format!("Icon pack '{name}' not found."));
    }
    fs::remove_dir_all(&target).map_err(|e| format!("Failed to delete icon pack '{name}': {e}"))
}

/// Writes `packs/locales/fa.json` and downloads `Vazirmatn-Regular.ttf` via OS `curl`
/// without linking any Rust HTTP/TLS crate. Safe to run on a background thread.
pub fn download_persian_pack() -> Result<PersianPackResult, String> {
    let loc_dir = locales_dir();
    fs::create_dir_all(&loc_dir)
        .map_err(|e| format!("Failed to create locales directory: {e}"))?;
    let locale_path = loc_dir.join("fa.json");
    let fa_json = builtin_persian_locale_json();
    write_bytes_atomic(&locale_path, fa_json.as_bytes())
        .map_err(|e| format!("Failed to write Persian locale file: {e}"))?;

    let f_dir = fonts_dir();
    fs::create_dir_all(&f_dir)
        .map_err(|e| format!("Failed to create fonts directory: {e}"))?;
    let dest_font = f_dir.join(VAZIRMATN_FILENAME);
    let tmp_font = f_dir.join(format!(".{VAZIRMATN_FILENAME}.{}.tmp", std::process::id()));

    let mut cmd = hidden_cmd("curl");
    cmd.args(["-fsSL", "-L", "--max-time", "25", "-o"])
        .arg(&tmp_font)
        .arg(VAZIRMATN_REGULAR_URL)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let font_res = match cmd.output() {
        Ok(out) if out.status.success() => match fs::read(&tmp_font) {
            Ok(bytes) => match validate_font_bytes(&bytes) {
                Ok(()) => {
                    if dest_font.exists() {
                        let _ = fs::remove_file(&dest_font);
                    }
                    match fs::rename(&tmp_font, &dest_font) {
                        Ok(()) => Ok(dest_font),
                        Err(e) => {
                            let _ = fs::remove_file(&tmp_font);
                            Err(format!("Failed to finalize Vazirmatn font: {e}"))
                        }
                    }
                }
                Err(err) => {
                    let _ = fs::remove_file(&tmp_font);
                    Err(format!("Downloaded font failed validation: {err}"))
                }
            },
            Err(e) => {
                let _ = fs::remove_file(&tmp_font);
                Err(format!("Failed to read downloaded font: {e}"))
            }
        },
        Ok(out) => {
            let _ = fs::remove_file(&tmp_font);
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            Err(if stderr.is_empty() {
                format!("curl exited with status {}", out.status)
            } else {
                stderr
            })
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp_font);
            Err(format!("Could not invoke system curl: {e}"))
        }
    };

    match font_res {
        Ok(font_path) => Ok(PersianPackResult {
            locale_path,
            font_path: Some(font_path),
            font_error: None,
        }),
        Err(err) => Ok(PersianPackResult {
            locale_path,
            font_path: None,
            font_error: Some(err),
        }),
    }
}

fn hidden_cmd(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("pack.tmp");
    let tmp = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(".{name}.{}.tmp", std::process::id()));
    fs::write(&tmp, bytes)?;
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

fn slugify_id(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if (ch == '-' || ch == '_' || ch.is_whitespace()) && !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

fn strip_archive_branch_suffix(stem: &str) -> String {
    for suffix in ["-master", "-main"] {
        if let Some(base) = stem.strip_suffix(suffix) {
            if !base.is_empty() {
                return base.to_owned();
            }
        }
    }
    stem.to_owned()
}

fn sanitize_pack_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Pack name cannot be empty.".to_owned());
    }
    if trimmed == "." || trimmed == ".." || trimmed.contains('/') || trimmed.contains('\\') {
        return Err("Invalid pack name.".to_owned());
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return Err("Pack name contains invalid characters.".to_owned());
    }
    Ok(trimmed.to_owned())
}

fn sanitize_simple_filename(name: &str) -> Result<String, String> {
    if name.trim().is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return Err("Invalid filename.".to_owned());
    }
    Ok(name.to_owned())
}

fn read_license_preview(dir: &Path) -> Option<String> {
    for name in ["LICENSE", "LICENSE.md", "LICENSE.txt", "NOTICE", "NOTICE.txt"] {
        let p = dir.join(name);
        if p.is_file() {
            if let Ok(raw) = fs::read_to_string(&p) {
                if let Some(prev) = preview_text(&raw) {
                    return Some(prev);
                }
            }
        }
    }
    None
}

fn preview_text(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().count() <= LICENSE_PREVIEW_MAX_CHARS {
        Some(trimmed.to_owned())
    } else {
        let mut s: String = trimmed.chars().take(LICENSE_PREVIEW_MAX_CHARS).collect();
        s.push_str("\n...");
        Some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn temp_dir(label: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let p = std::env::temp_dir().join(format!(
            "pyrust_packs_{label}_{}_{nonce}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn custom_theme_validate_import_export_roundtrip_and_reject_invalid() {
        let dir = temp_dir("themes");
        let themes_root = dir.join("themes");
        let src = dir.join("my_theme.json");

        let mut theme = CustomThemeFile {
            name: "Midnight Slate".to_owned(),
            is_light: false,
            colors: CustomThemeColors::default(),
        };
        theme.colors.accent = "#FF6B6B".to_owned();
        export_theme_json(&theme, &src).unwrap();

        let imported = validate_and_import_theme_in(&themes_root, &src).unwrap();
        assert_eq!(imported.name, "Midnight Slate");
        assert_eq!(imported.colors.accent, "#FF6B6B");

        let listed = list_custom_themes_in(&themes_root);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id(), "midnight-slate");

        // Reject invalid hex color.
        let bad_hex = dir.join("bad_hex.json");
        fs::write(
            &bad_hex,
            r##"{"name":"Bad","colors":{"accent":"#ZZZZZZ"}}"##,
        )
        .unwrap();
        assert!(validate_and_import_theme_in(&themes_root, &bad_hex).is_err());

        // Reject malformed JSON.
        let bad_json = dir.join("bad.json");
        fs::write(&bad_json, "{not-json").unwrap();
        assert!(validate_and_import_theme_in(&themes_root, &bad_json).is_err());

        // Reject blank theme name.
        let blank_name = dir.join("blank.json");
        fs::write(&blank_name, r#"{"name":"   "}"#).unwrap();
        assert!(validate_and_import_theme_in(&themes_root, &blank_name).is_err());

        delete_custom_theme_in(&themes_root, "midnight-slate").unwrap();
        assert!(list_custom_themes_in(&themes_root).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validates_ttf_and_otf_magic_bytes_and_rejects_garbage() {
        let mut ttf = vec![0x00, 0x01, 0x00, 0x00];
        ttf.extend_from_slice(&[0u8; 32]);
        assert!(validate_font_bytes(&ttf).is_ok());

        let mut otf = b"OTTO".to_vec();
        otf.extend_from_slice(&[0u8; 32]);
        assert!(validate_font_bytes(&otf).is_ok());

        assert!(validate_font_bytes(b"short").is_err());
        assert!(validate_font_bytes(b"<html>not a font file</html>").is_err());

        let dir = temp_dir("fonts");
        let fonts_root = dir.join("fonts");
        let good_src = dir.join("MyMono.ttf");
        fs::write(&good_src, &ttf).unwrap();
        let imported = import_font_file_in(&fonts_root, &good_src).unwrap();
        assert!(imported.is_file());
        assert_eq!(list_custom_fonts_in(&fonts_root).len(), 1);

        let bad_src = dir.join("Fake.ttf");
        fs::write(&bad_src, b"not really a font payload").unwrap();
        assert!(import_font_file_in(&fonts_root, &bad_src).is_err());

        delete_custom_font_in(&fonts_root, "MyMono").unwrap();
        assert!(list_custom_fonts_in(&fonts_root).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn icon_pack_zip_blocks_zip_slip_and_detects_vscode_icons_license() {
        let dir = temp_dir("zip");
        let icons_root = dir.join("icons");
        let zip_path = dir.join("vscode-icons-master.zip");
        let evil_outside = dir.join("evil.txt");

        {
            let f = File::create(&zip_path).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default();

            zw.start_file("vscode-icons-master/icons/file_type_python.svg", opts)
                .unwrap();
            zw.write_all(br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect width="32" height="32" fill="#3776AB"/></svg>"##)
                .unwrap();

            zw.start_file("vscode-icons-master/LICENSE", opts).unwrap();
            zw.write_all(b"Copyright The vscode-icons Contributors\nMIT / CC BY-SA 4.0")
                .unwrap();

            // Malicious Zip Slip entry must never be extracted anywhere.
            zw.start_file("../evil.txt", opts).unwrap();
            zw.write_all(b"pwned").unwrap();

            zw.finish().unwrap();
        }

        let meta = import_icon_pack_zip_in(&icons_root, &zip_path, None).unwrap();
        assert_eq!(meta.name, "vscode-icons");
        assert_eq!(meta.icon_count, 1);
        assert!(meta.license.contains("CC BY-SA 4.0"));
        assert!(meta.license.contains("The vscode-icons Contributors"));
        assert!(meta.icons_dir.join("file_type_python.svg").is_file());
        assert!(meta.dir.join("LICENSE").is_file());
        assert!(meta.dir.join("pack.json").is_file());
        assert!(!evil_outside.exists());
        assert!(!icons_root.join("evil.txt").exists());
        assert!(!meta.dir.join("evil.txt").exists());

        let listed = list_icon_packs_in(&icons_root);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "vscode-icons");

        delete_icon_pack_in(&icons_root, "vscode-icons").unwrap();
        assert!(list_icon_packs_in(&icons_root).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
