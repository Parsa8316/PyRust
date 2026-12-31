use crate::git_view::git_status_color;
use crate::icons::{entry_icon_kind, icon_button, paint_entry_icon, ToolIcon};
use crate::svg_icons::IconPackCache;
use crate::theme::IdeTheme;
use egui::{Color32, Event, Id, Key, Order, Pos2, Rect, RichText, Rounding, Sense, Stroke};
use ide_core::{FileLabelDisplayMode, GitChangeKind, LocaleTable};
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

const DRAG_THRESHOLD_PX: f32 = 6.0;
const ROW_HEIGHT: f32 = 21.0;
const INDENT_STEP: f32 = 14.0;
const ACTIVE_BAR_WIDTH: f32 = 2.5;

#[derive(Debug, Clone)]
struct TreeEntry {
    name: String,
    path: PathBuf,
    is_dir: bool,
}

#[derive(Debug, Clone)]
pub struct TreeClipboard {
    pub path: PathBuf,
    pub is_cut: bool,
}

#[derive(Debug, Clone)]
pub enum ProjectTreeAction {
    OpenFile(PathBuf),
    RequestNewFile(PathBuf),
    RequestNewFolder(PathBuf),
    RequestRename {
        path: PathBuf,
        is_dir: bool,
    },
    RequestDelete {
        path: PathBuf,
        is_dir: bool,
    },
    Copy(PathBuf),
    Cut(PathBuf),
    Paste {
        target_dir: PathBuf,
    },
    Duplicate(PathBuf),
    Move {
        src: PathBuf,
        target_dir: PathBuf,
    },
    CopyPath(PathBuf),
    CopyRelativePath(PathBuf),
    CopyForAi(Vec<PathBuf>),
    RevealInExplorer(PathBuf),
}

#[derive(Default)]
pub struct GitTreeDecorations {
    pub file_status: HashMap<PathBuf, GitChangeKind>,
    pub dirty_dirs: HashSet<PathBuf>,
}

struct RenderContext<'a> {
    active_file: Option<&'a Path>,
    active_scope_dir: Option<PathBuf>,
    active_scope_is_dir_sel: bool,
    active_scope_depth: usize,
    git_decorations: &'a GitTreeDecorations,
    icon_cache: &'a mut IconPackCache,
    locale: &'a LocaleTable,
    file_label_display: FileLabelDisplayMode,
    theme: &'a IdeTheme,
    modal_open: bool,
    dragging_src: Option<PathBuf>,
    pointer_pos: Option<Pos2>,
    drop_target: Option<PathBuf>,
    actions: Vec<ProjectTreeAction>,
    toggle_dirs: Vec<PathBuf>,
    new_selection: Option<Option<PathBuf>>,
    new_root_box_selected: Option<bool>,
    pending_drag_start: Option<(PathBuf, Pos2)>,
    focus_tree: bool,
}

pub struct ProjectTree {
    root: PathBuf,
    show_ignored: bool,
    /// Lazy cache: only directories expanded by the user are read from disk.
    children_cache: HashMap<PathBuf, Arc<[TreeEntry]>>,
    expanded_dirs: HashSet<PathBuf>,
    selected_path: Option<PathBuf>,
    root_box_selected: bool,
    clipboard: Option<TreeClipboard>,
    pending_drag: Option<(PathBuf, Pos2)>,
    dragging_path: Option<PathBuf>,
}

impl ProjectTree {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            show_ignored: false,
            children_cache: HashMap::new(),
            expanded_dirs: HashSet::new(),
            selected_path: None,
            root_box_selected: false,
            clipboard: None,
            pending_drag: None,
            dragging_path: None,
        }
    }

    pub fn set_root(&mut self, root: PathBuf) {
        self.root = root;
        self.children_cache.clear();
        self.expanded_dirs.clear();
        self.selected_path = None;
        self.root_box_selected = false;
        self.clipboard = None;
        self.pending_drag = None;
        self.dragging_path = None;
    }

    pub fn refresh(&mut self) {
        self.children_cache.clear();
    }

    pub fn collapse_all(&mut self) {
        self.expanded_dirs.clear();
    }

    pub fn expand_dir(&mut self, dir: &Path) {
        if dir != self.root && dir.starts_with(&self.root) {
            self.expanded_dirs.insert(dir.to_path_buf());
        }
    }

    pub fn expand_ancestors(&mut self, path: &Path) {
        let mut cur = path.parent();
        while let Some(dir) = cur {
            if dir == self.root {
                break;
            }
            if !dir.starts_with(&self.root) {
                break;
            }
            self.expanded_dirs.insert(dir.to_path_buf());
            cur = dir.parent();
        }
    }

    pub fn set_selected_path(&mut self, path: Option<PathBuf>) {
        self.selected_path = path;
        if self.selected_path.is_some() {
            self.root_box_selected = false;
        }
    }

    pub fn clipboard(&self) -> Option<&TreeClipboard> {
        self.clipboard.as_ref()
    }

    pub fn set_clipboard(&mut self, path: PathBuf, is_cut: bool) {
        self.clipboard = Some(TreeClipboard { path, is_cut });
    }

    pub fn clear_clipboard(&mut self) {
        self.clipboard = None;
    }

    pub fn target_dir_for_create(&self) -> PathBuf {
        match &self.selected_path {
            Some(sel) if sel.is_dir() => sel.clone(),
            Some(sel) => sel
                .parent()
                .map(PathBuf::from)
                .unwrap_or_else(|| self.root.clone()),
            None => self.root.clone(),
        }
    }

    pub fn relocate_state(&mut self, old_base: &Path, new_base: &Path) {
        let remap = |p: &Path| -> Option<PathBuf> {
            if p == old_base {
                Some(new_base.to_path_buf())
            } else {
                p.strip_prefix(old_base).ok().map(|rel| new_base.join(rel))
            }
        };

        let next_expanded: HashSet<PathBuf> = self
            .expanded_dirs
            .iter()
            .map(|d| remap(d).unwrap_or_else(|| d.clone()))
            .collect();
        self.expanded_dirs = next_expanded;

        if let Some(ref sel) = self.selected_path {
            if let Some(updated) = remap(sel) {
                self.selected_path = Some(updated);
            }
        }
        if let Some(ref mut clip) = self.clipboard {
            if let Some(updated) = remap(&clip.path) {
                clip.path = updated;
            }
        }
    }

    pub fn handle_deleted_path(&mut self, deleted: &Path) {
        let inside = |p: &Path| p == deleted || p.starts_with(deleted);
        self.expanded_dirs.retain(|d| !inside(d));
        if self.selected_path.as_deref().is_some_and(inside) {
            self.selected_path = None;
        }
        if self
            .clipboard
            .as_ref()
            .is_some_and(|c| inside(&c.path))
        {
            self.clipboard = None;
        }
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

        // PyCharm-style ordering: folders first, then files, case-insensitive alphabetical.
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

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        active_file: Option<&Path>,
        git_decorations: &GitTreeDecorations,
        icon_cache: &mut IconPackCache,
        locale: &LocaleTable,
        file_label_display: FileLabelDisplayMode,
        theme: &IdeTheme,
        modal_open: bool,
    ) -> Vec<ProjectTreeAction> {
        let tree_id = Id::new("pyrust_project_tree_focus");
        let mut actions = Vec::new();

        if modal_open {
            self.pending_drag = None;
            self.dragging_path = None;
        }

        // Row 1: workspace root name + `All` toggle.
        ui.horizontal(|ui| {
            let root_name = self
                .root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.root.display().to_string());
            ui.add(egui::Label::new(RichText::new(root_name).strong()).truncate());

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(!modal_open, egui::Checkbox::new(&mut self.show_ignored, "All"))
                    .on_hover_text("Show .venv, __pycache__, .git, etc.")
                    .changed()
                {
                    self.refresh();
                }
            });
        });

        // Row 2: crisp pure-vector icon toolbar.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0_f32;
            if icon_button(
                ui,
                ToolIcon::NewFile,
                "New File",
                !modal_open,
                theme,
            )
            .clicked()
            {
                actions.push(ProjectTreeAction::RequestNewFile(
                    self.target_dir_for_create(),
                ));
            }
            if icon_button(
                ui,
                ToolIcon::NewFolder,
                "New Folder",
                !modal_open,
                theme,
            )
            .clicked()
            {
                actions.push(ProjectTreeAction::RequestNewFolder(
                    self.target_dir_for_create(),
                ));
            }
            if icon_button(
                ui,
                ToolIcon::CollapseAll,
                "Collapse All Folders",
                !modal_open,
                theme,
            )
            .clicked()
            {
                self.collapse_all();
            }
            if icon_button(
                ui,
                ToolIcon::Refresh,
                "Refresh Project Tree",
                !modal_open,
                theme,
            )
            .clicked()
            {
                self.refresh();
            }
        });

        ui.separator();

        // Update drag state before rendering rows so drop targets can highlight cleanly.
        let primary_down = !modal_open && ui.input(|i| i.pointer.primary_down());
        let primary_released = !modal_open && ui.input(|i| i.pointer.primary_released());
        let pointer_pos = ui.input(|i| i.pointer.hover_pos().or_else(|| i.pointer.interact_pos()));

        if !modal_open && self.dragging_path.is_none() && primary_down {
            if let (Some((src, start_pos)), Some(cur_pos)) = (&self.pending_drag, pointer_pos) {
                if cur_pos.distance(*start_pos) > DRAG_THRESHOLD_PX {
                    self.dragging_path = Some(src.clone());
                }
            }
        }

        let tree_has_focus = !modal_open && ui.memory(|m| m.has_focus(tree_id));
        if tree_has_focus {
            self.handle_keyboard_shortcuts(ui, &mut actions);
        }

        // Determine active folder scope for the continuous left vertical blue indicator bar.
        let (active_scope_dir, active_scope_is_dir_sel) = if let Some(ref sel) = self.selected_path {
            if sel.is_dir() && sel != &self.root {
                (Some(sel.clone()), true)
            } else if sel != &self.root {
                (sel.parent().map(PathBuf::from), false)
            } else {
                (None, false)
            }
        } else if !self.root_box_selected {
            (
                active_file
                    .filter(|p| p.starts_with(&self.root))
                    .and_then(|p| p.parent())
                    .map(PathBuf::from),
                false,
            )
        } else {
            (None, false)
        };
        let active_scope_depth = active_scope_dir
            .as_deref()
            .and_then(|d| d.strip_prefix(&self.root).ok())
            .map_or(0, |rel| rel.components().count());

        let mut rctx = RenderContext {
            active_file,
            active_scope_dir,
            active_scope_is_dir_sel,
            active_scope_depth,
            git_decorations,
            icon_cache,
            locale,
            file_label_display,
            theme,
            modal_open,
            dragging_src: self.dragging_path.clone(),
            pointer_pos,
            drop_target: None,
            actions,
            toggle_dirs: Vec::new(),
            new_selection: None,
            new_root_box_selected: None,
            pending_drag_start: None,
            focus_tree: false,
        };

        let scroll_frame = egui::ScrollArea::both()
            .id_salt("project_tree_scroll")
            .auto_shrink([false, false])
            .enable_scrolling(!modal_open)
            .show(ui, |ui| {
                let root_path = self.root.clone();
                let clipboard_cut = self
                    .clipboard
                    .as_ref()
                    .filter(|c| c.is_cut)
                    .map(|c| c.path.clone());
                self.render_dir_contents(
                    ui,
                    &root_path,
                    0,
                    clipboard_cut.as_deref(),
                    &mut rctx,
                );

                // Empty space below entries targets workspace root and acts as root drop target.
                let remaining_h = (ui.available_height()).max(48.0_f32);
                let empty_w = ui.available_width().max(120.0_f32);
                let (empty_rect, empty_resp) = ui.allocate_exact_size(
                    egui::vec2(empty_w, remaining_h),
                    if modal_open {
                        Sense::hover()
                    } else {
                        Sense::click()
                    },
                );

                if !modal_open {
                    if let Some(ref drag_src) = rctx.dragging_src {
                        if rctx.drop_target.is_none()
                            && rctx.pointer_pos.is_some_and(|p| empty_rect.contains(p))
                            && is_valid_drop_target(drag_src, &root_path)
                        {
                            rctx.drop_target = Some(root_path.clone());
                            ui.painter().rect_filled(
                                empty_rect,
                                Rounding::same(2.0_f32),
                                Color32::from_rgba_unmultiplied(
                                    theme.accent.r(),
                                    theme.accent.g(),
                                    theme.accent.b(),
                                    40,
                                ),
                            );
                            ui.painter().rect_stroke(
                                empty_rect.shrink(1.0_f32),
                                Rounding::same(2.0_f32),
                                Stroke::new(1.0_f32, theme.accent),
                            );
                        }
                    }

                    if empty_resp.clicked() || empty_resp.secondary_clicked() {
                        rctx.new_selection = Some(None);
                        rctx.new_root_box_selected = Some(true);
                        rctx.focus_tree = true;
                    }
                    let has_clipboard = self.clipboard.is_some();
                    empty_resp.context_menu(|ui| {
                        render_root_context_menu(
                            ui,
                            &root_path,
                            has_clipboard,
                            rctx.locale,
                            &mut rctx.actions,
                        );
                    });
                }
            });

        // Register `tree_id` as a focusable non-interactive widget every frame so egui's
        // dead-man's-switch preserves keyboard focus without intercepting child row clicks/drags.
        ui.interact(
            scroll_frame.inner_rect,
            tree_id,
            Sense::focusable_noninteractive(),
        );

        // Paint outer blue border ONLY when clicking the empty container background.
        let container_border = if self.root_box_selected && tree_has_focus {
            Color32::from_rgba_unmultiplied(theme.accent.r(), theme.accent.g(), theme.accent.b(), 165)
        } else {
            theme.divider
        };
        ui.painter().rect_stroke(
            scroll_frame.inner_rect.shrink(0.5_f32),
            Rounding::ZERO,
            Stroke::new(1.0_f32, container_border),
        );

        if rctx.focus_tree && !modal_open {
            ui.memory_mut(|m| {
                if !m.has_focus(tree_id) {
                    m.request_focus(tree_id);
                }
            });
        }
        if let Some(sel) = rctx.new_selection {
            self.selected_path = sel;
        }
        if let Some(root_sel) = rctx.new_root_box_selected {
            self.root_box_selected = root_sel;
        }
        for dir in rctx.toggle_dirs {
            if !self.expanded_dirs.remove(&dir) {
                self.expanded_dirs.insert(dir);
            }
        }
        if let Some(start) = rctx.pending_drag_start {
            self.pending_drag = Some(start);
        }

        // Paint floating drag pill while dragging an item.
        if let (Some(ref drag_src), Some(pos)) = (&self.dragging_path, pointer_pos) {
            let file_name = drag_src
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| drag_src.display().to_string());
            let pill_label = match &rctx.drop_target {
                Some(dst) => {
                    let dst_name = dst
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| dst.display().to_string());
                    format!("Move: {file_name} -> {dst_name}")
                }
                None => format!("Move: {file_name}"),
            };
            egui::Area::new(Id::new("pyrust_tree_drag_pill"))
                .order(Order::Tooltip)
                .interactable(false)
                .fixed_pos(pos + egui::vec2(14.0_f32, 12.0_f32))
                .show(ui.ctx(), |ui| {
                    egui::Frame::none()
                        .fill(theme.card_bg)
                        .stroke(Stroke::new(1.0_f32, theme.accent))
                        .rounding(Rounding::same(4.0_f32))
                        .inner_margin(egui::Margin::symmetric(8.0_f32, 4.0_f32))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(pill_label)
                                    .small()
                                    .color(theme.text_primary),
                            );
                        });
                });
        }

        if primary_released {
            if let Some(src) = self.dragging_path.take() {
                if let Some(target_dir) = rctx.drop_target.take() {
                    if is_valid_drop_target(&src, &target_dir) {
                        rctx.actions.push(ProjectTreeAction::Move { src, target_dir });
                    }
                }
            }
            self.pending_drag = None;
        } else if !primary_down {
            self.pending_drag = None;
            self.dragging_path = None;
        }

        rctx.actions
    }

    fn handle_keyboard_shortcuts(&self, ui: &egui::Ui, actions: &mut Vec<ProjectTreeAction>) {
        let events = ui.input(|i| i.events.clone());
        let mut saw_copy = false;
        let mut saw_cut = false;
        let mut saw_paste = false;

        for event in events {
            match event {
                Event::Copy => saw_copy = true,
                Event::Cut => saw_cut = true,
                Event::Paste(_) => saw_paste = true,
                Event::Key {
                    key: Key::C,
                    pressed: true,
                    modifiers,
                    ..
                } if (modifiers.command || modifiers.ctrl) && !modifiers.alt && !modifiers.shift => {
                    saw_copy = true;
                }
                Event::Key {
                    key: Key::X,
                    pressed: true,
                    modifiers,
                    ..
                } if (modifiers.command || modifiers.ctrl) && !modifiers.alt && !modifiers.shift => {
                    saw_cut = true;
                }
                Event::Key {
                    key: Key::V,
                    pressed: true,
                    modifiers,
                    ..
                } if (modifiers.command || modifiers.ctrl) && !modifiers.alt && !modifiers.shift => {
                    saw_paste = true;
                }
                _ => {}
            }
        }

        let selected = self
            .selected_path
            .as_ref()
            .filter(|p| p.as_path() != self.root.as_path());

        if let Some(sel) = selected {
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::F2)) {
                actions.push(ProjectTreeAction::RequestRename {
                    path: sel.clone(),
                    is_dir: sel.is_dir(),
                });
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Delete)) {
                actions.push(ProjectTreeAction::RequestDelete {
                    path: sel.clone(),
                    is_dir: sel.is_dir(),
                });
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::D)) {
                actions.push(ProjectTreeAction::Duplicate(sel.clone()));
            }
            if saw_copy {
                actions.push(ProjectTreeAction::Copy(sel.clone()));
            }
            if saw_cut {
                actions.push(ProjectTreeAction::Cut(sel.clone()));
            }
        }

        if saw_paste && self.clipboard.is_some() {
            actions.push(ProjectTreeAction::Paste {
                target_dir: self.target_dir_for_create(),
            });
        }
    }

    fn render_dir_contents(
        &mut self,
        ui: &mut egui::Ui,
        dir: &Path,
        depth: usize,
        clipboard_cut: Option<&Path>,
        rctx: &mut RenderContext<'_>,
    ) {
        let theme = rctx.theme;
        let entries = self.get_or_load_children(dir);
        if entries.is_empty() {
            let row_w = ui.available_width().max(120.0_f32);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(row_w, ROW_HEIGHT), Sense::hover());
            let x = rect.left() + 8.0_f32 + depth as f32 * INDENT_STEP;
            let ui_fs = crate::theme::ui_font_size(ui.ctx());
            ui.painter().text(
                Pos2::new(x, rect.center().y),
                egui::Align2::LEFT_CENTER,
                "(empty)",
                egui::FontId::proportional((ui_fs - 1.0_f32).max(11.5_f32)),
                theme.text_muted,
            );
            return;
        }

        let has_clipboard = self.clipboard.is_some();

        for entry in entries.iter() {
            let is_selected = self
                .selected_path
                .as_deref()
                .is_some_and(|p| p == entry.path.as_path());
            let is_active = !entry.is_dir
                && rctx
                    .active_file
                    .is_some_and(|p| p == entry.path.as_path());
            let is_cut = clipboard_cut
                .is_some_and(|c| entry.path == c || entry.path.starts_with(c));
            let is_expanded = entry.is_dir && self.expanded_dirs.contains(&entry.path);
            let in_active_folder_scope = rctx.active_scope_dir.as_deref().is_some_and(|scope| {
                if rctx.active_scope_is_dir_sel {
                    entry.path.starts_with(scope) && entry.path != scope
                } else {
                    entry.path.parent() == Some(scope)
                }
            });

            let row_w = ui.available_width().max(160.0_f32);
            let row_id = Id::new(("pyrust_tree_row", &entry.path));
            let (_, rect) = ui.allocate_space(egui::vec2(row_w, ROW_HEIGHT));
            let sense = if rctx.modal_open {
                Sense::hover()
            } else {
                Sense::click_and_drag()
            };
            let resp = ui.interact(rect, row_id, sense);

            // Detect valid drop target while dragging.
            let candidate_drop_dir = if entry.is_dir {
                Some(entry.path.as_path())
            } else {
                entry.path.parent()
            };
            let is_drop_here = if let (Some(ref drag_src), Some(target_dir), Some(pos)) =
                (&rctx.dragging_src, candidate_drop_dir, rctx.pointer_pos)
            {
                rect.contains(pos) && is_valid_drop_target(drag_src, target_dir)
            } else {
                false
            };
            if is_drop_here {
                if let Some(target_dir) = candidate_drop_dir {
                    rctx.drop_target = Some(target_dir.to_path_buf());
                }
            }

            // Paint background.
            if is_drop_here && entry.is_dir {
                let drop_fill = Color32::from_rgba_unmultiplied(
                    theme.accent.r(),
                    theme.accent.g(),
                    theme.accent.b(),
                    55,
                );
                ui.painter().rect_filled(rect, Rounding::same(2.0_f32), drop_fill);
                ui.painter().rect_stroke(
                    rect.shrink(0.5_f32),
                    Rounding::same(2.0_f32),
                    Stroke::new(1.0_f32, theme.accent),
                );
            } else if is_selected {
                ui.painter()
                    .rect_filled(rect, Rounding::same(2.0_f32), theme.selected_bg);
            } else if is_active {
                ui.painter()
                    .rect_filled(rect, Rounding::same(2.0_f32), theme.active_line_bg);
            } else if !rctx.modal_open && resp.hovered() {
                ui.painter()
                    .rect_filled(rect, Rounding::same(2.0_f32), theme.hover_bg);
            }

            // Continuous 2.5px vertical blue indicator along the active folder scope.
            if in_active_folder_scope {
                let bar_x = rect.left() + 1.5_f32 + rctx.active_scope_depth as f32 * INDENT_STEP;
                let bar_rect = Rect::from_min_max(
                    Pos2::new(bar_x, rect.top()),
                    Pos2::new(bar_x + ACTIVE_BAR_WIDTH, rect.bottom()),
                );
                ui.painter().rect_filled(bar_rect, Rounding::ZERO, theme.accent);
            }

            // Draw chevron + optional vector icon + optional type badge + name.
            let ui_fs = crate::theme::ui_font_size(ui.ctx());
            let base_x = rect.left() + 8.0_f32 + depth as f32 * INDENT_STEP;
            let text_font = egui::FontId::proportional((ui_fs - 0.5_f32).max(12.0_f32));
            let mono_font = egui::FontId::monospace((ui_fs - 2.0_f32).max(11.0_f32));
            let show_icon = matches!(
                rctx.file_label_display,
                FileLabelDisplayMode::IconAndType | FileLabelDisplayMode::IconOnly
            );
            let show_type_badge = matches!(
                rctx.file_label_display,
                FileLabelDisplayMode::IconAndType | FileLabelDisplayMode::TypeOnly
            );
            let center_y = rect.center().y;

            if entry.is_dir {
                let dir_dirty = rctx.git_decorations.dirty_dirs.contains(&entry.path);
                let mut color = if dir_dirty {
                    if theme.is_light {
                        Color32::from_rgb(36, 98, 190)
                    } else {
                        Color32::from_rgb(122, 178, 232)
                    }
                } else {
                    theme.text_primary
                };
                if is_cut {
                    color = dim_color(color);
                }
                let cx = base_x + 4.0_f32;
                let chev_stroke = Stroke::new(1.25_f32, theme.text_muted);
                if is_expanded {
                    ui.painter().line_segment(
                        [Pos2::new(cx - 3.0_f32, cx_y(center_y, -1.5)), Pos2::new(cx, cx_y(center_y, 2.0))],
                        chev_stroke,
                    );
                    ui.painter().line_segment(
                        [Pos2::new(cx, cx_y(center_y, 2.0)), Pos2::new(cx + 3.0_f32, cx_y(center_y, -1.5))],
                        chev_stroke,
                    );
                } else {
                    ui.painter().line_segment(
                        [Pos2::new(cx - 1.5_f32, cx_y(center_y, -3.0)), Pos2::new(cx + 2.0_f32, center_y)],
                        chev_stroke,
                    );
                    ui.painter().line_segment(
                        [Pos2::new(cx + 2.0_f32, center_y), Pos2::new(cx - 1.5_f32, cx_y(center_y, 3.0))],
                        chev_stroke,
                    );
                }
                let mut cursor_x = base_x + 12.0_f32;
                if show_icon {
                    let icon_rect = Rect::from_center_size(
                        Pos2::new(cursor_x + 8.0_f32, center_y),
                        egui::vec2(16.0_f32, 16.0_f32),
                    );
                    if let Some(tex) =
                        rctx.icon_cache
                            .get_or_load(ui.ctx(), &entry.path, true, is_expanded)
                    {
                        let tint = if is_cut {
                            Color32::from_rgba_unmultiplied(255, 255, 255, 115)
                        } else {
                            Color32::WHITE
                        };
                        ui.painter().image(
                            tex.id(),
                            icon_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0_f32, 1.0_f32)),
                            tint,
                        );
                    } else {
                        paint_entry_icon(
                            ui.painter(),
                            icon_rect.shrink(1.0_f32),
                            entry_icon_kind(&entry.path, true, is_expanded),
                            theme,
                            is_cut,
                        );
                    }
                    cursor_x += 20.0_f32;
                }
                let label = if dir_dirty {
                    format!("{} *", entry.name)
                } else {
                    entry.name.clone()
                };
                ui.painter().text(
                    Pos2::new(cursor_x, center_y),
                    egui::Align2::LEFT_CENTER,
                    label,
                    text_font,
                    color,
                );
            } else {
                let (tag, dark_badge_color, light_badge_color) = file_badge(&entry.path);
                let base_color = if theme.is_light {
                    light_badge_color
                } else {
                    dark_badge_color
                };
                let mut color = rctx
                    .git_decorations
                    .file_status
                    .get(&entry.path)
                    .copied()
                    .map_or(base_color, git_status_color);
                if is_cut {
                    color = dim_color(color);
                }
                let mut cursor_x = base_x + 12.0_f32;
                if show_icon {
                    let icon_rect = Rect::from_center_size(
                        Pos2::new(cursor_x + 8.0_f32, center_y),
                        egui::vec2(16.0_f32, 16.0_f32),
                    );
                    if let Some(tex) =
                        rctx.icon_cache
                            .get_or_load(ui.ctx(), &entry.path, false, false)
                    {
                        let tint = if is_cut {
                            Color32::from_rgba_unmultiplied(255, 255, 255, 115)
                        } else {
                            Color32::WHITE
                        };
                        ui.painter().image(
                            tex.id(),
                            icon_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0_f32, 1.0_f32)),
                            tint,
                        );
                    } else {
                        paint_entry_icon(
                            ui.painter(),
                            icon_rect.shrink(1.0_f32),
                            entry_icon_kind(&entry.path, false, false),
                            theme,
                            is_cut,
                        );
                    }
                    cursor_x += 20.0_f32;
                }
                if show_type_badge {
                    let tag_galley =
                        ui.painter()
                            .layout_no_wrap(tag.to_owned(), mono_font.clone(), color);
                    let tag_w = tag_galley.size().x;
                    ui.painter().galley(
                        Pos2::new(cursor_x, center_y - tag_galley.size().y * 0.5_f32),
                        tag_galley,
                        color,
                    );
                    cursor_x += tag_w + 5.0_f32;
                }
                let name_color = if rctx.git_decorations.file_status.contains_key(&entry.path) {
                    color
                } else if is_cut {
                    dim_color(theme.text_primary)
                } else if show_type_badge {
                    color
                } else {
                    theme.text_primary
                };
                ui.painter().text(
                    Pos2::new(cursor_x, center_y),
                    egui::Align2::LEFT_CENTER,
                    &entry.name,
                    text_font,
                    name_color,
                );
            }

            // Interactions.
            if !rctx.modal_open {
                if resp.hovered() && ui.input(|i| i.pointer.primary_pressed()) {
                    rctx.new_selection = Some(Some(entry.path.clone()));
                    rctx.new_root_box_selected = Some(false);
                    rctx.focus_tree = true;
                    if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                        rctx.pending_drag_start = Some((entry.path.clone(), pos));
                    }
                }
                if resp.secondary_clicked() {
                    rctx.new_selection = Some(Some(entry.path.clone()));
                    rctx.new_root_box_selected = Some(false);
                    rctx.focus_tree = true;
                }
                if resp.clicked() && rctx.dragging_src.is_none() {
                    rctx.new_selection = Some(Some(entry.path.clone()));
                    rctx.new_root_box_selected = Some(false);
                    rctx.focus_tree = true;
                    if entry.is_dir {
                        rctx.toggle_dirs.push(entry.path.clone());
                    } else {
                        rctx.actions
                            .push(ProjectTreeAction::OpenFile(entry.path.clone()));
                    }
                }

                let entry_path = entry.path.clone();
                let is_dir = entry.is_dir;
                resp.context_menu(|ui| {
                    if is_dir {
                        render_folder_context_menu(
                            ui,
                            &entry_path,
                            has_clipboard,
                            rctx.locale,
                            &mut rctx.actions,
                        );
                    } else {
                        render_file_context_menu(ui, &entry_path, rctx.locale, &mut rctx.actions);
                    }
                });
            }

            if entry.is_dir && is_expanded {
                self.render_dir_contents(ui, &entry.path, depth + 1, clipboard_cut, rctx);
            }
        }
    }
}

fn render_root_context_menu(
    ui: &mut egui::Ui,
    root_path: &Path,
    has_clipboard: bool,
    locale: &LocaleTable,
    actions: &mut Vec<ProjectTreeAction>,
) {
    if ui.button("New File...").clicked() {
        actions.push(ProjectTreeAction::RequestNewFile(root_path.to_path_buf()));
        ui.close_menu();
    }
    if ui.button("New Folder...").clicked() {
        actions.push(ProjectTreeAction::RequestNewFolder(root_path.to_path_buf()));
        ui.close_menu();
    }
    ui.separator();
    if ui
        .add_enabled(has_clipboard, egui::Button::new("Paste"))
        .clicked()
    {
        actions.push(ProjectTreeAction::Paste {
            target_dir: root_path.to_path_buf(),
        });
        ui.close_menu();
    }
    ui.separator();
    if ui.button(locale.get("tree.menu.copy_for_ai")).clicked() {
        actions.push(ProjectTreeAction::CopyForAi(vec![root_path.to_path_buf()]));
        ui.close_menu();
    }
    if ui.button("Copy Path").clicked() {
        actions.push(ProjectTreeAction::CopyPath(root_path.to_path_buf()));
        ui.close_menu();
    }
    if ui.button("Reveal in File Explorer").clicked() {
        actions.push(ProjectTreeAction::RevealInExplorer(root_path.to_path_buf()));
        ui.close_menu();
    }
}

fn render_folder_context_menu(
    ui: &mut egui::Ui,
    dir_path: &Path,
    has_clipboard: bool,
    locale: &LocaleTable,
    actions: &mut Vec<ProjectTreeAction>,
) {
    if ui.button("New File...").clicked() {
        actions.push(ProjectTreeAction::RequestNewFile(dir_path.to_path_buf()));
        ui.close_menu();
    }
    if ui.button("New Folder...").clicked() {
        actions.push(ProjectTreeAction::RequestNewFolder(dir_path.to_path_buf()));
        ui.close_menu();
    }
    ui.separator();
    if ui
        .add_enabled(has_clipboard, egui::Button::new("Paste"))
        .clicked()
    {
        actions.push(ProjectTreeAction::Paste {
            target_dir: dir_path.to_path_buf(),
        });
        ui.close_menu();
    }
    if ui.button("Cut (Ctrl+X)").clicked() {
        actions.push(ProjectTreeAction::Cut(dir_path.to_path_buf()));
        ui.close_menu();
    }
    if ui.button("Copy (Ctrl+C)").clicked() {
        actions.push(ProjectTreeAction::Copy(dir_path.to_path_buf()));
        ui.close_menu();
    }
    if ui.button("Duplicate (Ctrl+D)").clicked() {
        actions.push(ProjectTreeAction::Duplicate(dir_path.to_path_buf()));
        ui.close_menu();
    }
    if ui.button("Rename (F2)").clicked() {
        actions.push(ProjectTreeAction::RequestRename {
            path: dir_path.to_path_buf(),
            is_dir: true,
        });
        ui.close_menu();
    }
    if ui.button("Delete (Del)").clicked() {
        actions.push(ProjectTreeAction::RequestDelete {
            path: dir_path.to_path_buf(),
            is_dir: true,
        });
        ui.close_menu();
    }
    ui.separator();
    if ui.button(locale.get("tree.menu.copy_for_ai")).clicked() {
        actions.push(ProjectTreeAction::CopyForAi(vec![dir_path.to_path_buf()]));
        ui.close_menu();
    }
    if ui.button("Copy Path").clicked() {
        actions.push(ProjectTreeAction::CopyPath(dir_path.to_path_buf()));
        ui.close_menu();
    }
    if ui.button("Copy Relative Path").clicked() {
        actions.push(ProjectTreeAction::CopyRelativePath(dir_path.to_path_buf()));
        ui.close_menu();
    }
    if ui.button("Reveal in File Explorer").clicked() {
        actions.push(ProjectTreeAction::RevealInExplorer(dir_path.to_path_buf()));
        ui.close_menu();
    }
}

fn render_file_context_menu(
    ui: &mut egui::Ui,
    file_path: &Path,
    locale: &LocaleTable,
    actions: &mut Vec<ProjectTreeAction>,
) {
    if ui.button("Open").clicked() {
        actions.push(ProjectTreeAction::OpenFile(file_path.to_path_buf()));
        ui.close_menu();
    }
    if ui.button("New File in Same Folder...").clicked() {
        if let Some(parent) = file_path.parent() {
            actions.push(ProjectTreeAction::RequestNewFile(parent.to_path_buf()));
        }
        ui.close_menu();
    }
    ui.separator();
    if ui.button("Cut (Ctrl+X)").clicked() {
        actions.push(ProjectTreeAction::Cut(file_path.to_path_buf()));
        ui.close_menu();
    }
    if ui.button("Copy (Ctrl+C)").clicked() {
        actions.push(ProjectTreeAction::Copy(file_path.to_path_buf()));
        ui.close_menu();
    }
    if ui.button("Duplicate (Ctrl+D)").clicked() {
        actions.push(ProjectTreeAction::Duplicate(file_path.to_path_buf()));
        ui.close_menu();
    }
    if ui.button("Rename (F2)").clicked() {
        actions.push(ProjectTreeAction::RequestRename {
            path: file_path.to_path_buf(),
            is_dir: false,
        });
        ui.close_menu();
    }
    if ui.button("Delete (Del)").clicked() {
        actions.push(ProjectTreeAction::RequestDelete {
            path: file_path.to_path_buf(),
            is_dir: false,
        });
        ui.close_menu();
    }
    ui.separator();
    if ui.button(locale.get("tree.menu.copy_for_ai")).clicked() {
        actions.push(ProjectTreeAction::CopyForAi(vec![file_path.to_path_buf()]));
        ui.close_menu();
    }
    if ui.button("Copy Path").clicked() {
        actions.push(ProjectTreeAction::CopyPath(file_path.to_path_buf()));
        ui.close_menu();
    }
    if ui.button("Copy Relative Path").clicked() {
        actions.push(ProjectTreeAction::CopyRelativePath(file_path.to_path_buf()));
        ui.close_menu();
    }
    if ui.button("Reveal in File Explorer").clicked() {
        actions.push(ProjectTreeAction::RevealInExplorer(file_path.to_path_buf()));
        ui.close_menu();
    }
}

fn is_valid_drop_target(src: &Path, target_dir: &Path) -> bool {
    if src == target_dir || target_dir.starts_with(src) {
        return false;
    }
    if src.parent() == Some(target_dir) {
        return false;
    }
    true
}

fn dim_color(c: Color32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 125)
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

fn cx_y(center_y: f32, dy: f32) -> f32 {
    center_y + dy
}

fn file_badge(path: &Path) -> (&'static str, Color32, Color32) {
    match path.extension().and_then(|e| e.to_str()) {
        Some("py" | "pyi" | "pyw") => (
            "[py]",
            Color32::from_rgb(112, 184, 255),
            Color32::from_rgb(26, 98, 178),
        ),
        Some("ipynb") => (
            "[nb]",
            Color32::from_rgb(245, 165, 75),
            Color32::from_rgb(186, 94, 16),
        ),
        Some("toml" | "yaml" | "yml" | "json") => (
            "[cfg]",
            Color32::from_rgb(210, 170, 110),
            Color32::from_rgb(142, 102, 26),
        ),
        Some("md" | "txt") => (
            "[doc]",
            Color32::from_rgb(140, 195, 145),
            Color32::from_rgb(42, 118, 56),
        ),
        Some("rs") => (
            "[rs]",
            Color32::from_rgb(225, 145, 115),
            Color32::from_rgb(172, 72, 34),
        ),
        Some("pt" | "pth" | "zip" | "pdf" | "docx") => (
            "[bin]",
            Color32::from_rgb(130, 134, 142),
            Color32::from_rgb(104, 110, 122),
        ),
        _ => (
            "[file]",
            Color32::from_rgb(175, 178, 185),
            Color32::from_rgb(68, 72, 82),
        ),
    }
}
