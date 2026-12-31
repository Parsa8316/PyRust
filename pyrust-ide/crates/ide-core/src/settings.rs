use crate::i18n::UiLanguage;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const MAX_RECENT_WORKSPACES: usize = 10;
pub const MAX_WORKSPACE_SESSIONS: usize = 25;
pub const MAX_SESSION_OPEN_FILES: usize = 20;
pub const DEFAULT_SCROLL_SPEED: f32 = 1.0;
pub const MIN_SCROLL_SPEED: f32 = 0.25;
pub const MAX_SCROLL_SPEED: f32 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThemeId {
    #[default]
    JetBrainsDark,
    OneDarkPro,
    NordDark,
    TokyoNight,
    JetBrainsLight,
}

impl ThemeId {
    pub const ALL: &[ThemeId] = &[
        Self::JetBrainsDark,
        Self::OneDarkPro,
        Self::NordDark,
        Self::TokyoNight,
        Self::JetBrainsLight,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::JetBrainsDark => "JetBrains Dark",
            Self::OneDarkPro => "One Dark Pro",
            Self::NordDark => "Nord Dark",
            Self::TokyoNight => "Tokyo Night",
            Self::JetBrainsLight => "JetBrains Light",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FileLabelDisplayMode {
    #[default]
    IconAndType,
    TypeOnly,
    IconOnly,
    None,
}

impl FileLabelDisplayMode {
    pub const ALL: &[FileLabelDisplayMode] = &[
        Self::IconAndType,
        Self::TypeOnly,
        Self::IconOnly,
        Self::None,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::IconAndType => "Icon + File Type",
            Self::TypeOnly => "File Type Only",
            Self::IconOnly => "Icon Only",
            Self::None => "None (Name Only)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum WelcomeTabMode {
    #[default]
    ShowWithoutHeader,
    ShowWithHeader,
    Disabled,
}

impl WelcomeTabMode {
    pub const ALL: &[WelcomeTabMode] = &[
        Self::ShowWithoutHeader,
        Self::ShowWithHeader,
        Self::Disabled,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::ShowWithoutHeader => "Show Welcome tab (hide tab header)",
            Self::ShowWithHeader => "Show Welcome tab (with tab header)",
            Self::Disabled => "Disabled (expand Project panel when empty)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AutoSaveMode {
    #[default]
    Off,
    OnFocusLost,
    AfterDelay {
        delay_ms: u64,
    },
}

fn default_ui_font_size() -> f32 {
    14.0
}

fn default_scroll_speed() -> f32 {
    DEFAULT_SCROLL_SPEED
}

fn default_true() -> bool {
    true
}

use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum NotificationAutoDismiss {
    Seconds1,
    Seconds2,
    Seconds3,
    Seconds4,
    Seconds5,
    Seconds7,
    Seconds10,
    Seconds20,
    Seconds30,
    Seconds60,
    #[default]
    UntilClicked,
}

impl NotificationAutoDismiss {
    pub const ALL: &'static [Self] = &[
        Self::Seconds1,
        Self::Seconds2,
        Self::Seconds3,
        Self::Seconds4,
        Self::Seconds5,
        Self::Seconds7,
        Self::Seconds10,
        Self::Seconds20,
        Self::Seconds30,
        Self::Seconds60,
        Self::UntilClicked,
    ];

    pub fn duration(self) -> Option<Duration> {
        match self {
            Self::Seconds1 => Some(Duration::from_secs(1)),
            Self::Seconds2 => Some(Duration::from_secs(2)),
            Self::Seconds3 => Some(Duration::from_secs(3)),
            Self::Seconds4 => Some(Duration::from_secs(4)),
            Self::Seconds5 => Some(Duration::from_secs(5)),
            Self::Seconds7 => Some(Duration::from_secs(7)),
            Self::Seconds10 => Some(Duration::from_secs(10)),
            Self::Seconds20 => Some(Duration::from_secs(20)),
            Self::Seconds30 => Some(Duration::from_secs(30)),
            Self::Seconds60 => Some(Duration::from_secs(60)),
            Self::UntilClicked => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Seconds1 => "1 second",
            Self::Seconds2 => "2 seconds",
            Self::Seconds3 => "3 seconds",
            Self::Seconds4 => "4 seconds",
            Self::Seconds5 => "5 seconds",
            Self::Seconds7 => "7 seconds",
            Self::Seconds10 => "10 seconds",
            Self::Seconds20 => "20 seconds",
            Self::Seconds30 => "30 seconds",
            Self::Seconds60 => "60 seconds",
            Self::UntilClicked => "Until clicked",
        }
    }

    pub fn locale_key(self) -> &'static str {
        match self {
            Self::Seconds1 => "settings.notif.dismiss.1s",
            Self::Seconds2 => "settings.notif.dismiss.2s",
            Self::Seconds3 => "settings.notif.dismiss.3s",
            Self::Seconds4 => "settings.notif.dismiss.4s",
            Self::Seconds5 => "settings.notif.dismiss.5s",
            Self::Seconds7 => "settings.notif.dismiss.7s",
            Self::Seconds10 => "settings.notif.dismiss.10s",
            Self::Seconds20 => "settings.notif.dismiss.20s",
            Self::Seconds30 => "settings.notif.dismiss.30s",
            Self::Seconds60 => "settings.notif.dismiss.60s",
            Self::UntilClicked => "settings.notif.dismiss.until_clicked",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IdeSettings {
    // Appearance
    pub theme: ThemeId,
    pub custom_theme_name: Option<String>,
    pub icon_pack: String,
    pub ui_language: UiLanguage,
    pub persian_font_enabled: bool,
    pub editor_font_family: String,
    #[serde(default = "default_ui_font_size")]
    pub ui_font_size: f32,
    pub editor_font_size: f32,
    pub terminal_font_size: f32,
    pub line_height_multiplier: f32,
    pub file_label_display: FileLabelDisplayMode,
    pub welcome_tab_mode: WelcomeTabMode,

    // Editor
    pub tab_size: usize,
    #[serde(default = "default_scroll_speed")]
    pub scroll_speed: f32,
    pub auto_close_pairs: bool,
    pub show_indent_guides: bool,
    pub show_occurrence_highlights: bool,
    pub show_gutter_git_diff: bool,
    pub show_code_folding: bool,
    pub caret_blink: bool,
    pub auto_save: AutoSaveMode,
    pub trim_trailing_whitespace_on_save: bool,
    pub ensure_final_newline_on_save: bool,

    // Python & Workflow
    pub preferred_shell: String,
    pub use_uv_when_available: bool,
    pub debug_just_my_code: bool,
    #[serde(default = "default_true")]
    pub enable_pyrefly: bool,
    #[serde(default)]
    pub pyrefly_path: Option<String>,
    pub reopen_last_workspace: bool,
    pub restore_open_tabs: bool,
    pub default_projects_dir: Option<PathBuf>,

    // Notifications
    #[serde(default = "default_true")]
    pub notifications_enabled: bool,
    #[serde(default = "default_true")]
    pub notify_updates: bool,
    #[serde(default = "default_true")]
    pub notify_star_prompt: bool,
    #[serde(default)]
    pub notification_auto_dismiss: NotificationAutoDismiss,
}

impl Default for IdeSettings {
    fn default() -> Self {
        Self {
            theme: ThemeId::JetBrainsDark,
            custom_theme_name: None,
            icon_pack: "Built-in".to_owned(),
            ui_language: UiLanguage::English,
            persian_font_enabled: true,
            editor_font_family: "Auto".to_owned(),
            ui_font_size: default_ui_font_size(),
            editor_font_size: 14.5,
            terminal_font_size: 13.5,
            line_height_multiplier: 1.48,
            file_label_display: FileLabelDisplayMode::IconAndType,
            welcome_tab_mode: WelcomeTabMode::ShowWithoutHeader,
            tab_size: 4,
            scroll_speed: default_scroll_speed(),
            auto_close_pairs: true,
            show_indent_guides: true,
            show_occurrence_highlights: true,
            show_gutter_git_diff: true,
            show_code_folding: true,
            caret_blink: true,
            auto_save: AutoSaveMode::Off,
            trim_trailing_whitespace_on_save: false,
            ensure_final_newline_on_save: true,
            preferred_shell: "Auto".to_owned(),
            use_uv_when_available: true,
            debug_just_my_code: true,
            enable_pyrefly: true,
            pyrefly_path: None,
            reopen_last_workspace: true,
            restore_open_tabs: true,
            default_projects_dir: None,
            notifications_enabled: true,
            notify_updates: true,
            notify_star_prompt: true,
            notification_auto_dismiss: NotificationAutoDismiss::UntilClicked,
        }
    }
}

impl IdeSettings {
    pub fn sanitized(mut self) -> Self {
        self.ui_font_size = self.ui_font_size.clamp(11.0, 20.0);
        self.editor_font_size = self.editor_font_size.clamp(10.0, 28.0);
        self.terminal_font_size = self.terminal_font_size.clamp(10.0, 24.0);
        self.line_height_multiplier = self.line_height_multiplier.clamp(1.2, 1.9);
        self.scroll_speed = if self.scroll_speed.is_finite() {
            self.scroll_speed.clamp(MIN_SCROLL_SPEED, MAX_SCROLL_SPEED)
        } else {
            DEFAULT_SCROLL_SPEED
        };
        self.tab_size = if self.tab_size == 2 { 2 } else { 4 };
        if let AutoSaveMode::AfterDelay { delay_ms } = &mut self.auto_save {
            *delay_ms = (*delay_ms).clamp(500, 30_000);
        }
        if self.editor_font_family.trim().is_empty() {
            self.editor_font_family = "Auto".to_owned();
        }
        if self.icon_pack.trim().is_empty() {
            self.icon_pack = "Built-in".to_owned();
        }
        if let Some(ref mut name) = self.custom_theme_name {
            let trimmed = name.trim().to_owned();
            if trimmed.is_empty() {
                self.custom_theme_name = None;
            } else {
                *name = trimmed;
            }
        }
        if self.preferred_shell.trim().is_empty() {
            self.preferred_shell = "Auto".to_owned();
        }
        if let Some(ref mut path) = self.pyrefly_path {
            let trimmed = path.trim().to_owned();
            if trimmed.is_empty() {
                self.pyrefly_path = None;
            } else {
                *path = trimmed;
            }
        }
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceSession {
    pub open_files: Vec<PathBuf>,
    pub active_file: Option<PathBuf>,
    pub selected_interpreter: Option<PathBuf>,
    pub selected_run_config_label: Option<String>,
    pub breakpoints: HashMap<String, Vec<usize>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IdeSession {
    pub last_workspace: Option<PathBuf>,
    pub recent_workspaces: Vec<PathBuf>,
    pub workspaces: HashMap<String, WorkspaceSession>,
}

impl IdeSession {
    pub fn workspace_key(path: &Path) -> String {
        let s = strip_verbatim(path).to_string_lossy().replace('\\', "/");
        #[cfg(windows)]
        {
            s.to_ascii_lowercase()
        }
        #[cfg(not(windows))]
        {
            s
        }
    }

    pub fn record_recent_workspace(&mut self, path: PathBuf) {
        let clean = strip_verbatim(&path);
        let key = Self::workspace_key(&clean);
        self.recent_workspaces
            .retain(|p| Self::workspace_key(p) != key);
        self.recent_workspaces.insert(0, clean.clone());
        self.recent_workspaces.truncate(MAX_RECENT_WORKSPACES);
        self.last_workspace = Some(clean);
    }

    pub fn clear_recent_workspaces(&mut self) {
        self.recent_workspaces.clear();
        self.last_workspace = None;
    }

    pub fn workspace_session(&self, ws_path: &Path) -> Option<&WorkspaceSession> {
        let key = Self::workspace_key(ws_path);
        self.workspaces.get(&key)
    }

    pub fn set_workspace_session(&mut self, ws_path: &Path, mut ws: WorkspaceSession) {
        ws.open_files.truncate(MAX_SESSION_OPEN_FILES);
        let key = Self::workspace_key(ws_path);
        self.workspaces.insert(key, ws);
        if self.workspaces.len() > MAX_WORKSPACE_SESSIONS {
            let keep: Vec<String> = self
                .recent_workspaces
                .iter()
                .map(|p| Self::workspace_key(p))
                .collect();
            let mut drop_keys = Vec::new();
            for k in self.workspaces.keys() {
                if !keep.contains(k) {
                    drop_keys.push(k.clone());
                }
            }
            for k in drop_keys {
                if self.workspaces.len() <= MAX_WORKSPACE_SESSIONS {
                    break;
                }
                self.workspaces.remove(&k);
            }
            while self.workspaces.len() > MAX_WORKSPACE_SESSIONS {
                if let Some(oldest_key) = self.workspaces.keys().next().cloned() {
                    self.workspaces.remove(&oldest_key);
                } else {
                    break;
                }
            }
        }
    }
}

pub fn config_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata).join("PyRustIDE");
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            return PathBuf::from(local).join("PyRustIDE");
        }
        std::env::temp_dir().join("PyRustIDE")
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("PyRustIDE");
        }
        std::env::temp_dir().join("PyRustIDE")
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            return PathBuf::from(xdg).join("pyrust-ide");
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(".config").join("pyrust-ide");
        }
        std::env::temp_dir().join("pyrust-ide")
    }
}

pub fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

pub fn session_path() -> PathBuf {
    config_dir().join("session.json")
}

pub fn load_settings() -> IdeSettings {
    load_settings_from_path(&settings_path())
}

pub fn save_settings(settings: &IdeSettings) -> io::Result<()> {
    save_settings_to_path(&settings_path(), settings)
}

pub fn load_settings_from_path(path: &Path) -> IdeSettings {
    let Ok(raw) = fs::read_to_string(path) else {
        return IdeSettings::default();
    };
    serde_json::from_str::<IdeSettings>(&raw)
        .map(IdeSettings::sanitized)
        .unwrap_or_default()
}

pub fn save_settings_to_path(path: &Path, settings: &IdeSettings) -> io::Result<()> {
    let clean = settings.clone().sanitized();
    let json = serde_json::to_string_pretty(&clean)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    write_atomic(path, &json)
}

pub fn load_session() -> IdeSession {
    load_session_from_path(&session_path())
}

pub fn save_session(session: &IdeSession) -> io::Result<()> {
    save_session_to_path(&session_path(), session)
}

pub fn load_session_from_path(path: &Path) -> IdeSession {
    let Ok(raw) = fs::read_to_string(path) else {
        return IdeSession::default();
    };
    serde_json::from_str::<IdeSession>(&raw).unwrap_or_default()
}

pub fn save_session_to_path(path: &Path, session: &IdeSession) -> io::Result<()> {
    let json = serde_json::to_string_pretty(session)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    write_atomic(path, &json)
}

fn write_atomic(path: &Path, content: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.json");
    let tmp_path = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(".{file_name}.{}.tmp", std::process::id()));
    fs::write(&tmp_path, content.as_bytes())?;
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

fn strip_verbatim(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_config_dir(label: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "pyrust_settings_{label}_{}_{nonce}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn settings_roundtrip_partial_json_and_corrupt_fallback() {
        let dir = temp_config_dir("settings");
        let path = dir.join("settings.json");

        // Missing file -> defaults
        assert_eq!(load_settings_from_path(&path), IdeSettings::default());

        // Full save/load roundtrip with clamping
        let custom = IdeSettings {
            theme: ThemeId::TokyoNight,
            editor_font_family: "Cascadia Mono".to_owned(),
            editor_font_size: 42.0, // clamped to 28.0
            tab_size: 2,
            auto_save: AutoSaveMode::AfterDelay { delay_ms: 100 }, // clamped to 500
            trim_trailing_whitespace_on_save: true,
            ..Default::default()
        };
        save_settings_to_path(&path, &custom).unwrap();
        let loaded = load_settings_from_path(&path);
        assert_eq!(loaded.theme, ThemeId::TokyoNight);
        assert_eq!(loaded.editor_font_size, 28.0);
        assert_eq!(loaded.tab_size, 2);
        assert_eq!(loaded.auto_save, AutoSaveMode::AfterDelay { delay_ms: 500 });
        assert!(loaded.trim_trailing_whitespace_on_save);

        // Partial JSON stays forward-compatible via #[serde(default)]
        fs::write(&path, r#"{"theme": "NordDark"}"#).unwrap();
        let partial = load_settings_from_path(&path);
        assert_eq!(partial.theme, ThemeId::NordDark);
        assert_eq!(partial.ui_font_size, 14.0);
        assert_eq!(partial.editor_font_size, 14.5);
        assert!(partial.notifications_enabled);
        assert!(partial.notify_updates);
        assert!(partial.notify_star_prompt);
        assert_eq!(
            partial.notification_auto_dismiss,
            NotificationAutoDismiss::UntilClicked
        );
        assert_eq!(partial.tab_size, 4);
        assert_eq!(partial.file_label_display, FileLabelDisplayMode::IconAndType);
        assert_eq!(partial.welcome_tab_mode, WelcomeTabMode::ShowWithoutHeader);
        assert_eq!(partial.custom_theme_name, None);
        assert_eq!(partial.icon_pack, "Built-in");
        assert_eq!(partial.ui_language, UiLanguage::English);
        assert!(partial.persian_font_enabled);

        // New personalization fields roundtrip cleanly
        let personalized = IdeSettings {
            custom_theme_name: Some("Midnight Slate".to_owned()),
            icon_pack: "vscode-icons".to_owned(),
            ui_language: UiLanguage::Persian,
            persian_font_enabled: true,
            ..Default::default()
        };
        save_settings_to_path(&path, &personalized).unwrap();
        let loaded_p = load_settings_from_path(&path);
        assert_eq!(loaded_p.custom_theme_name.as_deref(), Some("Midnight Slate"));
        assert_eq!(loaded_p.icon_pack, "vscode-icons");
        assert_eq!(loaded_p.ui_language, UiLanguage::Persian);
        assert!(loaded_p.persian_font_enabled);

        // WelcomeTabMode roundtrip across all variants
        for mode in WelcomeTabMode::ALL {
            let s = IdeSettings {
                welcome_tab_mode: *mode,
                ..Default::default()
            };
            save_settings_to_path(&path, &s).unwrap();
            assert_eq!(load_settings_from_path(&path).welcome_tab_mode, *mode);
        }

        // FileLabelDisplayMode roundtrip across all variants
        for mode in FileLabelDisplayMode::ALL {
            let s = IdeSettings {
                file_label_display: *mode,
                ..Default::default()
            };
            save_settings_to_path(&path, &s).unwrap();
            assert_eq!(load_settings_from_path(&path).file_label_display, *mode);
        }

        // Corrupt JSON falls back cleanly to defaults
        fs::write(&path, "{not valid json").unwrap();
        assert_eq!(load_settings_from_path(&path), IdeSettings::default());

        // `ui_font_size` clamps to [11.0, 20.0]
        save_settings_to_path(
            &path,
            &IdeSettings {
                ui_font_size: 6.0,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(load_settings_from_path(&path).ui_font_size, 11.0);
        save_settings_to_path(
            &path,
            &IdeSettings {
                ui_font_size: 30.0,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(load_settings_from_path(&path).ui_font_size, 20.0);

        // Notification preferences roundtrip cleanly
        save_settings_to_path(
            &path,
            &IdeSettings {
                notifications_enabled: false,
                notify_updates: false,
                notify_star_prompt: false,
                ..Default::default()
            },
        )
        .unwrap();
        let notif_loaded = load_settings_from_path(&path);
        assert!(!notif_loaded.notifications_enabled);
        assert!(!notif_loaded.notify_updates);
        assert!(!notif_loaded.notify_star_prompt);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scroll_speed_defaults_deserializes_and_clamps() {
        let dir = temp_config_dir("scroll_speed");
        let path = dir.join("settings.json");

        assert_eq!(IdeSettings::default().scroll_speed, DEFAULT_SCROLL_SPEED);
        assert_eq!(DEFAULT_SCROLL_SPEED, 1.0);

        // Existing config files missing `scroll_speed` default smoothly to 1.0.
        fs::write(&path, r#"{"theme": "JetBrainsDark", "tab_size": 2}"#).unwrap();
        let legacy = load_settings_from_path(&path);
        assert_eq!(legacy.scroll_speed, 1.0);
        assert_eq!(legacy.tab_size, 2);

        // Roundtrip valid value.
        save_settings_to_path(
            &path,
            &IdeSettings {
                scroll_speed: 2.25,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(load_settings_from_path(&path).scroll_speed, 2.25);

        // Clamp lower and upper bounds.
        save_settings_to_path(
            &path,
            &IdeSettings {
                scroll_speed: 0.05,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(load_settings_from_path(&path).scroll_speed, MIN_SCROLL_SPEED);

        save_settings_to_path(
            &path,
            &IdeSettings {
                scroll_speed: 12.0,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(load_settings_from_path(&path).scroll_speed, MAX_SCROLL_SPEED);

        // Non-finite values sanitize back to default.
        let sanitized_nan = IdeSettings {
            scroll_speed: f32::NAN,
            ..Default::default()
        }
        .sanitized();
        assert_eq!(sanitized_nan.scroll_speed, DEFAULT_SCROLL_SPEED);
        let sanitized_inf = IdeSettings {
            scroll_speed: f32::INFINITY,
            ..Default::default()
        }
        .sanitized();
        assert_eq!(sanitized_inf.scroll_speed, DEFAULT_SCROLL_SPEED);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pyrefly_settings_default_deserialize_and_sanitize() {
        let dir = temp_config_dir("pyrefly");
        let path = dir.join("settings.json");

        let defaults = IdeSettings::default();
        assert!(defaults.enable_pyrefly);
        assert_eq!(defaults.pyrefly_path, None);

        // Legacy config missing Pyrefly keys defaults cleanly.
        fs::write(&path, r#"{"theme": "JetBrainsDark"}"#).unwrap();
        let legacy = load_settings_from_path(&path);
        assert!(legacy.enable_pyrefly);
        assert_eq!(legacy.pyrefly_path, None);

        // Roundtrip custom path with whitespace trimming.
        save_settings_to_path(
            &path,
            &IdeSettings {
                enable_pyrefly: false,
                pyrefly_path: Some("  C:\\tools\\pyrefly.exe  ".to_owned()),
                ..Default::default()
            },
        )
        .unwrap();
        let loaded = load_settings_from_path(&path);
        assert!(!loaded.enable_pyrefly);
        assert_eq!(loaded.pyrefly_path.as_deref(), Some(r"C:\tools\pyrefly.exe"));

        // Blank custom path sanitizes to None.
        let sanitized = IdeSettings {
            pyrefly_path: Some("   ".to_owned()),
            ..Default::default()
        }
        .sanitized();
        assert_eq!(sanitized.pyrefly_path, None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn notification_auto_dismiss_variants_and_defaults() {
        let defaults = IdeSettings::default();
        assert!(defaults.notifications_enabled);
        assert!(defaults.notify_updates);
        assert!(defaults.notify_star_prompt);
        assert_eq!(
            defaults.notification_auto_dismiss,
            NotificationAutoDismiss::UntilClicked
        );

        let expected: &[(NotificationAutoDismiss, Option<u64>)] = &[
            (NotificationAutoDismiss::Seconds1, Some(1)),
            (NotificationAutoDismiss::Seconds2, Some(2)),
            (NotificationAutoDismiss::Seconds3, Some(3)),
            (NotificationAutoDismiss::Seconds4, Some(4)),
            (NotificationAutoDismiss::Seconds5, Some(5)),
            (NotificationAutoDismiss::Seconds7, Some(7)),
            (NotificationAutoDismiss::Seconds10, Some(10)),
            (NotificationAutoDismiss::Seconds20, Some(20)),
            (NotificationAutoDismiss::Seconds30, Some(30)),
            (NotificationAutoDismiss::Seconds60, Some(60)),
            (NotificationAutoDismiss::UntilClicked, None),
        ];
        assert_eq!(NotificationAutoDismiss::ALL.len(), expected.len());
        for (&variant, &(exp_variant, exp_secs)) in
            NotificationAutoDismiss::ALL.iter().zip(expected.iter())
        {
            assert_eq!(variant, exp_variant);
            assert_eq!(variant.duration(), exp_secs.map(Duration::from_secs));
            assert!(!variant.label().is_empty());
        }

        let dir = temp_config_dir("notif_dismiss");
        let path = dir.join("settings.json");
        save_settings_to_path(
            &path,
            &IdeSettings {
                notification_auto_dismiss: NotificationAutoDismiss::Seconds7,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            load_settings_from_path(&path).notification_auto_dismiss,
            NotificationAutoDismiss::Seconds7
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_mru_deduplicates_and_caps_recent_and_workspaces() {
        let dir = temp_config_dir("session");
        let path = dir.join("session.json");

        let mut session = IdeSession::default();
        for i in 0..14 {
            session.record_recent_workspace(PathBuf::from(format!("/ws/proj_{i}")));
        }
        assert_eq!(session.recent_workspaces.len(), MAX_RECENT_WORKSPACES);
        assert_eq!(session.recent_workspaces[0], PathBuf::from("/ws/proj_13"));

        // Re-recording moves existing entry to front without duplication
        session.record_recent_workspace(PathBuf::from("/ws/proj_10"));
        assert_eq!(session.recent_workspaces.len(), MAX_RECENT_WORKSPACES);
        assert_eq!(session.recent_workspaces[0], PathBuf::from("/ws/proj_10"));

        // Workspace sessions cap cleanly at MAX_WORKSPACE_SESSIONS
        for i in 0..32 {
            session.set_workspace_session(
                Path::new(&format!("/ws/proj_{i}")),
                WorkspaceSession {
                    open_files: vec![PathBuf::from(format!("/ws/proj_{i}/main.py"))],
                    ..Default::default()
                },
            );
        }
        assert_eq!(session.workspaces.len(), MAX_WORKSPACE_SESSIONS);

        save_session_to_path(&path, &session).unwrap();
        let loaded = load_session_from_path(&path);
        assert_eq!(loaded.recent_workspaces.len(), MAX_RECENT_WORKSPACES);
        assert_eq!(loaded.workspaces.len(), MAX_WORKSPACE_SESSIONS);
        assert_eq!(loaded.last_workspace, Some(PathBuf::from("/ws/proj_10")));

        let _ = fs::remove_dir_all(&dir);
    }
}
