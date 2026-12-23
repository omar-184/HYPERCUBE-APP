//! Updates on the Home screen: the check for a newer version (on unless
//! switched off in Settings, run once each time the app opens, in the
//! background, and quiet when it fails), and updating from inside the app.
//!
//! Nothing is downloaded until the user presses Update. Then the note on
//! Home shows the download, and one more press installs it: on Windows the
//! app closes, the installer runs and the app opens again; on Android the
//! system replaces the app. Files with unsaved changes are asked about
//! first, as when closing the window.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hc_platform::update::{self, DownloadError, Outcome, Release};
use slint::{ComponentHandle, SharedString};

use crate::ui::{AppWindow, UpdateBridge};
use crate::{save_settings, with_state};

/// What the note on Home is about: the newer release found, and the update
/// on its way.
#[derive(Default)]
struct Update {
    release: Option<Release>,
    /// Set to stop the download that is running.
    stop: Option<Arc<AtomicBool>>,
    /// The downloaded, checked file.
    ready: Option<PathBuf>,
    /// The user pressed install and is being asked about unsaved files.
    asked: bool,
}

thread_local! {
    static UPDATE: RefCell<Update> = RefCell::default();
}

fn with_update<R>(f: impl FnOnce(&mut Update) -> R) -> R {
    UPDATE.with(|u| f(&mut u.borrow_mut()))
}

/// Where updates are downloaded to: a folder only they use.
fn folder() -> PathBuf {
    // on Android the temporary folder is the app's own cache
    #[cfg(target_os = "android")]
    let cache = None;
    #[cfg(not(target_os = "android"))]
    let cache = dirs::cache_dir();
    hc_ui::leftovers::updates(cache)
}

/// The downloaded updates, unless one is on its way or waits for its
/// installation.
pub fn leftover() -> Option<PathBuf> {
    with_update(|u| u.stop.is_none() && u.ready.is_none()).then(folder)
}

/// Shows the switch, wires it, and starts the check when it is on.
pub fn wire(ui: &AppWindow) {
    let bridge = ui.global::<UpdateBridge>();
    let on = with_state(|s| s.settings.check_updates);
    bridge.set_check(on);
    bridge.set_available(update::available());
    let w = ui.as_weak();
    bridge.on_set_check(move |on| {
        let ui = w.unwrap();
        with_state(|s| s.settings.check_updates = on);
        save_settings();
        let bridge = ui.global::<UpdateBridge>();
        bridge.set_check(on);
        if !on {
            stop();
            bridge.set_newer(SharedString::new());
        }
    });
    bridge.on_open_page(|| {
        let Some(page) = with_update(|u| u.release.as_ref().map(|r| r.page.clone())) else {
            return;
        };
        #[cfg(target_os = "android")]
        if !crate::android::open_page(&page) {
            eprintln!("could not open {page}");
        }
        #[cfg(not(target_os = "android"))]
        if let Err(e) = update::open_page(&page) {
            eprintln!("could not open {page}: {e}");
        }
    });
    let w = ui.as_weak();
    bridge.on_download(move || download(&w.unwrap()));
    bridge.on_stop(stop);
    let w = ui.as_weak();
    bridge.on_install(move || ask_to_install(&w.unwrap()));
    match update::last_outcome() {
        Some(Outcome::Cancelled) => bridge.set_problem("cancelled".into()),
        Some(Outcome::Failed(code)) => {
            eprintln!("Windows Installer failed: error {code}");
            bridge.set_problem("install".into());
        }
        Some(Outcome::Done) | None => {}
    }
    if on && update::available() {
        start(ui);
    }
}

fn start(ui: &AppWindow) {
    let w = ui.as_weak();
    let spawned = std::thread::Builder::new()
        .name("update check".into())
        .spawn(move || {
            let release = match update::newer() {
                Ok(Some(release)) => release,
                Ok(None) => {
                    // up to date: an update downloaded earlier is used up
                    update::tidy(&folder());
                    return;
                }
                // no connection or not on this system: say nothing
                Err(e) => {
                    eprintln!("{e}");
                    return;
                }
            };
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade() {
                    offer(&ui, release);
                }
            });
        });
    if let Err(e) = spawned {
        eprintln!("could not start the update check: {e}");
    }
}

/// Says on Home that `release` is out.
fn offer(ui: &AppWindow, release: Release) {
    let bridge = ui.global::<UpdateBridge>();
    if !bridge.get_check() {
        return;
    }
    bridge.set_can_update(update::can_install() && release.file_for_this_system().is_some());
    bridge.set_newer(release.version.as_str().into());
    with_update(|u| u.release = Some(release));
}

/// Stops a running download.
fn stop() {
    if let Some(stop) = with_update(|u| u.stop.take()) {
        stop.store(true, Ordering::Relaxed);
    }
}

/// Downloads the update in the background, showing how far it is.
fn download(ui: &AppWindow) {
    let file = with_update(|u| {
        if u.stop.is_some() {
            return None; // one is running
        }
        u.release.as_ref()?.file_for_this_system().cloned()
    });
    let Some(file) = file else { return };
    let bridge = ui.global::<UpdateBridge>();
    bridge.set_problem(SharedString::new());
    bridge.set_percent(0);
    bridge.set_stage("downloading".into());
    let stop = Arc::new(AtomicBool::new(false));
    with_update(|u| u.stop = Some(stop.clone()));
    let w = ui.as_weak();
    let spawned = std::thread::Builder::new()
        .name("update download".into())
        .spawn(move || {
            let mut shown = 0;
            let result = update::download(&file, &folder(), &mut |done| {
                let percent = (done * 100 / file.size.max(1)) as i32;
                if percent != shown {
                    shown = percent;
                    let w = w.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = w.upgrade() {
                            ui.global::<UpdateBridge>().set_percent(percent);
                        }
                    });
                }
                !stop.load(Ordering::Relaxed)
            });
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade() {
                    downloaded(&ui, result);
                }
            });
        });
    if let Err(e) = spawned {
        eprintln!("could not start the download: {e}");
        with_update(|u| u.stop = None);
        bridge.set_stage(SharedString::new());
        bridge.set_problem("download".into());
    }
}

fn downloaded(ui: &AppWindow, result: Result<PathBuf, DownloadError>) {
    let bridge = ui.global::<UpdateBridge>();
    with_update(|u| u.stop = None);
    match result {
        Ok(file) => {
            with_update(|u| u.ready = Some(file));
            bridge.set_stage("ready".into());
        }
        Err(e) => {
            bridge.set_stage(SharedString::new());
            if e != DownloadError::Cancelled {
                eprintln!("{e}");
                bridge.set_problem("download".into());
            }
        }
    }
}

/// Installs the downloaded update, asking first when files have unsaved
/// changes (the app closes for it).
fn ask_to_install(ui: &AppWindow) {
    if with_update(|u| u.ready.is_none()) {
        return;
    }
    if crate::tabs::ask_before_closing(ui) {
        with_update(|u| u.asked = true);
    } else {
        install(ui);
    }
}

/// The answer to the question about unsaved files. Gives whether it was
/// asked for an update (and so has been dealt with).
pub fn closing_answered(ui: &AppWindow, close: bool) -> bool {
    let asked = with_update(|u| std::mem::take(&mut u.asked));
    if asked && close {
        install(ui);
    }
    asked
}

/// Hands the update to the system.
fn install(ui: &AppWindow) {
    let Some(file) = with_update(|u| u.ready.clone()) else {
        return;
    };
    let bridge = ui.global::<UpdateBridge>();
    bridge.set_problem(SharedString::new());
    #[cfg(target_os = "android")]
    {
        // Android closes the app when it replaces it; if it does not, the
        // answer arrives in `not_installed`.
        bridge.set_stage("installing".into());
        if !crate::android::install_update(&file) {
            not_installed(ui, false);
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        let app = std::env::current_exe().ok();
        let sum = with_update(|u| {
            let file = u.release.as_ref()?.file_for_this_system()?;
            Some(file.sha256.clone())
        })
        .unwrap_or_default();
        match update::start_install(&file, &sum, &folder(), app.as_deref()) {
            Ok(()) => {
                bridge.set_stage("installing".into());
                crate::tabs::close_window(ui);
            }
            Err(e) => {
                eprintln!("could not start the update: {e}");
                bridge.set_problem("install".into());
            }
        }
    }
}

/// Android did not install the update: the user said no, or it failed.
#[cfg(target_os = "android")]
pub fn not_installed(ui: &AppWindow, cancelled: bool) {
    let bridge = ui.global::<UpdateBridge>();
    bridge.set_stage("ready".into());
    let problem = if cancelled { "cancelled" } else { "install" };
    bridge.set_problem(problem.into());
}

/// The emulator check: installs the file at `path` as if it had just been
/// downloaded.
#[cfg(target_os = "android")]
pub fn test_install(ui: &AppWindow, path: PathBuf) {
    with_update(|u| u.ready = Some(path));
    ask_to_install(ui);
}
