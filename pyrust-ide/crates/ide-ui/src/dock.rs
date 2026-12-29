use crate::editor_view::{
    show_code_editor, AutocompleteAction, AutocompletePopupState, FindBarState,
};
use crate::notebook_view::{show_notebook_editor, NotebookAction};
use crate::project_tree::ProjectTree;
use egui::{Color32, RichText};
use egui_dock::{DockState, NodeIndex, TabViewer};
use ide_core::{DefinitionLocation, Diagnostic, DiagnosticSeverity};
use ide_editor::OpenDocument;
use ide_runtime::TerminalLineKind;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdeTab {
    ProjectTree,
    Editor(u64),
    Terminal,
    Problems,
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
    pub active_doc: Option<u64>,
    pub notebook_action: Option<(u64, NotebookAction)>,
    pub clear_terminal: bool,
    pub stop_script: bool,
    pub doc_updates: Vec<DocUpdateEvent>,
    pub trigger_completion: Option<(u64, u64, usize, bool)>,
    pub dismiss_completion: Option<u64>,
    pub autocomplete_action: Option<(u64, AutocompleteAction)>,
    pub accept_completion_index: Option<(u64, usize)>,
    pub goto_definition: Option<(u64, u64, usize)>,
    pub jump_to_location: Option<DefinitionLocation>,
    pub new_editor_font_size: Option<f32>,
}

pub fn create_default_layout(initial_doc_id: Option<u64>) -> DockState<IdeTab> {
    let initial_tabs = match initial_doc_id {
        Some(id) => vec![IdeTab::Editor(id)],
        None => Vec::new(),
    };

    let mut dock_state = DockState::new(initial_tabs);
    let surface = dock_state.main_surface_mut();

    let [center, _left] =
        surface.split_left(NodeIndex::root(), 0.22_f32, vec![IdeTab::ProjectTree]);

    let [_center, _bottom] =
        surface.split_below(center, 0.75_f32, vec![IdeTab::Terminal, IdeTab::Problems]);

    dock_state
}

pub struct IdeTabViewer<'a> {
    pub project_tree: &'a mut ProjectTree,
    pub documents: &'a mut HashMap<u64, OpenDocument>,
    pub active_file_path: Option<&'a Path>,
    pub terminal_lines: &'a [TerminalEntry],
    pub diagnostics_by_doc: &'a HashMap<u64, Vec<Diagnostic>>,
    pub autocomplete: Option<&'a AutocompletePopupState>,
    pub find_bar: &'a mut Option<FindBarState>,
    pub editor_font_size: f32,
    pub modal_open: bool,
    pub pending_focus_scroll: Option<u64>,
    pub pending_focus_doc: Option<u64>,
    pub script_running: bool,
    pub active_kernels: &'a HashSet<u64>,
    pub actions: &'a mut DockActions,
}

impl TabViewer for IdeTabViewer<'_> {
    type Tab = IdeTab;

    fn title(&mut self, tab: &mut Self::Tab) -> egui::WidgetText {
        match tab {
            IdeTab::ProjectTree => "Project".into(),
            IdeTab::Editor(doc_id) => self
                .documents
                .get(doc_id)
                .map(|d| d.tab_title())
                .unwrap_or_else(|| "Untitled".to_owned())
                .into(),
            IdeTab::Terminal => "Run / Terminal".into(),
            IdeTab::Problems => {
                let count: usize = self.diagnostics_by_doc.values().map(Vec::len).sum();
                if count > 0 {
                    format!("Problems ({count})").into()
                } else {
                    "Problems".into()
                }
            }
        }
    }

    fn closeable(&mut self, tab: &mut Self::Tab) -> bool {
        matches!(tab, IdeTab::Editor(_))
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Self::Tab) {
        match tab {
            IdeTab::ProjectTree => {
                if let Some(path) = self.project_tree.show(ui, self.active_file_path) {
                    self.actions.open_file = Some(path);
                }
            }
            IdeTab::Editor(doc_id) => {
                if let Some(doc) = self.documents.get_mut(doc_id) {
                    let doc_diags = self
                        .diagnostics_by_doc
                        .get(doc_id)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    let ac_for_doc = self.autocomplete.filter(|ac| ac.doc_id == *doc_id);
                    let force_scroll = self.pending_focus_scroll == Some(*doc_id);
                    let focus_only = self.pending_focus_doc == Some(*doc_id);

                    let outcome = match doc {
                        OpenDocument::Text(text_doc) => show_code_editor(
                            ui,
                            *doc_id,
                            text_doc,
                            doc_diags,
                            ac_for_doc,
                            force_scroll,
                            focus_only,
                            self.modal_open,
                            self.find_bar,
                            self.editor_font_size,
                        ),
                        OpenDocument::Notebook(nb_doc) => {
                            let kernel_alive = self.active_kernels.contains(doc_id);
                            let nb_out = show_notebook_editor(
                                ui,
                                *doc_id,
                                nb_doc,
                                kernel_alive,
                                self.editor_font_size,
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
                            if text_doc.is_python() {
                                self.actions.doc_updates.push(DocUpdateEvent {
                                    doc_id: *doc_id,
                                    path: text_doc.path.clone(),
                                    version: text_doc.version,
                                    content: Arc::from(text_doc.to_string_content()),
                                });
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
                }
            }
            IdeTab::Terminal => {
                ui.horizontal(|ui| {
                    if self.script_running {
                        ui.label(
                            RichText::new("● Running").color(Color32::from_rgb(106, 196, 120)),
                        );
                        if ui.small_button("■ Stop").clicked() {
                            self.actions.stop_script = true;
                        }
                    } else {
                        ui.label(RichText::new("Idle").weak());
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Clear").clicked() {
                            self.actions.clear_terminal = true;
                        }
                    });
                });
                ui.separator();

                egui::ScrollArea::both()
                    .id_salt("terminal_output_scroll")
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
                    na.cmp(nb)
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
                                    ("ERROR", Color32::from_rgb(235, 87, 87))
                                }
                                DiagnosticSeverity::Warning => {
                                    ("WARN", Color32::from_rgb(226, 180, 90))
                                }
                            };
                            let row = ui.horizontal(|ui| {
                                ui.label(RichText::new("●").color(Color32::from_rgb(235, 87, 87)));
                                ui.label(
                                    RichText::new(severity)
                                        .small()
                                        .strong()
                                        .color(severity_color),
                                );
                                let text = format!("{loc_label}  {}", diag.message);
                                ui.add(egui::SelectableLabel::new(
                                    false,
                                    RichText::new(text)
                                        .monospace()
                                        .color(Color32::from_rgb(225, 228, 234)),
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
        }
    }
}
