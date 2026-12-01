#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod export;
mod live;
mod model;

use directories::ProjectDirs;
use eframe::egui;

fn main() -> eframe::Result<()> {
    let path = ProjectDirs::from("io", "HavenGolf", "HavenGolf")
        .map(|dirs| dirs.data_local_dir().join("workspace.json"));
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1200.0, 800.0])
        .with_min_inner_size([760.0, 520.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../browser/icon.png")) {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "HavenGolf",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(&cc.egui_ctx, path)))),
    )
}
