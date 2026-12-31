use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UiLanguage {
    #[default]
    English,
    Persian,
}

impl UiLanguage {
    pub const ALL: &[UiLanguage] = &[Self::English, Self::Persian];

    pub fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Persian => "fa",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::Persian => "Persian (فارسی)",
        }
    }
}

/// Complete built-in `(key, english, persian)` dictionary.
/// Kept compact and static so English and fallback Persian lookups allocate zero memory.
const DICTIONARY: &[(&str, &str, &str)] = &[
    // Top menus
    ("menu.file", "File", "فایل"),
    ("menu.run", "Run", "اجرا"),
    ("menu.navigate", "Navigate", "پیمایش"),
    ("menu.view", "View", "نمایش"),
    ("menu.help", "Help", "راهنما"),
    ("menu.new_project", "New Project... (Ctrl+Alt+N)", "پروژه جدید... (Ctrl+Alt+N)"),
    ("menu.open_folder", "Open Folder...", "باز کردن پوشه..."),
    ("menu.recent_projects", "Recent Projects", "پروژه‌های اخیر"),
    ("menu.clear_recent", "Clear Recent", "پاک کردن اخیرها"),
    ("menu.no_recent", "No recent projects", "پروژه اخیری وجود ندارد"),
    ("menu.save", "Save (Ctrl+S)", "ذخیره (Ctrl+S)"),
    ("menu.settings", "Settings... (Ctrl+,)", "تنظیمات... (Ctrl+,)"),
    ("menu.quit", "Quit", "خروج"),
    ("menu.run_active", "Run Active File / Cell (F5)", "اجرای فایل / سلول فعال (F5)"),
    ("menu.debug_active", "Debug Active Target (Shift+F9)", "دیباگ هدف فعال (Shift+F9)"),
    ("menu.stop_script", "Stop Script", "توقف اسکریپت"),
    ("menu.create_venv", "Create .venv in Workspace", "ساخت .venv در محیط کاری"),
    ("menu.browse_python", "Browse Python Interpreter...", "انتخاب مفسر پایتون..."),
    ("menu.open_terminal", "Open Terminal (Alt+F12)", "باز کردن ترمینال (Alt+F12)"),
    ("menu.rescan_interpreters", "Rescan Interpreters", "اسکن مجدد مفسرها"),
    ("menu.go_to_file", "Go to File... (Ctrl+P / Ctrl+Shift+N)", "رفتن به فایل... (Ctrl+P)"),
    ("menu.go_to_symbol", "Go to Symbol... (Ctrl+Shift+O)", "رفتن به نماد... (Ctrl+Shift+O)"),
    ("menu.file_structure", "File Structure... (Ctrl+F12)", "ساختار فایل... (Ctrl+F12)"),
    ("menu.find_in_files", "Find in Files... (Ctrl+Shift+F)", "جست‌وجو در فایل‌ها... (Ctrl+Shift+F)"),
    ("menu.replace_in_files", "Replace in Files... (Ctrl+Shift+R)", "جایگزینی در فایل‌ها... (Ctrl+Shift+R)"),
    ("menu.go_to_line", "Go to Line... (Ctrl+G)", "رفتن به خط... (Ctrl+G)"),
    ("menu.folding", "Folding", "جمع‌کردن کد"),
    ("menu.tool_windows", "Tool Windows", "پنجره‌های ابزار"),
    ("menu.collapse_bottom", "Collapse Bottom Panel (Ctrl+J)", "جمع‌کردن پنل پایین (Ctrl+J)"),
    ("menu.show_bottom", "Show Bottom Panel (Ctrl+J)", "نمایش پنل پایین (Ctrl+J)"),
    ("menu.collapse_editor", "Collapse Editor Panel (Ctrl+Shift+J)", "جمع‌کردن پنل ادیتور (Ctrl+Shift+J)"),
    ("menu.show_editor", "Show Editor Panel (Ctrl+Shift+J)", "نمایش پنل ادیتور (Ctrl+Shift+J)"),
    ("menu.reset_layout", "Reset Default Layout", "بازنشانی چیدمان پیش‌فرض"),
    ("menu.panels_help", "How to Reopen Closed Panels...", "راهنمای بازگردانی پنل‌ها..."),
    ("menu.keymap", "Keyboard Shortcuts (Keymap)", "میانبرهای صفحه‌کلید"),
    ("menu.about_licenses", "About PyRust IDE...", "درباره PyRust IDE..."),
    // Dock tab titles
    ("tab.project", "Project", "پروژه"),
    ("tab.run", "Run", "اجرا"),
    ("tab.debug", "Debug", "دیباگ"),
    ("tab.debug_paused", "Debug (paused)", "دیباگ (متوقف)"),
    ("tab.terminal", "Terminal", "ترمینال"),
    ("tab.problems", "Problems", "خطاها"),
    ("tab.find", "Find", "جست‌وجو"),
    ("tab.git", "Git", "گیت"),
    ("tab.packages", "Packages", "بسته‌ها"),
    ("tab.welcome", "Welcome", "خوش آمدید"),
    // Welcome view
    ("welcome.title", "PyRust IDE", "محیط توسعه PyRust"),
    (
        "welcome.description",
        "A fast, native Rust-powered Python IDE designed for minimal RAM usage and zero idle CPU. Built-in smart indexing, Git integration, interactive terminal, package management, and DAP debugging.",
        "یک محیط توسعه پایتون سریع و بومی با Rust با مصرف رم بسیار کم و پردازنده نزدیک به صفر در حالت بیکار؛ همراه با ایندکس هوشمند، گیت، ترمینال، مدیریت بسته‌ها و دیباگر.",
    ),
    ("welcome.open_folder", "Open Folder...", "باز کردن پوشه..."),
    ("welcome.open_file", "Open File...", "باز کردن فایل..."),
    ("welcome.new_project", "New Project...", "پروژه جدید..."),
    (
        "welcome.shortcuts_hint",
        "Ctrl+P Quick Open  |  Ctrl+Shift+F Find in Files  |  Ctrl+, Settings",
        "Ctrl+P بازکردن سریع  |  Ctrl+Shift+F جست‌وجو  |  Ctrl+, تنظیمات",
    ),
    // Settings
    ("settings.title", "Settings", "تنظیمات"),
    ("settings.cat.appearance", "Appearance & Theme", "ظاهر و پوسته"),
    ("settings.cat.editor", "Editor", "ویرایشگر"),
    ("settings.editor.scroll_speed", "Scroll speed", "سرعت اسکرول"),
    (
        "settings.editor.scroll_speed_desc",
        "Multiplier for mouse wheel and trackpad scrolling in the editor.",
        "ضریب سرعت اسکرول ماوس و ترک‌پد در ویرایشگر.",
    ),
    ("settings.cat.python_tools", "Python & Tools", "پایتون و ابزارها"),
    ("settings.cat.language_packs", "Language & Packs", "زبان و بسته‌ها"),
    ("settings.cat.notifications", "Notifications", "اعلان‌ها"),
    ("settings.notif.auto_dismiss", "Auto-dismiss notifications", "زمان ناپدید شدن خودکار"),
    ("settings.notif.dismiss.1s", "1 second", "1 ثانیه"),
    ("settings.notif.dismiss.2s", "2 seconds", "2 ثانیه"),
    ("settings.notif.dismiss.3s", "3 seconds", "3 ثانیه"),
    ("settings.notif.dismiss.4s", "4 seconds", "4 ثانیه"),
    ("settings.notif.dismiss.5s", "5 seconds", "5 ثانیه"),
    ("settings.notif.dismiss.7s", "7 seconds", "7 ثانیه"),
    ("settings.notif.dismiss.10s", "10 seconds", "10 ثانیه"),
    ("settings.notif.dismiss.20s", "20 seconds", "20 ثانیه"),
    ("settings.notif.dismiss.30s", "30 seconds", "30 ثانیه"),
    ("settings.notif.dismiss.60s", "60 seconds", "60 ثانیه"),
    ("settings.notif.dismiss.until_clicked", "Until clicked", "تا زمان زدن روی گزینه‌ها"),
    ("settings.cat.keymap", "Keymap", "میانبرها"),
    ("settings.about_btn", "About PyRust IDE...", "درباره PyRust IDE..."),
    ("settings.save_close", "Save & Close", "ذخیره و بستن"),
    ("settings.cancel", "Cancel", "انصراف"),
    (
        "settings.preview_note",
        "Changes preview live; Cancel restores previous values.",
        "تغییرات زنده پیش‌نمایش می‌شوند؛ انصراف مقادیر قبلی را برمی‌گرداند.",
    ),
    ("settings.theme", "Theme", "پوسته"),
    ("settings.typography", "Typography", "تایپوگرافی و فونت"),
    ("settings.icon_pack", "Icon Pack", "بسته آیکون"),
    ("settings.language", "Language", "زبان رابط"),
    ("settings.download_persian_pack", "Download Persian Pack (Vazirmatn Font + FA)", "دانلود بسته فارسی (فونت وزیرمتن + ترجمه)"),
    ("settings.open_packs_folder", "Open Packs Folder", "باز کردن پوشه پک‌ها"),
    (
        "settings.rtl_note",
        "Note: Right-to-left (RTL) text shaping in egui is experimental; some Persian labels may appear reversed/disconnected.",
        "توجه: شکل‌دهی راست‌به‌چپ (RTL) در egui آزمایشی است؛ برخی متون فارسی ممکن است برعکس یا جدا نمایش داده شوند.",
    ),
    // Common buttons
    ("btn.open_folder", "Open Folder", "باز کردن پوشه"),
    ("btn.open_file", "Open File", "باز کردن فایل"),
    ("btn.new_project", "New Project", "پروژه جدید"),
    ("btn.refresh", "Refresh", "تازه‌سازی"),
    ("btn.install", "Install", "نصب"),
    ("btn.commit", "Commit", "کامیت"),
    ("btn.push", "Push", "ارسال"),
    ("btn.pull", "Pull", "دریافت"),
    ("btn.sync", "Sync", "همگام‌سازی"),
    ("btn.clear", "Clear", "پاک کردن"),
    ("btn.cancel", "Cancel", "انصراف"),
    ("btn.delete", "Delete", "حذف"),
    ("btn.close", "Close", "بستن"),
    ("btn.got_it", "Got it", "متوجه شدم"),
    // New File dialog
    ("dialog.new_file.title", "New File", "فایل جدید"),
    ("dialog.new_file.type_heading", "File type", "نوع فایل"),
    ("dialog.new_file.type.python", "Python (.py)", "پایتون (.py)"),
    ("dialog.new_file.type.notebook", "Notebook (.ipynb)", "نوت‌بوک (.ipynb)"),
    ("dialog.new_file.type.text", "Text (.txt)", "متن (.txt)"),
    ("dialog.new_file.type.custom", "Custom", "سفارشی"),
    ("dialog.new_file.name_label", "File name", "نام فایل"),
    ("dialog.new_file.preview", "Will create:", "ایجاد خواهد شد:"),
    (
        "dialog.new_file.hint.python",
        "module_name (.py added automatically)",
        "نام فایل (.py خودکار اضافه می‌شود)",
    ),
    (
        "dialog.new_file.hint.notebook",
        "notebook_name (.ipynb added automatically)",
        "نام نوت‌بوک (.ipynb خودکار اضافه می‌شود)",
    ),
    (
        "dialog.new_file.hint.text",
        "notes (.txt added automatically)",
        "نام فایل (.txt خودکار اضافه می‌شود)",
    ),
    (
        "dialog.new_file.hint.custom",
        "filename.ext (e.g. config.json, README.md, .env)",
        "filename.ext (مثال: config.json, .env)",
    ),
    ("dialog.new_file.create", "Create", "ایجاد"),
    ("dialog.new_file.cancel", "Cancel", "انصراف"),
    // Editor context menu
    ("editor.menu.cut", "Cut", "برش"),
    ("editor.menu.copy", "Copy", "کپی"),
    ("editor.menu.paste", "Paste", "چسباندن"),
    ("editor.menu.select_all", "Select All", "انتخاب همه"),
    ("editor.menu.collapse_all", "Collapse All", "جمع‌کردن همه"),
    ("editor.menu.expand_all", "Expand All", "بازکردن همه"),
    ("editor.menu.toggle_fold", "Toggle Fold at Line", "تغییر وضعیت جمع‌شدگی خط"),
    ("editor.menu.fold_line", "Fold at Line", "جمع‌کردن خط"),
    ("editor.menu.unfold_line", "Expand at Line", "بازکردن خط"),
    // Project Tree & Copy for AI
    ("tree.menu.copy_for_ai", "Copy for AI", "کپی برای هوش مصنوعی"),
    ("copy4ai.toast.title", "Copied for AI", "برای هوش مصنوعی کپی شد"),
    ("copy4ai.toast.warn_title", "Copy for AI", "کپی برای هوش مصنوعی"),
    ("copy4ai.toast.working", "Preparing files for AI...", "در حال آماده‌سازی فایل‌ها برای هوش مصنوعی..."),
    // Pyrefly LSP Settings
    ("settings.pyrefly.title", "Pyrefly Language Server (LSP)", "سرور زبان Pyrefly (LSP)"),
    (
        "settings.pyrefly.subtitle",
        "Optional native Rust Python type checker & LSP by Meta. Automatically falls back to the built-in analyzer when unavailable.",
        "تحلیلگر تایپ و سرور زبان اختیاری Pyrefly (ساخته Meta). در صورت نبود، از موتور داخلی استفاده می‌شود.",
    ),
    ("settings.pyrefly.enable", "Enable Pyrefly LSP (auto-detect)", "فعال‌سازی Pyrefly LSP (تشخیص خودکار)"),
    (
        "settings.pyrefly.enable_desc",
        "Checks custom path, active venv, app bin folder, and system PATH.",
        "مسیر سفارشی، محیط مجازی فعال، پوشه bin برنامه و PATH سیستم را بررسی می‌کند.",
    ),
    ("settings.pyrefly.path_label", "Custom pyrefly executable path", "مسیر سفارشی فایل اجرایی pyrefly"),
    (
        "settings.pyrefly.path_hint",
        "Auto-detect (venv / app bin / PATH)",
        "تشخیص خودکار (venv / پوشه bin / PATH)",
    ),
    ("settings.pyrefly.browse", "Browse...", "انتخاب..."),
    ("settings.pyrefly.clear", "Clear", "پاک کردن"),
    ("settings.pyrefly.status_active", "Active", "فعال"),
    ("settings.pyrefly.status_starting", "Starting", "در حال راه‌اندازی"),
    (
        "settings.pyrefly.status_not_found",
        "Not found (using built-in engine)",
        "یافت نشد (استفاده از موتور داخلی)",
    ),
    (
        "settings.pyrefly.status_disabled",
        "Disabled (using built-in engine)",
        "غیرفعال (استفاده از موتور داخلی)",
    ),
    ("settings.pyrefly.status_failed", "Failed (using built-in engine)", "خطا (استفاده از موتور داخلی)"),
    ("settings.pyrefly.install_hint", "Install with: pip install pyrefly", "نصب با دستور: pip install pyrefly"),
];

/// Fast zero-allocation static lookup returning built-in English or Persian text.
pub fn tr(lang: UiLanguage, key: &str) -> &'static str {
    for &(k, en, fa) in DICTIONARY {
        if k == key {
            return match lang {
                UiLanguage::English => en,
                UiLanguage::Persian => fa,
            };
        }
    }
    ""
}

/// Generates the full pretty-printed Persian (`fa.json`) locale file content.
pub fn builtin_persian_locale_json() -> String {
    let mut map = BTreeMap::new();
    for &(k, _en, fa) in DICTIONARY {
        map.insert(k, fa);
    }
    serde_json::to_string_pretty(&map).unwrap_or_else(|_| "{}".to_owned())
}

/// Runtime locale table combining built-in translations with optional `packs/locales/fa.json`.
#[derive(Debug, Clone)]
pub struct LocaleTable {
    lang: UiLanguage,
    overrides: HashMap<String, String>,
}

impl Default for LocaleTable {
    fn default() -> Self {
        Self::new(UiLanguage::English)
    }
}

impl LocaleTable {
    pub fn new(lang: UiLanguage) -> Self {
        Self {
            lang,
            overrides: HashMap::new(),
        }
    }

    pub fn load_with_locales_dir(lang: UiLanguage, locales_dir: &Path) -> Self {
        let mut overrides = HashMap::new();
        if lang == UiLanguage::Persian {
            let file = locales_dir.join("fa.json");
            if let Ok(raw) = fs::read_to_string(&file) {
                if let Ok(parsed) = serde_json::from_str::<HashMap<String, String>>(&raw) {
                    overrides = parsed;
                }
            }
        }
        Self { lang, overrides }
    }

    pub fn language(&self) -> UiLanguage {
        self.lang
    }

    pub fn get<'a>(&'a self, key: &'a str) -> &'a str {
        if let Some(custom) = self.overrides.get(key) {
            if !custom.is_empty() {
                return custom.as_str();
            }
        }
        let fallback = tr(self.lang, key);
        if !fallback.is_empty() {
            return fallback;
        }
        let en = tr(UiLanguage::English, key);
        if !en.is_empty() {
            en
        } else {
            key
        }
    }

    pub fn persian_locale_file(locales_dir: &Path) -> PathBuf {
        locales_dir.join("fa.json")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn static_translation_lookup_covers_english_and_persian() {
        assert_eq!(tr(UiLanguage::English, "menu.file"), "File");
        assert_eq!(tr(UiLanguage::Persian, "menu.file"), "فایل");
        assert_eq!(tr(UiLanguage::English, "tab.packages"), "Packages");
        assert_eq!(tr(UiLanguage::Persian, "tab.packages"), "بسته‌ها");
        assert_eq!(tr(UiLanguage::English, "btn.commit"), "Commit");
        assert_eq!(tr(UiLanguage::Persian, "btn.commit"), "کامیت");
        assert_eq!(tr(UiLanguage::English, "settings.save_close"), "Save & Close");
        assert_eq!(tr(UiLanguage::Persian, "settings.save_close"), "ذخیره و بستن");
        assert_eq!(tr(UiLanguage::English, "settings.editor.scroll_speed"), "Scroll speed");
        assert_eq!(tr(UiLanguage::Persian, "settings.editor.scroll_speed"), "سرعت اسکرول");
        assert_eq!(tr(UiLanguage::English, "dialog.new_file.type.python"), "Python (.py)");
        assert_eq!(tr(UiLanguage::Persian, "dialog.new_file.type.python"), "پایتون (.py)");
        assert_eq!(tr(UiLanguage::English, "dialog.new_file.type.notebook"), "Notebook (.ipynb)");
        assert_eq!(tr(UiLanguage::Persian, "dialog.new_file.type.notebook"), "نوت‌بوک (.ipynb)");
        assert_eq!(tr(UiLanguage::English, "dialog.new_file.type.text"), "Text (.txt)");
        assert_eq!(tr(UiLanguage::Persian, "dialog.new_file.type.text"), "متن (.txt)");
        assert_eq!(tr(UiLanguage::English, "dialog.new_file.type.custom"), "Custom");
        assert_eq!(tr(UiLanguage::Persian, "dialog.new_file.type.custom"), "سفارشی");
        assert_eq!(tr(UiLanguage::English, "editor.menu.collapse_all"), "Collapse All");
        assert_eq!(tr(UiLanguage::Persian, "editor.menu.collapse_all"), "جمع‌کردن همه");
        assert_eq!(tr(UiLanguage::English, "editor.menu.expand_all"), "Expand All");
        assert_eq!(tr(UiLanguage::Persian, "editor.menu.expand_all"), "بازکردن همه");
        assert_eq!(tr(UiLanguage::English, "editor.menu.paste"), "Paste");
        assert_eq!(tr(UiLanguage::Persian, "editor.menu.paste"), "چسباندن");
        assert_eq!(tr(UiLanguage::English, "tree.menu.copy_for_ai"), "Copy for AI");
        assert_eq!(tr(UiLanguage::Persian, "tree.menu.copy_for_ai"), "کپی برای هوش مصنوعی");
        assert_eq!(tr(UiLanguage::English, "copy4ai.toast.title"), "Copied for AI");
        assert_eq!(tr(UiLanguage::Persian, "copy4ai.toast.title"), "برای هوش مصنوعی کپی شد");
        assert_eq!(
            tr(UiLanguage::English, "settings.pyrefly.enable"),
            "Enable Pyrefly LSP (auto-detect)"
        );
        assert_eq!(
            tr(UiLanguage::Persian, "settings.pyrefly.enable"),
            "فعال‌سازی Pyrefly LSP (تشخیص خودکار)"
        );
        assert_eq!(tr(UiLanguage::English, "nonexistent.key"), "");
    }

    #[test]
    fn locale_table_merges_fa_json_override_and_falls_back_cleanly() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("pyrust_i18n_{}_{nonce}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let fa_json = builtin_persian_locale_json();
        let parsed: HashMap<String, String> = serde_json::from_str(&fa_json).unwrap();
        assert_eq!(parsed.get("menu.file").map(String::as_str), Some("فایل"));
        assert!(parsed.len() >= 40);

        fs::write(
            dir.join("fa.json"),
            r#"{"menu.file": "پرونده", "custom.greeting": "سلام"}"#,
        )
        .unwrap();

        let table = LocaleTable::load_with_locales_dir(UiLanguage::Persian, &dir);
        assert_eq!(table.get("menu.file"), "پرونده");
        assert_eq!(table.get("custom.greeting"), "سلام");
        // Missing key in fa.json falls back to built-in Persian.
        assert_eq!(table.get("menu.run"), "اجرا");
        // Completely unknown key echoes key safely.
        assert_eq!(table.get("totally.unknown"), "totally.unknown");

        let _ = fs::remove_dir_all(&dir);
    }
}
