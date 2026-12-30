mod app;
mod debug_view;
mod dock;
mod editor_view;
mod git_publish;
mod git_view;
mod help_view;
mod icons;
mod new_project;
mod notebook_view;
mod notifications;
mod packages_view;
mod project_tree;
mod quick_open;
mod search_view;
mod settings_view;
mod svg_icons;
mod terminal_view;
mod theme;
mod tree_dialog;
mod ui_kit;
mod welcome_view;

use app::PyRustApp;

fn main() -> eframe::Result<()> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([800.0, 500.0])
            .with_title("PyRust IDE"),
        vsync: true,
        ..Default::default()
    };

    eframe::run_native(
        "PyRust IDE",
        native_options,
        Box::new(|cc| Ok(Box::new(PyRustApp::new(cc)))),
    )
}
