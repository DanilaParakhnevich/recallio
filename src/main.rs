#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(target_os = "android"))]
mod desktop_main {
    use recallio::db::Db;
    use recallio::platform;

    pub fn run() -> eframe::Result<()> {
        // Give the process its own taskbar identity so Windows shows Recallio's
        // icon and groups its window under Recallio instead of the launcher.
        set_app_user_model_id();

        let data_dir = platform::data_dir();
        let db = Db::open(&data_dir).unwrap_or_else(|e| {
            platform::show_error(
                "Recallio",
                &format!("Failed to open database at {}:\n{e}", data_dir.display()),
            );
            std::process::exit(1);
        });

        platform::launch(db, ())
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
}

#[cfg(not(target_os = "android"))]
fn main() -> eframe::Result<()> {
    desktop_main::run()
}

// The Android app is started from the cdylib (`platform::android::android_main`),
// so the binary target is a stub kept only so `cargo build` does not fail.
#[cfg(target_os = "android")]
fn main() {}
