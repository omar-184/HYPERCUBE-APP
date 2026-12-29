//! Markup mode: drawing boxes on the pages for Blacken, Annotate and Sign,
//! the signature sheet, and saving the marked copy.

use std::cell::RefCell;
use std::path::PathBuf;

use hc_pdf::Document;
use hc_pdf::forms::NewKind;
use hc_pdf::markup::{Area, Comment, Strokes};
use hc_ui::Language;
use hc_ui::form::{copy_path, suffix};
use hc_ui::marks::{self, Desk, MarkKind, Session};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::tabs::is_fresh;
use crate::ui::{AppWindow, MarkItem};
use crate::{file_name, language, open, with_state};

/// How the signature is made.
#[derive(Debug, Clone)]
enum Signature {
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
    !marks::kinds(tool).is_empty()
}

/// Every kind, in the order the interface numbers them.
const ALL: [MarkKind; 12] = [
    MarkKind::Blacken,
    MarkKind::Highlight,
    MarkKind::Underline,
    MarkKind::StrikeOut,
    MarkKind::Box,
    MarkKind::Note,
    MarkKind::Sign,
    MarkKind::TextField,
    MarkKind::CheckBox,
    MarkKind::Dropdown,
    MarkKind::Picture,
    MarkKind::ReadText,
];

fn kind_index(k: MarkKind) -> i32 {
    ALL.iter().position(|&x| x == k).unwrap_or(0) as i32
}

fn current_kind(ui: &AppWindow) -> Option<MarkKind> {
    let tool = here(|s| s.tool)?;
    marks::kinds(tool)
        .get(ui.get_mark_kind().max(0) as usize)
        .copied()
}

fn title(tool: &str, lang: Language) -> &'static str {
    match (tool, lang) {
        ("redact", Language::English) => {
            "Drag over what to blacken. It is removed from the copy, not just covered."
        }
        ("redact", Language::Arabic) => "اسحب فوق ما تريد تسويده. يُزال من النسخة، لا يُغطى فقط.",
        ("sign", Language::English) => "Drag a box where the signature goes.",
        ("sign", Language::Arabic) => "اسحب مربعًا حيث تريد التوقيع.",
        ("form", Language::English) => {
            "Pick a kind of field, then drag a box where it goes. Fill it in later with Fill In a Form."
        }
        ("form", Language::Arabic) => {
            "اختر نوع الحقل، ثم اسحب مربعًا حيث تريده. عبّئه لاحقًا بأداة تعبئة نموذج."
        }
        ("picture", Language::English) => "Drag a box where the picture goes, then pick it.",
        ("picture", Language::Arabic) => "اسحب مربعًا حيث تريد الصورة، ثم اخترها.",
        ("ocr-area", Language::English) => {
            "Drag a box over text on the page. Its text is read and copied, ready to paste."
        }
        ("ocr-area", Language::Arabic) => {
            "اسحب مربعًا فوق نص في الصفحة. يُقرأ نصه ويُنسخ، جاهزًا للصق."
        }
        (_, Language::English) => "Pick a kind, then drag over the text (click for a note).",
        (_, Language::Arabic) => "اختر النوع، ثم اسحب فوق النص (انقر لإضافة ملاحظة).",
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
                label: match k.kind {
                    MarkKind::CheckBox => format!("☐ {}", k.text).into(),
                    MarkKind::Picture => SharedString::new(),
                    _ => k.text.as_str().into(),
                },
            })
            .collect()
    })
    .unwrap_or_default();
    ui.set_marks(ModelRc::new(VecModel::from(items)));
}

/// Starts markup mode for `tool` on the open file (asking for one if none
/// is open), with one of its kinds picked. Sign first asks for the signature.
pub fn start(ui: &AppWindow, tool: &'static str, kind: Option<MarkKind>) {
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
    let go = move |ui: &AppWindow| {
        begin(ui, tool);
        let at = kind.and_then(|kind| marks::kinds(tool).iter().position(|&k| k == kind));
        if let Some(i) = at {
            ui.set_mark_kind(i as i32);
        }
    };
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

/// The tool and kind behind a button of the PDF's tabs that starts one kind.
pub fn of_button(id: &str) -> Option<(&'static str, MarkKind)> {
    Some(match id {
        "highlight" => ("annotate", MarkKind::Highlight),
        "underline" => ("annotate", MarkKind::Underline),
        "strike-out" => ("annotate", MarkKind::StrikeOut),
        "box" => ("annotate", MarkKind::Box),
        "note" => ("annotate", MarkKind::Note),
        "picture" => ("picture", MarkKind::Picture),
        "text-field" => ("form", MarkKind::TextField),
        "check-box" => ("form", MarkKind::CheckBox),
        "dropdown" => ("form", MarkKind::Dropdown),
        _ => return None,
    })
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
        ui.set_sign_open(true);
    }
    resume(ui);
}

/// Another file comes into view: this one's marks wait for it.
pub fn park(ui: &AppWindow) {
    let (kind, text) = (ui.get_mark_kind(), ui.get_mark_note_text());
    here(|s| {
        s.kind = kind.max(0) as usize;
        s.text = text.to_string();
    });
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
    let Some((tool, kind, text, drawing)) = here(|s| (s.tool, s.kind, s.text.clone(), s.drawing))
    else {
        ui.set_mark_mode(false);
        show(ui);
        return;
    };
    let labels: Vec<SharedString> = marks::kinds(tool)
        .iter()
        .map(|k| k.label(lang).into())
        .collect();
    ui.set_mark_kinds(ModelRc::new(VecModel::from(labels)));
    let takes: Vec<bool> = marks::kinds(tool).iter().map(|k| k.takes_text()).collect();
    let prompts: Vec<SharedString> = marks::kinds(tool)
        .iter()
        .map(|k| k.prompt(lang).into())
        .collect();
    ui.set_mark_takes_text(ModelRc::new(VecModel::from(takes)));
    ui.set_mark_prompts(ModelRc::new(VecModel::from(prompts)));
    ui.set_mark_kind(kind as i32);
    ui.set_mark_title(title(tool, lang).into());
    // Copying text out of an area changes nothing in the file.
    ui.set_mark_saves(tool != "ocr-area");
    ui.set_mark_in_place(in_place(tool) || with_state(|s| s.file.as_deref().is_some_and(is_fresh)));
    ui.set_mark_status(SharedString::new());
    ui.set_mark_note_text(text.into());
    ui.set_mark_busy(false);
    show(ui);
    ui.set_mark_mode(drawing);
}

/// The pad's strokes as path commands in a box 1000 units wide (and
/// 1000 / ratio tall, matching the pad's viewbox).
fn pad_path() -> String {
    with(|m| {
        let tall = 1000.0 / m.pad_ratio.max(0.05);
        let mut out = String::new();
        for stroke in &m.pad {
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
    })
}

/// Adds a mark of `kind` at `rect` on `page`, with its text (or picture).
fn add_mark(ui: &AppWindow, page: usize, rect: (f32, f32, f32, f32), kind: MarkKind, text: &str) {
    let Some(added) = here(|s| s.marks.add(page, rect, kind, text)) else {
        return;
    };
    match added {
        Ok(()) => {
            ui.set_mark_status(SharedString::new());
            if kind.takes_text() {
                ui.set_mark_note_text(SharedString::new());
            }
        }
        Err(why) => ui.set_mark_status(why.message(language()).into()),
    }
    show(ui);
}

/// Connects the markup and signature callbacks.
pub fn wire(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_mark_add(move |page, x, y, width, height| {
        let ui = w.unwrap();
        let Some(kind) = current_kind(&ui) else {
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
        let text = ui.get_mark_note_text().to_string();
        add_mark(&ui, page, rect, kind, &text);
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
        with(|m| m.signature = Some(signature));
        ui.set_sign_open(false);
        here(|s| s.drawing = true);
        ui.set_mark_mode(true);
    });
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
            let mut fields = Vec::new();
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
                    MarkKind::Highlight => doc.comment(area, &Comment::Highlight, [255, 214, 10]),
                    MarkKind::Underline => doc.comment(area, &Comment::Underline, [10, 132, 255]),
                    MarkKind::StrikeOut => doc.comment(area, &Comment::StrikeOut, [255, 59, 48]),
                    MarkKind::Box => doc.comment(area, &Comment::Rectangle, [255, 59, 48]),
                    MarkKind::Note => {
                        doc.comment(area, &Comment::Note(m.text.clone()), [255, 214, 10])
                    }
                    MarkKind::TextField | MarkKind::CheckBox | MarkKind::Dropdown => {
                        fields.push((m.clone(), area));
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
            let mut bytes = doc.to_bytes().map_err(|e| e.to_string())?;
            if !fields.is_empty() {
                let mut taken: Vec<String> = hc_pdf::forms::fields(&bytes)
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .map(|f| f.name)
                    .collect();
                for (m, area) in fields {
                    let (name, kind) = field_spec(&m, &taken, lang);
                    bytes = hc_pdf::forms::add_field(&bytes, &name, &kind, area)
                        .map_err(|e| e.to_string())?;
                    taken.push(name);
                }
            }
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

/// A new field's name and kind from its box. Text and check boxes are
/// named by the bar's text; a dropdown's text is its options, with an
/// optional "Name:" first. Missing or taken names get a number.
fn field_spec(m: &marks::Mark, taken: &[String], lang: Language) -> (String, NewKind) {
    let (wanted, kind) = match m.kind {
        MarkKind::Dropdown => {
            let (name, options) = match m.text.split_once([':', '：']) {
                Some((n, o)) => (n.trim().to_string(), o),
                None => (String::new(), m.text.as_str()),
            };
            let options = options
                .split([',', '،'])
                .map(|o| o.trim().to_string())
                .filter(|o| !o.is_empty())
                .collect();
            (name, NewKind::Choice(options))
        }
        MarkKind::CheckBox => (m.text.trim().to_string(), NewKind::Check),
        _ => (m.text.trim().to_string(), NewKind::Text(m.h > 0.06)),
    };
    let named = wanted.replace('.', " ");
    let base = if named.is_empty() {
        let (en, ar) = match m.kind {
            MarkKind::CheckBox => ("Check box", "مربع اختيار"),
            MarkKind::Dropdown => ("Choice", "اختيار"),
            _ => ("Text", "نص"),
        };
        match lang {
            Language::English => en.to_string(),
            Language::Arabic => ar.to_string(),
        }
    } else {
        named.clone()
    };
    let name = if !named.is_empty() && !taken.contains(&base) {
        base
    } else {
        (1..)
            .map(|n| format!("{base} {n}"))
            .find(|n| !taken.contains(n))
            .expect("some number is free")
    };
    (name, kind)
}
