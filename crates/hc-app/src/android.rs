//! The app on Android: started by `hc-android`, and the bridge to the app's
//! Java side (`android/app/src/main/java/.../HypercubeActivity.java`) for
//! what only Android's own Java interfaces offer: the system file picker,
//! the share sheet, the clipboard, the camera, printing, opening a web page
//! and the update check, download and installation.
//!
//! Rust asks with a JNI call on the activity; Java answers later through
//! the native methods in `hc-android`, which hand the answer to
//! [`picked`], [`frame`] or [`photo`]. Those run the waiting work on the
//! window's thread.
//!
//! This module uses `unsafe` in one place, [`with_activity`]: the Java VM
//! and the activity reach Rust only as raw pointers (from the
//! `android-activity` glue), which `jni` can wrap only in `unsafe`. The
//! VM lives as long as the process, and the activity's reference as long as
//! the `AndroidApp` it came from, which is held during each call.

#![allow(unsafe_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use jni::objects::{JObject, JValue};
use jni::{Env, JavaVM, jni_sig, jni_str};
use slint::ComponentHandle;
use slint::android::AndroidApp;

use crate::ui::AppWindow;

/// The running activity. Android may destroy it and make a new one in the
/// same process (closed and opened again, or a setting it restarts apps
/// for): then [`main`] runs again, and this must be the new one.
static APP: Mutex<Option<AndroidApp>> = Mutex::new(None);

fn app() -> Option<AndroidApp> {
    APP.lock().ok()?.clone()
}

type Waiting = Box<dyn FnOnce(Vec<PathBuf>)>;

thread_local! {
    /// What to do with each answer from the file picker, by request.
    static WAITING: RefCell<HashMap<i32, Waiting>> = RefCell::new(HashMap::new());
    static NEXT: RefCell<i32> = const { RefCell::new(1) };
    /// The window, for files sent to the app ("Open with", Share to).
    static WINDOW: RefCell<Option<slint::Weak<AppWindow>>> = const { RefCell::new(None) };
}

/// Runs the app until Android closes it.
pub fn main(app: AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("Hypercube"),
    );
    std::panic::set_hook(Box::new(|info| {
        log::error!(
            "crashed: {info}\n{}",
            std::backtrace::Backtrace::force_capture()
        );
    }));
    let started = std::time::Instant::now();
    log::info!("starting");
    hc_ocr::offline();
    if let Err(e) = slint::android::init(app.clone()) {
        log::error!("Slint could not start on Android: {e}");
        return;
    }
    let config = app.internal_data_path();
    if let Ok(mut current) = APP.lock() {
        *current = Some(app);
    }
    // The update check's and download's requests go through Java's web client.
    hc_platform::update::set_web_client(web_get);
    log::info!("ready to open the window after {:?}", started.elapsed());
    if let Err(e) = crate::run(Vec::new(), config) {
        log::error!("the app stopped: {e}");
    }
}

/// Writes a progress note to Android's log.
pub fn note(what: &str) {
    log::info!("{what}");
}

/// Remembers the window, so files sent to the app later can open.
pub fn window_ready(ui: &AppWindow) {
    WINDOW.with(|w| *w.borrow_mut() = Some(ui.as_weak()));
    let early: Vec<PathBuf> = EARLY
        .lock()
        .map(|mut e| std::mem::take(&mut *e))
        .unwrap_or_default();
    if !early.is_empty() {
        let weak = ui.as_weak();
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            if let Some(ui) = weak.upgrade() {
                crate::files::open_files(&ui, &early);
            }
        });
    }
}

/// The app is put aside: what is not saved is copied, as Android may end
/// the app without another word.
pub fn aside() {
    let _ = slint::invoke_from_event_loop(|| {
        if let Some(ui) = window() {
            crate::recovery::copy(&ui, true);
        }
    });
}

/// The app's Documents folder, where saved files go (visible to file
/// managers under Android/data, and sent elsewhere with Share).
pub fn documents() -> Option<PathBuf> {
    let app = app()?;
    let base = app
        .external_data_path()
        .or_else(|| app.internal_data_path())?;
    let dir = base.join("Documents");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// Runs `f` with the JNI environment and the activity object.
fn with_activity<T>(f: impl FnOnce(&mut Env, &JObject) -> jni::errors::Result<T>) -> Option<T> {
    let app = app()?;
    // SAFETY: android-activity gives the process's Java VM and the
    // activity's global reference; `app` keeps the second one alive.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let result = vm.attach_current_thread(|env| -> jni::errors::Result<T> {
        // SAFETY: as above; the reference is global, so it is valid here.
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        // (a JObject never frees its reference: the global reference stays
        // with android-activity)
        f(env, &activity)
    });
    match result {
        Ok(v) => Some(v),
        Err(e) => {
            log::warn!("Java call failed: {e}");
            None
        }
    }
}

/// Calls a `void` method of the activity that takes one string.
fn call_with_text(method: &'static str, text: &str) -> bool {
    with_activity(|env, activity| {
        let s = env.new_string(text)?;
        let name = jni::strings::JNIString::from(method);
        env.call_method(
            activity,
            &name,
            jni_sig!("(Ljava/lang/String;)V"),
            &[JValue::Object(&s)],
        )?;
        Ok(())
    })
    .is_some()
}

/// Content types for file extensions, for the system file picker.
fn mime_types(extensions: &[String]) -> String {
    let mut out: Vec<&str> = Vec::new();
    for e in extensions {
        let m = match e.as_str() {
            "pdf" => "application/pdf",
            "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "doc" => "application/msword",
            "xlsx" | "xlsm" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "xls" => "application/vnd.ms-excel",
            "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            "ppt" => "application/vnd.ms-powerpoint",
            "csv" => "text/*",
            "md" | "markdown" => "text/*",
            "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "tif" | "tiff" | "svg" => "image/*",
            _ => "*/*",
        };
        if !out.contains(&m) {
            out.push(m);
        }
    }
    // Markdown is often typed as anything at all
    if (out.is_empty() || out.contains(&"text/*")) && !out.contains(&"*/*") {
        out.push("*/*");
    }
    out.join(",")
}

/// Opens the system file picker; `then` gets copies of the chosen files
/// (in the app's own folder) once the user has chosen.
pub fn pick(extensions: &[String], multiple: bool, then: impl FnOnce(Vec<PathBuf>) + 'static) {
    let id = NEXT.with(|n| {
        let mut n = n.borrow_mut();
        *n += 1;
        *n
    });
    WAITING.with(|w| w.borrow_mut().insert(id, Box::new(then)));
    let mimes = mime_types(extensions);
    let asked = with_activity(|env, activity| {
        let m = env.new_string(&mimes)?;
        env.call_method(
            activity,
            jni_str!("pickFiles"),
            jni_sig!("(Ljava/lang/String;ZI)V"),
            &[JValue::Object(&m), JValue::Bool(multiple), JValue::Int(id)],
        )?;
        Ok(())
    });
    if asked.is_none() {
        WAITING.with(|w| w.borrow_mut().remove(&id));
    }
}

/// The picker's answer for request `id` (paths one per line; none when
/// cancelled). Request 0 is files sent to the app: they open (pictures
/// on the Scan screen).
pub fn picked(id: i32, paths: String) {
    let files: Vec<PathBuf> = paths
        .lines()
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect();
    log::info!("files for request {id}: {}", files.len());
    if files.is_empty() {
        let _ = slint::invoke_from_event_loop(move || {
            WAITING.with(|w| w.borrow_mut().remove(&id));
        });
        return;
    }
    let kept = files.clone();
    let sent = slint::invoke_from_event_loop(move || {
        match WAITING.with(|w| w.borrow_mut().remove(&id)) {
            Some(then) => then(files),
            // Sent to the app, or chosen in a picker opened before Android
            // closed and restarted the app (it may, to free memory, while
            // the picker is open): open them.
            None => open_or_keep(files),
        }
    });
    if let Err(e) = sent {
        log::warn!("the window is not there yet ({e}): the files wait for it");
        keep(kept);
    }
}

/// Files that arrived before the window: opened once it is there.
static EARLY: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn keep(files: Vec<PathBuf>) {
    if let Ok(mut early) = EARLY.lock() {
        early.extend(files);
    }
}

fn window() -> Option<AppWindow> {
    WINDOW.with(|w| w.borrow().as_ref().and_then(slint::Weak::upgrade))
}

fn in_language(english: String, arabic: String) -> String {
    match crate::language() {
        hc_ui::Language::English => english,
        hc_ui::Language::Arabic => arabic,
    }
}

/// A file from another app is being copied in, which can take a while for
/// a large one, or could not be. Pictures show up on the Scan screen.
pub fn copying(name: String, failed: bool) {
    let _ = slint::invoke_from_event_loop(move || {
        let Some(ui) = window() else { return };
        if failed {
            let text = format!("Could not open {name}");
            ui.set_message(in_language(text, format!("تعذّر فتح {name}")).into());
        } else if !hc_ui::scan::is_picture(std::path::Path::new(&name)) {
            let text = format!("Opening {name}…");
            ui.set_message(in_language(text, format!("يُفتح {name}…")).into());
        }
    });
}

/// A file was saved in the app's folder: writes it to the document it is a
/// copy of, or, for a new file, asks where to put it. The answer arrives in
/// [`saved_back`].
pub fn save_back(path: &std::path::Path, ask: bool) {
    with_activity(|env, activity| {
        let p = env.new_string(path.to_string_lossy())?;
        env.call_method(
            activity,
            jni_str!("saveBack"),
            jni_sig!("(Ljava/lang/String;Z)V"),
            &[JValue::Object(&p), JValue::Bool(ask)],
        )?;
        Ok(())
    });
}

/// How [`save_back`] went: `saved`, `inside` (it is only in the app's own
/// folder) or `failed` (the document may not be changed).
pub fn saved_back(path: PathBuf, answer: String) {
    log::info!("saved back: {answer}");
    let _ = slint::invoke_from_event_loop(move || {
        let Some(ui) = window() else { return };
        let name = crate::file_name(&path);
        match answer.as_str() {
            "saved" => ui
                .set_page_label(in_language(format!("Saved {name}"), format!("حُفظ {name}")).into()),
            "inside" => ui.set_page_label(
                in_language(
                    format!("{name} is saved inside Hypercube only"),
                    format!("حُفظ {name} داخل Hypercube فقط"),
                )
                .into(),
            ),
            _ => {
                let title = in_language(
                    "The original file was not changed".into(),
                    "لم يتغير الملف الأصلي".into(),
                );
                let text = in_language(
                    format!(
                        "The app that {name} came from does not let it be changed. Your \
                         changes are saved inside Hypercube only."
                    ),
                    format!(
                        "التطبيق الذي جاء منه {name} لا يسمح بتغييره. تغييراتك محفوظة داخل \
                         Hypercube فقط."
                    ),
                );
                let no = in_language("Not now".into(), "ليس الآن".into());
                let yes = in_language("Save it to...".into(), "حفظه في...".into());
                crate::ask::ask(&ui, &title, &text, &[&no, &yes], move |_, answer| {
                    if answer == 1 {
                        call_with_text("saveTo", &path.to_string_lossy());
                    }
                });
            }
        }
    });
}

/// Opens files in the window, or keeps them until it is there.
fn open_or_keep(files: Vec<PathBuf>) {
    let ui = window();
    match ui {
        Some(ui) => crate::files::open_files(&ui, &files),
        None => {
            log::warn!("no window yet for {} files: they wait for it", files.len());
            keep(files);
        }
    }
}

/// The emulator check pressing a button: `open` (Open a file), `scan`
/// (Scan photos), `camera` (the Scan screen's Camera), `save` (types a word
/// in the open Markdown file and saves it), `sheet`, `word` and
/// `slides` (a new file of that kind),
/// `leftovers` (makes the empty folders that 0.4.0 left when it froze) or
/// `update` (Install now, with `update.apk` in the Documents folder).
pub fn test_action(action: String) {
    log::info!("test action {action}");
    let _ = slint::invoke_from_event_loop(move || {
        let ui = window();
        let Some(ui) = ui else { return };
        match action.as_str() {
            "open" => ui.invoke_open_file(),
            "scan" => ui
                .global::<crate::ui::ScanBridge>()
                .invoke_action("start".into()),
            "camera" => ui
                .global::<crate::ui::ScanBridge>()
                .invoke_action("camera".into()),
            "save" => {
                let text = format!("{}checked\n", ui.get_md_text());
                ui.set_md_text(text.into());
                crate::tabs::save_in_view(&ui);
            }
            "word" => crate::tabs::new_file(&ui, "word"),
            "slides" => crate::tabs::new_file(&ui, "powerpoint"),
            "sheet" => crate::tabs::new_file(&ui, "excel"),
            "leftovers" => {
                crate::recovery::leave_empty_folders(20_000);
                note("leftovers made");
            }
            "update" => {
                if let Some(dir) = documents() {
                    crate::updates::test_install(&ui, dir.join("update.apk"));
                }
            }
            _ => {}
        }
    });
}

/// The copies of opened files that are not needed any more: the document
/// each came from is as they are, and none is in `open`. Asks other apps
/// about the documents, so not for the window's thread.
pub fn finished_copies(open: &[PathBuf]) -> Vec<PathBuf> {
    let open: Vec<_> = open.iter().map(|p| p.to_string_lossy()).collect();
    call_for_text("finishedCopies", Some(&open.join("\n")))
        .unwrap_or_default()
        .lines()
        .map(PathBuf::from)
        .collect()
}

/// Calls a method of the activity that takes no arguments and gives a
/// string (empty when it gave none).
fn call_for_text(method: &'static str, sig_arg: Option<&str>) -> Option<String> {
    with_activity(|env, activity| {
        let name = jni::strings::JNIString::from(method);
        let s = match sig_arg {
            Some(arg) => {
                let a = env.new_string(arg)?;
                env.call_method(
                    activity,
                    &name,
                    jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"),
                    &[JValue::Object(&a)],
                )?
            }
            None => env.call_method(activity, &name, jni_sig!("()Ljava/lang/String;"), &[])?,
        };
        let obj = s.l()?;
        if obj.is_null() {
            return Ok(String::new());
        }
        let js = env.cast_local::<jni::objects::JString>(obj)?;
        js.try_to_string(env)
    })
}

/// A web reply being read through Java's `HttpURLConnection`.
struct WebReply {
    call: i32,
    /// The piece Java gave last, and how much of it is read.
    piece: Vec<u8>,
    at: usize,
}

impl std::io::Read for WebReply {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.at == self.piece.len() {
            let call = self.call;
            // null at the end; empty when the connection failed
            let next = with_activity(|env, activity| {
                let got = env.call_method(
                    activity,
                    jni_str!("webRead"),
                    jni_sig!("(I)[B"),
                    &[JValue::Int(call)],
                )?;
                let obj = got.l()?;
                if obj.is_null() {
                    return Ok(None);
                }
                let bytes = env.cast_local::<jni::objects::JByteArray>(obj)?;
                env.convert_byte_array(&bytes).map(Some)
            });
            match next {
                Some(None) => return Ok(0),
                Some(Some(piece)) if !piece.is_empty() => {
                    self.piece = piece;
                    self.at = 0;
                }
                _ => return Err(std::io::Error::other("the connection was cut")),
            }
        }
        let n = buf.len().min(self.piece.len() - self.at);
        buf[..n].copy_from_slice(&self.piece[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

impl Drop for WebReply {
    fn drop(&mut self) {
        let call = self.call;
        with_activity(|env, activity| {
            env.call_method(
                activity,
                jni_str!("webClose"),
                jni_sig!("(I)V"),
                &[JValue::Int(call)],
            )?;
            Ok(())
        });
    }
}

/// The update check's and download's requests, through Java's
/// `HttpURLConnection` (which only ever asks for this app's releases).
/// Java answers "status call", or "!" and why it failed.
fn web_get(host: &str, path: &str) -> Result<(u32, Box<dyn std::io::Read>), String> {
    let url = format!("https://{host}{path}");
    let answer = call_for_text("webOpen", Some(&url)).ok_or("Java did not answer")?;
    if let Some(why) = answer.strip_prefix('!') {
        return Err(why.to_string());
    }
    let numbers = answer
        .split_once(' ')
        .and_then(|(status, call)| Some((status.parse().ok()?, call.parse().ok()?)));
    let (status, call) = numbers.ok_or("no status in the reply")?;
    let reply = WebReply {
        call,
        piece: Vec::new(),
        at: 0,
    };
    Ok((status, Box::new(reply)))
}

/// Installs a downloaded update over the app; Android asks the user first.
/// When it is not installed, the reason arrives in [`install_answer`].
pub fn install_update(apk: &std::path::Path) -> bool {
    call_with_text("installUpdate", &apk.to_string_lossy())
}

/// The update was not installed: `cancelled` or `failed`.
pub fn install_answer(answer: String) {
    log::warn!("update not installed: {answer}");
    let _ = slint::invoke_from_event_loop(move || {
        let ui = window();
        if let Some(ui) = ui {
            crate::updates::not_installed(&ui, answer == "cancelled");
        }
    });
}

/// Opens a web page in the phone's browser.
pub fn open_page(url: &str) -> bool {
    url.starts_with("https://") && call_with_text("openPage", url)
}

/// Opens a link the user pressed in a file, in the phone's browser or mail
/// program.
pub fn open_link(address: &str) -> bool {
    let low = address.to_lowercase();
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|k| low.starts_with(k))
        && call_with_text("openPage", address)
}

/// Shows Android's print dialog for a PDF.
pub fn print(pdf: &std::path::Path) -> bool {
    call_with_text("printPdf", &pdf.to_string_lossy())
}

/// The pictures on the clipboard, copied into the app's folder.
pub fn paste_pictures() -> Vec<PathBuf> {
    call_for_text("pastePictures", None)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// The text on the clipboard.
pub fn clipboard_text() -> Option<String> {
    call_for_text("clipboardText", None).filter(|t| !t.is_empty())
}

/// The text on the clipboard with its looks, as HTML.
pub fn clipboard_html() -> Option<String> {
    call_for_text("clipboardHtml", None).filter(|t| !t.is_empty())
}

/// Puts text on the clipboard.
pub fn copy_text(text: &str) -> bool {
    call_with_text("copyText", text)
}

/// Opens the screen keyboard for the field that has the focus.
pub fn show_keyboard() {
    with_activity(|env, activity| {
        env.call_method(activity, jni_str!("showKeyboard"), jni_sig!("()V"), &[])?;
        Ok(())
    });
}

/// Sends a file to another app through the share sheet.
pub fn share(path: &std::path::Path) -> bool {
    call_with_text("shareFile", &path.to_string_lossy())
}

/// Whether the app may use the microphone. The first time the system asks
/// the person, and this is not yet so.
pub fn microphone_allowed() -> bool {
    call_for_text("microphoneAllowed", None).as_deref() == Some("yes")
}

/// Starts the camera preview; frames arrive in [`frame`].
pub fn camera_start() -> bool {
    call_with_text("cameraStart", "")
}

/// Stops the camera.
pub fn camera_stop() {
    call_with_text("cameraStop", "");
}

/// Takes a full-size photo; it arrives in [`photo`].
pub fn camera_capture() -> bool {
    call_with_text("cameraCapture", "")
}

/// A preview frame from the camera (RGBA, upright).
pub fn frame(rgba: Vec<u8>, width: u32, height: u32) {
    static FIRST: std::sync::Once = std::sync::Once::new();
    FIRST.call_once(|| log::info!("first camera frame reached Rust: {width}x{height}"));
    // The camera's thread gives no next frame before this one is done, so
    // a slow phone shows fewer frames and stays smooth.
    let Some((frame, outline)) = crate::scan::look_at_frame(&rgba, width, height) else {
        return;
    };
    let _ = slint::invoke_from_event_loop(move || {
        let ui = window();
        if let Some(ui) = ui {
            crate::scan::camera_frame(&ui, frame, outline);
        }
    });
}

/// A photo taken with [`camera_capture`], saved at `path` (or a message
/// when it failed, starting with `!`).
pub fn photo(path: String) {
    let _ = slint::invoke_from_event_loop(move || {
        let ui = window();
        if let Some(ui) = ui {
            crate::scan::camera_photo(&ui, path);
        }
    });
}
