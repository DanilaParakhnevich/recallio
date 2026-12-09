#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::PathBuf;

use directories::ProjectDirs;
use eframe::egui;

use recallio::app::RecallioApp;
use recallio::db::Db;

fn main() -> eframe::Result<()> {
    let data_dir = data_dir();
    let db = Db::open(&data_dir).unwrap_or_else(|e| {
        rfd::MessageDialog::new()
            .set_title("Recallio")
            .set_description(format!(
                "Failed to open database at {}:\n{e}",
                data_dir.display()
            ))
            .set_level(rfd::MessageLevel::Error)
            .show();
        std::process::exit(1);
    });

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1200.0, 780.0])
            .with_min_inner_size([1000.0, 640.0])
            .with_decorations(false),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    eframe::run_native(
        "Recallio",
        options,
        Box::new(move |cc| Ok(Box::new(RecallioApp::new(cc, db)))),
    )
}

fn data_dir() -> PathBuf {
    if let Some(dirs) = ProjectDirs::from("com", "recallio", "Recallio") {
        return dirs.data_dir().to_path_buf();
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("recallio-data")
}
