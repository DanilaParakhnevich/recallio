//! Platform integration for desktop and Android.
//!
//! Each backend module exposes the same small surface used by the app:
//! data directory, file dialogs, error reporting and save notification.
//! The eframe entry point [`launch`] is shared; Android additionally stores
//! the `AndroidApp` handle so the Java activity can be reached through JNI.

use crate::app::RecallioApp;
use crate::db::Db;

#[cfg(target_os = "android")]
mod android;
#[cfg(not(target_os = "android"))]
mod desktop;

#[cfg(target_os = "android")]
pub use android::*;
#[cfg(not(target_os = "android"))]
pub use desktop::*;

/// Logical kind of file the user picks or saves.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Package,
    Image,
    Audio,
}

impl FileKind {
    pub fn mime(self) -> &'static str {
        match self {
            FileKind::Package => "*/*",
            FileKind::Image => "image/*",
            FileKind::Audio => "audio/*",
        }
    }

    #[cfg(not(target_os = "android"))]
    pub fn title(self) -> &'static str {
        match self {
            FileKind::Package => "Anki package",
            FileKind::Image => "Images",
            FileKind::Audio => "Audio",
        }
    }

    #[cfg(not(target_os = "android"))]
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            FileKind::Package => &["apkg"],
            FileKind::Image => &["png", "jpg", "jpeg", "gif", "webp", "bmp"],
            FileKind::Audio => &["mp3", "wav", "ogg", "flac", "m4a", "opus"],
        }
    }
}

/// Opaque platform handle passed to [`launch`].
#[cfg(target_os = "android")]
pub type AppHandle = winit::platform::android::activity::AndroidApp;
#[cfg(not(target_os = "android"))]
pub type AppHandle = ();

/// Start the eframe application.
pub fn launch(db: Db, app_handle: AppHandle) -> eframe::Result<()> {
    #[allow(unused_mut)]
    let mut viewport = eframe::egui::ViewportBuilder::default();
    #[cfg(not(target_os = "android"))]
    {
        let _ = &app_handle;
        viewport = viewport
            .with_inner_size([1200.0, 780.0])
            .with_min_inner_size([1000.0, 640.0])
            .with_decorations(false);
        if let Some(icon) = desktop::window_icon() {
            viewport = viewport.with_icon(icon);
        }
    }
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    #[cfg(target_os = "android")]
    {
        options.android_app = Some(app_handle);
    }
    eframe::run_native(
        "Recallio",
        options,
        Box::new(move |cc| Ok(Box::new(RecallioApp::new(cc, db)))),
    )
}

/// True when the window has custom desktop chrome (close/min/max buttons,
/// drag-to-move, borderless resizing). Android draws its own system UI.
pub fn has_window_chrome() -> bool {
    !cfg!(target_os = "android")
}

/// True when the screen is narrow enough to stack the deck list above the
/// main panel instead of keeping it in a left sidebar. Android phones are
/// always treated as compact.
pub fn compact_layout() -> bool {
    cfg!(target_os = "android")
}
