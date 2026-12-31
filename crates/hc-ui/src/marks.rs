//! Marks drawn on the pages in markup mode (Blacken, Sign, Picture):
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
    /// The signature, fitted inside.
    Sign,
    /// A picture fitted inside (its file is the mark's text).
    Picture,
    /// Read the text inside the box (OCR) and copy it.
    ReadText,
}

/// What a tool draws; none for tools that do not draw on the pages.
pub fn kind(tool: &str) -> Option<MarkKind> {
    Some(match tool {
        "redact" => MarkKind::Blacken,
        "sign" => MarkKind::Sign,
        "picture" => MarkKind::Picture,
        "ocr-area" => MarkKind::ReadText,
        _ => return None,
    })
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
    /// The file of a picture.
    pub text: String,
    /// Which step put it there; marks found together are one step.
    step: usize,
}

/// Why a box was not added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The box is too small to be meant (a stray click).
    TooSmall,
}

impl Refused {
    /// What to tell the user.
    pub fn message(self, lang: Language) -> &'static str {
        match (self, lang) {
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
    /// How many steps there were.
    steps: usize,
}

impl Marks {
    /// Adds a box. A signature box is at least 6% of the page wide.
    pub fn add(
        &mut self,
        page: usize,
        (x, y, w, h): (f32, f32, f32, f32),
        kind: MarkKind,
        text: &str,
    ) -> Result<(), Refused> {
        let (mut w, mut h) = (w.abs(), h.abs());
        if w < MIN_SIDE || h < MIN_SIDE {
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
            text: text.to_string(),
            step: self.steps,
        });
        self.steps += 1;
        Ok(())
    }

    /// Adds boxes to blacken that were found together: page, left, top, width
    /// and height. Those that lie under one that is there are left out. Says
    /// how many were added.
    pub fn add_found(&mut self, found: &[(usize, [f32; 4])]) -> usize {
        let had = self.list.len();
        for &(page, [x, y, w, h]) in found {
            let (x1, y1) = ((x + w).min(1.0), (y + h).min(1.0));
            let (x, y) = (x.max(0.0), y.max(0.0));
            const NEAR: f32 = 0.002;
            let there = self.list.iter().any(|m| {
                m.page == page
                    && m.x <= x + NEAR
                    && m.y <= y + NEAR
                    && m.x + m.w >= x1 - NEAR
                    && m.y + m.h >= y1 - NEAR
            });
            if !there && x1 > x && y1 > y {
                self.list.push(Mark {
                    page,
                    x,
                    y,
                    w: x1 - x,
                    h: y1 - y,
                    kind: MarkKind::Blacken,
                    text: String::new(),
                    step: self.steps,
                });
            }
        }
        self.steps += 1;
        self.list.len() - had
    }

    /// Takes back the last step.
    pub fn undo(&mut self) {
        let last = self.list.iter().map(|m| m.step).max();
        self.list.retain(|m| Some(m.step) != last);
    }

    /// Takes off the box at a point of a page, the one drawn last. False
    /// where there is none.
    pub fn take_off(&mut self, page: usize, x: f32, y: f32) -> bool {
        let at = self.list.iter().rposition(|m| {
            m.page == page && (m.x..=m.x + m.w).contains(&x) && (m.y..=m.y + m.h).contains(&y)
        });
        at.map(|at| self.list.remove(at)).is_some()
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
    /// The words typed on the bar, to be found and blackened.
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
    fn found_places_are_one_step_and_can_be_taken_off() {
        assert_eq!(kind("redact"), Some(MarkKind::Blacken));
        assert_eq!(kind("merge"), None);
        let mut m = Marks::default();
        let found = [(1, [0.1, 0.1, 0.2, 0.05]), (3, [0.5, 0.5, 0.1, 0.05])];
        assert_eq!(m.add_found(&found), 2);
        // Found once more, with a new one that leaves the page.
        let more = [found[1], (2, [0.95, 0.2, 0.2, 0.05])];
        assert_eq!(m.add_found(&more), 1);
        assert!((m.list()[2].w - 0.05).abs() < 1e-6);
        m.undo();
        assert_eq!(m.list().len(), 2);
        assert!(!m.take_off(1, 0.5, 0.52));
        assert!(m.take_off(3, 0.55, 0.52));
        assert_eq!(m.list().len(), 1);
        m.undo();
        assert!(m.is_empty());
    }

    #[test]
    fn boxes_are_checked_and_kept_on_the_page() {
        let mut m = Marks::default();
        assert_eq!(
            m.add(1, (0.5, 0.5, 0.001, 0.2), MarkKind::Blacken, ""),
            Err(Refused::TooSmall)
        );
        m.add(2, (0.5, 0.5, 0.2, 0.1), MarkKind::Picture, "a.png")
            .unwrap();
        let picture = &m.list()[0];
        assert_eq!((picture.page, picture.text.as_str()), (2, "a.png"));
        // Dragged past the edge: pulled back inside.
        m.add(1, (0.9, 0.95, 0.3, 0.2), MarkKind::Blacken, "")
            .unwrap();
        let black = &m.list()[1];
        assert!(black.x + black.w <= 1.0 + 1e-6 && black.y + black.h <= 1.0 + 1e-6);
        // A tiny signature box grows to a usable size, keeping its shape.
        m.add(1, (0.1, 0.1, 0.03, 0.01), MarkKind::Sign, "")
            .unwrap();
        let s = &m.list()[2];
        assert!((s.w - 0.06).abs() < 1e-6 && (s.h - 0.02).abs() < 1e-6);
        m.undo();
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
        assert!(desk.begin(lab, "sign").marks.is_empty());
        desk.end(lab);
        assert!(desk.on(lab).is_none());
    }
}
