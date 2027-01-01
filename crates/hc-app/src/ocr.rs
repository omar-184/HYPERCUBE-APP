//! OCR in the app: the Read Text tool (background job with progress and
//! stop), the "this page is a picture" bar, copying text from a box drawn
//! on a page, and the number check.
//!
//! The engine is loaded once, on first use, from the models that ship next
//! to the program. Nothing is downloaded.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use hc_ocr::export::{self, Format};
use hc_ocr::source::{Picture, is_picture_page};
use hc_ocr::{Models, Number, Ocria, Page};
use hc_pdf::Document;
use hc_ui::Language;
use hc_ui::checks::{self, Checks, Item, Status};
use hc_ui::form::{copy_path_as, suffix};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer, SharedString};

use crate::pdf_edit::scan::Scan;
use crate::ui::{AppWindow, OcrBridge};
use crate::{file_name, language, with_state};

/// Picture files the Read Text tool takes besides PDFs.
pub const PICTURES: [&str; 7] = ["png", "jpg", "jpeg", "tif", "tiff", "webp", "bmp"];

/// What the Read Text tool writes, in the sheet's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// The same pages with an invisible text layer.
    Searchable,
    /// A text, Markdown, Word or Excel file.
    File(Format),
}

impl Output {
    /// From the sheet's choice.
    pub fn from_index(i: usize) -> Self {
        match i {
            1 => Self::File(Format::Text),
            2 => Self::File(Format::Markdown),
            3 => Self::File(Format::Word),
            4 => Self::File(Format::Excel),
            _ => Self::Searchable,
        }
    }
}

static ENGINE: Mutex<Option<Arc<Ocria>>> = Mutex::new(None);
static STOP: AtomicBool = AtomicBool::new(false);

pub(crate) fn engine(lang: Language) -> Result<Arc<Ocria>, String> {
    let mut slot = ENGINE
        .lock()
        .map_err(|_| "OCR engine unavailable".to_string())?;
    if let Some(e) = slot.as_ref() {
        return Ok(e.clone());
    }
    let models = Models::find().map_err(|e| match lang {
        Language::English => format!("The OCR models are missing ({e})."),
        Language::Arabic => format!("ملفات نماذج التعرّف الضوئي غير موجودة ({e})."),
    })?;
    let e = Arc::new(Ocria::load(&models, 0).map_err(|e| e.to_string())?);
    *slot = Some(e.clone());
    Ok(e)
}

/// Gives a scanned PDF a hidden text layer, read with OCR. Pages that
/// already have text are left alone. The "numbers not checked" note goes
/// into the file's details when any number was read.
pub(crate) fn searchable_bytes(bytes: Vec<u8>, lang: Language) -> Result<Vec<u8>, String> {
    let rec = engine(lang)?;
    let mut doc = Document::from_bytes(bytes).map_err(|e| e.to_string())?;
    let pages: Vec<usize> = (1..=doc.page_count()).collect();
    let results = hc_ocr::source::make_searchable(&*rec, &mut doc, &pages, &mut |_, _, _| true)
        .map_err(|e| e.to_string())?;
    let mut out = doc.to_bytes().map_err(|e| e.to_string())?;
    let read: Vec<&Page> = results
        .iter()
        .filter_map(|(_, r)| match r {
            hc_ocr::source::PageResult::Read(p) => Some(p),
            hc_ocr::source::PageResult::HadText => None,
        })
        .collect();
    if let Some(note) = hc_ocr::source::not_checked_note(&read) {
        out = hc_pdf::secure::set_metadata(&out, &[(export::NOT_CHECKED_KEY, &note)])
            .map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// A small picture of where a number is, with the number boxed.
pub struct Crop {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

/// Widest a crop is kept, in pixels.
const CROP_W: u32 = 1100;

fn crop(pic: &Picture, line: [f32; 4], number: [f32; 4]) -> Crop {
    let pad = ((line[3] - line[1]) * 0.6).max(8.0);
    let x0 = (line[0] - pad).max(0.0) as u32;
    let y0 = (line[1] - pad).max(0.0) as u32;
    let x1 = ((line[2] + pad) as u32).min(pic.width);
    let y1 = ((line[3] + pad) as u32).min(pic.height);
    let (w, h) = (x1.saturating_sub(x0).max(1), y1.saturating_sub(y0).max(1));
    let k = (w as f32 / CROP_W as f32).max(1.0);
    let (ow, oh) = ((w as f32 / k) as u32, (h as f32 / k).max(1.0) as u32);
    let mut rgba = Vec::with_capacity((ow * oh * 4) as usize);
    for oy in 0..oh {
        for ox in 0..ow {
            let x = x0 + ((ox as f32 * k) as u32).min(w - 1);
            let y = y0 + ((oy as f32 * k) as u32).min(h - 1);
            let i = ((y * pic.width + x) * 3) as usize;
            let (px, py) = (x as f32, y as f32);
            // a 3-pixel accent frame around the number
            let t = 3.0 * k;
            let inside = px >= number[0] - t
                && px <= number[2] + t
                && py >= number[1] - t
                && py <= number[3] + t;
            let core = px >= number[0] && px <= number[2] && py >= number[1] && py <= number[3];
            if inside && !core {
                rgba.extend_from_slice(&[crate::MARK[0], crate::MARK[1], crate::MARK[2], 255]);
            } else {
                rgba.extend_from_slice(&[pic.rgb[i], pic.rgb[i + 1], pic.rgb[i + 2], 255]);
            }
        }
    }
    Crop {
        width: ow,
        height: oh,
        rgba,
    }
}

/// One finished OCR job, kept for the number check.
pub struct Run {
    source: PathBuf,
    output: PathBuf,
    kind: Output,
    /// The PDF the searchable copy is built from (a new one for a picture).
    base: Option<PathBuf>,
    pages: Vec<(usize, Page)>,
    numbers: Vec<Vec<Number>>,
    crops: Vec<Vec<Crop>>,
    checks: Checks,
    /// The page of the open PDF whose ink is to become text, instead of a
    /// file to write.
    scan: Option<Scan>,
}

thread_local! {
    static RUN: RefCell<Option<Run>> = const { RefCell::new(None) };
}

fn is_pdf(p: &Path) -> bool {
    p.extension()
        .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case("pdf"))
}

fn progress_text(done: usize, total: usize, lang: Language) -> String {
    match lang {
        Language::English => format!("Reading page {} of {total}…", done + 1),
        Language::Arabic => format!("قراءة الصفحة {} من {total}…", done + 1),
    }
}

/// Write the run's output from `pages`; `checked` drops the "numbers not
/// checked" note.
fn write(run: &Run, pages: &[(usize, Page)], checked: bool) -> Result<(), String> {
    let pages: Vec<(usize, &Page)> = pages.iter().map(|(n, p)| (*n, p)).collect();
    let bytes = match run.kind {
        Output::Searchable => {
            let base = run.base.as_deref().unwrap_or(&run.source);
            export::searchable_pdf(base, &pages, checked)?
        }
        Output::File(f) => export::bytes(&pages, f, checked)?,
    };
    hc_core::files::write(&run.output, bytes).map_err(|e| e.to_string())
}

/// The job itself, on its own thread.
fn work(
    source: PathBuf,
    kind: Output,
    pages_text: String,
    folder: Option<PathBuf>,
    lang: Language,
    report: &dyn Fn(String),
) -> Result<(Run, bool), String> {
    let rec = engine(lang)?;
    let mut read: Vec<(usize, Page, Picture)> = Vec::new();
    let mut stopped = false;
    let mut base = None;
    if is_pdf(&source) {
        let doc = Document::open(&crate::pdf_edit::now(&source)).map_err(|e| e.to_string())?;
        let list = if pages_text.trim().is_empty() {
            (1..=doc.page_count()).collect()
        } else {
            hc_pdf::ranges::parse(&pages_text, doc.page_count())?
        };
        for (i, &p) in list.iter().enumerate() {
            if STOP.load(Ordering::Relaxed) {
                stopped = true;
                break;
            }
            // a searchable copy only needs the pages that are pictures
            if kind == Output::Searchable && !is_picture_page(&doc, p) {
                continue;
            }
            report(progress_text(i, list.len(), lang));
            let pic = Picture::from_pdf(&doc, p).map_err(|e| e.to_string())?;
            let page = pic.read(rec.as_ref()).map_err(|e| e.to_string())?;
            read.push((p, page, pic));
        }
    } else {
        report(progress_text(0, 1, lang));
        let pic = Picture::open(&source).map_err(|e| e.to_string())?;
        let page = pic.read(rec.as_ref()).map_err(|e| e.to_string())?;
        if kind == Output::Searchable {
            // the picture becomes a one-page PDF first
            let doc =
                Document::from_images(&[source.as_path()], None, 0.0).map_err(|e| e.to_string())?;
            let tmp = crate::scratch::dir("read")?.join("picture.pdf");
            doc.save(&tmp).map_err(|e| e.to_string())?;
            base = Some(tmp);
        }
        read.push((1, page, pic));
    }
    if read.is_empty() {
        return Err(match (lang, stopped) {
            (Language::English, true) => "Stopped before any page was read.".into(),
            (Language::Arabic, true) => "توقف قبل قراءة أي صفحة.".into(),
            (Language::English, false) => {
                "Every page already has its own text, so there is nothing to read.".into()
            }
            (Language::Arabic, false) => "كل الصفحات فيها نص بالفعل، فلا شيء للقراءة.".into(),
        });
    }
    if read.iter().all(|(_, page, _)| page.is_empty()) {
        return Err(match lang {
            Language::English => "No text was found.".into(),
            Language::Arabic => "لم يُعثر على أي نص.".into(),
        });
    }
    let named = match (folder, source.file_name()) {
        (Some(folder), Some(name)) => folder.join(name),
        _ => source.clone(),
    };
    let output = match kind {
        Output::Searchable => copy_path_as(&named, suffix("ocr", lang), Some("pdf")),
        Output::File(f) => copy_path_as(&named, suffix("ocr-text", lang), Some(f.ext())),
    };
    let run = run_of(read, source, output, kind, base);
    write(&run, &run.pages, false)?;
    Ok((run, stopped))
}

/// What was read, ready for its numbers to be checked.
fn run_of(
    read: Vec<(usize, Page, Picture)>,
    source: PathBuf,
    output: PathBuf,
    kind: Output,
    base: Option<PathBuf>,
) -> Run {
    let mut pages = Vec::new();
    let mut numbers = Vec::new();
    let mut crops = Vec::new();
    let mut items = Vec::new();
    for (pi, (n, page, pic)) in read.into_iter().enumerate() {
        let nums = hc_ocr::numbers(&page);
        crops.push(
            nums.iter()
                .map(|x| crop(&pic, page.lines[x.line].bbox, x.bbox))
                .collect(),
        );
        for (ni, x) in nums.iter().enumerate() {
            items.push(Item {
                page: pi,
                number: ni,
                read: x.text.clone(),
                flags: x.flags.iter().map(|f| f.code()).collect(),
                status: Status::Open,
            });
        }
        numbers.push(nums);
        pages.push((n, page));
    }
    Run {
        source,
        output,
        kind,
        base,
        pages,
        numbers,
        crops,
        checks: Checks::new(items),
        scan: None,
    }
}

/// Shows the numbers of a page that is to become text, the doubtful ones
/// first. Gives everything back when there is no number.
pub(crate) fn check_scan(ui: &AppWindow, scan: Scan, page: Page) -> Option<(Scan, Page)> {
    let number = scan.page();
    let none = PathBuf::new();
    let picture = Picture {
        rgb: scan.picture.rgb.clone(),
        ..scan.picture
    };
    let read = vec![(number, page, picture)];
    let mut run = run_of(read, none.clone(), none, Output::Searchable, None);
    let (_, all, flagged) = run.checks.counts();
    if all == 0 {
        return Some((scan, run.pages.pop()?.1));
    }
    run.checks.set_flagged_only(flagged > 0);
    run.scan = Some(scan);
    RUN.with(|r| *r.borrow_mut() = Some(run));
    let b = ui.global::<OcrBridge>();
    b.set_can_check(false);
    b.set_scan(true);
    b.set_status(
        match language() {
            Language::English => {
                "A line with a flagged number stays as the picture until you confirm or fix the number."
            }
            Language::Arabic => "السطر الذي فيه رقم مُعلَّم يبقى صورة حتى تؤكد الرقم أو تصححه.",
        }
        .into(),
    );
    b.set_check_open(true);
    show_check(ui);
    None
}

/// Ends the check of a scan: its text goes on the page. Lines with a doubtful
/// number that nobody looked at stay ink.
fn put_scan(ui: &AppWindow) {
    ui.global::<OcrBridge>().set_check_open(false);
    let Some(mut run) = RUN.with(|r| r.borrow_mut().take()) else {
        return;
    };
    let (Some(scan), Some(page)) = (run.scan.take(), run.fixed().pop()) else {
        return;
    };
    let stay = run.unsure_lines(&page.1);
    crate::pdf_edit::scan::put(ui, scan, page.1, stay, run.checks.done());
}

/// The lines of the scan being checked that would stay ink now, and its page.
#[cfg(test)]
pub(crate) fn scan_lines() -> Option<(BTreeSet<usize>, Page)> {
    RUN.with(|r| {
        let r = r.borrow();
        let run = r.as_ref()?;
        let page = run.fixed().pop()?.1;
        Some((run.unsure_lines(&page), page))
    })
}

impl Run {
    /// The pages with the numbers as they were put right.
    fn fixed(&self) -> Vec<(usize, Page)> {
        let fixes = self.checks.fixes();
        (self.pages.iter().enumerate())
            .map(|(pi, (n, page))| {
                let mine: Vec<(&Number, &str)> = fixes
                    .iter()
                    .filter(|(p, _, _)| *p == pi)
                    .map(|(_, ni, t)| (&self.numbers[pi][*ni], t.as_str()))
                    .collect();
                let fixed = if mine.is_empty() {
                    page.clone()
                } else {
                    hc_ocr::numbers::apply_fixes(page, &mine)
                };
                (*n, fixed)
            })
            .collect()
    }

    /// The lines of the first page, as it is in `fixed`, with a flagged
    /// number that nobody looked at.
    fn unsure_lines(&self, fixed: &Page) -> BTreeSet<usize> {
        let unsure: Vec<[f32; 4]> = (self.checks.items().iter())
            .filter(|i| i.page == 0 && !i.flags.is_empty() && i.status == Status::Open)
            .map(|i| self.pages[0].1.lines[self.numbers[0][i.number].line].bbox)
            .collect();
        (fixed.lines.iter().enumerate())
            .filter(|(_, l)| {
                let [x0, y0, x1, y1] = l.bbox;
                let (x, y) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
                (unsure.iter()).any(|b| x >= b[0] && y >= b[1] && x <= b[2] && y <= b[3])
            })
            .map(|(i, _)| i)
            .collect()
    }
}

/// Stops reading after the page being read.
pub fn stop() {
    STOP.store(true, Ordering::Relaxed);
}

/// Start the Read Text tool from its sheet; the result goes beside the
/// source, or into `folder`.
pub fn start(
    ui: &AppWindow,
    source: Option<PathBuf>,
    output: usize,
    pages: String,
    folder: Option<PathBuf>,
) {
    let lang = language();
    let Some(source) = source else {
        ui.set_form_failed(true);
        ui.set_form_status(crate::errors::told("open a PDF or a picture first"));
        return;
    };
    STOP.store(false, Ordering::Relaxed);
    ui.set_form_busy(true);
    ui.set_form_failed(false);
    ui.set_form_has_result(false);
    ui.set_form_status(SharedString::new());
    ui.global::<OcrBridge>().set_can_check(false);
    let kind = Output::from_index(output);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let w = weak.clone();
        let report = move |text: String| {
            let _ = w.upgrade_in_event_loop(move |ui| {
                if in_sheet(&ui) {
                    ui.set_form_status(text.into());
                }
            });
        };
        let result = work(source, kind, pages, folder, lang, &report);
        let _ = weak.upgrade_in_event_loop(move |ui| finished(&ui, result, lang));
    });
}

/// Whether the sheet that is open is still that of this tool.
fn in_sheet(ui: &AppWindow) -> bool {
    ui.get_form_open() && with_state(|s| s.form_tool == "ocr")
}

fn finished(ui: &AppWindow, result: Result<(Run, bool), String>, lang: Language) {
    if !in_sheet(ui) {
        // Another tool's sheet, or none: Home and the page tell it.
        let text = match result {
            Ok((run, _)) => match lang {
                Language::English => format!("Saved as {}", file_name(&run.output)),
                Language::Arabic => format!("حُفظ باسم {}", file_name(&run.output)),
            },
            Err(e) => crate::errors::in_words(&e, lang),
        };
        ui.set_message(text.into());
        return;
    }
    ui.set_form_busy(false);
    match result {
        Ok((run, stopped)) => {
            let name = file_name(&run.output);
            let (_, all, flagged) = run.checks.counts();
            let mut text = match (lang, stopped) {
                (Language::English, false) => format!("Saved as {name}"),
                (Language::Arabic, false) => format!("حُفظ باسم {name}"),
                (Language::English, true) => format!(
                    "Stopped. The {} pages read so far are saved as {name}",
                    run.pages.len()
                ),
                (Language::Arabic, true) => format!(
                    "توقف. حُفظت الصفحات المقروءة ({}) باسم {name}",
                    run.pages.len()
                ),
            };
            if all > 0 {
                text.push('\n');
                text.push_str(&checks::offer(flagged, all, lang));
            }
            ui.set_form_status(text.into());
            ui.set_form_has_result(true);
            ui.global::<OcrBridge>().set_can_check(all > 0);
            with_state(|s| s.form_results = vec![run.output.clone()]);
            RUN.with(|r| *r.borrow_mut() = Some(run));
        }
        Err(e) => {
            ui.set_form_failed(true);
            ui.set_form_status(crate::errors::told(e));
        }
    }
}

fn image_of(c: &Crop) -> Image {
    let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&c.rgba, c.width, c.height);
    Image::from_rgba8(buf)
}

/// Fill the check view from the number on screen.
fn show_check(ui: &AppWindow) {
    let lang = language();
    let b = ui.global::<OcrBridge>();
    RUN.with(|r| {
        let r = r.borrow();
        let Some(run) = r.as_ref() else { return };
        let c = &run.checks;
        let (done, all, open_flagged) = c.counts();
        let (at, shown) = c.place();
        b.set_place(format!("{at} / {shown}").into());
        b.set_counts(
            match lang {
                Language::English => {
                    format!("{done} of {all} checked · {open_flagged} flagged left")
                }
                Language::Arabic => {
                    format!("رُوجع {done} من {all} · بقي {open_flagged} مُعلَّم")
                }
            }
            .into(),
        );
        b.set_flagged_only(c.flagged_only);
        b.set_done(c.done());
        let Some(i) = c.current() else {
            b.set_read(SharedString::new());
            b.set_value(SharedString::new());
            b.set_context(SharedString::new());
            b.set_flags(SharedString::new());
            b.set_crop(Image::default());
            return;
        };
        let item = &c.items()[i];
        let n = &run.numbers[item.page][item.number];
        b.set_read(item.read.as_str().into());
        b.set_value(item.text().into());
        b.set_context(n.context.as_str().into());
        b.set_state(match item.status {
            Status::Open => 0,
            Status::Confirmed => 1,
            Status::Fixed(_) => 2,
        });
        b.set_flags(
            item.flags
                .iter()
                .map(|f| checks::flag_label(f, lang))
                .collect::<Vec<_>>()
                .join(" · ")
                .into(),
        );
        b.set_page_label(
            match lang {
                Language::English => format!("Page {}", run.pages[item.page].0),
                Language::Arabic => format!("صفحة {}", run.pages[item.page].0),
            }
            .into(),
        );
        b.set_crop(image_of(&run.crops[item.page][item.number]));
    });
}

/// Save the run's output again with the fixes; without the note once
/// every number is checked. The pages as read are kept, and every save
/// applies all fixes to them, so the numbers' places never go stale.
fn save_checked(ui: &AppWindow) {
    let lang = language();
    let result = RUN.with(|r| {
        let r = r.borrow();
        let run = r.as_ref().ok_or("nothing to save")?;
        let done = run.checks.done();
        write(run, &run.fixed(), done)?;
        Ok::<_, String>((file_name(&run.output), done, run.checks.fixes().len()))
    });
    let b = ui.global::<OcrBridge>();
    match result {
        Ok((name, done, fixed)) => b.set_status(
            match (lang, done) {
                (Language::English, true) => {
                    format!("Saved {name}: all numbers checked, {fixed} fixed.")
                }
                (Language::Arabic, true) => {
                    format!("حُفظ {name}: رُوجعت كل الأرقام، وصُحح {fixed}.")
                }
                (Language::English, false) => format!(
                    "Saved {name} with {fixed} {}. It still notes that not every number is checked.",
                    if fixed == 1 { "fix" } else { "fixes" }
                ),
                (Language::Arabic, false) => format!(
                    "حُفظ {name} مع {fixed} تصحيحات. ما زال يذكر أن الأرقام لم تُراجع كلها."
                ),
            }
            .into(),
        ),
        Err(e) => b.set_status(crate::errors::told(e)),
    }
}

/// Read the text inside a box drawn on a page (fractions of the page) and
/// copy it.
pub fn read_area(ui: &AppWindow, page: usize, rect: (f32, f32, f32, f32)) {
    let lang = language();
    let Some(file) = with_state(|s| s.file.clone()) else {
        return;
    };
    ui.set_mark_busy(true);
    ui.set_mark_status(
        match lang {
            Language::English => "Reading…",
            Language::Arabic => "جارٍ القراءة…",
        }
        .into(),
    );
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = (|| {
            let doc = Document::open(&crate::pdf_edit::now(&file)).map_err(|e| e.to_string())?;
            // The page's own letters are exact; only scans need reading.
            if !is_picture_page(&doc, page) {
                let (x, y, w, h) = rect;
                let own = doc.text_inside(page, [x, y, w, h]);
                if let Ok(own) = own
                    && !own.trim().is_empty()
                {
                    return Ok(own);
                }
            }
            let rec = engine(lang)?;
            let pic = Picture::from_pdf(&doc, page).map_err(|e| e.to_string())?;
            let read = pic.read(rec.as_ref()).map_err(|e| e.to_string())?;
            let (w, h) = (pic.width as f32, pic.height as f32);
            let (x, y, bw, bh) = rect;
            Ok::<_, String>(read.area([x * w, y * h, bw * w, bh * h]).text())
        })();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_mark_busy(false);
            let status = match result {
                Ok(t) if t.trim().is_empty() => match lang {
                    Language::English => "No text found inside that box.".to_string(),
                    Language::Arabic => "لا يوجد نص داخل هذا المربع.".to_string(),
                },
                Ok(t) => {
                    let short: String = t.chars().take(120).collect();
                    let more = if t.chars().count() > 120 { "…" } else { "" };
                    match (lang, crate::clip::copy(&t)) {
                        (Language::English, true) => format!("Copied: {short}{more}"),
                        (Language::Arabic, true) => format!("نُسخ: {short}{more}"),
                        (Language::English, false) => {
                            format!("Could not reach the clipboard. Text: {short}{more}")
                        }
                        (Language::Arabic, false) => {
                            format!("تعذّر الوصول إلى الحافظة. النص: {short}{more}")
                        }
                    }
                }
                Err(e) => e,
            };
            ui.set_mark_status(status.into());
        });
    });
}

/// Connects the bridge's callbacks.
pub fn wire(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.global::<OcrBridge>().on_action(move |what| {
        let ui = w.unwrap();
        match what.as_str() {
            "stop" => stop(),
            "check" => {
                ui.global::<OcrBridge>().set_scan(false);
                ui.global::<OcrBridge>().set_status(SharedString::new());
                ui.global::<OcrBridge>().set_check_open(true);
                show_check(&ui);
            }
            "close" => {
                ui.global::<OcrBridge>().set_check_open(false);
                RUN.with(|r| {
                    let mut r = r.borrow_mut();
                    if r.as_ref().is_some_and(|r| r.scan.is_some()) {
                        *r = None;
                    }
                });
            }
            "edit-scan" => crate::pdf_edit::placed::start(&ui, "edit-scan"),
            "put" => put_scan(&ui),
            "next" => {
                RUN.with(|r| r.borrow_mut().as_mut().map(|r| r.checks.next()));
                show_check(&ui);
            }
            "prev" => {
                RUN.with(|r| r.borrow_mut().as_mut().map(|r| r.checks.previous()));
                show_check(&ui);
            }
            "flagged-only" | "all" => {
                let on = what.as_str() == "flagged-only";
                RUN.with(|r| {
                    r.borrow_mut()
                        .as_mut()
                        .map(|r| r.checks.set_flagged_only(on))
                });
                show_check(&ui);
            }
            "save" => save_checked(&ui),
            "read-page" => crate::open_form(&ui, "ocr"),
            "dismiss" => ui.global::<OcrBridge>().set_picture_page(false),
            _ => {}
        }
    });
    let w = ui.as_weak();
    ui.global::<OcrBridge>().on_accept(move |typed| {
        let ui = w.unwrap();
        RUN.with(|r| r.borrow_mut().as_mut().map(|r| r.checks.accept(&typed)));
        show_check(&ui);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_choices_match_the_sheet() {
        assert_eq!(Output::from_index(0), Output::Searchable);
        assert_eq!(Output::from_index(4), Output::File(Format::Excel));
    }

    #[test]
    fn crop_frames_the_number() {
        let pic = Picture {
            rgb: vec![255; 200 * 100 * 3],
            width: 200,
            height: 100,
        };
        let c = crop(&pic, [20., 40., 180., 60.], [50., 40., 80., 60.]);
        assert!(c.width <= CROP_W && c.height > 20);
        // some accent pixels, the rest white
        assert!(c.rgba.chunks(4).any(|p| p[..3] == crate::MARK));
        assert!(c.rgba.chunks(4).any(|p| p == [255, 255, 255, 255]));
    }
}
