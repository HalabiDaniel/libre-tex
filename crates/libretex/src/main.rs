// No console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! LibreTeX — a free, lightweight, offline LaTeX editor.
//!
//! Usage: `libretex [PROJECT_FOLDER | FILE.tex]`

mod app;
mod compiler;
mod document;
mod editor;
mod highlight;
mod packs;
mod preview;
mod tree;

fn main() -> eframe::Result {
    let open = std::env::args_os().nth(1).map(std::path::PathBuf::from);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("LibreTeX")
            .with_app_id("libretex")
            .with_inner_size([1400.0, 860.0])
            .with_min_inner_size([720.0, 420.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "LibreTeX",
        options,
        Box::new(move |cc| Ok(Box::new(app::LibreTexApp::new(cc, open)))),
    )
}
