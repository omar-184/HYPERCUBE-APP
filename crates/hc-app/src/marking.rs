//! Markup mode: drawing boxes on the pages for Blacken, Annotate and Sign,
//! the signature sheet, and saving the marked copy.

use std::cell::RefCell;
use std::path::PathBuf;

use hc_pdf::Document;
use hc_pdf::markup::{Area, Comment, Strokes};
use hc_ui::Language;
use hc_ui::form::{copy_path, suffix};
use hc_ui::marks::{self, MarkKind, Marks};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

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
    tool: &'static str,
    marks: Marks,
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

/// Whether `tool` is drawn on the pages rather than run from a sheet.
pub fn is_marking_tool(tool: &str) -> bool {
    !marks::kinds(tool).is_empty()
}

const ALL: [MarkKind; 7] = [
    MarkKind::Blacken,
    MarkKind::Highlight,
    MarkKind::Underline,
    MarkKind::StrikeOut,
    MarkKind::Box,
    MarkKind::Note,
    MarkKind::Sign,
];

fn kind_index(k: MarkKind) -> i32 {
    ALL.iter().position(|&x| x == k).unwrap_or(0) as i32
}

fn current_kind(ui: &AppWindow) -> Option<MarkKind> {
    let tool = with(|m| m.tool);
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
        (_, Language::English) => "Pick a kind, then drag over the text (click for a note).",
        (_, Language::Arabic) => "اختر النوع، ثم اسحب فوق النص (انقر لإضافة ملاحظة).",
    }
}

fn show(ui: &AppWindow) {
    let items: Vec<MarkItem> = with(|m| {
        m.marks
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
    });
    ui.set_marks(ModelRc::new(VecModel::from(items)));
    ui.set_mark_note(current_kind(ui).is_some_and(MarkKind::takes_text));
}

/// Starts markup mode for `tool` on the open file (asking for one if none
/// is open). Sign first asks for the signature.
pub fn start(ui: &AppWindow, tool: &'static str) {
    if with_state(|s| s.file.is_none() || s.sizes.is_empty()) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PDF", &["pdf", "PDF"])
            .pick_file()
        else {
            return;
        };
        open(ui, path);
    }
    let lang = language();
    with(|m| {
        m.tool = tool;
        m.marks.clear();
    });
    let labels: Vec<SharedString> = marks::kinds(tool)
        .iter()
        .map(|k| k.label(lang).into())
        .collect();
    ui.set_mark_kinds(ModelRc::new(VecModel::from(labels)));
    ui.set_mark_kind(0);
    ui.set_mark_title(title(tool, lang).into());
    ui.set_mark_status(SharedString::new());
    ui.set_mark_note_text(SharedString::new());
    ui.set_mark_busy(false);
    show(ui);
    if tool == "sign" {
        ui.set_sign_status(SharedString::new());
        ui.set_sign_open(true);
    } else {
        ui.set_mark_mode(true);
    }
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

/// Connects the markup and signature callbacks.
pub fn wire(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_mark_add(move |page, x, y, width, height| {
        let ui = w.unwrap();
        let Some(kind) = current_kind(&ui) else {
            return;
        };
        let text = ui.get_mark_note_text().to_string();
        let added = with(|m| {
            m.marks
                .add(page.max(1) as usize, (x, y, width, height), kind, &text)
        });
        match added {
            Ok(()) => {
                ui.set_mark_status(SharedString::new());
                if kind.takes_text() {
                    ui.set_mark_note_text(SharedString::new());
                }
            }
            Err(why) => ui.set_mark_status(why.message(language()).into()),
        }
        show(&ui);
    });

    let w = ui.as_weak();
    ui.on_mark_undo(move || {
        let ui = w.unwrap();
        with(|m| m.marks.undo());
        show(&ui);
    });

    let w = ui.as_weak();
    ui.on_mark_cancel(move || {
        let ui = w.unwrap();
        with(|m| m.marks.clear());
        ui.set_mark_mode(false);
        show(&ui);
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
        let ui = w.unwrap();
        if let Some(p) = rfd::FileDialog::new()
            .add_filter(
                "Pictures",
                &["png", "jpg", "jpeg", "webp", "bmp", "PNG", "JPG", "JPEG"],
            )
            .pick_file()
        {
            ui.set_sign_picture_name(file_name(&p).into());
            with(|m| m.picture = Some(p));
        }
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
            && !hc_pdf::edit::standard_font_can_write(name)
        {
            ui.set_sign_status(
                match lang {
                    Language::English => {
                        "Typed signatures take Latin letters in this beta. Draw it instead."
                    }
                    Language::Arabic => {
                        "التوقيع المكتوب يقبل الحروف اللاتينية فقط في هذا الإصدار. ارسمه بدلًا من ذلك."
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
        ui.set_mark_mode(true);
    });
}

/// Writes the marked copy on a worker thread, then opens it.
fn apply(ui: &AppWindow) {
    let Some(source) = with_state(|s| s.file.clone()) else {
        return;
    };
    let (tool, list, signature) = with(|m| (m.tool, m.marks.list().to_vec(), m.signature.clone()));
    if list.is_empty() {
        return;
    }
    let lang = language();
    ui.set_mark_busy(true);
    ui.set_mark_status(SharedString::new());
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = (|| -> Result<PathBuf, String> {
            let mut doc = Document::open(&source).map_err(|e| e.to_string())?;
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
                    MarkKind::Highlight => doc.comment(area, &Comment::Highlight, [255, 214, 10]),
                    MarkKind::Underline => doc.comment(area, &Comment::Underline, [10, 132, 255]),
                    MarkKind::StrikeOut => doc.comment(area, &Comment::StrikeOut, [255, 59, 48]),
                    MarkKind::Box => doc.comment(area, &Comment::Rectangle, [255, 59, 48]),
                    MarkKind::Note => {
                        doc.comment(area, &Comment::Note(m.text.clone()), [255, 214, 10])
                    }
                    MarkKind::Sign => match &signature {
                        Some(Signature::Drawn(s, ratio)) => doc.place_strokes(s, *ratio, area),
                        Some(Signature::Typed(name)) => doc.place_typed_signature(name, area),
                        Some(Signature::Picture(p)) => doc.place_image_file(p, area),
                        None => Ok(()),
                    },
                };
                done.map_err(|e| e.to_string())?;
            }
            // Last, so comments on a blackened page are burned in too.
            if !blacken.is_empty() {
                doc.redact(&blacken, 200).map_err(|e| e.to_string())?;
            }
            let out = copy_path(&source, suffix(tool, lang));
            doc.save(&out).map_err(|e| e.to_string())?;
            Ok(out)
        })();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_mark_busy(false);
            match result {
                Ok(out) => {
                    with(|m| m.marks.clear());
                    ui.set_mark_mode(false);
                    show(&ui);
                    open(&ui, out);
                }
                Err(e) => ui.set_mark_status(e.into()),
            }
        });
    });
}
