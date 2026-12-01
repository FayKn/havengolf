#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod export;
mod model;

use directories::ProjectDirs;
use eframe::egui;

fn main() -> eframe::Result<()> {
    let path = ProjectDirs::from("io", "HavenGolf", "HavenGolf")
        .map(|dirs| dirs.data_local_dir().join("workspace.json"));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1140.0, 770.0])
            .with_min_inner_size([760.0, 520.0]),
        ..Default::default()
    };
    eframe::run_native(
        "HavenGolf",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(&cc.egui_ctx, path)))),
    )
}
