use crate::git_view::git_status_color;
use egui::{Color32, RichText};
use ide_core::GitChangeKind;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const IGNORED_DIRS: &[&str] = &[
    ".venv",
    "venv",
    "__pycache__",
    ".git",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
    ".eggs",
    ".idea",
    ".vscode",
    "node_modules",
    "target",
];

const IGNORED_EXTENSIONS: &[&str] = &["pyc", "pyo", "pyd"];

#[derive(Debug, Clone)]
struct TreeEntry {
    name: String,
    path: PathBuf,
    is_dir: bool,
}

#[derive(Default)]
pub struct GitTreeDecorations {
    pub file_status: HashMap<PathBuf, GitChangeKind>,
    pub dirty_dirs: HashSet<PathBuf>,
}

pub struct ProjectTree {
    root: PathBuf,
    show_ignored: bool,
    /// کش تنبل: فقط پوشه‌هایی که کاربر باز کرده خوانده می‌شوند
    children_cache: HashMap<PathBuf, Arc<[TreeEntry]>>,
}

impl ProjectTree {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            show_ignored: false,
            children_cache: HashMap::new(),
        }
    }

    pub fn set_root(&mut self, root: PathBuf) {
        self.root = root;
        self.children_cache.clear();
    }

    pub fn refresh(&mut self) {
        self.children_cache.clear();
    }

    fn get_or_load_children(&mut self, dir: &Path) -> Arc<[TreeEntry]> {
        if let Some(cached) = self.children_cache.get(dir) {
            return Arc::clone(cached);
        }

        let mut entries = Vec::new();
        if let Ok(read_dir) = fs::read_dir(dir) {
            for item in read_dir.flatten() {
                let path = item.path();
                let name = item.file_name().to_string_lossy().into_owned();
                let is_dir = item.file_type().map(|t| t.is_dir()).unwrap_or(false);

                if !self.show_ignored && should_ignore(&name, &path, is_dir) {
                    continue;
                }

                entries.push(TreeEntry { name, path, is_dir });
            }
        }

        // مرتب‌سازی مثل PyCharm: اول پوشه‌ها، بعد فایل‌ها (حروف الفبا بدون حساسیت به بزرگ/کوچک)
        entries.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        let arc: Arc<[TreeEntry]> = Arc::from(entries);
        self.children_cache
            .insert(dir.to_path_buf(), Arc::clone(&arc));
        arc
    }

    /// در صورت کلیک کاربر روی یک فایل، مسیر آن را برمی‌گرداند
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        active_file: Option<&Path>,
        git_decorations: &GitTreeDecorations,
    ) -> Option<PathBuf> {
        let mut file_to_open = None;

        ui.horizontal(|ui| {
            let root_name = self
                .root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.root.display().to_string());
            ui.strong(root_name);

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Refresh").clicked() {
                    self.refresh();
                }
                if ui
                    .checkbox(&mut self.show_ignored, "All")
                    .on_hover_text("Show .venv, __pycache__, .git, etc.")
                    .changed()
                {
                    self.refresh();
                }
            });
        });

        ui.separator();

        egui::ScrollArea::both()
            .id_salt("project_tree_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let root_path = self.root.clone();
                self.render_dir_contents(
                    ui,
                    &root_path,
                    active_file,
                    git_decorations,
                    &mut file_to_open,
                );
            });

        file_to_open
    }

    fn render_dir_contents(
        &mut self,
        ui: &mut egui::Ui,
        dir: &Path,
        active_file: Option<&Path>,
        git_decorations: &GitTreeDecorations,
        file_to_open: &mut Option<PathBuf>,
    ) {
        let entries = self.get_or_load_children(dir);

        if entries.is_empty() {
            ui.label(RichText::new("(empty)").weak().italics());
            return;
        }

        for entry in entries.iter() {
            if entry.is_dir {
                let dir_dirty = git_decorations.dirty_dirs.contains(&entry.path);
                let (label_text, dir_color) = if dir_dirty {
                    (
                        format!("{} •", entry.name),
                        Color32::from_rgb(122, 178, 232),
                    )
                } else {
                    (entry.name.clone(), Color32::from_rgb(200, 205, 215))
                };
                let label = RichText::new(label_text).color(dir_color);
                egui::CollapsingHeader::new(label)
                    .id_salt(&entry.path)
                    .show(ui, |ui| {
                        self.render_dir_contents(
                            ui,
                            &entry.path,
                            active_file,
                            git_decorations,
                            file_to_open,
                        );
                    });
            } else {
                let is_active = active_file.is_some_and(|p| p == entry.path);
                let (tag, base_color) = file_badge(&entry.path);
                let color = git_decorations
                    .file_status
                    .get(&entry.path)
                    .copied()
                    .map_or(base_color, git_status_color);
                let text = RichText::new(format!("{tag} {}", entry.name)).color(color);

                if ui.selectable_label(is_active, text).clicked() {
                    *file_to_open = Some(entry.path.clone());
                }
            }
        }
    }
}

fn should_ignore(name: &str, path: &Path, is_dir: bool) -> bool {
    if is_dir {
        if IGNORED_DIRS.contains(&name)
            || name.ends_with(".egg-info")
            || path.join("pyvenv.cfg").is_file()
        {
            return true;
        }
    } else if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        if IGNORED_EXTENSIONS.contains(&ext) {
            return true;
        }
    }
    false
}

fn file_badge(path: &Path) -> (&'static str, Color32) {
    match path.extension().and_then(|e| e.to_str()) {
        Some("py" | "pyi" | "pyw") => ("[py]", Color32::from_rgb(112, 184, 255)),
        Some("ipynb") => ("[nb]", Color32::from_rgb(245, 165, 75)),
        Some("toml" | "yaml" | "yml" | "json") => ("[cfg]", Color32::from_rgb(210, 170, 110)),
        Some("md" | "txt") => ("[doc]", Color32::from_rgb(140, 195, 145)),
        Some("rs") => ("[rs]", Color32::from_rgb(225, 145, 115)),
        Some("pt" | "pth" | "zip" | "pdf" | "docx") => ("[bin]", Color32::from_rgb(130, 134, 142)),
        _ => ("[file]", Color32::from_rgb(175, 178, 185)),
    }
}
