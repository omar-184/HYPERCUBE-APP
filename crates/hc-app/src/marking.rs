//! Markup mode: drawing boxes on the pages for Blacken, Sign and pictures, finding
//! what to blacken, the signature sheet, and saving the marked copy.

use std::cell::RefCell;
use std::path::PathBuf;

use hc_pdf::Document;
use hc_pdf::markup::{Area, Strokes};
use hc_pdf::private::{Hits, What};
use hc_ui::Language;
use hc_ui::form::{copy_path, suffix};
use hc_ui::marks::{self, Desk, MarkKind, Session};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::tabs::is_fresh;
use crate::ui::{AppWindow, KeptSign, MarkItem};
use crate::{file_name, language, open, with_state};

/// How the signature is made.
#[derive(Debug, Clone)]
pub enum Signature {
    /// Strokes and the pad's width / height.
    Drawn(Strokes, f32),
    Typed(String),
    Picture(PathBuf),
}

#[derive(Default)]
struct Marking {
    /// Each open file's own marks.
    desk: Desk,
    pad: Strokes,
    pad_ratio: f32,
    picture: Option<PathBuf>,
    signature: Option<Signature>,
    /// Those from earlier, as the sheet lists them.
    kept: Vec<(PathBuf, Signature)>,
}

thread_local! {
    static MARKING: RefCell<Marking> = RefCell::new(Marking::default());
}

fn with<R>(f: impl FnOnce(&mut Marking) -> R) -> R {
    MARKING.with(|m| f(&mut m.borrow_mut()))
}

/// The marks on the file in view.
fn here<R>(f: impl FnOnce(&mut Session) -> R) -> Option<R> {
    let file = with_state(|s| s.file.clone())?;
    with(|m| m.desk.on(&file).map(f))
}

/// Whether `tool` is drawn on the pages rather than run from a sheet.
pub fn is_marking_tool(tool: &str) -> bool {
    marks::kind(tool).is_some()
}

/// Every kind, in the order the interface numbers them.
const ALL: [MarkKind; 4] = [
    MarkKind::Blacken,
    MarkKind::Sign,
    MarkKind::Picture,
    MarkKind::ReadText,
];

fn kind_index(k: MarkKind) -> i32 {
    ALL.iter().position(|&x| x == k).unwrap_or(0) as i32
}

fn current_kind() -> Option<MarkKind> {
    marks::kind(here(|s| s.tool)?)
}

fn title(tool: &str, lang: Language) -> &'static str {
    match (tool, lang) {
        ("redact", Language::English) => {
            "Drag over what to blacken, or have it found. Press a mark to take it off. It is removed from the copy, not just covered."
        }
        ("redact", Language::Arabic) => {
            "اسحب فوق ما تريد تسويده، أو ابحث عنه. اضغط علامة لإزالتها. يُزال من النسخة، لا يُغطى فقط."
        }
        ("sign", Language::English) => "Drag a box where the signature goes.",
        ("sign", Language::Arabic) => "اسحب مربعًا حيث تريد التوقيع.",
        ("picture", Language::English) => "Drag a box where the picture goes, then pick it.",
        ("picture", Language::Arabic) => "اسحب مربعًا حيث تريد الصورة، ثم اخترها.",
        ("ocr-area", Language::English) => {
            "Drag a box over text on the page. Its text is read and copied, ready to paste."
        }
        ("ocr-area", Language::Arabic) => {
            "اسحب مربعًا فوق نص في الصفحة. يُقرأ نصه ويُنسخ، جاهزًا للصق."
        }
        (_, Language::English) => "Drag a box on the page.",
        (_, Language::Arabic) => "اسحب مربعًا على الصفحة.",
    }
}

fn show(ui: &AppWindow) {
    let items: Vec<MarkItem> = here(|s| {
        s.marks
            .list()
            .iter()
            .map(|k| MarkItem {
                page: k.page as i32,
                x: k.x,
                y: k.y,
                w: k.w,
                h: k.h,
                kind: kind_index(k.kind),
            })
            .collect()
    })
    .unwrap_or_default();
    ui.set_marks(ModelRc::new(VecModel::from(items)));
}

/// Starts markup mode for `tool` on the open file (asking for one if none
/// is open). Sign first asks for the signature.
pub fn start(ui: &AppWindow, tool: &'static str) {
    if with_state(|s| s.file.is_none() || s.sizes.is_empty()) {
        let w = ui.as_weak();
        crate::dialog::FileDialog::new()
            .add_filter("PDF", &["pdf", "PDF"])
            .pick_file(move |path| {
                let Some(ui) = w.upgrade() else { return };
                open(&ui, path);
                begin(&ui, tool);
            });
        return;
    }
    let go = move |ui: &AppWindow| begin(ui, tool);
    if in_place(tool) && crate::pdf_edit::is_open() {
        crate::pdf_edit::allowed(ui, go);
    } else {
        go(ui);
    }
}

/// Whether what `tool` draws goes into the open PDF, to be saved with it.
/// Blackening goes into a copy: the opened file keeps what is to be hidden,
/// and so would its backup.
fn in_place(tool: &str) -> bool {
    !matches!(tool, "redact" | "ocr-area")
}

/// Before text is changed: marks that are not on the page yet are asked
/// about, and the bar goes.
pub fn leave(ui: &AppWindow) {
    if ui.get_mark_mode() {
        ui.invoke_mark_cancel();
    }
}

/// Markup mode for `tool` on the open file.
fn begin(ui: &AppWindow, tool: &'static str) {
    let Some(file) = with_state(|s| s.file.clone()) else {
        return;
    };
    with(|m| m.desk.begin(&file, tool).drawing = tool != "sign");
    if tool == "sign" {
        ui.set_sign_status(SharedString::new());
        list_kept(ui);
        // Ready to be placed, when there is one.
        match with(|m| m.kept.len()) {
            0 if ui.get_sign_tab() == KEPT => ui.set_sign_tab(0),
            0 => {}
            _ => ui.set_sign_tab(KEPT),
        }
        ui.set_sign_keep(false);
        ui.set_sign_open(true);
    }
    resume(ui);
}

/// Another file comes into view: this one's marks wait for it.
pub fn park(ui: &AppWindow) {
    let text = ui.get_mark_words();
    here(|s| s.text = text.to_string());
    ui.set_mark_mode(false);
    ui.set_sign_open(false);
    ui.set_marks(ModelRc::default());
}

/// `file` was closed or could not be opened.
pub fn forget(file: &std::path::Path) {
    with(|m| m.desk.end(file));
}

/// Shows the bar and the marks of the file in view, if it has any.
pub fn resume(ui: &AppWindow) {
    let lang = language();
    let Some((tool, text, drawing)) = here(|s| (s.tool, s.text.clone(), s.drawing)) else {
        ui.set_mark_mode(false);
        show(ui);
        return;
    };
    ui.set_mark_finds(tool == "redact");
    ui.set_mark_title(title(tool, lang).into());
    // Copying text out of an area changes nothing in the file.
    ui.set_mark_saves(tool != "ocr-area");
    let file = with_state(|s| s.file.clone());
    ui.set_mark_in_place(in_place(tool) || file.as_deref().is_some_and(is_fresh));
    ui.set_mark_status(SharedString::new());
    ui.set_mark_words(text.into());
    ui.set_mark_busy(false);
    show(ui);
    ui.set_mark_mode(drawing);
}

/// The tab of the sheet with the signatures from earlier.
const KEPT: i32 = 3;

/// Shows the signatures that are kept on this device.
fn list_kept(ui: &AppWindow) {
    let kept = crate::kept_signs::all();
    let items: Vec<KeptSign> = (kept.iter())
        .map(|(_, s)| {
            let mut item = KeptSign::default();
            match s {
                Signature::Drawn(strokes, ratio) => {
                    item.path = path_of(strokes, *ratio).into();
                    item.ratio = *ratio;
                }
                Signature::Typed(name) => item.text = name.as_str().into(),
                Signature::Picture(file) => {
                    item.picture = slint::Image::load_from_path(file).unwrap_or_default();
                }
            }
            item
        })
        .collect();
    ui.set_sign_kept_at(items.len() as i32 - 1);
    ui.set_sign_kept(ModelRc::new(VecModel::from(items)));
    with(|m| m.kept = kept);
}

/// The pad's strokes as path commands.
fn pad_path() -> String {
    with(|m| path_of(&m.pad, m.pad_ratio))
}

/// Strokes as path commands in a box 1000 units wide (and 1000 / ratio
/// tall, matching the viewbox).
fn path_of(strokes: &Strokes, ratio: f32) -> String {
    let tall = 1000.0 / ratio.max(0.05);
    let mut out = String::new();
    for stroke in strokes {
        for (i, (x, y)) in stroke.iter().enumerate() {
            let cmd = if i == 0 { 'M' } else { 'L' };
            out.push_str(&format!("{cmd}{:.0} {:.0} ", x * 1000.0, y * tall));
        }
        if stroke.len() == 1 {
            let (x, y) = stroke[0];
            out.push_str(&format!("L{:.0} {:.0} ", x * 1000.0 + 2.0, y * tall));
        }
    }
    out
}

/// Adds a mark of `kind` at `rect` on `page`, with its text (or picture).
fn add_mark(ui: &AppWindow, page: usize, rect: (f32, f32, f32, f32), kind: MarkKind, text: &str) {
    let added = here(|s| match s.marks.add(page, rect, kind, text) {
        // A press on a mark takes it off.
        Err(_) if s.marks.take_off(page, rect.0, rect.1) => Ok(()),
        done => done,
    });
    let Some(added) = added else {
        return;
    };
    match added {
        Ok(()) => ui.set_mark_status(SharedString::new()),
        Err(why) => ui.set_mark_status(why.message(language()).into()),
    }
    show(ui);
}

/// Connects the markup and signature callbacks.
pub fn wire(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_mark_add(move |page, x, y, width, height| {
        let ui = w.unwrap();
        let Some(kind) = current_kind() else {
            return;
        };
        if kind == MarkKind::ReadText {
            crate::ocr::read_area(&ui, page.max(1) as usize, (x, y, width, height));
            return;
        }
        let rect = (x, y, width, height);
        let page = page.max(1) as usize;
        if kind == MarkKind::Picture {
            let w = ui.as_weak();
            crate::dialog::FileDialog::new()
                .add_filter(
                    "Pictures",
                    &["png", "jpg", "jpeg", "webp", "bmp", "PNG", "JPG", "JPEG"],
                )
                .pick_file(move |p| {
                    if let Some(ui) = w.upgrade() {
                        add_mark(&ui, page, rect, kind, &p.to_string_lossy());
                    }
                });
            return;
        }
        add_mark(&ui, page, rect, kind, "");
    });

    let w = ui.as_weak();
    ui.on_mark_find(move |what| {
        let ui = w.unwrap();
        find(
            &ui,
            match what.as_str() {
                "emails" => What::Emails,
                "phones" => What::Phones,
                "cards" => What::Cards,
                _ => What::Words(ui.get_mark_words().trim().to_string()),
            },
        );
    });

    let w = ui.as_weak();
    ui.on_mark_undo(move || {
        let ui = w.unwrap();
        here(|s| s.marks.undo());
        show(&ui);
    });

    let w = ui.as_weak();
    ui.on_mark_cancel(move || {
        let ui = w.unwrap();
        let count = here(|s| s.marks.list().len()).unwrap_or(0);
        if count == 0 || !ui.get_mark_saves() {
            drop_marks(&ui);
            return;
        }
        // Esc and Back are pressed by accident, and there is no way back.
        let (title, text, answers) = match language() {
            Language::English => (
                "Leave without saving?",
                format!("What you put on the pages is lost ({count})."),
                ["Keep going", "Leave"],
            ),
            Language::Arabic => (
                "الخروج دون حفظ؟",
                format!("سيضيع ما وضعته على الصفحات ({count})."),
                ["متابعة", "خروج"],
            ),
        };
        crate::ask::ask(&ui, title, &text, &answers, |ui, answer| {
            if answer == 1 {
                drop_marks(ui);
            }
        });
    });

    let w = ui.as_weak();
    ui.on_mark_apply(move || apply(&w.unwrap()));

    let w = ui.as_weak();
    ui.on_sign_pad_down(move |x, y, ratio| {
        with(|m| {
            m.pad_ratio = ratio;
            m.pad.push(vec![(x, y)]);
        });
        w.unwrap().set_sign_pad_path(pad_path().into());
    });
    let w = ui.as_weak();
    ui.on_sign_pad_move(move |x, y| {
        with(|m| {
            if let Some(stroke) = m.pad.last_mut() {
                let far = stroke
                    .last()
                    .is_none_or(|&(px, py)| (px - x).abs() + (py - y).abs() > 0.004);
                if far {
                    stroke.push((x, y));
                }
            }
        });
        w.unwrap().set_sign_pad_path(pad_path().into());
    });
    let w = ui.as_weak();
    ui.on_sign_pad_clear(move || {
        with(|m| m.pad.clear());
        w.unwrap().set_sign_pad_path(SharedString::new());
    });
    let w = ui.as_weak();
    ui.on_sign_pick_picture(move || {
        let w = w.clone();
        crate::dialog::FileDialog::new()
            .add_filter(
                "Pictures",
                &["png", "jpg", "jpeg", "webp", "bmp", "PNG", "JPG", "JPEG"],
            )
            .pick_file(move |p| {
                let Some(ui) = w.upgrade() else { return };
                ui.set_sign_picture_name(file_name(&p).into());
                with(|m| m.picture = Some(p));
            });
    });
    let w = ui.as_weak();
    ui.on_sign_forget(move |at| {
        let ui = w.unwrap();
        let file = with(|m| {
            let at = usize::try_from(at).ok()?;
            m.kept.get(at).map(|(file, _)| file.clone())
        });
        let Some(file) = file else { return };
        let (title, text, answers) = match language() {
            Language::English => (
                "Delete this signature?",
                "It is deleted from this device. Files that have it keep it.",
                ["Cancel", "Delete"],
            ),
            Language::Arabic => (
                "حذف هذا التوقيع؟",
                "يُحذف من هذا الجهاز، ويبقى في الملفات التي وُضع فيها.",
                ["إلغاء", "حذف"],
            ),
        };
        crate::ask::ask(&ui, title, text, &answers, move |ui, answer| {
            if answer == 1 {
                if let Err(e) = std::fs::remove_file(&file) {
                    ui.set_sign_status(crate::errors::told(e.to_string()));
                }
                list_kept(ui);
                if with(|m| m.kept.is_empty()) {
                    ui.set_sign_tab(0);
                }
            }
        });
    });
    let w = ui.as_weak();
    ui.on_sign_place(move || {
        let ui = w.unwrap();
        let lang = language();
        let typed = ui.get_sign_typed().trim().to_string();
        let signature = with(|m| match ui.get_sign_tab() {
            0 if m.pad.iter().any(|s| !s.is_empty()) => {
                Some(Signature::Drawn(m.pad.clone(), m.pad_ratio))
            }
            1 if !typed.is_empty() => Some(Signature::Typed(typed.clone())),
            2 => m.picture.clone().map(Signature::Picture),
            KEPT => {
                let at = usize::try_from(ui.get_sign_kept_at()).ok();
                at.and_then(|at| m.kept.get(at)).map(|(_, s)| s.clone())
            }
            _ => None,
        });
        if let Some(Signature::Typed(name)) = &signature
            && !hc_pdf::can_write(name)
        {
            ui.set_sign_status(
                match lang {
                    Language::English => {
                        "Typed signatures take Arabic and Latin letters in this beta. Draw it instead."
                    }
                    Language::Arabic => {
                        "التوقيع المكتوب يقبل الحروف العربية واللاتينية فقط في هذا الإصدار. ارسمه بدلًا من ذلك."
                    }
                }
                .into(),
            );
            return;
        }
        let Some(signature) = signature else {
            ui.set_sign_status(
                match lang {
                    Language::English => "Draw, type or pick your signature first.",
                    Language::Arabic => "ارسم توقيعك أو اكتبه أو اختر صورته أولًا.",
                }
                .into(),
            );
            return;
        };
        if ui.get_sign_keep()
            && ui.get_sign_tab() != KEPT
            && let Err(e) = crate::kept_signs::keep(&signature)
        {
            return ui.set_sign_status(crate::errors::told(e));
        }
        with(|m| m.signature = Some(signature));
        ui.set_sign_open(false);
        here(|s| s.drawing = true);
        ui.set_mark_mode(true);
    });
}

/// Marks every place of `what` in the open file, to be looked at before
/// anything is removed.
fn find(ui: &AppWindow, what: What) {
    let Some(source) = with_state(|s| s.file.clone()) else {
        return;
    };
    if ui.get_mark_busy() || matches!(&what, What::Words(w) if w.is_empty()) {
        return;
    }
    let read = crate::pdf_edit::now(&source);
    ui.set_mark_busy(true);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let found = Document::open(&read)
            .and_then(|doc| doc.private(&[what]))
            .map_err(|e| e.to_string());
        let _ = weak.upgrade_in_event_loop(move |ui| {
            // Another file may have come into view meanwhile.
            if with_state(|s| s.file.as_deref() != Some(source.as_path())) {
                return;
            }
            ui.set_mark_busy(false);
            match found {
                Ok(hits) => mark_found(&ui, &hits),
                Err(e) => ui.set_mark_status(crate::errors::told(e)),
            }
        });
    });
}

/// Puts what was found among the marks and shows the first of it.
pub fn mark_found(ui: &AppWindow, hits: &Hits) {
    let places: Vec<(usize, [f32; 4])> = (hits.areas.iter())
        .map(|a| (a.page, [a.x, a.y, a.w, a.h]))
        .collect();
    let Some(added) = here(|s| s.marks.add_found(&places)) else {
        return;
    };
    show(ui);
    if let Some((page, _)) = places.first() {
        crate::go_to(ui, page - 1);
    }
    let count = hits.count;
    let arabic = language() == Language::Arabic;
    let mut told = match (arabic, count, added) {
        (false, 0, _) => "Not found.".to_string(),
        (true, 0, _) => "لم يُعثر على شيء.".to_string(),
        (false, _, 0) => "Everything found is marked already.".to_string(),
        (true, _, 0) => "كل ما عُثر عليه معلَّم من قبل.".to_string(),
        (false, ..) => {
            format!("Found: {count}. Look at each mark before you save; press one to take it off.")
        }
        (true, ..) => {
            format!("عُثر على: {count}. راجع كل علامة قبل الحفظ، واضغط علامة لإزالتها.")
        }
    };
    if !hits.pictures.is_empty() {
        let pages = hits.pictures_written();
        told += &match arabic {
            false => {
                format!(" Scanned pages could not be searched, look at them yourself: {pages}.")
            }
            true => format!(" تعذّر البحث في الصفحات الممسوحة ضوئيًا، راجعها بنفسك: {pages}."),
        };
    }
    ui.set_mark_status(told.into());
}

/// Leaves marking and forgets the marks.
fn drop_marks(ui: &AppWindow) {
    if let Some(file) = with_state(|s| s.file.clone()) {
        forget(&file);
    }
    resume(ui);
}

/// What came of the marks.
enum Done {
    /// The open PDF with them, and the page of the first.
    Changed(Vec<u8>, usize),
    /// A copy.
    Copy(PathBuf),
}

/// Puts the marks on the pages on a worker thread: into the open PDF, or into
/// a copy that is then opened.
fn apply(ui: &AppWindow) {
    let Some(source) = with_state(|s| s.file.clone()) else {
        return;
    };
    let Some((tool, list)) = here(|s| (s.tool, s.marks.list().to_vec())) else {
        return;
    };
    let signature = with(|m| m.signature.clone());
    if list.is_empty() {
        return;
    }
    let lang = language();
    // The open PDF changes in place, to be saved with its other changes.
    let fresh = is_fresh(&source) || in_place(tool);
    let read = crate::pdf_edit::now(&source);
    let folder = if fresh {
        None
    } else {
        match crate::files::results_folder(&source) {
            Ok(folder) => folder,
            Err(()) => return,
        }
    };
    ui.set_mark_busy(true);
    ui.set_mark_status(SharedString::new());
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = (|| -> Result<Done, String> {
            let mut doc = Document::open(&read).map_err(|e| e.to_string())?;
            let mut blacken = Vec::new();
            for m in &list {
                let area = Area {
                    page: m.page,
                    x: m.x,
                    y: m.y,
                    w: m.w,
                    h: m.h,
                };
                let done = match m.kind {
                    MarkKind::Blacken => {
                        blacken.push(area);
                        Ok(())
                    }
                    MarkKind::Picture => doc.place_image_file(std::path::Path::new(&m.text), area),
                    MarkKind::Sign => match &signature {
                        Some(Signature::Drawn(s, ratio)) => doc.place_strokes(s, *ratio, area),
                        Some(Signature::Typed(name)) => doc.place_typed_signature(name, area),
                        Some(Signature::Picture(p)) => doc.place_image_file(p, area),
                        None => Ok(()),
                    },
                    // Copied at once, never saved into the file.
                    MarkKind::ReadText => Ok(()),
                };
                done.map_err(|e| e.to_string())?;
            }
            // Last, so comments on a blackened page are burned in too.
            if !blacken.is_empty() {
                doc.redact(&blacken, 200).map_err(|e| e.to_string())?;
            }
            let bytes = doc.to_bytes().map_err(|e| e.to_string())?;
            if fresh {
                let page = list.first().map_or(1, |m| m.page).max(1) - 1;
                return Ok(Done::Changed(bytes, page));
            }
            let named = match (&folder, source.file_name()) {
                (Some(folder), Some(name)) => folder.join(name),
                _ => source.clone(),
            };
            let out = copy_path(&named, suffix(tool, lang));
            hc_core::files::write(&out, bytes).map_err(|e| e.to_string())?;
            Ok(Done::Copy(out))
        })();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            // Another file may have come into view meanwhile.
            let in_view = with_state(|s| s.file.as_deref() == Some(source.as_path()));
            if in_view {
                ui.set_mark_busy(false);
            }
            match result {
                Ok(Done::Copy(out)) => {
                    forget(&source);
                    if in_view {
                        resume(&ui);
                    }
                    open(&ui, out);
                }
                Ok(Done::Changed(bytes, page)) => {
                    // Out of view, or changed meanwhile, the marks wait on it.
                    if !in_view || crate::pdf_edit::now(&source) != read {
                        return;
                    }
                    match crate::pdf_edit::changed(&ui, &bytes, page) {
                        Ok(()) => {
                            forget(&source);
                            resume(&ui);
                        }
                        Err(e) => ui.set_mark_status(crate::errors::told(e)),
                    }
                }
                Err(e) if in_view => ui.set_mark_status(crate::errors::told(e)),
                Err(e) => {
                    ui.set_message(crate::errors::told(format!("{}: {e}", file_name(&source))))
                }
            }
        });
    });
}
