//! The Scan screen: photos of pages become flat, clean pages, then one PDF
//! (searchable by default) or a set of pictures.
//!
//! Work on the screen uses a copy of each photo no longer than
//! [`PREVIEW`] pixels, so dragging corners and trying looks stays quick;
//! saving goes back to the full photos. Corners are kept in the full
//! photo's pixels.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use hc_imaging::{Filter, Page, Quad, Settings, export};
use hc_pdf::scan::{ScanPage, ScanPicture, scan_pdf};
use hc_ui::Language;
use hc_ui::scan::{ScanSession, filter_label};
use image::{RgbImage, imageops};
use slint::{ComponentHandle, Image, Model, ModelRc, Rgb8Pixel, SharedPixelBuffer, VecModel};

use crate::language;
use crate::ui::{AppWindow, ScanBridge, ScanLook, ScanThumb};

/// Long side of the working copy of a photo.
const PREVIEW: u32 = 1600;
/// Long side of the page strip's pictures and the looks row.
const THUMB: u32 = 360;

/// A photo's working copy and the full photo's size.
#[derive(Clone)]
struct Preview {
    picture: Arc<RgbImage>,
    full: (u32, u32),
}

impl Preview {
    /// Full-photo pixels per working-copy pixel.
    fn scale(&self) -> f32 {
        self.full.0 as f32 / self.picture.width() as f32
    }
}

struct Scan {
    session: ScanSession,
    previews: HashMap<PathBuf, Preview>,
    thumbs: Rc<VecModel<ScanThumb>>,
    /// Bumped on every change to the page shown; late results are dropped.
    generation: u64,
    /// Size of the result shown, in working-copy pixels, and where the
    /// photo's points are on it.
    shown: ((u32, u32), hc_imaging::Place),
}

thread_local! {
    static SCAN: RefCell<Option<Scan>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Scan) -> R) -> R {
    SCAN.with(|s| {
        let mut s = s.borrow_mut();
        let scan = s.get_or_insert_with(|| Scan {
            session: ScanSession::new(),
            previews: HashMap::new(),
            thumbs: Rc::new(VecModel::default()),
            generation: 0,
            shown: Default::default(),
        });
        f(scan)
    })
}

fn rgb_image(img: &RgbImage) -> Image {
    let buf =
        SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(img.as_raw(), img.width(), img.height());
    Image::from_rgb8(buf)
}

fn buffer(img: &RgbImage) -> SharedPixelBuffer<Rgb8Pixel> {
    SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(img.as_raw(), img.width(), img.height())
}

pub(crate) fn shrink(img: &RgbImage, long: u32) -> RgbImage {
    let (w, h) = img.dimensions();
    if w.max(h) <= long {
        return img.clone();
    }
    let k = long as f32 / w.max(h) as f32;
    imageops::resize(
        img,
        ((w as f32 * k).round() as u32).max(1),
        ((h as f32 * k).round() as u32).max(1),
        imageops::FilterType::Triangle,
    )
}

fn page_rgb(page: &Page) -> RgbImage {
    page.to_dynamic().to_rgb8()
}

fn scaled(shapes: &[hc_imaging::Shape], k: f32) -> Vec<hc_imaging::Shape> {
    shapes
        .iter()
        .map(|s| s.iter().map(|p| p.map(|v| v * k)).collect())
        .collect()
}

/// The settings for the working copy: corners and erased areas scaled.
fn for_preview(s: &Settings, p: &Preview) -> Settings {
    let k = 1.0 / p.scale();
    Settings {
        corners: s.corners.map(|q| Quad(q.0.map(|c| [c[0] * k, c[1] * k]))),
        erase: scaled(&s.erase, k),
        ..s.clone()
    }
}

fn load(path: &Path) -> Result<Preview, String> {
    let full = hc_imaging::open(path).map_err(|e| e.to_string())?;
    Ok(Preview {
        full: full.dimensions(),
        picture: Arc::new(shrink(&full, PREVIEW)),
    })
}

/// Shows the Scan screen, with what this device can do.
fn enter(ui: &AppWindow) {
    let b = ui.global::<ScanBridge>();
    b.set_open(true);
    b.set_thumbs(ModelRc::from(with(|s| s.thumbs.clone())));
    b.set_can_screenshot(hc_platform::screenshot::available());
    b.set_has_camera(cfg!(target_os = "android") || hc_platform::camera::available());
    b.set_can_scan(hc_platform::scanner::available());
    b.set_can_handwriting(hc_imaging::marks::can_remove_handwriting());
    b.set_paste_button(cfg!(target_os = "android"));
    b.set_status("".into());
}

/// Forgets the pages on the Scan screen, so nothing of one patient is left
/// for the next, and deletes the pictures the app made for them (never a
/// person's own photos).
fn clear(ui: &AppWindow) {
    let (files, thumbs) = with(|s| {
        s.previews.clear();
        // Late results of the old pages are dropped.
        s.generation += 1;
        s.shown = Default::default();
        s.thumbs = Rc::new(VecModel::default());
        (s.session.clear(), s.thumbs.clone())
    });
    crate::scratch::forget(&files);
    let b = ui.global::<ScanBridge>();
    b.set_thumbs(ModelRc::from(thumbs));
    b.set_looks(ModelRc::new(VecModel::from(Vec::<ScanLook>::new())));
    show(ui);
}

/// Runs `go` on an empty Scan screen, or on the pages left from before if
/// the person wants to go on with them.
fn with_old_pages_settled(ui: &AppWindow, go: impl FnOnce(&AppWindow) + 'static) {
    let left = with(|s| {
        if s.session.has_unsaved() {
            s.session.pages().len()
        } else {
            0
        }
    });
    if left == 0 {
        clear(ui);
        go(ui);
        return;
    }
    let lang = language();
    let (title, text, answers) = match lang {
        Language::English => (
            "Continue the last scan?",
            format!("It has {left} page(s) that were not saved. A new scan deletes them."),
            ["New scan", "Continue"],
        ),
        Language::Arabic => (
            "متابعة المسح السابق؟",
            format!("فيه صفحات لم تُحفظ، عددها {left}. المسح الجديد يحذفها."),
            ["مسح جديد", "متابعة"],
        ),
    };
    // Back gives no answer: neither mixed nor deleted.
    let answers = [
        match lang {
            Language::English => "Cancel",
            Language::Arabic => "إلغاء",
        },
        answers[0],
        answers[1],
    ];
    crate::ask::ask(ui, title, &text, &answers, move |ui, answer| match answer {
        1 => {
            clear(ui);
            go(ui);
        }
        2 => go(ui),
        _ => {}
    });
}

/// Opens the Scan screen; called from Home.
fn start(ui: &AppWindow) {
    with_old_pages_settled(ui, |ui| {
        enter(ui);
        if with(|s| s.session.pages().is_empty()) {
            add(ui);
        } else {
            show(ui);
        }
    });
}

/// Opens the Scan screen with these photos (from the command line, a drop
/// or another app).
pub(crate) fn open_with(ui: &AppWindow, photos: Vec<PathBuf>) {
    with_old_pages_settled(ui, |ui| {
        enter(ui);
        add_paths(ui, photos);
    });
}

fn add(ui: &AppWindow) {
    let lang = language();
    let w = ui.as_weak();
    crate::dialog::FileDialog::new()
        .set_title(match lang {
            Language::English => "Add photos of pages",
            Language::Arabic => "إضافة صور الصفحات",
        })
        .add_filter(
            match lang {
                Language::English => "Pictures and PDF",
                Language::Arabic => "الصور و PDF",
            },
            &["jpg", "jpeg", "png", "webp", "tif", "tiff", "bmp", "pdf"],
        )
        .pick_files(move |paths| {
            if let Some(ui) = w.upgrade() {
                add_picked(&ui, paths);
            }
        });
}

fn add_picked(ui: &AppWindow, paths: Vec<PathBuf>) {
    let (pdfs, pictures): (Vec<PathBuf>, Vec<PathBuf>) = paths
        .into_iter()
        .partition(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")));
    let (pictures, other): (Vec<PathBuf>, Vec<PathBuf>) = pictures
        .into_iter()
        .partition(|p| hc_ui::scan::is_picture(p));
    add_paths(ui, pictures);
    if let Some(other) = other.first() {
        ui.global::<ScanBridge>()
            .set_status(crate::files::cannot_open(other).into());
    }
    for pdf in pdfs {
        add_pdf(ui, pdf);
    }
}

/// Opens the camera: the phone's or tablet's, or the computer's webcam.
fn camera_open(ui: &AppWindow) {
    #[cfg(target_os = "android")]
    {
        let b = ui.global::<ScanBridge>();
        b.set_camera_outline("".into());
        b.set_camera_busy(false);
        b.set_camera_on(crate::android::camera_start());
    }
    #[cfg(not(target_os = "android"))]
    crate::scan_devices::camera_open(ui);
}

fn camera_close(ui: &AppWindow) {
    #[cfg(target_os = "android")]
    crate::android::camera_stop();
    #[cfg(not(target_os = "android"))]
    crate::scan_devices::camera_close();
    ui.global::<ScanBridge>().set_camera_on(false);
}

fn camera_shoot(ui: &AppWindow) {
    let b = ui.global::<ScanBridge>();
    if b.get_camera_on() && !b.get_camera_busy() {
        #[cfg(target_os = "android")]
        b.set_camera_busy(crate::android::camera_capture());
        #[cfg(not(target_os = "android"))]
        crate::scan_devices::camera_shoot(ui);
    }
}

/// The page outline for a camera frame, as path commands on a 1000 by
/// 1000 box; empty when no page is found.
pub(crate) fn outline(frame: &RgbImage) -> String {
    let (w, h) = frame.dimensions();
    let Some(q) = hc_imaging::edges::find_page(frame) else {
        return String::new();
    };
    let p = |i: usize| {
        let [x, y] = q.0[i];
        format!(
            "{:.0} {:.0}",
            x / w.max(1) as f32 * 1000.0,
            y / h.max(1) as f32 * 1000.0
        )
    };
    format!("M {} L {} L {} L {} Z", p(0), p(1), p(2), p(3))
}

/// A preview frame from the camera (RGBA) made ready to show: its picture
/// and the page outline. Finding the page takes a while on a slow phone, so
/// this is for the camera's thread, not the interface's.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn look_at_frame(
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Option<(SharedPixelBuffer<Rgb8Pixel>, String)> {
    if rgba.len() != width as usize * height as usize * 4 {
        return None;
    }
    let rgb: Vec<u8> = (rgba.chunks_exact(4))
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let rgb = RgbImage::from_raw(width, height, rgb)?;
    let buf = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(rgb.as_raw(), width, height);
    Some((buf, outline(&rgb)))
}

/// Shows a frame [`look_at_frame`] made ready.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn camera_frame(ui: &AppWindow, frame: SharedPixelBuffer<Rgb8Pixel>, outline: String) {
    let b = ui.global::<ScanBridge>();
    if b.get_camera_on() {
        b.set_camera_outline(outline.into());
        b.set_camera_frame(Image::from_rgb8(frame));
    }
}

/// A photo the camera took (its path, or a message starting with `!`):
/// added as a page; the camera stays open for the next one.
pub(crate) fn camera_photo(ui: &AppWindow, path: String) {
    let b = ui.global::<ScanBridge>();
    b.set_camera_busy(false);
    match path.strip_prefix('!') {
        Some(why) => {
            if why == "denied" || why == "none" || why == "busy" {
                b.set_camera_on(false);
            }
            b.set_status(camera_problem(why, language()).into());
        }
        None => add_paths(ui, vec![PathBuf::from(path)]),
    }
}

/// What the camera's Java side reports (`denied`, `none` or a reason),
/// said plainly.
fn camera_problem(code: &str, lang: Language) -> String {
    match (code, lang) {
        ("denied", Language::English) if cfg!(target_os = "android") => {
            "Hypercube may not use the camera. Allow it in Android's settings for this app.".into()
        }
        ("denied", Language::Arabic) if cfg!(target_os = "android") => {
            "لا يُسمح لـ Hypercube باستخدام الكاميرا. اسمح بذلك من إعدادات أندرويد لهذا التطبيق."
                .into()
        }
        ("denied", Language::English) => {
            "Windows does not let apps use the camera. Turn on camera access in Settings, Privacy and security, Camera, including for desktop apps.".into()
        }
        ("denied", Language::Arabic) => {
            "لا يسمح ويندوز للتطبيقات باستخدام الكاميرا. شغّل الوصول إلى الكاميرا من الإعدادات، الخصوصية والأمان، الكاميرا، بما في ذلك تطبيقات سطح المكتب."
                .into()
        }
        ("busy", Language::English) => {
            "Another app is using the camera. Close it and try again.".into()
        }
        ("busy", Language::Arabic) => {
            "يستخدم تطبيق آخر الكاميرا. أغلقه ثم حاول مرة أخرى.".into()
        }
        ("none", Language::English) => "This device has no camera Hypercube can use.".into(),
        ("none", Language::Arabic) => {
            "لا توجد كاميرا يمكن لـ Hypercube استخدامها في هذا الجهاز.".into()
        }
        (why, Language::English) => format!("The photo could not be taken: {why}"),
        (why, Language::Arabic) => format!("تعذر التقاط الصورة: {why}"),
    }
}

/// A folder for pictures the Scan screen makes (screenshots, pasted
/// pictures, PDF pages).
pub(crate) fn work_dir() -> Result<PathBuf, String> {
    crate::scratch::dir("scan")
}

/// Draws each page of a PDF at 200 dots per inch, as a picture.
pub(crate) fn pdf_pages(pdf: &Path, dir: &Path) -> Result<Vec<PathBuf>, String> {
    let doc = hc_pdf::Document::open(pdf).map_err(|e| e.to_string())?;
    let stem = pdf
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut out = Vec::new();
    for page in 1..=doc.page_count() {
        let size = doc.page_size(page).map_err(|e| e.to_string())?;
        let width = (size.width / 72.0 * 200.0).round().clamp(16.0, 4000.0) as u32;
        let bmp = doc.render(page, width).map_err(|e| e.to_string())?;
        let file = unused(&dir.join(format!("{stem} {page:02}.png")));
        bmp.save_png(&file).map_err(|e| e.to_string())?;
        out.push(file);
    }
    Ok(out)
}

/// Adds the pages of a PDF as flat pages (levelled, not flattened).
fn add_pdf(ui: &AppWindow, pdf: PathBuf) {
    let weak = ui.as_weak();
    ui.global::<ScanBridge>().set_working(true);
    std::thread::spawn(move || {
        let pages = work_dir().and_then(|dir| pdf_pages(&pdf, &dir));
        let _ = weak.upgrade_in_event_loop(move |ui| match pages {
            Ok(files) => add_kept(&ui, files),
            Err(e) => ui.global::<ScanBridge>().set_status(crate::errors::told(e)),
        });
    });
}

/// Adds pictures that are already flat pages.
pub(crate) fn add_kept(ui: &AppWindow, files: Vec<PathBuf>) {
    let jobs: Vec<(usize, PathBuf, Settings)> = with(|s| {
        let range = s.session.add_flat(files);
        range
            .map(|i| {
                s.thumbs.push(ScanThumb {
                    picture: Image::default(),
                    ready: false,
                });
                (
                    i,
                    s.session.pages()[i].path.clone(),
                    s.session.pages()[i].settings.clone(),
                )
            })
            .collect()
    });
    show(ui);
    load_in_background(ui, jobs);
}

/// Adds the picture on the clipboard (or picture files copied there).
fn paste(ui: &AppWindow) {
    let lang = language();
    #[cfg(target_os = "android")]
    let got: Result<Vec<PathBuf>, String> = {
        let files = crate::android::paste_pictures();
        if files.is_empty() {
            Err(match lang {
                Language::English => "There is no picture to paste.".into(),
                Language::Arabic => "لا توجد صورة للصق.".into(),
            })
        } else {
            Ok(files)
        }
    };
    #[cfg(not(target_os = "android"))]
    let got = (|| {
        let mut clip = arboard::Clipboard::new().map_err(|e| e.to_string())?;
        if let Ok(files) = clip.get().file_list() {
            let files: Vec<PathBuf> = files
                .into_iter()
                .filter(|f| hc_ui::scan::is_picture(f))
                .collect();
            if !files.is_empty() {
                return Ok(files);
            }
        }
        let img = clip.get_image().map_err(|_| match lang {
            Language::English => "There is no picture to paste.".to_string(),
            Language::Arabic => "لا توجد صورة للصق.".to_string(),
        })?;
        let rgba =
            image::RgbaImage::from_raw(img.width as u32, img.height as u32, img.bytes.into_owned())
                .ok_or("The pasted picture could not be read.")?;
        let file = unused(&work_dir()?.join("Pasted.png"));
        image::DynamicImage::ImageRgba8(rgba)
            .to_rgb8()
            .save(&file)
            .map_err(|e| e.to_string())?;
        Ok::<_, String>(vec![file])
    })();
    match got {
        Ok(files) => add_paths(ui, files),
        Err(e) => ui.global::<ScanBridge>().set_status(crate::errors::told(e)),
    }
}

/// Hides the window, takes a screenshot of the screen, brings the window
/// back and adds the screenshot as a page (Crop picks an area of it).
fn screenshot(ui: &AppWindow) {
    ui.window().set_minimized(true);
    let weak = ui.as_weak();
    // Give the window time to get out of the way.
    slint::Timer::single_shot(std::time::Duration::from_millis(700), move || {
        let weak = weak.clone();
        std::thread::spawn(move || {
            let taken = hc_platform::screenshot::screen()
                .map_err(|e| e.to_string())
                .and_then(|img| {
                    let file = unused(&work_dir()?.join("Screenshot.png"));
                    img.save(&file).map_err(|e| e.to_string())?;
                    Ok(file)
                });
            let _ = weak.upgrade_in_event_loop(move |ui| {
                ui.window().set_minimized(false);
                match taken {
                    Ok(file) => {
                        let job = with(|s| {
                            let i = s.session.add_screenshot(file.clone());
                            s.thumbs.push(ScanThumb {
                                picture: Image::default(),
                                ready: false,
                            });
                            (i, file, s.session.pages()[i].settings.clone())
                        });
                        show(&ui);
                        load_in_background(&ui, vec![job]);
                    }
                    Err(e) => ui.global::<ScanBridge>().set_status(crate::errors::told(e)),
                }
            });
        });
    });
}

/// Adds photos and finds their pages in the background.
pub(crate) fn add_paths(ui: &AppWindow, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let added = with(|s| {
        let range = s.session.add(paths.clone());
        for _ in range.clone() {
            s.thumbs.push(ScanThumb {
                picture: Image::default(),
                ready: false,
            });
        }
        range
    });
    show(ui);
    let todo: Vec<(usize, PathBuf, Settings)> = with(|s| {
        added
            .map(|i| {
                (
                    i,
                    s.session.pages()[i].path.clone(),
                    s.session.pages()[i].settings.clone(),
                )
            })
            .collect()
    });
    load_in_background(ui, todo);
}

/// Opens photos, finds their pages and draws their strip pictures, off
/// the window's thread.
fn load_in_background(ui: &AppWindow, todo: Vec<(usize, PathBuf, Settings)>) {
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        for (i, path, settings) in todo {
            let done = load(&path).map(|p| {
                // Screenshots are kept whole; photos have their page found.
                let found = if ScanSession::is_kept_whole(&settings) {
                    None
                } else {
                    hc_imaging::find_page(&p.picture)
                };
                let k = p.scale();
                let corners = found.map(|q| Quad(q.0.map(|c| [c[0] * k, c[1] * k])));
                let mut s = settings.clone();
                s.corners = Some(corners.unwrap_or(Quad::whole(p.full.0, p.full.1)));
                let small = shrink(
                    &page_rgb(&hc_imaging::scan(&p.picture, &for_preview(&s, &p)).page),
                    THUMB,
                );
                (p, s.corners, buffer(&small))
            });
            let path = path.clone();
            let _ = weak.upgrade_in_event_loop(move |ui| loaded(&ui, i, path, done));
        }
    });
}

type Loaded = (Preview, Option<Quad>, SharedPixelBuffer<Rgb8Pixel>);

fn loaded(ui: &AppWindow, i: usize, path: PathBuf, done: Result<Loaded, String>) {
    match done {
        Ok((preview, corners, thumb)) => {
            let shown = with(|s| {
                // Not a page any more: the scan was cleared meanwhile.
                if !s.session.pages().iter().any(|p| p.path == path) {
                    return false;
                }
                s.previews.insert(path.clone(), preview);
                // The page may have moved since; find it by its photo.
                let at = s
                    .session
                    .pages()
                    .iter()
                    .position(|p| p.path == path && p.settings.corners.is_none());
                if let Some(at) = at {
                    if let Some(q) = corners {
                        s.session.set_found(at, q);
                    }
                    if at < s.thumbs.row_count() {
                        s.thumbs.set_row_data(
                            at,
                            ScanThumb {
                                picture: Image::from_rgb8(thumb),
                                ready: true,
                            },
                        );
                    }
                }
                s.session.current() == at
            });
            if shown {
                show(ui);
            }
        }
        Err(e) => {
            ui.global::<ScanBridge>().set_status(crate::errors::told(e));
            with(|s| {
                if let Some(at) = s.session.pages().iter().position(|p| p.path == path) {
                    s.session.drop_unreadable(at);
                    s.thumbs.remove(at);
                }
            });
            let _ = i;
            show(ui);
        }
    }
}

/// Puts the page shown on screen, and renders its result and looks in
/// the background.
fn show(ui: &AppWindow) {
    let lang = language();
    let b = ui.global::<ScanBridge>();
    let info = with(|s| {
        s.generation += 1;
        let current = s.session.current()?;
        let page = s.session.pages()[current].clone();
        let preview = s.previews.get(&page.path).cloned();
        Some((
            s.generation,
            current,
            page,
            preview,
            s.session.place(lang),
            s.session.cropping,
        ))
    });
    b.set_erasing(with(|s| s.session.erasing));
    b.set_can_undo(with(|s| s.session.can_undo()));
    b.set_can_redo(with(|s| s.session.can_redo()));
    let Some((generation, current, page, preview, place, cropping)) = info else {
        b.set_place("".into());
        b.set_cropping(false);
        b.set_result(Image::default());
        b.set_photo(Image::default());
        return;
    };
    b.set_current(current as i32);
    b.set_place(place.into());
    b.set_cropping(cropping);
    b.set_look(
        Filter::ALL
            .iter()
            .position(|f| *f == page.settings.filter)
            .unwrap_or(0) as i32,
    );
    b.set_ink(page.settings.remove_ink.is_some());
    b.set_faint(page.settings.remove_faint);
    b.set_handwriting(page.settings.remove_handwriting);
    b.set_erased(page.settings.erase.len() as i32);
    let Some(preview) = preview else {
        b.set_working(true);
        return;
    };
    b.set_photo(rgb_image(&preview.picture));
    let (fw, fh) = (preview.full.0 as f32, preview.full.1 as f32);
    let q = page
        .settings
        .corners
        .unwrap_or(Quad::whole(preview.full.0, preview.full.1));
    b.set_c0x(q.0[0][0] / fw);
    b.set_c0y(q.0[0][1] / fh);
    b.set_c1x(q.0[1][0] / fw);
    b.set_c1y(q.0[1][1] / fh);
    b.set_c2x(q.0[2][0] / fw);
    b.set_c2y(q.0[2][1] / fh);
    b.set_c3x(q.0[3][0] / fw);
    b.set_c3y(q.0[3][1] / fh);
    if cropping {
        b.set_working(false);
        return;
    }
    b.set_working(true);
    let weak = ui.as_weak();
    let settings = for_preview(&page.settings, &preview);
    std::thread::spawn(move || {
        let done = hc_imaging::scan(&preview.picture, &settings);
        let size = done.page.size();
        let curved = done.curved;
        let place = done.place.clone();
        let result = buffer(&page_rgb(&done.page));
        let thumb = buffer(&shrink(&page_rgb(&done.page), THUMB));
        // The looks: the flat page in each, small.
        let flat_settings = Settings {
            filter: Filter::Original,
            ..settings.clone()
        };
        let small = Preview {
            picture: Arc::new(shrink(&preview.picture, THUMB * 2)),
            full: preview.full,
        };
        let flat = hc_imaging::scan(
            &small.picture,
            &for_preview(&page_settings(&flat_settings, &preview), &small),
        );
        let flat = page_rgb(&flat.page);
        let looks: Vec<SharedPixelBuffer<Rgb8Pixel>> = Filter::ALL
            .iter()
            .map(|f| buffer(&shrink(&page_rgb(&f.apply(&flat)), THUMB / 2)))
            .collect();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if with(|s| s.generation) != generation {
                return;
            }
            let lang = language();
            let b = ui.global::<ScanBridge>();
            with(|s| s.shown = (size, place));
            b.set_result(Image::from_rgb8(result));
            b.set_curved(curved);
            b.set_working(false);
            let rows: Vec<ScanLook> = looks
                .into_iter()
                .zip(Filter::ALL)
                .map(|(p, f)| ScanLook {
                    picture: Image::from_rgb8(p),
                    label: filter_label(f, lang).into(),
                })
                .collect();
            b.set_looks(ModelRc::new(VecModel::from(rows)));
            with(|s| {
                if current < s.thumbs.row_count() {
                    s.thumbs.set_row_data(
                        current,
                        ScanThumb {
                            picture: Image::from_rgb8(thumb),
                            ready: true,
                        },
                    );
                }
            });
        });
    });
}

/// `s` (in working-copy pixels) back in full-photo pixels.
fn page_settings(s: &Settings, p: &Preview) -> Settings {
    let k = p.scale();
    Settings {
        corners: s.corners.map(|q| Quad(q.0.map(|c| [c[0] * k, c[1] * k]))),
        erase: scaled(&s.erase, k),
        ..s.clone()
    }
}

/// A box dragged on the page shown (shares of it) becomes paper.
fn erase_box(ui: &AppWindow, area: [f32; 4]) {
    let done = with(|s| {
        let i = s.session.current()?;
        let p = s.previews.get(&s.session.pages()[i].path)?;
        let ((w, h), place) = &s.shown;
        if *w == 0 || *h == 0 {
            return None;
        }
        let px = |v: f32, side: u32| v.clamp(0.0, 1.0) * side as f32;
        let area = [
            px(area[0], *w),
            px(area[1], *h),
            px(area[2], *w).max(1.0),
            px(area[3], *h).max(1.0),
        ];
        // Working-copy pixels, then the full photo's.
        let shape = scaled(&[place.shape_under(area)], p.scale()).remove(0);
        s.session.add_erase(shape);
        Some(())
    });
    if done.is_some() {
        show(ui);
    }
}

/// Reads the dragged corners back from the screen.
fn corners_moved(ui: &AppWindow) {
    let b = ui.global::<ScanBridge>();
    with(|s| {
        let Some(i) = s.session.current() else { return };
        let Some(p) = s.previews.get(&s.session.pages()[i].path) else {
            return;
        };
        let (fw, fh) = (p.full.0 as f32, p.full.1 as f32);
        let q = Quad([
            [b.get_c0x() * fw, b.get_c0y() * fh],
            [b.get_c1x() * fw, b.get_c1y() * fh],
            [b.get_c2x() * fw, b.get_c2y() * fh],
            [b.get_c3x() * fw, b.get_c3y() * fh],
        ]);
        s.session.set_corners(Quad(hc_imaging::edges::order(q.0)));
    });
}

fn find_again(ui: &AppWindow, whole: bool) {
    with(|s| {
        let Some(i) = s.session.current() else { return };
        let Some(p) = s.previews.get(&s.session.pages()[i].path).cloned() else {
            return;
        };
        let q = if whole {
            None
        } else {
            hc_imaging::find_page(&p.picture)
                .map(|q| Quad(q.0.map(|c| [c[0] * p.scale(), c[1] * p.scale()])))
        };
        s.session
            .set_corners(q.unwrap_or(Quad::whole(p.full.0, p.full.1)));
    });
    show(ui);
}

/// Re-renders every page's strip picture (after a look is used on all).
fn refresh_strip(ui: &AppWindow) {
    let jobs: Vec<(usize, Settings, Preview)> = with(|s| {
        s.session
            .pages()
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                s.previews
                    .get(&p.path)
                    .map(|pr| (i, p.settings.clone(), pr.clone()))
            })
            .collect()
    });
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        for (i, settings, preview) in jobs {
            let small = Preview {
                picture: Arc::new(shrink(&preview.picture, THUMB * 2)),
                full: preview.full,
            };
            let done = hc_imaging::scan(&small.picture, &for_preview(&settings, &small));
            let thumb = buffer(&shrink(&page_rgb(&done.page), THUMB));
            let _ = weak.upgrade_in_event_loop(move |_| {
                with(|s| {
                    if i < s.thumbs.row_count() {
                        s.thumbs.set_row_data(
                            i,
                            ScanThumb {
                                picture: Image::from_rgb8(thumb),
                                ready: true,
                            },
                        );
                    }
                });
            });
        }
    });
}

/// One finished page as a PDF page.
fn pdf_page(done: &hc_imaging::Scanned) -> ScanPage {
    let points = export::page_points(done);
    let page = export::fit(&done.page, points);
    let picture = match export::encode(&page) {
        export::Encoded::Jpeg {
            data,
            width,
            height,
            grey,
        } => ScanPicture::Jpeg {
            data,
            width,
            height,
            grey,
        },
        export::Encoded::Bits {
            data,
            width,
            height,
        } => ScanPicture::Bits {
            data,
            width,
            height,
        },
    };
    ScanPage {
        picture,
        width: points.0,
        height: points.1,
        paper: None,
    }
}

/// How a scan is saved.
#[derive(Clone)]
struct Save {
    /// As pictures, not as a PDF.
    pictures: bool,
    searchable: bool,
    /// Each two pages on one A4 page.
    id_card: bool,
    /// The paper of every page; the page's own size without it.
    paper: Option<hc_pdf::PageSize>,
    /// The file's name without its ending.
    name: String,
}

impl Save {
    fn read(ui: &AppWindow, pictures: bool, pages: usize) -> Save {
        use hc_pdf::pages::Paper;
        let b = ui.global::<ScanBridge>();
        let papers = [Paper::A4, Paper::A5, Paper::Letter];
        let paper = usize::try_from(b.get_paper() - 1).ok();
        Save {
            pictures,
            searchable: !pictures && b.get_searchable(),
            id_card: pages > 1 && b.get_id_card(),
            paper: paper.and_then(|i| papers.get(i)).map(|p| p.size()),
            name: hc_ui::scan::save_name(&b.get_save_name(), language()),
        }
    }
}

/// Counts the estimates, so that one for an older state stops.
static ESTIMATE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Says about how large the PDF will be. The working copies are cleaned as
/// they would be saved; one page of each kind (colour, grey, black and
/// white) is done in full to see how much larger the real pages are.
fn estimate(ui: &AppWindow) {
    use std::sync::atomic::Ordering::SeqCst;
    let turn = ESTIMATE.fetch_add(1, SeqCst) + 1;
    let b = ui.global::<ScanBridge>();
    b.set_size(slint::SharedString::new());
    if !b.get_save_open() {
        return;
    }
    let pages: Vec<(PathBuf, Settings, Option<Preview>)> = with(|s| {
        let pages = s.session.pages().iter();
        pages
            .map(|p| {
                let preview = s.previews.get(&p.path).cloned();
                (p.path.clone(), p.settings.clone(), preview)
            })
            .collect()
    });
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let bytes = |done: &hc_imaging::Scanned| {
            scan_pdf(&[pdf_page(done)]).map_or(0.0, |pdf| pdf.len() as f64)
        };
        let mut larger: HashMap<std::mem::Discriminant<Page>, f64> = HashMap::new();
        let mut total = 0.0;
        for (path, settings, preview) in pages {
            if ESTIMATE.load(SeqCst) != turn {
                return;
            }
            let Some(preview) = preview else { return };
            let small = hc_imaging::scan(&preview.picture, &for_preview(&settings, &preview));
            let size = bytes(&small);
            let kind = std::mem::discriminant(&small.page);
            let times = match larger.get(&kind) {
                Some(&times) => times,
                None => {
                    let Ok(photo) = hc_imaging::open(&path) else {
                        return;
                    };
                    let times = bytes(&hc_imaging::scan(&photo, &settings)) / size.max(1.0);
                    larger.insert(kind, times);
                    times
                }
            };
            total += size * times;
        }
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if ESTIMATE.load(SeqCst) == turn {
                let size = crate::file_size(total as u64);
                ui.global::<ScanBridge>().set_size(size.into());
            }
        });
    });
}

fn save(ui: &AppWindow, pictures: bool) {
    let lang = language();
    let pages: Vec<(PathBuf, Settings)> = with(|s| {
        s.session
            .pages()
            .iter()
            .map(|p| (p.path.clone(), p.settings.clone()))
            .collect()
    });
    if pages.is_empty() {
        return;
    }
    let how = Save::read(ui, pictures, pages.len());
    let target = if pictures {
        crate::dialog::FileDialog::new().pick_folder()
    } else {
        crate::dialog::FileDialog::new()
            .add_filter("PDF", &["pdf"])
            .set_file_name(format!("{}.pdf", how.name))
            .save_file()
    };
    let Some(target) = target else { return };
    let b = ui.global::<ScanBridge>();
    b.set_saving(true);
    b.set_status("".into());
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let say = |text: String| {
            let _ = weak
                .upgrade_in_event_loop(move |ui| ui.global::<ScanBridge>().set_status(text.into()));
        };
        let result = write_scan(&pages, &target, &how, lang, &say);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let b = ui.global::<ScanBridge>();
            b.set_saving(false);
            match result {
                Ok(Some(pdf)) => {
                    b.set_save_open(false);
                    b.set_open(false);
                    clear(&ui);
                    crate::open(&ui, pdf.clone());
                    crate::dialog::written(&pdf, true);
                }
                Ok(None) => {
                    // They stay on the screen until it is left, to save them
                    // as a PDF too.
                    with(|s| s.session.mark_saved());
                    b.set_status(
                        match language() {
                            Language::English => format!("Saved in {}", target.display()),
                            Language::Arabic => format!("حُفظت في {}", target.display()),
                        }
                        .into(),
                    );
                }
                Err(e) => b.set_status(crate::errors::told(e)),
            }
        });
    });
}

/// Writes the scan; gives the PDF's path when one was written.
fn write_scan(
    pages: &[(PathBuf, Settings)],
    target: &Path,
    how: &Save,
    lang: Language,
    say: &dyn Fn(String),
) -> Result<Option<PathBuf>, String> {
    let total = pages.len();
    let mut out = Vec::new();
    let mut files: Vec<PathBuf> = Vec::new();
    // One page (or the two sides of a card) at a time: only its small, saved
    // form is kept, or a phone runs out of memory on a long scan.
    let each = if how.id_card { 2 } else { 1 };
    for (at, sheet) in pages.chunks(each).enumerate() {
        let mut sides = Vec::new();
        for (i, (path, settings)) in sheet.iter().enumerate() {
            let page = at * each + i + 1;
            say(match lang {
                Language::English => format!("Page {page} of {total}…"),
                Language::Arabic => format!("صفحة {page} من {total}…"),
            });
            let photo = hc_imaging::open(path).map_err(|e| e.to_string());
            let photo = photo.inspect_err(|_| remove(&files))?;
            sides.push(hc_imaging::scan(&photo, settings));
        }
        // ID cards: each two pages (front, back) on one A4 page.
        let done = if how.id_card {
            hc_imaging::layout::id_card(&sides[0].page, sides.get(1).map(|b| &b.page))
        } else {
            sides.remove(0)
        };
        if how.pictures {
            let ext = if matches!(done.page, Page::Bits(_)) {
                "png"
            } else {
                "jpg"
            };
            let name = format!("{} {:02}.{ext}", how.name, at + 1);
            let file = unused(&target.join(name));
            files.push(file.clone());
            let saved = done.page.save(&file).map_err(|e| e.to_string());
            saved.inspect_err(|_| remove(&files))?;
        } else {
            out.push(ScanPage {
                // A card's sheet is A4 already, at real size.
                paper: how.paper.filter(|_| !how.id_card),
                ..pdf_page(&done)
            });
        }
    }
    if how.pictures {
        return Ok(None);
    }
    let mut bytes = scan_pdf(&out).map_err(|e| e.to_string())?;
    if how.searchable {
        say(match lang {
            Language::English => "Reading the text…".into(),
            Language::Arabic => "قراءة النص…".into(),
        });
        bytes = crate::ocr::searchable_bytes(bytes, lang)?;
    }
    let target = if target.extension().is_none() {
        target.with_extension("pdf")
    } else {
        target.to_path_buf()
    };
    hc_core::files::write(&target, bytes).map_err(|e| e.to_string())?;
    Ok(Some(target))
}

/// Takes away the pictures of a scan that could not be finished: saved again,
/// they would be there twice.
fn remove(files: &[PathBuf]) {
    for file in files {
        std::fs::remove_file(file).ok();
    }
}

pub(crate) use hc_core::files::unused;

pub(crate) fn wire(ui: &AppWindow) {
    let b = ui.global::<ScanBridge>();
    let w = ui.as_weak();
    b.on_action(move |what| {
        let Some(ui) = w.upgrade() else { return };
        match what.as_str() {
            "start" => start(&ui),
            "add" => add(&ui),
            "screenshot" => screenshot(&ui),
            "paste" => paste(&ui),
            "camera" => camera_open(&ui),
            "camera-close" => camera_close(&ui),
            "shoot" => camera_shoot(&ui),
            #[cfg(not(target_os = "android"))]
            "scanner" => crate::scan_devices::scanner_open(&ui),
            #[cfg(not(target_os = "android"))]
            "scanner-go" => crate::scan_devices::scanner_go(&ui),
            "corners-all" => {
                corners_moved(&ui);
                with(|s| {
                    let sizes: HashMap<PathBuf, (u32, u32)> = s
                        .previews
                        .iter()
                        .map(|(k, v)| (k.clone(), v.full))
                        .collect();
                    s.session.corners_to_all(|p| sizes.get(p).copied());
                });
                refresh_strip(&ui);
                show(&ui);
            }
            "close" => {
                ui.global::<ScanBridge>().set_open(false);
                if !with(|s| s.session.has_unsaved()) {
                    clear(&ui);
                }
            }
            "crop" => {
                with(|s| s.session.cropping = true);
                show(&ui);
            }
            "crop-done" => {
                corners_moved(&ui);
                with(|s| s.session.cropping = false);
                show(&ui);
            }
            "erase" | "erase-done" => {
                with(|s| s.session.erasing = what == "erase");
                show(&ui);
            }
            "erase-undo" => {
                with(|s| s.session.undo_erase());
                show(&ui);
            }
            "auto" => find_again(&ui, false),
            "whole" => find_again(&ui, true),
            "turn-left" | "turn-right" => {
                with(|s| s.session.turn(what == "turn-right"));
                show(&ui);
            }
            "earlier" | "later" => {
                with(|s| {
                    let from = s.session.current().unwrap_or(0);
                    if s.session.move_current(if what == "later" { 1 } else { -1 }) {
                        let to = s.session.current().unwrap_or(0);
                        let (a, b) = (s.thumbs.row_data(from), s.thumbs.row_data(to));
                        if let (Some(a), Some(b)) = (a, b) {
                            s.thumbs.set_row_data(from, b);
                            s.thumbs.set_row_data(to, a);
                        }
                    }
                });
                show(&ui);
            }
            "delete" => {
                with(|s| {
                    if let Some(i) = s.session.current() {
                        s.session.remove_current();
                        if i < s.thumbs.row_count() {
                            s.thumbs.remove(i);
                        }
                    }
                });
                show(&ui);
            }
            "ink" => {
                with(|s| {
                    let on = s.session.settings().is_some_and(|x| x.remove_ink.is_none());
                    s.session.set_remove_ink(on, false);
                });
                show(&ui);
            }
            "curved" => {
                let on = !ui.global::<ScanBridge>().get_curved();
                with(|s| s.session.set_curved(on));
                show(&ui);
            }
            "handwriting" => {
                with(|s| {
                    let on = s.session.settings().is_some_and(|x| !x.remove_handwriting);
                    s.session.set_remove_handwriting(on, false);
                });
                show(&ui);
            }
            "faint" => {
                with(|s| {
                    let on = s.session.settings().is_some_and(|x| !x.remove_faint);
                    s.session.set_remove_faint(on, false);
                });
                show(&ui);
            }
            "look-all" => {
                with(|s| s.session.look_to_all());
                refresh_strip(&ui);
                show(&ui);
            }
            "undo" | "redo" => {
                let done = with(|s| {
                    if what == "undo" {
                        s.session.undo()
                    } else {
                        s.session.redo()
                    }
                });
                if done {
                    // pages may have come back or moved: draw the strip again
                    with(|s| {
                        let n = s.session.pages().len();
                        while s.thumbs.row_count() > n {
                            s.thumbs.remove(s.thumbs.row_count() - 1);
                        }
                        while s.thumbs.row_count() < n {
                            s.thumbs.push(ScanThumb {
                                picture: Image::default(),
                                ready: false,
                            });
                        }
                    });
                    refresh_strip(&ui);
                    show(&ui);
                }
            }
            "size" => estimate(&ui),
            "save-pdf" => save(&ui, false),
            "save-pictures" => save(&ui, true),
            _ => {}
        }
    });
    let w = ui.as_weak();
    b.on_move(move |from, gap| {
        let Some(ui) = w.upgrade() else { return };
        with(|s| {
            let (from, gap) = (from.max(0) as usize, gap.max(0) as usize);
            if let Some(to) = s.session.move_to(from, gap)
                && from < s.thumbs.row_count()
            {
                let thumb = s.thumbs.remove(from);
                s.thumbs.insert(to.min(s.thumbs.row_count()), thumb);
            }
        });
        show(&ui);
    });
    let w = ui.as_weak();
    b.on_erase_box(move |x, y, bw, bh| {
        if let Some(ui) = w.upgrade() {
            erase_box(&ui, [x, y, bw, bh]);
        }
    });
    let w = ui.as_weak();
    b.on_corners_moved(move || {
        if let Some(ui) = w.upgrade() {
            corners_moved(&ui);
        }
    });
    let w = ui.as_weak();
    b.on_pick(move |i| {
        let Some(ui) = w.upgrade() else { return };
        with(|s| {
            s.session.select(i.max(0) as usize);
        });
        show(&ui);
    });
    let w = ui.as_weak();
    b.on_pick_look(move |i| {
        let Some(ui) = w.upgrade() else { return };
        if let Some(f) = Filter::ALL.get(i.max(0) as usize) {
            with(|s| s.session.set_filter(*f, false));
            show(&ui);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_settings_scale_both_ways() {
        let p = Preview {
            picture: Arc::new(RgbImage::new(400, 500)),
            full: (1600, 2000),
        };
        let s = Settings {
            corners: Some(Quad([
                [100.0, 200.0],
                [1500.0, 200.0],
                [1500.0, 1900.0],
                [100.0, 1900.0],
            ])),
            erase: vec![vec![[400.0, 400.0], [480.0, 400.0], [480.0, 440.0]]],
            ..Settings::default()
        };
        let small = for_preview(&s, &p);
        assert_eq!(small.corners.unwrap().0[0], [25.0, 50.0]);
        assert_eq!(
            small.erase[0],
            [[100.0, 100.0], [120.0, 100.0], [120.0, 110.0]]
        );
        assert_eq!(page_settings(&small, &p), s);
    }

    #[test]
    fn photos_become_one_pdf_and_pictures() {
        let photo =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../hc-imaging/tests/data/tilted-photo.jpg");
        let dir = std::env::temp_dir().join(format!("hc-scan-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bw = Settings {
            filter: Filter::BlackWhite,
            remove_ink: Some(hc_imaging::Colours::ALL),
            ..Settings::default()
        };
        let pages = vec![(photo.clone(), Settings::default()), (photo, bw)];
        let said = RefCell::new(Vec::new());
        let say = |t: String| said.borrow_mut().push(t);
        // OCR only where the models are present.
        let searchable = hc_ocr::Models::find().is_ok();
        let how = Save {
            pictures: false,
            searchable: false,
            id_card: false,
            paper: None,
            name: "Scan".into(),
        };
        let pdf = write_scan(
            &pages,
            &dir.join("Scan"),
            &Save {
                searchable,
                ..how.clone()
            },
            Language::English,
            &say,
        )
        .unwrap()
        .unwrap();
        assert_eq!(pdf, dir.join("Scan.pdf"));
        let doc = hc_pdf::Document::open(&pdf).unwrap();
        assert_eq!(doc.page_count(), 2);
        let size = doc.page_size(1).unwrap();
        let (w, h) = (size.width, size.height);
        // The test photo is drawn, not taken with a camera, so its shape
        // comes out a little narrower than A4; the long side is A4's.
        assert!(
            (h - 841.9).abs() < 1.5 && (520.0..600.0).contains(&w),
            "{w}x{h}"
        );
        if searchable {
            assert!(doc.page_text(1).unwrap().contains("Hypercube test page"));
        }
        assert_eq!(said.borrow()[0], "Page 1 of 2…");
        let pictures = Save {
            pictures: true,
            ..how.clone()
        };
        write_scan(&pages, &dir, &pictures, Language::English, &say).unwrap();
        assert!(dir.join("Scan 01.jpg").exists());
        assert!(dir.join("Scan 02.png").exists());
        // As an ID card: both sides on one A4 page.
        let card = dir.join("Card.pdf");
        let both = Save {
            id_card: true,
            paper: Some(hc_pdf::pages::Paper::A5.size()),
            ..how.clone()
        };
        write_scan(&pages, &card, &both, Language::English, &say).unwrap();
        let doc = hc_pdf::Document::open(&card).unwrap();
        assert_eq!(doc.page_count(), 1);
        assert!((doc.page_size(1).unwrap().width - 595.3).abs() < 1.5);
        // On the paper asked for.
        let small = Save {
            id_card: false,
            ..both
        };
        write_scan(&pages[..1], &card, &small, Language::English, &say).unwrap();
        let doc = hc_pdf::Document::open(&card).unwrap();
        assert!((doc.page_size(1).unwrap().width - 419.5).abs() < 0.5);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pdf_pages_become_pictures() {
        let dir = std::env::temp_dir().join(format!("hc-scan-pdfpages-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let md = dir.join("two.md");
        std::fs::write(
            &md,
            "# One\n\n<div style=\"page-break-after: always\"></div>\n\nText\n",
        )
        .unwrap();
        let pdf = dir.join("two.pdf");
        crate::files::to_pdf(&md, &pdf).unwrap();
        let n = hc_pdf::Document::open(&pdf).unwrap().page_count();
        let files = pdf_pages(&pdf, &dir).unwrap();
        assert_eq!(files.len(), n);
        // A4 at 200 dpi is about 1654 px across.
        let (w, _) = image::image_dimensions(&files[0]).unwrap();
        assert!((1640..1670).contains(&w), "{w}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn camera_problems_read_plainly() {
        assert!(
            camera_problem("denied", Language::English)
                .to_lowercase()
                .contains("settings")
        );
        assert!(camera_problem("none", Language::Arabic).contains("كاميرا"));
        assert!(camera_problem("busy", Language::English).contains("Another app"));
        assert!(camera_problem("lens cap", Language::English).ends_with("lens cap"));
    }

    #[test]
    fn camera_outline_is_drawn_on_a_thousand_box() {
        // a light page on a dark table
        let img = RgbImage::from_fn(320, 240, |x, y| {
            if (60..260).contains(&x) && (40..200).contains(&y) {
                image::Rgb([235, 235, 230])
            } else {
                image::Rgb([40, 50, 60])
            }
        });
        let path = outline(&img);
        assert!(path.starts_with("M ") && path.ends_with(" Z"), "{path}");
        let nums: Vec<f32> = path
            .split(|c: char| !c.is_ascii_digit() && c != '.')
            .filter_map(|t| t.parse().ok())
            .collect();
        assert_eq!(nums.len(), 8, "{path}");
        assert!(
            (nums[0] - 188.0).abs() < 25.0 && (nums[1] - 167.0).abs() < 25.0,
            "{path}"
        );
        assert!(outline(&RgbImage::new(320, 240)).is_empty());
    }

    #[test]
    fn unused_names_count_up() {
        let dir = std::env::temp_dir().join(format!("hc-scan-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("Scan 01.jpg");
        assert_eq!(unused(&a), a);
        std::fs::write(&a, b"x").unwrap();
        assert_eq!(unused(&a), dir.join("Scan 01 (2).jpg"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
