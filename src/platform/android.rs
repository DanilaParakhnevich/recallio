use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use jni::bind_java_type;
use jni::errors::Error;
use jni::objects::{JClass, JString};
use jni::sys::jint;
use jni::{Env, JavaVM};
use winit::platform::android::activity::AndroidApp;

use crate::db::Db;
use crate::platform::FileKind;

static ANDROID_APP: OnceLock<Mutex<Option<AndroidApp>>> = OnceLock::new();
static NEXT_REQUEST: AtomicI32 = AtomicI32::new(1);
static PENDING: OnceLock<Mutex<HashMap<i32, mpsc::Sender<Option<PathBuf>>>>> = OnceLock::new();

bind_java_type! {
    pub MainActivity => com.recallio.app.MainActivity,
    methods {
        static fn pick_file {
            name = "pickFile",
            sig = (request_id: jint, mime: JString),
        },
        static fn save_file {
            name = "saveFile",
            sig = (request_id: jint, file_name: JString),
        },
        static fn finish_save {
            name = "finishSave",
            sig = (path: JString),
        },
    },
    native_methods {
        static extern fn native_file_result {
            name = "nativeFileResult",
            sig = (request_id: jint, path: JString),
        },
        static extern fn native_save_ready {
            name = "nativeSaveReady",
            sig = (request_id: jint, path: JString),
        },
    },
}

impl MainActivityNativeInterface for MainActivityAPI {
    type Error = Error;

    fn native_file_result<'local>(
        env: &mut Env<'local>,
        _class: JClass<'local>,
        request_id: jint,
        path: JString<'local>,
    ) -> Result<(), Self::Error> {
        let path = path.try_to_string(env).unwrap_or_default();
        deliver(request_id, path);
        Ok(())
    }

    fn native_save_ready<'local>(
        env: &mut Env<'local>,
        _class: JClass<'local>,
        request_id: jint,
        path: JString<'local>,
    ) -> Result<(), Self::Error> {
        let path = path.try_to_string(env).unwrap_or_default();
        deliver(request_id, path);
        Ok(())
    }
}

fn pending() -> &'static Mutex<HashMap<i32, mpsc::Sender<Option<PathBuf>>>> {
    PENDING.get_or_init(|| Mutex::new(HashMap::new()))
}

fn deliver(request_id: i32, path: String) {
    let sender = pending().lock().unwrap().remove(&request_id);
    if let Some(tx) = sender {
        let value = if path.is_empty() {
            None
        } else {
            Some(PathBuf::from(path))
        };
        let _ = tx.send(value);
    }
}

fn app_handle() -> Option<AndroidApp> {
    ANDROID_APP
        .get()
        .and_then(|slot| slot.lock().unwrap().clone())
}

/// Run `f` on the Java main thread (attached to the JVM) and wait for its result.
fn on_java_main<R, F>(f: F) -> Option<R>
where
    R: Send + 'static,
    F: FnOnce(&mut Env) -> Result<R, Error> + Send + 'static,
{
    let app = app_handle()?;
    let (tx, rx) = mpsc::channel();
    let app_for_closure = app.clone();
    app.run_on_java_main_thread(Box::new(move || {
        let vm = unsafe { JavaVM::from_raw(app_for_closure.vm_as_ptr() as _) };
        let res = vm.attach_current_thread(|env| f(env));
        let _ = tx.send(res.ok());
    }));
    rx.recv_timeout(Duration::from_secs(30)).ok().flatten()
}

pub fn init(app: AndroidApp) {
    let slot = ANDROID_APP.get_or_init(|| Mutex::new(None));
    *slot.lock().unwrap() = Some(app);
}

pub fn data_dir() -> PathBuf {
    if let Some(app) = app_handle() {
        if let Some(path) = app.internal_data_path() {
            return path;
        }
        if let Some(path) = app.external_data_path() {
            return path;
        }
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("recallio-data")
}

pub fn show_error(title: &str, message: &str) {
    eprintln!("{title}: {message}");
}

pub fn pick_file(kind: FileKind) -> Option<PathBuf> {
    let id = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel();
    pending().lock().unwrap().insert(id, tx);
    let mime = kind.mime().to_string();
    let started = on_java_main(move |env| {
        let mime = JString::from_str(env, &mime)?;
        MainActivity::pick_file(env, id, &mime)?;
        Ok(())
    });
    if started.is_none() {
        pending().lock().unwrap().remove(&id);
        return None;
    }
    rx.recv_timeout(Duration::from_secs(600)).ok().flatten()
}

pub fn save_file(file_name: &str, kind: FileKind) -> Option<PathBuf> {
    let id = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel();
    pending().lock().unwrap().insert(id, tx);
    let name = if file_name.is_empty() {
        match kind {
            FileKind::Package => "export.apkg".to_string(),
            FileKind::Image => "image".to_string(),
            FileKind::Audio => "audio.mp3".to_string(),
        }
    } else {
        file_name.to_string()
    };
    let started = on_java_main(move |env| {
        let name = JString::from_str(env, &name)?;
        MainActivity::save_file(env, id, &name)?;
        Ok(())
    });
    if started.is_none() {
        pending().lock().unwrap().remove(&id);
        return None;
    }
    rx.recv_timeout(Duration::from_secs(600)).ok().flatten()
}

/// Called after an export job finished writing the file. The Java side copies
/// it from the app cache into the document location the user chose and shows
/// a toast.
pub fn finish_save(path: &Path) {
    let path = path.to_string_lossy().to_string();
    let _ = on_java_main(move |env| {
        let path = JString::from_str(env, &path)?;
        MainActivity::finish_save(env, &path)?;
        Ok(())
    });
}

/// Android entry point, invoked by `android-activity` from `MainActivity.onCreate`.
#[no_mangle]
pub fn android_main(app: AndroidApp) {
    init(app.clone());
    let data_dir = data_dir();
    let db = match Db::open(&data_dir) {
        Ok(db) => db,
        Err(e) => {
            show_error(
                "Recallio",
                &format!("Failed to open database at {}:\n{e}", data_dir.display()),
            );
            return;
        }
    };
    if let Err(e) = crate::platform::launch(db, app) {
        show_error("Recallio", &format!("Failed to start UI: {e}"));
    }
}
