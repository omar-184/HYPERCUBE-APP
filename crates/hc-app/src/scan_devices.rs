//! The Scan screen's computer camera (webcam) and flatbed or sheet-feeder
//! scanner, on Windows. Phones use their own camera through
//! [`crate::android`]; both end in the same preview and pages.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use hc_platform::camera::{Camera, CameraError};
use hc_platform::scanner::{self, ScanSettings, ScannerError, ScannerInfo, Source};
use hc_ui::Language;
use slint::{ComponentHandle, Image, ModelRc, Rgb8Pixel, SharedPixelBuffer, SharedString};

use crate::language;
use crate::ui::{AppWindow, ScanBridge};

/// The running webcam, if any.
static CAMERA: Mutex<Option<Camera>> = Mutex::new(None);
/// The scanners last listed, in the order shown.
static SCANNERS: Mutex<Vec<ScannerInfo>> = Mutex::new(Vec::new());

/// Long side of the preview shown while the camera runs.
const LIVE: u32 = 960;

/// The camera's problems in the words of the camera code the phone uses
/// (`denied`, `none`, `busy` or a reason).
fn code(e: &CameraError) -> String {
    match e {
        CameraError::Denied => "denied".into(),
        CameraError::NoCamera | CameraError::NotHere => "none".into(),
        CameraError::Busy => "busy".into(),
        CameraError::Failed(why) => why.clone(),
    }
}

/// Starts the webcam; its pictures appear on the Scan screen with the
/// page outline.
pub(crate) fn camera_open(ui: &AppWindow) {
    let b = ui.global::<ScanBridge>();
    b.set_camera_outline("".into());
    b.set_camera_frame(Image::default());
    b.set_camera_busy(true);
    b.set_camera_on(true);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        // One picture at a time on its way to the screen; others are
        // skipped so the preview never lags behind.
        let pending = Arc::new(AtomicBool::new(false));
        let w = weak.clone();
        let opened = Camera::open("", move |img| {
            if pending.swap(true, Ordering::SeqCst) {
                return;
            }
            let small = crate::scan::shrink(&img, LIVE);
            let outline = crate::scan::outline(&small);
            let (sw, sh) = small.dimensions();
            let buf = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(small.as_raw(), sw, sh);
            let pending = pending.clone();
            let _ = w.upgrade_in_event_loop(move |ui| {
                pending.store(false, Ordering::SeqCst);
                let b = ui.global::<ScanBridge>();
                if b.get_camera_on() {
                    b.set_camera_outline(outline.into());
                    b.set_camera_frame(Image::from_rgb8(buf));
                }
            });
        });
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let b = ui.global::<ScanBridge>();
            b.set_camera_busy(false);
            match opened {
                // Closed while it was starting: stop it again.
                Ok(cam) if !b.get_camera_on() => drop_later(cam),
                Ok(cam) => {
                    if let Ok(mut c) = CAMERA.lock() {
                        *c = Some(cam);
                    }
                }
                Err(e) => crate::scan::camera_photo(&ui, format!("!{}", code(&e))),
            }
        });
    });
}

/// Stops a camera on another thread (stopping waits for the camera).
fn drop_later(cam: Camera) {
    std::thread::spawn(move || drop(cam));
}

/// Stops the webcam.
pub(crate) fn camera_close() {
    if let Some(cam) = CAMERA.lock().ok().and_then(|mut c| c.take()) {
        drop_later(cam);
    }
}

/// Keeps the newest full-size picture as a page.
pub(crate) fn camera_shoot(ui: &AppWindow) {
    let latest = CAMERA
        .lock()
        .ok()
        .and_then(|c| c.as_ref().and_then(|c| c.latest()));
    let Some(img) = latest else { return };
    ui.global::<ScanBridge>().set_camera_busy(true);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let saved = crate::scan::work_dir().and_then(|dir| {
            let file = crate::scan::unused(&dir.join("Camera.jpg"));
            img.save(&file).map_err(|e| e.to_string())?;
            Ok(file)
        });
        let _ = weak.upgrade_in_event_loop(move |ui| match saved {
            Ok(file) => crate::scan::camera_photo(&ui, file.display().to_string()),
            Err(e) => crate::scan::camera_photo(&ui, format!("!{e}")),
        });
    });
}

fn scanner_problem(e: &ScannerError, lang: Language) -> String {
    match (e, lang) {
        (ScannerError::NoScanner(_), Language::English) => {
            "No scanner is connected. Connect one, switch it on, and try again.".into()
        }
        (ScannerError::NoScanner(_), Language::Arabic) => {
            "لا توجد ماسحة ضوئية متصلة. صِلها وشغّلها ثم حاول مرة أخرى.".into()
        }
        (ScannerError::NoSource, Language::English) => {
            "This scanner has no sheet feeder. Untick “Every sheet in the feeder”.".into()
        }
        (ScannerError::NoSource, Language::Arabic) => {
            "لا تحتوي هذه الماسحة على وحدة تغذية للأوراق. ألغِ اختيار «كل الأوراق في وحدة التغذية»."
                .into()
        }
        (e, Language::English) => {
            let e = e.to_string();
            let mut c = e.chars();
            match c.next() {
                Some(first) => format!("{}{}.", first.to_uppercase(), c.as_str()),
                None => e,
            }
        }
        (e, Language::Arabic) => format!("تعذر المسح: {e}"),
    }
}

/// Opens the scanner sheet and lists the scanners Windows knows.
pub(crate) fn scanner_open(ui: &AppWindow) {
    let b = ui.global::<ScanBridge>();
    b.set_scanner_open(true);
    b.set_scanner_busy(true);
    b.set_scanner_note(match language() {
        Language::English => "Looking for scanners…".into(),
        Language::Arabic => "جارٍ البحث عن الماسحات الضوئية…".into(),
    });
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let found = scanner::scanners();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let b = ui.global::<ScanBridge>();
            b.set_scanner_busy(false);
            let (list, note) = match found {
                Ok(list) if list.is_empty() => (
                    list,
                    scanner_problem(&ScannerError::NoScanner(String::new()), language()),
                ),
                Ok(list) => (list, String::new()),
                Err(e) => (Vec::new(), scanner_problem(&e, language())),
            };
            b.set_scanner_note(note.into());
            let names: Vec<SharedString> = list.iter().map(|s| s.name.as_str().into()).collect();
            b.set_scanners(ModelRc::from(names.as_slice()));
            if b.get_scanner_pick() < 0 || b.get_scanner_pick() as usize >= list.len() {
                b.set_scanner_pick(0);
            }
            if let Ok(mut s) = SCANNERS.lock() {
                *s = list;
            }
        });
    });
}

/// Scans with the chosen scanner; the pages are added as flat pages.
pub(crate) fn scanner_go(ui: &AppWindow) {
    let b = ui.global::<ScanBridge>();
    let pick = b.get_scanner_pick().max(0) as usize;
    let Some(chosen) = SCANNERS.lock().ok().and_then(|s| s.get(pick).cloned()) else {
        return;
    };
    let settings = ScanSettings {
        source: if b.get_scanner_feeder() {
            Source::Feeder
        } else {
            Source::Glass
        },
        grey: b.get_scanner_grey(),
        dpi: 300,
    };
    b.set_scanner_busy(true);
    b.set_scanner_note(match language() {
        Language::English => "Scanning…".into(),
        Language::Arabic => "جارٍ المسح…".into(),
    });
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        // The pages are copied out of the scan's own folder, which goes
        // away with it.
        let kept = scanner::scan(&chosen.id, &settings)
            .map_err(|e| scanner_problem(&e, language()))
            .and_then(|scan| {
                let dir = crate::scan::work_dir()?;
                let mut out = Vec::new();
                for p in &scan.pages {
                    let ext = p
                        .extension()
                        .map(|e| e.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "png".into());
                    let file = crate::scan::unused(&dir.join(format!("Scanned.{ext}")));
                    std::fs::copy(p, &file).map_err(|e| e.to_string())?;
                    out.push(file);
                }
                Ok(out)
            });
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let b = ui.global::<ScanBridge>();
            b.set_scanner_busy(false);
            match kept {
                Ok(files) if files.is_empty() => b.set_scanner_note(match language() {
                    Language::English => "The scanner gave no pages. Is there paper in it?".into(),
                    Language::Arabic => "لم تُرجع الماسحة أي صفحة. هل يوجد ورق فيها؟".into(),
                }),
                Ok(files) => {
                    b.set_scanner_note("".into());
                    b.set_scanner_open(false);
                    crate::scan::add_kept(&ui, files);
                }
                Err(e) => b.set_scanner_note(crate::errors::told(e)),
            }
        });
    });
}
