use crate::editor_view::{show_inline_code_editor, EditorOutcome};
use egui::{Color32, RichText, Rounding, Stroke};
use ide_editor::{CellKind, CellOutput, NotebookDocument};

#[derive(Debug, Clone, Copy)]
pub enum NotebookAction {
    RunCell(usize),
    RunAll,
    RestartKernel,
    StopKernel,
}

pub struct NotebookOutcome {
    pub editor: EditorOutcome,
    pub action: Option<NotebookAction>,
}

enum CellMutation {
    AddAt(usize, CellKind),
    Delete(usize),
    Move(usize, isize),
}

pub fn show_notebook_editor(
    ui: &mut egui::Ui,
    doc_id: u64,
    nb: &mut NotebookDocument,
    kernel_alive: bool,
    editor_font_size: f32,
    modal_open: bool,
) -> NotebookOutcome {
    let mut modified = false;
    let mut any_focus = false;
    let mut new_editor_font_size: Option<f32> = None;
    let mut pending_mutation: Option<CellMutation> = None;
    let mut action: Option<NotebookAction> = None;

    // نوار ابزار بالای نوت‌بوک
    egui::Frame::none()
        .fill(Color32::from_rgb(38, 40, 44))
        .inner_margin(egui::Margin::symmetric(10.0, 6.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.small_button("▶ Run All").clicked() {
                    action = Some(NotebookAction::RunAll);
                }
                if ui.small_button("Restart Kernel").clicked() {
                    action = Some(NotebookAction::RestartKernel);
                }
                if kernel_alive && ui.small_button("Stop Kernel").clicked() {
                    action = Some(NotebookAction::StopKernel);
                }
                ui.separator();
                if ui.small_button("+ Code").clicked() {
                    let insert_at = if nb.cells.is_empty() {
                        0
                    } else {
                        nb.active_cell + 1
                    };
                    pending_mutation = Some(CellMutation::AddAt(insert_at, CellKind::Code));
                }
                if ui.small_button("+ Markdown").clicked() {
                    let insert_at = if nb.cells.is_empty() {
                        0
                    } else {
                        nb.active_cell + 1
                    };
                    pending_mutation = Some(CellMutation::AddAt(insert_at, CellKind::Markdown));
                }
                ui.separator();
                ui.checkbox(&mut nb.show_outputs, "Outputs");

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (k_text, k_color) = if kernel_alive {
                        ("Kernel: Active", Color32::from_rgb(106, 196, 120))
                    } else {
                        ("Kernel: Idle", Color32::from_rgb(145, 150, 160))
                    };
                    ui.label(RichText::new(k_text).small().color(k_color));
                    ui.separator();
                    ui.label(
                        RichText::new(format!("{} cells", nb.cells.len()))
                            .weak()
                            .small(),
                    );
                });
            });
        });

    ui.separator();

    egui::Frame::none()
        .fill(Color32::from_rgb(30, 31, 34))
        .inner_margin(egui::Margin::same(10.0))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(("notebook_scroll", doc_id))
                .auto_shrink([false, false])
                .enable_scrolling(!modal_open)
                .show(ui, |ui| {
                    let cell_count = nb.cells.len();

                    for idx in 0..cell_count {
                        let is_active = idx == nb.active_cell;
                        let border_color = if is_active {
                            Color32::from_rgb(76, 134, 224)
                        } else {
                            Color32::from_rgb(56, 59, 66)
                        };

                        egui::Frame::none()
                            .fill(Color32::from_rgb(34, 36, 40))
                            .stroke(Stroke::new(1.0_f32, border_color))
                            .rounding(Rounding::same(4.0))
                            .inner_margin(egui::Margin::same(6.0))
                            .show(ui, |ui| {
                                let cell = &mut nb.cells[idx];
                                let cell_editor_id =
                                    ui.make_persistent_id(("nb_cell_editor", doc_id, idx));

                                // میانبر Shift+Enter برای اجرای سریع سلول فعال
                                if !modal_open
                                    && cell.kind == CellKind::Code
                                    && ui.memory(|m| m.has_focus(cell_editor_id))
                                    && ui.input_mut(|i| {
                                        i.consume_key(egui::Modifiers::SHIFT, egui::Key::Enter)
                                    })
                                {
                                    action = Some(NotebookAction::RunCell(idx));
                                }

                                // هدر سلول
                                ui.horizontal(|ui| {
                                    if cell.kind == CellKind::Code {
                                        if ui
                                            .small_button(if cell.running { "..." } else { "▶" })
                                            .on_hover_text("Run cell (Shift+Enter)")
                                            .clicked()
                                        {
                                            action = Some(NotebookAction::RunCell(idx));
                                        }
                                    }

                                    let (badge, badge_color) = match cell.kind {
                                        CellKind::Code => {
                                            if cell.running {
                                                (
                                                    "In [*]:".to_owned(),
                                                    Color32::from_rgb(235, 195, 95),
                                                )
                                            } else {
                                                let count = cell
                                                    .execution_count
                                                    .map(|n| n.to_string())
                                                    .unwrap_or_else(|| " ".to_owned());
                                                (
                                                    format!("In [{count}]:"),
                                                    Color32::from_rgb(106, 176, 245),
                                                )
                                            }
                                        }
                                        CellKind::Markdown => (
                                            "Markdown".to_owned(),
                                            Color32::from_rgb(142, 200, 145),
                                        ),
                                        CellKind::Raw => {
                                            ("Raw".to_owned(), Color32::from_rgb(175, 175, 175))
                                        }
                                    };
                                    ui.label(
                                        RichText::new(badge)
                                            .monospace()
                                            .strong()
                                            .color(badge_color),
                                    );

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui.small_button("Del").clicked() {
                                                pending_mutation = Some(CellMutation::Delete(idx));
                                            }
                                            if idx + 1 < cell_count
                                                && ui.small_button("Down").clicked()
                                            {
                                                pending_mutation = Some(CellMutation::Move(idx, 1));
                                            }
                                            if idx > 0 && ui.small_button("Up").clicked() {
                                                pending_mutation =
                                                    Some(CellMutation::Move(idx, -1));
                                            }
                                        },
                                    );
                                });

                                ui.add_space(4.0);

                                let outcome = show_inline_code_editor(
                                    ui,
                                    cell_editor_id,
                                    &mut cell.doc,
                                    editor_font_size,
                                    modal_open,
                                );

                                if outcome.has_focus {
                                    nb.active_cell = idx;
                                    any_focus = true;
                                }
                                if outcome.modified {
                                    modified = true;
                                }
                                if outcome.new_editor_font_size.is_some() {
                                    new_editor_font_size = outcome.new_editor_font_size;
                                }

                                if nb.show_outputs && !cell.outputs.is_empty() {
                                    ui.add_space(6.0);
                                    egui::Frame::none()
                                        .fill(Color32::from_rgb(22, 23, 26))
                                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(48, 50, 56)))
                                        .rounding(Rounding::same(3.0))
                                        .inner_margin(egui::Margin::same(8.0))
                                        .show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            for output in &cell.outputs {
                                                render_cell_output(ui, output);
                                            }
                                        });
                                }
                            });

                        ui.add_space(8.0);
                    }
                });
        });

    if let Some(mutation) = pending_mutation {
        match mutation {
            CellMutation::AddAt(idx, kind) => nb.add_cell(idx, kind),
            CellMutation::Delete(idx) => nb.delete_cell(idx),
            CellMutation::Move(idx, delta) => nb.move_cell(idx, delta),
        }
        modified = true;
    }

    if modified {
        nb.version += 1;
    }

    NotebookOutcome {
        editor: EditorOutcome {
            modified,
            has_focus: any_focus,
            new_editor_font_size,
            ..Default::default()
        },
        action,
    }
}

fn render_cell_output(ui: &mut egui::Ui, output: &CellOutput) {
    match output {
        CellOutput::Stream { is_stderr, text } => {
            let color = if *is_stderr {
                Color32::from_rgb(235, 130, 125)
            } else {
                Color32::from_rgb(198, 202, 210)
            };
            ui.label(
                RichText::new(text.trim_end_matches('\n'))
                    .monospace()
                    .color(color),
            );
        }
        CellOutput::PlainText(text) => {
            ui.label(
                RichText::new(text.trim_end_matches('\n'))
                    .monospace()
                    .color(Color32::from_rgb(176, 212, 184)),
            );
        }
        CellOutput::ImagePlaceholder(mime) => {
            ui.label(
                RichText::new(format!(
                    "[Rendered output omitted in lightweight mode: {mime}]"
                ))
                .italics()
                .color(Color32::from_rgb(160, 165, 175)),
            );
        }
        CellOutput::Error {
            ename,
            evalue,
            traceback,
        } => {
            ui.label(
                RichText::new(format!("{ename}: {evalue}"))
                    .monospace()
                    .strong()
                    .color(Color32::from_rgb(245, 115, 110)),
            );
            if !traceback.is_empty() {
                ui.label(
                    RichText::new(traceback)
                        .monospace()
                        .small()
                        .color(Color32::from_rgb(225, 145, 140)),
                );
            }
        }
    }
}
