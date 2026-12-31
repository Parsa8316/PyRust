use crate::debug_view::{show_debug_view, DebugPanelState, DebugViewAction};
use crate::editor_view::{
    show_code_editor, AutocompleteAction, AutocompletePopupState, EditorViewConfig, FindBarState,
};
use crate::git_view::{show_git_view, GitPanelState, GitViewAction};
use crate::notebook_view::{show_notebook_editor, NotebookAction};
use crate::packages_view::{show_packages_view, PackagesPanelState, PackagesViewAction};
use crate::project_tree::{GitTreeDecorations, ProjectTree, ProjectTreeAction};
use crate::search_view::{show_search_view, SearchPanelState, SearchViewAction};
use crate::svg_icons::IconPackCache;
use crate::terminal_view::TerminalManager;
use crate::theme::IdeTheme;
use crate::ui_kit::{danger_button, ghost_button_colored};
use crate::welcome_view::{show_welcome_view, WelcomeAction};
use egui::{Color32, Pos2, Rect, RichText};
use egui_dock::{DockState, Node, NodeIndex, SurfaceIndex, TabViewer};
use ide_core::{
    DefinitionLocation, Diagnostic, DiagnosticSeverity, FileLabelDisplayMode, GitSnapshot,
    GutterDiffMark, LocaleTable, WelcomeTabMode,
};
use ide_debug::breakpoint_path_key;
use ide_editor::OpenDocument;
use ide_runtime::{PythonInterpreter, RepaintFn, TerminalLineKind};
use ide_terminal::{TerminalEnvConfig, VenvTarget};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdeTab {
    ProjectTree,
    Welcome,
    Editor(u64),
    Run,
    Debug,
    Terminal,
    Problems,
    Search,
    Git,
    Packages,
}

impl IdeTab {
    pub const BOTTOM_TOOL_TABS: &'static [IdeTab] = &[
        Self::Run,
        Self::Debug,
        Self::Terminal,
        Self::Problems,
        Self::Search,
        Self::Git,
        Self::Packages,
    ];

    pub fn is_bottom_tool(&self) -> bool {
        matches!(
            self,
            Self::Run
                | Self::Debug
                | Self::Terminal
                | Self::Problems
                | Self::Search
                | Self::Git
                | Self::Packages
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabCloseMode {
    Others,
    ToRight,
    ToLeft,
    All,
}

#[derive(Debug, Clone)]
pub enum TabContextAction {
    CloseToolTab(IdeTab),
    CollapseBottomPanel,
    CollapseTopPanel,
    OpenPanelsHelp,
    CloseEditorTabsBatch {
        surface: SurfaceIndex,
        node: NodeIndex,
        anchor_doc_id: u64,
        mode: TabCloseMode,
    },
    CopyEditorPath(u64),
    RevealEditorPath(u64),
    CloseWelcomeTab,
}

#[derive(Debug, Clone)]
pub struct TerminalEntry {
    pub kind: TerminalLineKind,
    pub text: String,
}

pub struct DocUpdateEvent {
    pub doc_id: u64,
    pub path: Option<PathBuf>,
    pub version: u64,
    pub content: Arc<str>,
}

#[derive(Default)]
pub struct DockActions {
    pub open_file: Option<PathBuf>,
    pub tree_actions: Vec<ProjectTreeAction>,
    pub active_doc: Option<u64>,
    pub notebook_action: Option<(u64, NotebookAction)>,
    pub clear_terminal: bool,
    pub stop_script: bool,
    pub doc_updates: Vec<DocUpdateEvent>,
    pub git_doc_updates: Vec<DocUpdateEvent>,
    pub trigger_completion: Option<(u64, u64, usize, bool)>,
    pub dismiss_completion: Option<u64>,
    pub autocomplete_action: Option<(u64, AutocompleteAction)>,
    pub accept_completion_index: Option<(u64, usize)>,
    pub goto_definition: Option<(u64, u64, usize)>,
    pub jump_to_location: Option<DefinitionLocation>,
    pub new_editor_font_size: Option<f32>,
    pub git_action: Option<GitViewAction>,
    pub search_action: Option<SearchViewAction>,
    pub packages_action: Option<PackagesViewAction>,
    pub debug_action: Option<DebugViewAction>,
    pub toggle_breakpoint: Option<(u64, Option<PathBuf>, usize)>,
    pub tab_context_action: Option<TabContextAction>,
    pub welcome_action: Option<WelcomeAction>,
}

pub fn editor_leaf_positions(dock_state: &DockState<IdeTab>) -> HashMap<u64, (usize, usize)> {
    let mut map = HashMap::new();
    for surface in dock_state.iter_surfaces() {
        for node in surface.iter_nodes() {
            if let Node::Leaf { tabs, .. } = node {
                let editors: Vec<u64> = tabs
                    .iter()
                    .filter_map(|t| match t {
                        IdeTab::Editor(id) => Some(*id),
                        _ => None,
                    })
                    .collect();
                let len = editors.len();
                for (idx, doc_id) in editors.into_iter().enumerate() {
                    map.insert(doc_id, (idx, len));
                }
            }
        }
    }
    map
}

pub fn editor_tabs_to_close(
    dock_state: &DockState<IdeTab>,
    surface: SurfaceIndex,
    node: NodeIndex,
    anchor_doc_id: u64,
    mode: TabCloseMode,
) -> Vec<u64> {
    let Some(tree) = dock_state.get_surface(surface).and_then(|s| s.node_tree()) else {
        return Vec::new();
    };
    let Node::Leaf { tabs, .. } = &tree[node] else {
        return Vec::new();
    };
    let editors: Vec<u64> = tabs
        .iter()
        .filter_map(|t| match t {
            IdeTab::Editor(id) => Some(*id),
            _ => None,
        })
        .collect();
    match mode {
        TabCloseMode::All => editors,
        TabCloseMode::Others => editors
            .into_iter()
            .filter(|&id| id != anchor_doc_id)
            .collect(),
        TabCloseMode::ToRight => {
            if let Some(pos) = editors.iter().position(|&id| id == anchor_doc_id) {
                editors[pos + 1..].to_vec()
            } else {
                Vec::new()
            }
        }
        TabCloseMode::ToLeft => {
            if let Some(pos) = editors.iter().position(|&id| id == anchor_doc_id) {
                editors[..pos].to_vec()
            } else {
                Vec::new()
            }
        }
    }
}

pub fn collect_bottom_tools(dock_state: &DockState<IdeTab>) -> (Vec<IdeTab>, Option<IdeTab>) {
    let mut tabs = Vec::new();
    let mut active = None;
    for node in dock_state.main_surface().iter() {
        if let Node::Leaf {
            tabs: leaf_tabs,
            active: active_idx,
            ..
        } = node
        {
            for (idx, t) in leaf_tabs.iter().enumerate() {
                if t.is_bottom_tool() && !tabs.contains(t) {
                    tabs.push(t.clone());
                    if idx == active_idx.0 && active.is_none() {
                        active = Some(t.clone());
                    }
                }
            }
        }
    }
    (tabs, active)
}

pub fn has_any_bottom_tool(dock_state: &DockState<IdeTab>) -> bool {
    IdeTab::BOTTOM_TOOL_TABS
        .iter()
        .any(|t| dock_state.find_tab(t).is_some())
}

pub fn collect_top_panel_tabs(dock_state: &DockState<IdeTab>) -> (Vec<IdeTab>, Option<IdeTab>) {
    let mut tabs = Vec::new();
    let mut active = None;
    for node in dock_state.main_surface().iter() {
        if let Node::Leaf {
            tabs: leaf_tabs,
            active: active_idx,
            ..
        } = node
        {
            for (idx, t) in leaf_tabs.iter().enumerate() {
                if matches!(t, IdeTab::Editor(_) | IdeTab::Welcome) && !tabs.contains(t) {
                    tabs.push(t.clone());
                    if idx == active_idx.0 && active.is_none() {
                        active = Some(t.clone());
                    }
                }
            }
        }
    }
    (tabs, active)
}

/// Removes top editor/welcome tabs from `dock_state` without touching open documents,
/// allowing the bottom panel to expand to full height beside `Project`.
/// Returns `None` if no bottom tool tab is open (refusing to collapse into an empty void).
pub fn remove_top_panel_tabs(
    dock_state: &mut DockState<IdeTab>,
) -> Option<(Vec<IdeTab>, Option<IdeTab>)> {
    if !has_any_bottom_tool(dock_state) {
        return None;
    }
    let (tabs, active) = collect_top_panel_tabs(dock_state);
    if tabs.is_empty() {
        return None;
    }
    for t in &tabs {
        if let Some(loc) = dock_state.find_tab(t) {
            dock_state.remove_tab(loc);
        }
    }
    Some((tabs, active))
}

/// Restores saved top editor/welcome tabs above the bottom panel (75%/25% split)
/// while keeping `Project` untouched on the left.
pub fn restore_top_panel(
    dock_state: &mut DockState<IdeTab>,
    saved_tabs: &[IdeTab],
    saved_active: Option<IdeTab>,
    open_doc_ids: &HashSet<u64>,
    allow_welcome: bool,
) {
    let mut to_restore: Vec<IdeTab> = saved_tabs
        .iter()
        .filter(|t| match t {
            IdeTab::Editor(id) => open_doc_ids.contains(id),
            IdeTab::Welcome => allow_welcome,
            _ => false,
        })
        .cloned()
        .collect();

    if to_restore.is_empty() {
        if let Some(&first_id) = open_doc_ids.iter().next() {
            to_restore.push(IdeTab::Editor(first_id));
        } else if allow_welcome {
            to_restore.push(IdeTab::Welcome);
        }
    }
    if to_restore.is_empty() {
        return;
    }

    if let Some(editor_node) = find_main_editor_leaf(dock_state) {
        dock_state.set_focused_node_and_surface((SurfaceIndex::main(), editor_node));
        for t in &to_restore {
            if dock_state.find_tab(t).is_none() {
                dock_state.push_to_focused_leaf(t.clone());
            }
        }
    } else if let Some(bottom_node) = find_main_bottom_leaf(dock_state) {
        // Verified in egui_dock 0.14 (`tree/mod.rs`): `split_above` puts the new top node
        // at `parent.left()` receiving `fraction` (0.75 = 75% Editor, 25% Bottom Panel).
        let [_bottom, ed_node] = dock_state.main_surface_mut().split_above(
            bottom_node,
            0.75_f32,
            to_restore.clone(),
        );
        dock_state.set_focused_node_and_surface((SurfaceIndex::main(), ed_node));
    } else if let Some((surface, proj_node, _)) = dock_state.find_tab(&IdeTab::ProjectTree) {
        if surface == SurfaceIndex::main() {
            let [_left, ed_node] = dock_state.main_surface_mut().split_right(
                proj_node,
                0.22_f32,
                to_restore.clone(),
            );
            dock_state.set_focused_node_and_surface((SurfaceIndex::main(), ed_node));
        } else {
            for t in &to_restore {
                dock_state.push_to_focused_leaf(t.clone());
            }
        }
    } else {
        *dock_state = DockState::new(to_restore.clone());
    }

    if let Some(active) = saved_active {
        if let Some(loc) = dock_state.find_tab(&active) {
            dock_state.set_active_tab(loc);
        }
    } else if let Some(first) = to_restore.first() {
        if let Some(loc) = dock_state.find_tab(first) {
            dock_state.set_active_tab(loc);
        }
    }
}

pub fn top_editor_tab_bar_rect(dock_state: &DockState<IdeTab>) -> Option<Rect> {
    for node in dock_state.main_surface().iter() {
        if let Node::Leaf {
            rect,
            viewport,
            tabs,
            ..
        } = node
        {
            if tabs
                .iter()
                .any(|t| matches!(t, IdeTab::Editor(_) | IdeTab::Welcome))
                && viewport.is_positive()
                && viewport.min.y > rect.min.y + 1.0_f32
            {
                return Some(Rect::from_min_max(
                    rect.min,
                    Pos2::new(rect.max.x, viewport.min.y),
                ));
            }
        }
    }
    None
}

pub fn remove_bottom_tools(dock_state: &mut DockState<IdeTab>) -> (Vec<IdeTab>, Option<IdeTab>) {
    let (tabs, active) = collect_bottom_tools(dock_state);
    for t in &tabs {
        if let Some(loc) = dock_state.find_tab(t) {
            dock_state.remove_tab(loc);
        }
    }
    (tabs, active)
}

fn find_main_editor_leaf(dock_state: &DockState<IdeTab>) -> Option<NodeIndex> {
    for (idx, node) in dock_state.main_surface().iter().enumerate() {
        if let Node::Leaf { tabs, .. } = node {
            if tabs
                .iter()
                .any(|t| matches!(t, IdeTab::Editor(_) | IdeTab::Welcome))
            {
                return Some(NodeIndex(idx));
            }
        }
    }
    None
}

pub fn has_any_editor_tab(dock_state: &DockState<IdeTab>) -> bool {
    for surface in dock_state.iter_surfaces() {
        for node in surface.iter_nodes() {
            if let Node::Leaf { tabs, .. } = node {
                if tabs.iter().any(|t| matches!(t, IdeTab::Editor(_))) {
                    return true;
                }
            }
        }
    }
    false
}

pub fn ensure_welcome_tab(dock_state: &mut DockState<IdeTab>) {
    if let Some(loc) = dock_state.find_tab(&IdeTab::Welcome) {
        dock_state.set_active_tab(loc);
        return;
    }
    if has_any_editor_tab(dock_state) {
        return;
    }
    if let Some(bottom_node) = find_main_bottom_leaf(dock_state) {
        let [_bottom, welcome_node] = dock_state.main_surface_mut().split_above(
            bottom_node,
            0.75_f32,
            vec![IdeTab::Welcome],
        );
        dock_state.set_focused_node_and_surface((SurfaceIndex::main(), welcome_node));
        return;
    }
    if let Some((surface, proj_node, _)) = dock_state.find_tab(&IdeTab::ProjectTree) {
        if surface == SurfaceIndex::main() {
            let [_left, welcome_node] = dock_state.main_surface_mut().split_right(
                proj_node,
                0.22_f32,
                vec![IdeTab::Welcome],
            );
            dock_state.set_focused_node_and_surface((SurfaceIndex::main(), welcome_node));
            return;
        }
    }
    *dock_state = DockState::new(vec![IdeTab::Welcome]);
}

pub fn remove_welcome_tab(dock_state: &mut DockState<IdeTab>) -> bool {
    if let Some(loc) = dock_state.find_tab(&IdeTab::Welcome) {
        dock_state.remove_tab(loc);
        true
    } else {
        false
    }
}

pub fn sole_welcome_header_strip(dock_state: &DockState<IdeTab>) -> Option<Rect> {
    for node in dock_state.main_surface().iter() {
        if let Node::Leaf {
            rect,
            viewport,
            tabs,
            ..
        } = node
        {
            if tabs.len() == 1
                && tabs[0] == IdeTab::Welcome
                && viewport.is_positive()
                && viewport.min.y > rect.min.y + 1.0_f32
            {
                return Some(Rect::from_min_max(
                    rect.min,
                    Pos2::new(rect.max.x, viewport.min.y),
                ));
            }
        }
    }
    None
}

pub fn bottom_panel_tab_bar_rect(dock_state: &DockState<IdeTab>) -> Option<Rect> {
    for node in dock_state.main_surface().iter() {
        if let Node::Leaf {
            rect,
            viewport,
            tabs,
            ..
        } = node
        {
            if tabs.iter().any(IdeTab::is_bottom_tool)
                && viewport.is_positive()
                && viewport.min.y > rect.min.y + 1.0_f32
            {
                return Some(Rect::from_min_max(
                    rect.min,
                    Pos2::new(rect.max.x, viewport.min.y),
                ));
            }
        }
    }
    None
}

fn find_main_bottom_leaf(dock_state: &DockState<IdeTab>) -> Option<NodeIndex> {
    for (idx, node) in dock_state.main_surface().iter().enumerate() {
        if let Node::Leaf { tabs, .. } = node {
            if tabs.iter().any(IdeTab::is_bottom_tool) {
                return Some(NodeIndex(idx));
            }
        }
    }
    None
}

pub fn restore_bottom_panel(
    dock_state: &mut DockState<IdeTab>,
    saved_tabs: &[IdeTab],
    focus_tab: Option<IdeTab>,
) {
    let mut tabs_to_restore: Vec<IdeTab> = saved_tabs
        .iter()
        .filter(|t| t.is_bottom_tool())
        .cloned()
        .collect();
    if let Some(ref ft) = focus_tab {
        if ft.is_bottom_tool() && !tabs_to_restore.contains(ft) {
            tabs_to_restore.push(ft.clone());
        }
    }
    if tabs_to_restore.is_empty() {
        tabs_to_restore = IdeTab::BOTTOM_TOOL_TABS.to_vec();
    }

    if let Some(bottom_node) = find_main_bottom_leaf(dock_state) {
        dock_state.set_focused_node_and_surface((SurfaceIndex::main(), bottom_node));
        for t in tabs_to_restore {
            if dock_state.find_tab(&t).is_none() {
                dock_state.push_to_focused_leaf(t);
            }
        }
    } else if let Some(editor_node) = find_main_editor_leaf(dock_state) {
        // Verified in egui_dock 0.14 (`tree/mod.rs`): `split_below` puts old (Editor) at top
        // with `fraction` (0.75) and new (Bottom Panel) below with remaining height (0.25).
        let [_ed, _bottom] = dock_state.main_surface_mut().split_below(
            editor_node,
            0.75_f32,
            tabs_to_restore,
        );
    } else if let Some((surface, proj_node, _)) = dock_state.find_tab(&IdeTab::ProjectTree) {
        if surface == SurfaceIndex::main() {
            let [_proj, _bottom] = dock_state.main_surface_mut().split_right(
                proj_node,
                0.22_f32,
                tabs_to_restore,
            );
        } else {
            for t in tabs_to_restore {
                dock_state.push_to_focused_leaf(t);
            }
        }
    } else {
        *dock_state = DockState::new(tabs_to_restore);
    }

    if let Some(target) = focus_tab {
        if let Some(loc) = dock_state.find_tab(&target) {
            dock_state.set_active_tab(loc);
        }
    }
}

pub fn ensure_tool_window_open(
    dock_state: &mut DockState<IdeTab>,
    tab: IdeTab,
    saved_bottom_tabs: &mut Vec<IdeTab>,
) {
    if let Some(loc) = dock_state.find_tab(&tab) {
        dock_state.set_active_tab(loc);
        return;
    }

    if tab == IdeTab::ProjectTree {
        if dock_state.main_surface().root_node().is_some() {
            let [_rest, _left] = dock_state.main_surface_mut().split_left(
                NodeIndex::root(),
                0.22_f32,
                vec![IdeTab::ProjectTree],
            );
        } else {
            *dock_state = DockState::new(vec![IdeTab::ProjectTree]);
        }
        return;
    }

    if tab.is_bottom_tool() {
        if let Some(bottom_node) = find_main_bottom_leaf(dock_state) {
            dock_state.set_focused_node_and_surface((SurfaceIndex::main(), bottom_node));
            dock_state.push_to_focused_leaf(tab.clone());
            if let Some(loc) = dock_state.find_tab(&tab) {
                dock_state.set_active_tab(loc);
            }
        } else {
            if !saved_bottom_tabs.contains(&tab) {
                saved_bottom_tabs.push(tab.clone());
            }
            restore_bottom_panel(dock_state, saved_bottom_tabs, Some(tab));
        }
    }
}

pub fn reset_default_layout_keeping_editors(
    open_doc_ids: Vec<u64>,
    active_doc_id: Option<u64>,
) -> DockState<IdeTab> {
    let first = active_doc_id
        .filter(|id| open_doc_ids.contains(id))
        .or_else(|| open_doc_ids.first().copied());
    let mut dock = create_default_layout(first);
    if let Some(first_id) = first {
        for doc_id in open_doc_ids {
            if doc_id != first_id {
                insert_editor_tab(&mut dock, doc_id, std::iter::once(first_id));
            }
        }
        if let Some(loc) = dock.find_tab(&IdeTab::Editor(first_id)) {
            dock.set_active_tab(loc);
        }
    }
    dock
}

pub fn create_default_layout(initial_doc_id: Option<u64>) -> DockState<IdeTab> {
    match initial_doc_id {
        Some(id) => {
            let mut dock_state = DockState::new(vec![IdeTab::Editor(id)]);
            let surface = dock_state.main_surface_mut();

            let [center, _left] =
                surface.split_left(NodeIndex::root(), 0.22_f32, vec![IdeTab::ProjectTree]);

            let [_center, _bottom] = surface.split_below(
                center,
                0.75_f32,
                vec![
                    IdeTab::Run,
                    IdeTab::Debug,
                    IdeTab::Terminal,
                    IdeTab::Problems,
                    IdeTab::Search,
                    IdeTab::Git,
                    IdeTab::Packages,
                ],
            );

            dock_state
        }
        None => {
            let mut dock_state = DockState::new(vec![
                IdeTab::Run,
                IdeTab::Debug,
                IdeTab::Terminal,
                IdeTab::Problems,
                IdeTab::Search,
                IdeTab::Git,
                IdeTab::Packages,
            ]);
            let surface = dock_state.main_surface_mut();

            let [_right, _left] =
                surface.split_left(NodeIndex::root(), 0.22_f32, vec![IdeTab::ProjectTree]);

            dock_state
        }
    }
}

pub fn insert_editor_tab(
    dock_state: &mut DockState<IdeTab>,
    doc_id: u64,
    existing_editor_ids: impl IntoIterator<Item = u64>,
) {
    // If `Welcome` is currently open, insert the new editor tab into that exact same leaf
    // FIRST, then remove `Welcome`, so the split never collapses or flickers.
    if let Some((surface, node, _)) = dock_state.find_tab(&IdeTab::Welcome) {
        dock_state.set_focused_node_and_surface((surface, node));
        dock_state.push_to_focused_leaf(IdeTab::Editor(doc_id));
        if let Some(wloc) = dock_state.find_tab(&IdeTab::Welcome) {
            dock_state.remove_tab(wloc);
        }
        if let Some(eloc) = dock_state.find_tab(&IdeTab::Editor(doc_id)) {
            dock_state.set_active_tab(eloc);
        }
        return;
    }

    let existing_editor_leaf = existing_editor_ids
        .into_iter()
        .filter(|&id| id != doc_id)
        .find_map(|id| dock_state.find_tab(&IdeTab::Editor(id)))
        .map(|(surface, node, _)| (surface, node));

    if let Some((surface, node)) = existing_editor_leaf {
        dock_state.set_focused_node_and_surface((surface, node));
        dock_state.push_to_focused_leaf(IdeTab::Editor(doc_id));
        return;
    }

    // Prefer splitting vertically above Terminal/Problems on the main surface so the
    // new editor gets ~75% height above the bottom panel while leaving Project untouched.
    // Note: in egui_dock 0.14, `Node::Vertical.fraction` is always the TOP child's share
    // (`parent.left()`), and `split_above` places the new node at `parent.left()` without
    // inverting `fraction` (even though its doc comment says it is the old node's share).
    let bottom_node_main = dock_state
        .find_tab(&IdeTab::Run)
        .filter(|(surface, _, _)| *surface == SurfaceIndex::main())
        .or_else(|| {
            dock_state
                .find_tab(&IdeTab::Debug)
                .filter(|(surface, _, _)| *surface == SurfaceIndex::main())
        })
        .or_else(|| {
            dock_state
                .find_tab(&IdeTab::Terminal)
                .filter(|(surface, _, _)| *surface == SurfaceIndex::main())
        })
        .or_else(|| {
            dock_state
                .find_tab(&IdeTab::Problems)
                .filter(|(surface, _, _)| *surface == SurfaceIndex::main())
        })
        .or_else(|| {
            dock_state
                .find_tab(&IdeTab::Search)
                .filter(|(surface, _, _)| *surface == SurfaceIndex::main())
        })
        .or_else(|| {
            dock_state
                .find_tab(&IdeTab::Git)
                .filter(|(surface, _, _)| *surface == SurfaceIndex::main())
        })
        .or_else(|| {
            dock_state
                .find_tab(&IdeTab::Packages)
                .filter(|(surface, _, _)| *surface == SurfaceIndex::main())
        })
        .map(|(_, node, _)| node);

    if let Some(bottom_node) = bottom_node_main {
        let [_bottom, editor_node] = dock_state.main_surface_mut().split_above(
            bottom_node,
            0.75_f32,
            vec![IdeTab::Editor(doc_id)],
        );
        dock_state.set_focused_node_and_surface((SurfaceIndex::main(), editor_node));
        return;
    }

    if let Some((surface, tree_node, _)) = dock_state.find_tab(&IdeTab::ProjectTree) {
        if surface == SurfaceIndex::main() {
            let [_left, editor_node] = dock_state.main_surface_mut().split_right(
                tree_node,
                0.22_f32,
                vec![IdeTab::Editor(doc_id)],
            );
            dock_state.set_focused_node_and_surface((SurfaceIndex::main(), editor_node));
            return;
        }
    }

    dock_state.push_to_focused_leaf(IdeTab::Editor(doc_id));
}

pub struct IdeTabViewer<'a> {
    pub project_tree: &'a mut ProjectTree,
    pub documents: &'a mut HashMap<u64, OpenDocument>,
    pub active_file_path: Option<&'a Path>,
    pub terminal_lines: &'a VecDeque<TerminalEntry>,
    pub terminal_manager: &'a mut TerminalManager,
    pub terminal_env: TerminalEnvConfig,
    pub active_venv: Option<VenvTarget>,
    pub debug_state: &'a mut DebugPanelState,
    pub breakpoints: &'a HashMap<PathBuf, BTreeSet<usize>>,
    pub unsaved_breakpoints: &'a HashMap<u64, BTreeSet<usize>>,
    pub debug_temp_map: &'a HashMap<String, u64>,
    pub repaint: RepaintFn,
    pub diagnostics_by_doc: &'a HashMap<u64, Vec<Diagnostic>>,
    pub gutter_marks_by_doc: &'a HashMap<u64, Vec<GutterDiffMark>>,
    pub git_state: &'a mut GitPanelState,
    pub git_snapshot: Option<&'a GitSnapshot>,
    pub git_tree_decorations: &'a GitTreeDecorations,
    pub icon_cache: &'a mut IconPackCache,
    pub locale: &'a LocaleTable,
    pub search_state: &'a mut SearchPanelState,
    pub packages_state: &'a mut PackagesPanelState,
    pub active_interpreter: Option<&'a PythonInterpreter>,
    pub has_workspace_venv: bool,
    pub workspace_root: &'a Path,
    pub uv_path: Option<&'a Path>,
    pub packages_running: bool,
    pub creating_venv: bool,
    pub autocomplete: Option<&'a AutocompletePopupState>,
    pub find_bar: &'a mut Option<FindBarState>,
    pub editor_config: EditorViewConfig,
    pub terminal_font_size: f32,
    pub file_label_display: FileLabelDisplayMode,
    pub welcome_tab_mode: WelcomeTabMode,
    pub bottom_panel_open: bool,
    pub editor_leaf_positions: &'a HashMap<u64, (usize, usize)>,
    pub theme: &'a IdeTheme,
    pub modal_open: bool,
    pub pending_focus_scroll: Option<u64>,
    pub pending_focus_doc: Option<u64>,
    pub script_running: bool,
    pub active_kernels: &'a HashSet<u64>,
    pub actions: &'a mut DockActions,
}

impl TabViewer for IdeTabViewer<'_> {
    type Tab = IdeTab;

    fn id(&mut self, tab: &mut Self::Tab) -> egui::Id {
        match tab {
            IdeTab::ProjectTree => egui::Id::new("ide_tab_project_tree"),
            IdeTab::Welcome => egui::Id::new("ide_tab_welcome"),
            IdeTab::Editor(doc_id) => egui::Id::new(("ide_tab_editor", *doc_id)),
            IdeTab::Run => egui::Id::new("ide_tab_run"),
            IdeTab::Debug => egui::Id::new("ide_tab_debug"),
            IdeTab::Terminal => egui::Id::new("ide_tab_terminal"),
            IdeTab::Problems => egui::Id::new("ide_tab_problems"),
            IdeTab::Search => egui::Id::new("ide_tab_search"),
            IdeTab::Git => egui::Id::new("ide_tab_git"),
            IdeTab::Packages => egui::Id::new("ide_tab_packages"),
        }
    }

    fn title(&mut self, tab: &mut Self::Tab) -> egui::WidgetText {
        match tab {
            IdeTab::ProjectTree => self.locale.get("tab.project").to_owned().into(),
            IdeTab::Welcome => self.locale.get("tab.welcome").to_owned().into(),
            IdeTab::Editor(doc_id) => self
                .documents
                .get(doc_id)
                .map(|d| d.tab_title())
                .unwrap_or_else(|| "Untitled".to_owned())
                .into(),
            IdeTab::Run => self.locale.get("tab.run").to_owned().into(),
            IdeTab::Debug => {
                if self.debug_state.is_paused() {
                    self.locale.get("tab.debug_paused").to_owned().into()
                } else {
                    self.locale.get("tab.debug").to_owned().into()
                }
            }
            IdeTab::Terminal => self.locale.get("tab.terminal").to_owned().into(),
            IdeTab::Problems => {
                let count: usize = self.diagnostics_by_doc.values().map(Vec::len).sum();
                let base = self.locale.get("tab.problems");
                if count > 0 {
                    format!("{base} ({count})").into()
                } else {
                    base.to_owned().into()
                }
            }
            IdeTab::Search => {
                let count = self.search_state.active_match_count();
                let base = self.locale.get("tab.find");
                if count > 0 {
                    format!("{base} ({count})").into()
                } else {
                    base.to_owned().into()
                }
            }
            IdeTab::Git => {
                let count = self.git_snapshot.map_or(0, GitSnapshot::total_changes);
                let base = self.locale.get("tab.git");
                if count > 0 {
                    format!("{base} ({count})").into()
                } else {
                    base.to_owned().into()
                }
            }
            IdeTab::Packages => {
                let count = self.packages_state.loaded_count();
                let base = self.locale.get("tab.packages");
                if count > 0 {
                    format!("{base} ({count})").into()
                } else {
                    base.to_owned().into()
                }
            }
        }
    }

    fn closeable(&mut self, tab: &mut Self::Tab) -> bool {
        matches!(tab, IdeTab::Editor(_))
            || (matches!(tab, IdeTab::Welcome)
                && self.welcome_tab_mode == WelcomeTabMode::ShowWithHeader)
    }

    fn allowed_in_windows(&self, _tab: &mut Self::Tab) -> bool {
        // Prevent egui_dock from appending "Eject" to tab context menus or detaching tabs.
        false
    }

    fn context_menu(
        &mut self,
        ui: &mut egui::Ui,
        tab: &mut Self::Tab,
        surface: SurfaceIndex,
        node: NodeIndex,
    ) {
        match tab {
            IdeTab::Editor(doc_id) => {
                let doc_id = *doc_id;
                let (pos_idx, leaf_len) = self
                    .editor_leaf_positions
                    .get(&doc_id)
                    .copied()
                    .unwrap_or((0, 1));
                let has_others = leaf_len > 1;
                let has_right = pos_idx + 1 < leaf_len;
                let has_left = pos_idx > 0;
                let has_path = self
                    .documents
                    .get(&doc_id)
                    .is_some_and(|d| d.path().is_some());

                // Note: egui_dock appends its own built-in "Close" item below `context_menu`
                // for closeable tabs, so we do not emit a duplicate "Close" here.
                if ui
                    .add_enabled(has_others, egui::Button::new("Close Others"))
                    .clicked()
                {
                    self.actions.tab_context_action =
                        Some(TabContextAction::CloseEditorTabsBatch {
                            surface,
                            node,
                            anchor_doc_id: doc_id,
                            mode: TabCloseMode::Others,
                        });
                    ui.close_menu();
                }
                if ui
                    .add_enabled(has_right, egui::Button::new("Close Tabs to the Right"))
                    .clicked()
                {
                    self.actions.tab_context_action =
                        Some(TabContextAction::CloseEditorTabsBatch {
                            surface,
                            node,
                            anchor_doc_id: doc_id,
                            mode: TabCloseMode::ToRight,
                        });
                    ui.close_menu();
                }
                if ui
                    .add_enabled(has_left, egui::Button::new("Close Tabs to the Left"))
                    .clicked()
                {
                    self.actions.tab_context_action =
                        Some(TabContextAction::CloseEditorTabsBatch {
                            surface,
                            node,
                            anchor_doc_id: doc_id,
                            mode: TabCloseMode::ToLeft,
                        });
                    ui.close_menu();
                }
                if ui.button("Close All").clicked() {
                    self.actions.tab_context_action =
                        Some(TabContextAction::CloseEditorTabsBatch {
                            surface,
                            node,
                            anchor_doc_id: doc_id,
                            mode: TabCloseMode::All,
                        });
                    ui.close_menu();
                }
                ui.separator();
                if ui
                    .add_enabled(has_path, egui::Button::new("Copy Path"))
                    .clicked()
                {
                    self.actions.tab_context_action =
                        Some(TabContextAction::CopyEditorPath(doc_id));
                    ui.close_menu();
                }
                if ui
                    .add_enabled(has_path, egui::Button::new("Reveal in File Explorer"))
                    .clicked()
                {
                    self.actions.tab_context_action =
                        Some(TabContextAction::RevealEditorPath(doc_id));
                    ui.close_menu();
                }
                if self.bottom_panel_open {
                    ui.separator();
                    if ui.button("Collapse Editor Panel (Ctrl+Shift+J)").clicked() {
                        self.actions.tab_context_action = Some(TabContextAction::CollapseTopPanel);
                        ui.close_menu();
                    }
                }
                ui.separator();
            }
            IdeTab::Welcome => {
                if self.bottom_panel_open
                    && ui.button("Collapse Editor Panel (Ctrl+Shift+J)").clicked()
                {
                    self.actions.tab_context_action = Some(TabContextAction::CollapseTopPanel);
                    ui.close_menu();
                }
                if self.welcome_tab_mode == WelcomeTabMode::ShowWithHeader {
                    ui.separator();
                } else if ui.button("Close").clicked() {
                    self.actions.tab_context_action = Some(TabContextAction::CloseWelcomeTab);
                    ui.close_menu();
                }
            }
            tool_tab => {
                if ui.button("Close").clicked() {
                    self.actions.tab_context_action =
                        Some(TabContextAction::CloseToolTab(tool_tab.clone()));
                    ui.close_menu();
                }
                if tool_tab.is_bottom_tool() {
                    if ui.button("Collapse Bottom Panel (Ctrl+J)").clicked() {
                        self.actions.tab_context_action =
                            Some(TabContextAction::CollapseBottomPanel);
                        ui.close_menu();
                    }
                }
                ui.separator();
                if ui.button("Help: How to Reopen Panels...").clicked() {
                    self.actions.tab_context_action = Some(TabContextAction::OpenPanelsHelp);
                    ui.close_menu();
                }
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Self::Tab) {
        match tab {
            IdeTab::ProjectTree => {
                let tree_actions = self.project_tree.show(
                    ui,
                    self.active_file_path,
                    self.git_tree_decorations,
                    self.icon_cache,
                    self.locale,
                    self.file_label_display,
                    self.theme,
                    self.modal_open,
                );
                self.actions.tree_actions.extend(tree_actions);
            }
            IdeTab::Welcome => {
                let show_corner_close =
                    self.welcome_tab_mode == WelcomeTabMode::ShowWithoutHeader;
                let act = show_welcome_view(
                    ui,
                    self.theme,
                    self.locale,
                    show_corner_close,
                    self.modal_open,
                );
                if act != WelcomeAction::None {
                    self.actions.welcome_action = Some(act);
                }
            }
            IdeTab::Editor(doc_id) => {
                if let Some(doc) = self.documents.get_mut(doc_id) {
                    let doc_diags = self
                        .diagnostics_by_doc
                        .get(doc_id)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    let doc_marks = self
                        .gutter_marks_by_doc
                        .get(doc_id)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    let doc_path_opt = doc.path().map(PathBuf::from);
                    let doc_bps = match doc_path_opt.as_deref() {
                        Some(p) => {
                            let target_key = breakpoint_path_key(p);
                            self.breakpoints
                                .iter()
                                .find(|(bp_path, _)| breakpoint_path_key(bp_path) == target_key)
                                .map(|(_, set)| set)
                        }
                        None => self.unsaved_breakpoints.get(doc_id),
                    };
                    let paused_line = self.debug_state.paused_location().and_then(|(pf, pl)| {
                        let paused_key = breakpoint_path_key(pf);
                        match doc_path_opt.as_deref() {
                            Some(dp) => (breakpoint_path_key(dp) == paused_key).then_some(pl),
                            None => self
                                .debug_temp_map
                                .get(&paused_key)
                                .is_some_and(|&mapped_id| mapped_id == *doc_id)
                                .then_some(pl),
                        }
                    });
                    let ac_for_doc = self.autocomplete.filter(|ac| ac.doc_id == *doc_id);
                    let force_scroll = self.pending_focus_scroll == Some(*doc_id);
                    let focus_only = self.pending_focus_doc == Some(*doc_id);

                    let outcome = match doc {
                        OpenDocument::Text(text_doc) => show_code_editor(
                            ui,
                            *doc_id,
                            text_doc,
                            doc_diags,
                            doc_marks,
                            doc_bps,
                            paused_line,
                            ac_for_doc,
                            force_scroll,
                            focus_only,
                            self.modal_open,
                            self.find_bar,
                            &self.editor_config,
                            self.theme,
                            self.locale,
                        ),
                        OpenDocument::Notebook(nb_doc) => {
                            let kernel_alive = self.active_kernels.contains(doc_id);
                            let nb_out = show_notebook_editor(
                                ui,
                                *doc_id,
                                nb_doc,
                                kernel_alive,
                                &self.editor_config,
                                self.theme,
                                self.modal_open,
                            );
                            if let Some(act) = nb_out.action {
                                self.actions.notebook_action = Some((*doc_id, act));
                            }
                            nb_out.editor
                        }
                    };

                    if outcome.has_focus || self.actions.active_doc.is_none() {
                        self.actions.active_doc = Some(*doc_id);
                    }
                    if outcome.modified {
                        if let OpenDocument::Text(text_doc) = doc {
                            if text_doc.is_python() || text_doc.path.is_some() {
                                let content = Arc::from(text_doc.to_string_content());
                                if text_doc.is_python() {
                                    self.actions.doc_updates.push(DocUpdateEvent {
                                        doc_id: *doc_id,
                                        path: text_doc.path.clone(),
                                        version: text_doc.version,
                                        content: Arc::clone(&content),
                                    });
                                }
                                if text_doc.path.is_some() {
                                    self.actions.git_doc_updates.push(DocUpdateEvent {
                                        doc_id: *doc_id,
                                        path: text_doc.path.clone(),
                                        version: text_doc.version,
                                        content,
                                    });
                                }
                            }
                        }
                    }
                    if let Some((cursor_byte, manual)) = outcome.trigger_completion {
                        self.actions.trigger_completion =
                            Some((*doc_id, doc.version(), cursor_byte, manual));
                    }
                    if outcome.dismiss_completion {
                        self.actions.dismiss_completion = Some(*doc_id);
                    }
                    if let Some(ac_act) = outcome.autocomplete_action {
                        self.actions.autocomplete_action = Some((*doc_id, ac_act));
                    }
                    if let Some(idx) = outcome.accept_completion_index {
                        self.actions.accept_completion_index = Some((*doc_id, idx));
                    }
                    if let Some(cursor_byte) = outcome.goto_definition_at {
                        self.actions.goto_definition = Some((*doc_id, doc.version(), cursor_byte));
                    }
                    if let Some(new_size) = outcome.new_editor_font_size {
                        self.actions.new_editor_font_size = Some(new_size);
                    }
                    if let Some(bp_line) = outcome.toggle_breakpoint_line {
                        self.actions.toggle_breakpoint = Some((*doc_id, doc_path_opt, bp_line));
                    }
                }
            }
            IdeTab::Run => {
                ui.horizontal(|ui| {
                    if self.script_running {
                        let (dot_rect, _) = ui.allocate_exact_size(
                            egui::vec2(10.0_f32, 14.0_f32),
                            egui::Sense::hover(),
                        );
                        ui.painter().circle_filled(
                            dot_rect.center(),
                            3.2_f32,
                            Color32::from_rgb(106, 196, 120),
                        );
                        ui.label(
                            RichText::new("Running").color(Color32::from_rgb(106, 196, 120)),
                        );
                        if danger_button(
                            ui,
                            self.theme,
                            "Stop",
                            !self.modal_open,
                            egui::Vec2::ZERO,
                        )
                        .clicked()
                        {
                            self.actions.stop_script = true;
                        }
                    } else {
                        ui.label(RichText::new("Idle").weak());
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ghost_button_colored(ui, self.theme, "Clear", None, !self.modal_open)
                            .clicked()
                        {
                            self.actions.clear_terminal = true;
                        }
                    });
                });
                ui.separator();

                egui::ScrollArea::both()
                    .id_salt("run_output_scroll")
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for entry in self.terminal_lines {
                            let color = match entry.kind {
                                TerminalLineKind::System => Color32::from_rgb(106, 176, 245),
                                TerminalLineKind::Stdout => Color32::from_rgb(210, 214, 222),
                                TerminalLineKind::Stderr => Color32::from_rgb(240, 120, 115),
                            };
                            ui.label(RichText::new(&entry.text).monospace().color(color));
                        }
                    });
            }
            IdeTab::Debug => {
                let act = show_debug_view(
                    ui,
                    self.debug_state,
                    self.breakpoints,
                    self.modal_open,
                    self.theme,
                );
                if !matches!(act, DebugViewAction::None) {
                    self.actions.debug_action = Some(act);
                }
            }
            IdeTab::Terminal => {
                let env_cfg = self.terminal_env.clone();
                self.terminal_manager.show(
                    ui,
                    self.modal_open,
                    self.terminal_font_size,
                    self.editor_config.caret_blink,
                    self.theme,
                    move || env_cfg.clone(),
                    self.active_venv.as_ref(),
                    Arc::clone(&self.repaint),
                );
            }
            IdeTab::Problems => {
                let mut entries: Vec<(u64, String, &Diagnostic)> = Vec::new();
                for (doc_id, diags) in self.diagnostics_by_doc {
                    let display_name = self
                        .documents
                        .get(doc_id)
                        .map(|d| d.title().to_owned())
                        .unwrap_or_else(|| "Untitled".to_owned());
                    for d in diags {
                        let name = d
                            .path
                            .as_ref()
                            .and_then(|p| p.file_name())
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| display_name.clone());
                        entries.push((*doc_id, name, d));
                    }
                }
                entries.sort_by(|(_, na, a), (_, nb, b)| {
                    a.severity
                        .cmp(&b.severity)
                        .then_with(|| na.cmp(nb))
                        .then_with(|| a.line.cmp(&b.line))
                        .then_with(|| a.col.cmp(&b.col))
                });

                if entries.is_empty() {
                    ui.label(RichText::new("No problems detected.").weak());
                    return;
                }

                egui::ScrollArea::both()
                    .id_salt("problems_list_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for (doc_id, file_label, diag) in entries {
                            let loc_label =
                                format!("{file_label}  Ln {}:Col {}", diag.line + 1, diag.col + 1);
                            let (severity, severity_color) = match diag.severity {
                                DiagnosticSeverity::Error => {
                                    ("ERROR", Color32::from_rgb(0xF7, 0x54, 0x64))
                                }
                                DiagnosticSeverity::Warning => {
                                    ("WARN", Color32::from_rgb(0xE5, 0xB5, 0x67))
                                }
                                DiagnosticSeverity::Info => {
                                    ("INFO", Color32::from_rgb(0x90, 0x99, 0xA8))
                                }
                            };
                            let row = ui.horizontal(|ui| {
                                let (dot_rect, _) = ui.allocate_exact_size(
                                    egui::vec2(10.0_f32, 14.0_f32),
                                    egui::Sense::hover(),
                                );
                                ui.painter().circle_filled(
                                    dot_rect.center(),
                                    3.2_f32,
                                    severity_color,
                                );
                                ui.label(
                                    RichText::new(severity)
                                        .small()
                                        .strong()
                                        .color(severity_color),
                                );
                                if let Some(code) = diag.code.as_deref() {
                                    ui.label(
                                        RichText::new(format!("[{code}]"))
                                            .small()
                                            .monospace()
                                            .color(self.theme.text_muted),
                                    );
                                }
                                let text = format!("{loc_label}  {}", diag.message);
                                ui.add(egui::SelectableLabel::new(
                                    false,
                                    RichText::new(text)
                                        .monospace()
                                        .color(self.theme.text_primary),
                                ))
                            });
                            if row.inner.clicked() {
                                self.actions.jump_to_location = Some(DefinitionLocation {
                                    doc_id: Some(doc_id),
                                    path: diag.path.clone(),
                                    line: diag.line,
                                    col: diag.col,
                                    is_external_library: false,
                                });
                            }
                        }
                    });
            }
            IdeTab::Search => {
                let act = show_search_view(ui, self.search_state, self.modal_open, self.theme);
                if !matches!(act, SearchViewAction::None) {
                    self.actions.search_action = Some(act);
                }
            }
            IdeTab::Git => {
                let act = show_git_view(ui, self.git_state, self.git_snapshot, self.theme);
                if !matches!(act, GitViewAction::None) {
                    self.actions.git_action = Some(act);
                }
            }
            IdeTab::Packages => {
                let act = show_packages_view(
                    ui,
                    self.packages_state,
                    self.active_interpreter,
                    self.has_workspace_venv,
                    self.workspace_root,
                    self.uv_path,
                    self.packages_running,
                    self.creating_venv,
                    self.modal_open,
                    self.theme,
                );
                if !matches!(act, PackagesViewAction::None) {
                    self.actions.packages_action = Some(act);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{create_default_layout, insert_editor_tab, IdeTab, IdeTabViewer};
    use crate::debug_view::DebugPanelState;
    use crate::git_view::GitPanelState;
    use crate::packages_view::PackagesPanelState;
    use crate::project_tree::{GitTreeDecorations, ProjectTree};
    use crate::search_view::SearchPanelState;
    use crate::svg_icons::IconPackCache;
    use crate::terminal_view::TerminalManager;
    use crate::theme::IdeTheme;
    use egui_dock::{Node, SurfaceIndex, TabViewer};
    use ide_core::{LocaleTable, ThemeId};
    use ide_editor::{Document, OpenDocument};
    use ide_terminal::TerminalEnvConfig;
    use std::collections::{HashMap, HashSet};
    use std::path::PathBuf;
    use std::sync::Arc;

    #[test]
    fn tab_viewer_id_stays_stable_when_editor_becomes_dirty() {
        let mut docs = HashMap::new();
        docs.insert(42, OpenDocument::Text(Document::from_text("foo.py", "x = 1\n")));
        let mut tree = ProjectTree::new(PathBuf::from("."));
        let mut term_mgr = TerminalManager::default();
        let empty_terminal = std::collections::VecDeque::new();
        let diags = HashMap::new();
        let marks = HashMap::new();
        let mut git_state = GitPanelState::default();
        let git_deco = GitTreeDecorations::default();
        let mut icon_cache = IconPackCache::new();
        let locale = LocaleTable::default();
        let mut search_state = SearchPanelState::default();
        let mut packages_state = PackagesPanelState::new(false);
        let mut debug_state = DebugPanelState::default();
        let breakpoints = HashMap::new();
        let unsaved_breakpoints = HashMap::new();
        let debug_temp_map = HashMap::new();
        let ws_root = PathBuf::from(".");
        let mut find_bar = None;
        let theme = IdeTheme::from_id(ThemeId::JetBrainsDark);
        let editor_leaf_positions = HashMap::new();
        let kernels = HashSet::new();
        let mut actions = super::DockActions::default();
        let repaint: ide_runtime::RepaintFn = Arc::new(|| {});

        let (clean_id, clean_title) = {
            let mut viewer = IdeTabViewer {
                project_tree: &mut tree,
                documents: &mut docs,
                active_file_path: None,
                terminal_lines: &empty_terminal,
                terminal_manager: &mut term_mgr,
                terminal_env: TerminalEnvConfig {
                    cwd: PathBuf::from("."),
                    python_env_root: None,
                    env_label: None,
                    is_conda: false,
                },
                active_venv: None,
                debug_state: &mut debug_state,
                breakpoints: &breakpoints,
                unsaved_breakpoints: &unsaved_breakpoints,
                debug_temp_map: &debug_temp_map,
                repaint: Arc::clone(&repaint),
                diagnostics_by_doc: &diags,
                gutter_marks_by_doc: &marks,
                git_state: &mut git_state,
                git_snapshot: None,
                git_tree_decorations: &git_deco,
                icon_cache: &mut icon_cache,
                locale: &locale,
                search_state: &mut search_state,
                packages_state: &mut packages_state,
                active_interpreter: None,
                has_workspace_venv: false,
                workspace_root: &ws_root,
                uv_path: None,
                packages_running: false,
                creating_venv: false,
                autocomplete: None,
                find_bar: &mut find_bar,
                editor_config: super::EditorViewConfig::default(),
                terminal_font_size: 13.5,
                file_label_display: ide_core::FileLabelDisplayMode::IconAndType,
                welcome_tab_mode: ide_core::WelcomeTabMode::ShowWithoutHeader,
                bottom_panel_open: true,
                editor_leaf_positions: &editor_leaf_positions,
                theme: &theme,
                modal_open: false,
                pending_focus_scroll: None,
                pending_focus_doc: None,
                script_running: false,
                active_kernels: &kernels,
                actions: &mut actions,
            };
            let mut tab = IdeTab::Editor(42);
            (viewer.id(&mut tab), viewer.title(&mut tab).text().to_owned())
        };

        if let Some(OpenDocument::Text(d)) = docs.get_mut(&42) {
            d.insert_text("y");
        }

        let (dirty_id, dirty_title) = {
            let mut viewer = IdeTabViewer {
                project_tree: &mut tree,
                documents: &mut docs,
                active_file_path: None,
                terminal_lines: &empty_terminal,
                terminal_manager: &mut term_mgr,
                terminal_env: TerminalEnvConfig {
                    cwd: PathBuf::from("."),
                    python_env_root: None,
                    env_label: None,
                    is_conda: false,
                },
                active_venv: None,
                debug_state: &mut debug_state,
                breakpoints: &breakpoints,
                unsaved_breakpoints: &unsaved_breakpoints,
                debug_temp_map: &debug_temp_map,
                repaint,
                diagnostics_by_doc: &diags,
                gutter_marks_by_doc: &marks,
                git_state: &mut git_state,
                git_snapshot: None,
                git_tree_decorations: &git_deco,
                icon_cache: &mut icon_cache,
                locale: &locale,
                search_state: &mut search_state,
                packages_state: &mut packages_state,
                active_interpreter: None,
                has_workspace_venv: false,
                workspace_root: &ws_root,
                uv_path: None,
                packages_running: false,
                creating_venv: false,
                autocomplete: None,
                find_bar: &mut find_bar,
                editor_config: super::EditorViewConfig::default(),
                terminal_font_size: 13.5,
                file_label_display: ide_core::FileLabelDisplayMode::IconAndType,
                welcome_tab_mode: ide_core::WelcomeTabMode::ShowWithoutHeader,
                bottom_panel_open: true,
                editor_leaf_positions: &editor_leaf_positions,
                theme: &theme,
                modal_open: false,
                pending_focus_scroll: None,
                pending_focus_doc: None,
                script_running: false,
                active_kernels: &kernels,
                actions: &mut actions,
            };
            let mut tab = IdeTab::Editor(42);
            (viewer.id(&mut tab), viewer.title(&mut tab).text().to_owned())
        };

        assert_eq!(clean_title, "foo.py");
        assert_eq!(dirty_title, "foo.py *");
        assert_eq!(clean_id, dirty_id);
    }

    #[test]
    fn reopening_editor_after_closing_last_tab_splits_above_terminal() {
        let mut dock = create_default_layout(Some(1));
        let editor_loc = dock
            .find_tab(&IdeTab::Editor(1))
            .expect("initial editor tab should exist");
        dock.remove_tab(editor_loc);

        assert!(dock.find_tab(&IdeTab::Editor(1)).is_none());

        insert_editor_tab(&mut dock, 2, std::iter::empty());

        let (proj_surface, proj_node, _) = dock
            .find_tab(&IdeTab::ProjectTree)
            .expect("project tree should exist");
        let (ed_surface, ed_node, _) = dock
            .find_tab(&IdeTab::Editor(2))
            .expect("new editor tab should exist");
        let (term_surface, term_node, _) = dock
            .find_tab(&IdeTab::Terminal)
            .expect("terminal tab should exist");

        assert_eq!(proj_surface, SurfaceIndex::main());
        assert_eq!(ed_surface, SurfaceIndex::main());
        assert_eq!(term_surface, SurfaceIndex::main());

        // Editor and Terminal must share the same parent vertical split, with Editor on top (left)
        // receiving 75% height and Terminal on bottom (right) receiving 25% height.
        let ed_parent = ed_node.parent().expect("editor must have parent split");
        assert_eq!(Some(ed_parent), term_node.parent());
        assert_eq!(ed_node, ed_parent.left());
        assert_eq!(term_node, ed_parent.right());
        match dock.main_surface()[ed_parent] {
            Node::Vertical { fraction, .. } => {
                assert!((fraction - 0.75_f32).abs() < f32::EPSILON);
            }
            ref other => panic!("expected vertical split above terminal, got {other:?}"),
        }

        // ProjectTree must remain directly on the left of the root horizontal split (22% width).
        let proj_parent = proj_node.parent().expect("project tree must have parent");
        assert_eq!(proj_parent, ed_parent.parent().expect("vertical split must sit under root"));
        assert_eq!(proj_node, proj_parent.left());
        assert_eq!(ed_parent, proj_parent.right());
        match dock.main_surface()[proj_parent] {
            Node::Horizontal { fraction, .. } => {
                assert!((fraction - 0.22_f32).abs() < f32::EPSILON);
            }
            ref other => panic!("expected root horizontal split, got {other:?}"),
        }
    }

    #[test]
    fn default_layout_without_editor_inserts_first_editor_above_terminal() {
        let mut dock = create_default_layout(None);
        insert_editor_tab(&mut dock, 7, std::iter::empty());

        let (_, ed_node, _) = dock.find_tab(&IdeTab::Editor(7)).unwrap();
        let (_, term_node, _) = dock.find_tab(&IdeTab::Terminal).unwrap();
        let parent = ed_node.parent().unwrap();
        assert_eq!(Some(parent), term_node.parent());
        assert_eq!(ed_node, parent.left());
        assert_eq!(term_node, parent.right());
        match dock.main_surface()[parent] {
            Node::Vertical { fraction, .. } => {
                assert!((fraction - 0.75_f32).abs() < f32::EPSILON);
            }
            ref other => panic!("expected vertical split, got {other:?}"),
        }
    }

    #[test]
    fn editor_tab_close_modes_select_exact_tabs() {
        let mut dock = create_default_layout(Some(1));
        for id in [2, 3, 4] {
            insert_editor_tab(&mut dock, id, std::iter::once(1));
        }
        let (surface, node, _) = dock.find_tab(&IdeTab::Editor(2)).unwrap();

        assert_eq!(
            super::editor_tabs_to_close(&dock, surface, node, 2, super::TabCloseMode::Others),
            vec![1, 3, 4]
        );
        assert_eq!(
            super::editor_tabs_to_close(&dock, surface, node, 2, super::TabCloseMode::ToRight),
            vec![3, 4]
        );
        assert_eq!(
            super::editor_tabs_to_close(&dock, surface, node, 2, super::TabCloseMode::ToLeft),
            vec![1]
        );
        assert_eq!(
            super::editor_tabs_to_close(&dock, surface, node, 2, super::TabCloseMode::All),
            vec![1, 2, 3, 4]
        );
    }

    #[test]
    fn collapse_and_restore_bottom_panel_preserves_editor_and_project_tree_split() {
        let mut dock = create_default_layout(Some(1));
        let (saved_tabs, active) = super::remove_bottom_tools(&mut dock);
        assert!(saved_tabs.contains(&IdeTab::Run));
        assert!(saved_tabs.contains(&IdeTab::Terminal));
        assert!(!super::has_any_bottom_tool(&dock));
        assert!(dock.find_tab(&IdeTab::Editor(1)).is_some());
        assert!(dock.find_tab(&IdeTab::ProjectTree).is_some());

        super::restore_bottom_panel(&mut dock, &saved_tabs, active);
        assert!(super::has_any_bottom_tool(&dock));

        let (_, proj_node, _) = dock.find_tab(&IdeTab::ProjectTree).unwrap();
        let (_, ed_node, _) = dock.find_tab(&IdeTab::Editor(1)).unwrap();
        let (_, term_node, _) = dock.find_tab(&IdeTab::Terminal).unwrap();
        let v_parent = ed_node.parent().unwrap();
        assert_eq!(Some(v_parent), term_node.parent());
        assert_eq!(ed_node, v_parent.left());
        assert_eq!(term_node, v_parent.right());
        match dock.main_surface()[v_parent] {
            Node::Vertical { fraction, .. } => {
                assert!((fraction - 0.75_f32).abs() < f32::EPSILON);
            }
            ref other => panic!("expected vertical split, got {other:?}"),
        }
        let h_parent = proj_node.parent().unwrap();
        assert_eq!(h_parent, v_parent.parent().unwrap());
        assert_eq!(proj_node, h_parent.left());
        assert_eq!(v_parent, h_parent.right());
    }

    #[test]
    fn reopening_closed_tool_window_restores_it_in_bottom_dock() {
        let mut dock = create_default_layout(Some(1));
        let git_loc = dock.find_tab(&IdeTab::Git).unwrap();
        dock.remove_tab(git_loc);
        assert!(dock.find_tab(&IdeTab::Git).is_none());

        let mut saved = Vec::new();
        super::ensure_tool_window_open(&mut dock, IdeTab::Git, &mut saved);
        assert!(dock.find_tab(&IdeTab::Git).is_some());
        let (_, git_node, _) = dock.find_tab(&IdeTab::Git).unwrap();
        let (_, term_node, _) = dock.find_tab(&IdeTab::Terminal).unwrap();
        assert_eq!(git_node, term_node);

        // Close Packages while bottom panel is collapsed, then reopen it.
        let (collapsed, _) = super::remove_bottom_tools(&mut dock);
        saved = collapsed;
        saved.retain(|t| t != &IdeTab::Packages);
        super::ensure_tool_window_open(&mut dock, IdeTab::Packages, &mut saved);
        assert!(dock.find_tab(&IdeTab::Packages).is_some());
    }

    #[test]
    fn welcome_tab_opens_on_empty_replaces_on_file_open_and_closes_cleanly() {
        let mut dock = create_default_layout(Some(1));
        let loc = dock.find_tab(&IdeTab::Editor(1)).unwrap();
        dock.remove_tab(loc);
        assert!(!super::has_any_editor_tab(&dock));

        // Closing the last editor opens Welcome in the top-right slot above bottom panel.
        super::ensure_welcome_tab(&mut dock);
        assert!(dock.find_tab(&IdeTab::Welcome).is_some());
        let (_, proj_node, _) = dock.find_tab(&IdeTab::ProjectTree).unwrap();
        let (_, wel_node, _) = dock.find_tab(&IdeTab::Welcome).unwrap();
        let (_, term_node, _) = dock.find_tab(&IdeTab::Terminal).unwrap();
        let v_parent = wel_node.parent().unwrap();
        assert_eq!(Some(v_parent), term_node.parent());
        assert_eq!(wel_node, v_parent.left());
        assert_eq!(term_node, v_parent.right());
        assert_eq!(proj_node.parent(), v_parent.parent());

        // Opening an editor replaces Welcome in the exact same leaf.
        insert_editor_tab(&mut dock, 9, std::iter::empty());
        assert!(dock.find_tab(&IdeTab::Welcome).is_none());
        let (_, ed_node, _) = dock.find_tab(&IdeTab::Editor(9)).unwrap();
        assert_eq!(ed_node, wel_node);

        // Explicitly removing Welcome clears it cleanly without re-adding.
        let ed_loc = dock.find_tab(&IdeTab::Editor(9)).unwrap();
        dock.remove_tab(ed_loc);
        super::ensure_welcome_tab(&mut dock);
        assert!(super::remove_welcome_tab(&mut dock));
        assert!(dock.find_tab(&IdeTab::Welcome).is_none());
        assert!(!super::remove_welcome_tab(&mut dock));
    }

    #[test]
    fn collapse_and_restore_top_editor_panel_preserves_project_and_restores_vertical_split() {
        let mut dock = create_default_layout(Some(1));
        insert_editor_tab(&mut dock, 2, std::iter::once(1));
        let loc2 = dock.find_tab(&IdeTab::Editor(2)).unwrap();
        dock.set_active_tab(loc2);

        let (saved_tabs, saved_active) =
            super::remove_top_panel_tabs(&mut dock).expect("top panel should collapse when bottom is open");
        assert_eq!(saved_tabs, vec![IdeTab::Editor(1), IdeTab::Editor(2)]);
        assert_eq!(saved_active, Some(IdeTab::Editor(2)));
        assert!(dock.find_tab(&IdeTab::Editor(1)).is_none());
        assert!(dock.find_tab(&IdeTab::Editor(2)).is_none());
        assert!(dock.find_tab(&IdeTab::ProjectTree).is_some());
        assert!(super::has_any_bottom_tool(&dock));

        // Simulate open documents remaining alive in memory and restore.
        let open_ids: HashSet<u64> = [1, 2].into_iter().collect();
        super::restore_top_panel(&mut dock, &saved_tabs, saved_active, &open_ids, true);

        let (_, proj_node, _) = dock.find_tab(&IdeTab::ProjectTree).unwrap();
        let (_, ed1_node, _) = dock.find_tab(&IdeTab::Editor(1)).unwrap();
        let (_, ed2_node, _) = dock.find_tab(&IdeTab::Editor(2)).unwrap();
        let (_, term_node, _) = dock.find_tab(&IdeTab::Terminal).unwrap();
        assert_eq!(ed1_node, ed2_node);

        // Editor must sit directly above Bottom Panel (75% / 25%) beside Project (22%).
        let v_parent = ed1_node.parent().unwrap();
        assert_eq!(Some(v_parent), term_node.parent());
        assert_eq!(ed1_node, v_parent.left());
        assert_eq!(term_node, v_parent.right());
        match dock.main_surface()[v_parent] {
            Node::Vertical { fraction, .. } => {
                assert!((fraction - 0.75_f32).abs() < f32::EPSILON);
            }
            ref other => panic!("expected vertical split, got {other:?}"),
        }
        let h_parent = proj_node.parent().unwrap();
        assert_eq!(h_parent, v_parent.parent().unwrap());
        assert_eq!(proj_node, h_parent.left());
        assert_eq!(v_parent, h_parent.right());

        // Refusing to collapse top when bottom panel is already closed.
        let _ = super::remove_bottom_tools(&mut dock);
        assert!(super::remove_top_panel_tabs(&mut dock).is_none());
    }
}
