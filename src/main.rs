#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::PathBuf;

use directories::ProjectDirs;
use eframe::egui;

use recallio::app::RecallioApp;
use recallio::db::Db;

fn main() -> eframe::Result<()> {
    // Give the process its own taskbar identity so Windows shows Recallio's
    // icon and groups its window under Recallio instead of the launcher.
    set_app_user_model_id();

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

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1200.0, 780.0])
        .with_min_inner_size([1000.0, 640.0])
        .with_decorations(false);
    if let Some(icon) = window_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    eframe::run_native(
        "Recallio",
        options,
        Box::new(move |cc| Ok(Box::new(RecallioApp::new(cc, db)))),
    )
}

fn window_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../assets/icon.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

#[cfg(windows)]
fn set_app_user_model_id() {
    #[link(name = "shell32")]
    extern "system" {
        fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> i32;
    }
    let id: Vec<u16> = "com.recallio.Recallio\0".encode_utf16().collect();
    // SAFETY: `id` is a valid, NUL-terminated UTF-16 string for the duration of the call.
    unsafe {
        SetCurrentProcessExplicitAppUserModelID(id.as_ptr());
    }
}

#[cfg(not(windows))]
fn set_app_user_model_id() {}

fn data_dir() -> PathBuf {
    if let Some(dirs) = ProjectDirs::from("com", "recallio", "Recallio") {
        return dirs.data_dir().to_path_buf();
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("recallio-data")
}
