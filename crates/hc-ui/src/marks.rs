//! Marks drawn on the pages in markup mode (Blacken, Annotate, Sign):
//! what each tool offers, the list of boxes drawn so far, and undo.
//!
//! Boxes are kept as fractions of the page as the reader sees it, from its
//! top-left corner, the same as `hc_pdf::markup::Area`.

use std::path::{Path, PathBuf};

use crate::Language;

/// What a box does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
    /// Black out and remove what is under it.
    Blacken,
    /// See-through yellow.
    Highlight,
    /// A line under it.
    Underline,
    /// A line through it.
    StrikeOut,
    /// A red rectangle around it.
    Box,
    /// A note with text.
    Note,
    /// The signature, fitted inside.
    Sign,
    /// A form text box (the bar's text names it).
    TextField,
    /// A form check box (the bar's text names it).
    CheckBox,
    /// A form dropdown: the bar's text gives its options.
    Dropdown,
    /// New text written in the box.
    AddText,
    /// The text in the box written again with the bar's text.
    Retype,
    /// A picture fitted inside (its file is the mark's text).
    Picture,
    /// Read the text inside the box (OCR) and copy it.
    ReadText,
}

impl MarkKind {
    /// Name on the markup bar.
    pub fn label(self, lang: Language) -> &'static str {
        let (en, ar) = match self {
            MarkKind::Blacken => ("Blacken", "تسويد"),
            MarkKind::Highlight => ("Highlight", "تظليل"),
            MarkKind::Underline => ("Underline", "تسطير"),
            MarkKind::StrikeOut => ("Strike out", "شطب"),
            MarkKind::Box => ("Box", "مربع"),
            MarkKind::Note => ("Note", "ملاحظة"),
            MarkKind::Sign => ("Signature", "توقيع"),
            MarkKind::TextField => ("Text box", "مربع نص"),
            MarkKind::CheckBox => ("Check box", "مربع اختيار"),
            MarkKind::Dropdown => ("Dropdown", "قائمة منسدلة"),
            MarkKind::AddText => ("Add text", "إضافة نص"),
            MarkKind::Retype => ("Change text", "تغيير النص"),
            MarkKind::Picture => ("Picture", "صورة"),
            MarkKind::ReadText => ("Copy text", "نسخ النص"),
        };
        match lang {
            Language::English => en,
            Language::Arabic => ar,
        }
    }

    /// Whether the mark carries text typed on the bar.
    pub fn takes_text(self) -> bool {
        use MarkKind::*;
        matches!(
            self,
            Note | TextField | CheckBox | Dropdown | AddText | Retype
        )
    }

    /// Whether the bar's text must be filled in first.
    pub fn needs_text(self) -> bool {
        use MarkKind::*;
        matches!(self, Note | Dropdown | AddText)
    }

    /// What the bar's text box asks for.
    pub fn prompt(self, lang: Language) -> &'static str {
        use MarkKind::*;
        let (en, ar) = match self {
            Note => (
                "Note text, then click on the page",
                "نص الملاحظة، ثم انقر على الصفحة",
            ),
            TextField | CheckBox => (
                "Field name (optional), then drag a box",
                "اسم الحقل (اختياري)، ثم اسحب مربعًا",
            ),
            Dropdown => (
                "Name: options separated by commas, e.g. City: Cairo, Giza",
                "الاسم: الخيارات مفصولة بفواصل، مثل المدينة: القاهرة، الجيزة",
            ),
            AddText => (
                "Text to add, then drag a box",
                "النص المراد إضافته، ثم اسحب مربعًا",
            ),
            Retype => (
                "New text (empty deletes), then drag over the old text",
                "النص الجديد (فارغ للحذف)، ثم اسحب فوق النص القديم",
            ),
            _ => ("", ""),
        };
        match lang {
            Language::English => en,
            Language::Arabic => ar,
        }
    }
}

/// The kinds a tool offers, in bar order; empty for other tools.
pub fn kinds(tool: &str) -> &'static [MarkKind] {
    use MarkKind::*;
    match tool {
        "redact" => &[Blacken],
        "annotate" => &[Highlight, Underline, StrikeOut, Box, Note],
        "sign" => &[Sign],
        "form" => &[TextField, CheckBox, Dropdown],
        "edit" => &[Retype, AddText, Picture],
        "ocr-area" => &[ReadText],
        _ => &[],
    }
}

/// One box drawn on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    /// Page, from 1.
    pub page: usize,
    /// Left, top, width and height in fractions of the page.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
    /// What it does.
    pub kind: MarkKind,
    /// A note's text.
    pub text: String,
}

/// Why a box was not added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// A note needs its text typed first.
    NoText,
    /// The box is too small to be meant (a stray click).
    TooSmall,
}

impl Refused {
    /// What to tell the user.
    pub fn message(self, lang: Language) -> &'static str {
        match (self, lang) {
            (Refused::NoText, Language::English) => "Type the text in the bar first.",
            (Refused::NoText, Language::Arabic) => "اكتب النص في الشريط أولًا.",
            (Refused::TooSmall, Language::English) => "Drag to draw a box.",
            (Refused::TooSmall, Language::Arabic) => "اسحب لرسم مربع.",
        }
    }
}

/// Smallest box side kept, as a fraction of the page.
const MIN_SIDE: f32 = 0.006;

/// The boxes drawn so far, oldest first.
#[derive(Debug, Clone, Default)]
pub struct Marks {
    list: Vec<Mark>,
}

impl Marks {
    /// Adds a box. A click (no drag) is enough for a note, which gets a
    /// small box; a signature box is at least 6% of the page wide.
    pub fn add(
        &mut self,
        page: usize,
        (x, y, w, h): (f32, f32, f32, f32),
        kind: MarkKind,
        text: &str,
    ) -> Result<(), Refused> {
        let text = text.trim();
        if kind.needs_text() && text.is_empty() {
            return Err(Refused::NoText);
        }
        let (mut w, mut h) = (w.abs(), h.abs());
        if kind == MarkKind::Note {
            w = w.max(0.04);
            h = h.max(0.03);
        } else if w < MIN_SIDE || h < MIN_SIDE {
            return Err(Refused::TooSmall);
        }
        if kind == MarkKind::Sign && w < 0.06 {
            h *= 0.06 / w;
            w = 0.06;
        }
        let x = x.clamp(0.0, 1.0 - w.min(1.0));
        let y = y.clamp(0.0, 1.0 - h.min(1.0));
        self.list.push(Mark {
            page,
            x,
            y,
            w: w.min(1.0),
            h: h.min(1.0),
            kind,
            text: if kind.takes_text() || kind == MarkKind::Picture {
                text.to_string()
            } else {
                String::new()
            },
        });
        Ok(())
    }

    /// Takes back the last box.
    pub fn undo(&mut self) -> Option<Mark> {
        self.list.pop()
    }

    /// Removes every box.
    pub fn clear(&mut self) {
        self.list.clear();
    }

    /// The boxes, oldest first.
    pub fn list(&self) -> &[Mark] {
        &self.list
    }

    /// Whether nothing has been drawn.
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
}

/// The marks being drawn on one open file, and with what.
#[derive(Debug, Clone, Default)]
pub struct Session {
    /// The tool they are drawn with.
    pub tool: &'static str,
    /// The boxes so far.
    pub marks: Marks,
    /// The kind picked on the bar, counted in [`kinds`].
    pub kind: usize,
    /// The text typed on the bar.
    pub text: String,
    /// Whether boxes can be drawn yet (Sign asks for the signature first).
    pub drawing: bool,
}

/// Every file's own marks. They are looked up by the file they were
/// started on, so they never show on, or are saved into, another one.
#[derive(Debug, Clone, Default)]
pub struct Desk {
    sessions: Vec<(PathBuf, Session)>,
}

impl Desk {
    /// Starts afresh with `tool` on `file`.
    pub fn begin(&mut self, file: &Path, tool: &'static str) -> &mut Session {
        self.end(file);
        let session = Session {
            tool,
            ..Session::default()
        };
        self.sessions.push((file.to_path_buf(), session));
        &mut self.sessions.last_mut().expect("just added").1
    }

    /// The marks on `file`, if any are being drawn there.
    pub fn on(&mut self, file: &Path) -> Option<&mut Session> {
        self.sessions
            .iter_mut()
            .find(|(f, _)| f == file)
            .map(|(_, s)| s)
    }

    /// `file` is done with: saved, cancelled or closed.
    pub fn end(&mut self, file: &Path) {
        self.sessions.retain(|(f, _)| f != file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_offer_their_kinds() {
        assert_eq!(kinds("redact"), &[MarkKind::Blacken]);
        assert_eq!(kinds("annotate").len(), 5);
        assert_eq!(kinds("sign"), &[MarkKind::Sign]);
        assert!(kinds("merge").is_empty());
        assert_eq!(kinds("form").len(), 3);
        assert_eq!(kinds("edit")[0], MarkKind::Retype);
        assert!(MarkKind::Retype.takes_text() && !MarkKind::Retype.needs_text());
        assert_ne!(MarkKind::Dropdown.prompt(Language::Arabic), "");
        for k in kinds("annotate") {
            assert_ne!(k.label(Language::Arabic), k.label(Language::English));
        }
    }

    #[test]
    fn boxes_are_checked_and_kept_on_the_page() {
        let mut m = Marks::default();
        assert_eq!(
            m.add(1, (0.5, 0.5, 0.001, 0.2), MarkKind::Blacken, ""),
            Err(Refused::TooSmall)
        );
        assert_eq!(
            m.add(1, (0.5, 0.5, 0.0, 0.0), MarkKind::Note, " "),
            Err(Refused::NoText)
        );
        m.add(2, (0.5, 0.5, 0.0, 0.0), MarkKind::Note, " check ")
            .unwrap();
        let note = &m.list()[0];
        assert_eq!((note.page, note.text.as_str()), (2, "check"));
        assert!(note.w > 0.0 && note.h > 0.0);
        // Dragged past the edge: pulled back inside.
        m.add(1, (0.9, 0.95, 0.3, 0.2), MarkKind::Highlight, "ignored")
            .unwrap();
        let hl = &m.list()[1];
        assert!(hl.x + hl.w <= 1.0 + 1e-6 && hl.y + hl.h <= 1.0 + 1e-6);
        assert!(hl.text.is_empty());
        // A tiny signature box grows to a usable size, keeping its shape.
        m.add(1, (0.1, 0.1, 0.03, 0.01), MarkKind::Sign, "")
            .unwrap();
        let s = &m.list()[2];
        assert!((s.w - 0.06).abs() < 1e-6 && (s.h - 0.02).abs() < 1e-6);
        assert_eq!(m.undo().map(|m| m.kind), Some(MarkKind::Sign));
        assert_eq!(m.list().len(), 2);
        m.clear();
        assert!(m.is_empty());
    }

    #[test]
    fn marks_stay_with_the_file_they_were_drawn_on() {
        let (lab, report) = (Path::new("lab.pdf"), Path::new("report.pdf"));
        let mut desk = Desk::default();
        desk.begin(lab, "redact")
            .marks
            .add(1, (0.1, 0.1, 0.2, 0.2), MarkKind::Blacken, "")
            .unwrap();
        // the other file shows none, and its own do not touch the first's
        assert!(desk.on(report).is_none());
        desk.begin(report, "sign");
        assert!(desk.on(report).unwrap().marks.is_empty());
        desk.end(report);
        let back = desk.on(lab).unwrap();
        assert_eq!((back.tool, back.marks.list().len()), ("redact", 1));
        // starting again on the same file starts empty
        assert!(desk.begin(lab, "annotate").marks.is_empty());
        desk.end(lab);
        assert!(desk.on(lab).is_none());
    }
}
