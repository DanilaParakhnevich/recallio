use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use eframe::egui;

use crate::platform::FileKind;

pub fn data_dir() -> PathBuf {
    if let Some(dirs) = ProjectDirs::from("com", "recallio", "Recallio") {
        return dirs.data_dir().to_path_buf();
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("recallio-data")
}

pub fn show_error(title: &str, message: &str) {
    rfd::MessageDialog::new()
        .set_title(title)
        .set_description(message)
        .set_level(rfd::MessageLevel::Error)
        .show();
}

pub fn pick_file(kind: FileKind) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter(kind.title(), kind.extensions())
        .pick_file()
}

pub fn save_file(file_name: &str, kind: FileKind) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter(kind.title(), kind.extensions())
        .set_file_name(file_name)
        .save_file()
}

/// Desktop writes exports straight to the chosen path.
pub fn finish_save(_path: &Path) {}

pub(crate) fn window_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../../assets/icon.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}
