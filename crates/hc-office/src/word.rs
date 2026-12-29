//! Word files edited on the page: the text, its looks, the pages it falls
//! on, and what a click or a key does to it.
//!
//! The work is done by WordCraft's engine (see docs/specs/v0.4.md). This
//! module is the only place that knows it: the app and the `hc` command
//! speak of pages, points, and the plain commands below. Positions and
//! sizes are in points (1/72 inch) from the top left corner of a page.
//! Which side text starts from is the text's own affair: left and right
//! here always mean the sides of the page.

use std::sync::{Arc, Once, OnceLock};

use serde_json::{Value, json};
use wordcraft_engine::doc::props::Align as EngineAlign;
use wordcraft_engine::doc::styles::{Style, StyleKind, StyleSheet};
use wordcraft_engine::doc::{Document, Pos, StoryRef};
use wordcraft_engine::layout::DocLayout;
use wordcraft_engine::render::{render_area_to, render_page};
use wordcraft_engine::{Selection, Session, io};
use wordcraft_fonts::FontDb;

mod clips;
mod equations;
mod hands;
mod models;
mod spelling;
mod things;
mod views;
pub mod zotero;

pub use hands::{Hand, Trace};
pub use spelling::Doubt;
pub use things::{Frame, Hold};
pub use views::{Mark, ScreenLines};

use crate::tools::{self, Raw, Tool};
use crate::{NEEDS_PASSWORD, OfficeError, Result, WRONG_PASSWORD};

/// Where text stands between the margins, as seen on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    /// At the left margin.
    #[default]
    Left,
    /// In the middle.
    Center,
    /// At the right margin.
    Right,
    /// Stretched to both margins.
    Justify,
}

/// The kind of list a paragraph is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum List {
    /// None.
    #[default]
    None,
    /// Bullets.
    Bullets,
    /// Numbers.
    Numbers,
}

/// A place the caret can go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    /// One letter to the left.
    Left,
    /// One letter to the right.
    Right,
    /// A line up.
    Up,
    /// A line down.
    Down,
    /// A word to the left.
    WordLeft,
    /// A word to the right.
    WordRight,
    /// The start of the line.
    LineStart,
    /// The end of the line.
    LineEnd,
    /// The start of the document.
    Start,
    /// The end of the document.
    End,
    /// A page up.
    PageUp,
    /// A page down.
    PageDown,
}

/// A change made at the caret or to the selected text.
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    /// Types text; each line of it becomes a paragraph.
    Type(String),
    /// Starts a new paragraph.
    Paragraph,
    /// Starts a new line in the same paragraph.
    Line,
    /// Starts a new page.
    PageBreak,
    /// The Tab key: the next cell in a table, a deeper list level, or a tab.
    Tab,
    /// Shift+Tab.
    BackTab,
    /// Deletes the selection, or the letter before the caret.
    Backspace,
    /// Deletes the selection, or the letter after the caret.
    Delete,
    /// Deletes the word before the caret.
    BackspaceWord,
    /// Deletes the word after the caret.
    DeleteWord,
    /// Bold on or off.
    Bold,
    /// Italic on or off.
    Italic,
    /// Underline on or off.
    Underline,
    /// Strikethrough on or off.
    Strike,
    /// Below the line, small.
    Subscript,
    /// Above the line, small.
    Superscript,
    /// The font, by name.
    Font(String),
    /// The text size in points.
    Size(f32),
    /// The next larger size.
    Larger,
    /// The next smaller size.
    Smaller,
    /// The text colour, `RRGGBB` or `auto`.
    Color(String),
    /// The highlight behind text: a Word highlight name (`yellow`), or `none`.
    Highlight(String),
    /// Takes the text's own looks off, back to its style.
    ClearFormat,
    /// A paragraph style, by name (`Heading 1`).
    Style(String),
    /// Where the paragraph stands.
    Align(Align),
    /// Which way the paragraph reads: true from right to left.
    RightToLeft(bool),
    /// Bullets on or off.
    Bullets,
    /// Numbers on or off.
    Numbers,
    /// Further from the margin.
    Indent,
    /// Closer to the margin.
    Outdent,
    /// Space between lines, as a multiple of single spacing.
    LineSpacing(f32),
    /// A table of rows and columns.
    Table(u32, u32),
    /// A row above the caret's.
    RowAbove,
    /// A row below the caret's.
    RowBelow,
    /// A column to the left of the caret's.
    ColumnLeft,
    /// A column to the right of the caret's.
    ColumnRight,
    /// Deletes the caret's row.
    DeleteRow,
    /// Deletes the caret's column.
    DeleteColumn,
    /// Deletes the whole table.
    DeleteTable,
    /// A picture (PNG, JPEG or GIF), fitted between the margins.
    Picture(Vec<u8>),
    /// A link to an address on the selected text, or the address itself.
    Link(String),
}

impl Edit {
    /// The change that goes by a name, as toolbar buttons and `hc office
    /// word` give it: `bold`, `size:12`, `style:Heading 1`, `table:3x4`.
    pub fn named(id: &str) -> Option<Edit> {
        if let Some((kind, value)) = id.split_once(':') {
            return Some(match kind {
                "style" => Edit::Style(value.into()),
                "font" => Edit::Font(value.into()),
                "size" => Edit::Size(value.parse().ok()?),
                "spacing" => Edit::LineSpacing(value.parse().ok()?),
                "color" => Edit::Color(value.into()),
                "highlight" => Edit::Highlight(value.into()),
                "table" => {
                    let (rows, cols) = value.split_once('x')?;
                    Edit::Table(rows.parse().ok()?, cols.parse().ok()?)
                }
                "link" => Edit::Link(value.into()),
                "type" => Edit::Type(value.into()),
                _ => return None,
            });
        }
        Some(match id {
            "bold" => Edit::Bold,
            "italic" => Edit::Italic,
            "underline" => Edit::Underline,
            "strike" => Edit::Strike,
            "subscript" => Edit::Subscript,
            "superscript" => Edit::Superscript,
            "larger" => Edit::Larger,
            "smaller" => Edit::Smaller,
            "clear-format" => Edit::ClearFormat,
            "left" => Edit::Align(Align::Left),
            "center" => Edit::Align(Align::Center),
            "right" => Edit::Align(Align::Right),
            "justify" => Edit::Align(Align::Justify),
            "rtl" => Edit::RightToLeft(true),
            "ltr" => Edit::RightToLeft(false),
            "bullets" => Edit::Bullets,
            "numbers" => Edit::Numbers,
            "indent" => Edit::Indent,
            "outdent" => Edit::Outdent,
            "page-break" => Edit::PageBreak,
            "paragraph" => Edit::Paragraph,
            "line" => Edit::Line,
            "tab" => Edit::Tab,
            "back-tab" => Edit::BackTab,
            "backspace" => Edit::Backspace,
            "delete" => Edit::Delete,
            "row-above" => Edit::RowAbove,
            "row-below" => Edit::RowBelow,
            "column-left" => Edit::ColumnLeft,
            "column-right" => Edit::ColumnRight,
            "delete-row" => Edit::DeleteRow,
            "delete-column" => Edit::DeleteColumn,
            "delete-table" => Edit::DeleteTable,
            _ => return None,
        })
    }
}

/// The looks of the selected text, for the toolbar.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Looks {
    /// All of it is bold.
    pub bold: bool,
    /// All of it is italic.
    pub italic: bool,
    /// All of it is underlined.
    pub underline: bool,
    /// All of it is struck through.
    pub strike: bool,
    /// Its font, when it has one only.
    pub font: Option<String>,
    /// Its size in points, when it has one only.
    pub size: Option<f32>,
    /// The paragraph's style.
    pub style: String,
    /// Where the paragraph stands.
    pub align: Align,
    /// The paragraph reads from right to left.
    pub rtl: bool,
    /// The list it is in.
    pub list: List,
    /// The caret is in a table.
    pub table: bool,
}

/// A rectangle on a page, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    /// The page, from 0.
    pub page: usize,
    /// Left side.
    pub x: f32,
    /// Top side.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

/// A drawn page: `width` by `height` pixels of red, green, blue and
/// (premultiplied) alpha bytes.
#[derive(Clone)]
pub struct Picture {
    /// Pixels across.
    pub width: u32,
    /// Pixels down.
    pub height: u32,
    /// The bytes, row by row.
    pub rgba: Vec<u8>,
}

impl Picture {
    /// The picture as a PNG file.
    pub fn to_png(&self) -> Vec<u8> {
        wordcraft_engine::render::Rendered {
            width: self.width,
            height: self.height,
            pixels: self.rgba.clone(),
        }
        .to_png()
    }
}

/// Text on its way to the clipboard.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Copied {
    /// The plain text.
    pub text: String,
    /// The same with its looks, for programs that read HTML.
    pub html: String,
}

/// An open Word file.
pub struct Word {
    s: Session,
    /// The other end of a word or paragraph selected by clicks, while a
    /// drag extends it.
    grip: Option<(Pos, Pos)>,
    /// The picture or shape held by a press.
    drag: Option<things::Drag>,
    /// The tool used on the page, and what it or the pointer holds.
    hand: Option<Hand>,
    grasp: Option<hands::Grasp>,
    /// What the system clipboard holds, for the paste tools.
    outside: Copied,
    /// What the spelling check found.
    found: spelling::Found,
    /// Two parts of the document are in view.
    split: bool,
}

/// The styles every file can use, whether it lists them or not.
const BASIC_STYLES: [&str; 7] = [
    "Normal",
    "Title",
    "Subtitle",
    "Heading 1",
    "Heading 2",
    "Heading 3",
    "Quote",
];

/// The names of the styles of one kind, each once.
fn names_of<'a>(all: impl Iterator<Item = &'a Style>, kind: StyleKind) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in all.filter(|s| s.kind == kind) {
        if !out.contains(&s.name) {
            out.push(s.name.clone());
        }
    }
    out
}

/// Every `key` in an answer, however deep.
fn ids(v: &Value, key: &str) -> Vec<String> {
    match v {
        Value::Array(all) => all.iter().flat_map(|v| ids(v, key)).collect(),
        Value::Object(map) => map
            .iter()
            .flat_map(|(k, v)| match v.as_str() {
                Some(id) if k == key => vec![id.to_string()],
                _ => ids(v, key),
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn fail(e: impl std::fmt::Display) -> OfficeError {
    OfficeError(e.to_string())
}

/// The fonts the engines cannot find themselves, with their names: the
/// Arabic font the app carries, and on Android the system's (the engines do
/// not know where Android keeps them).
pub(crate) fn own_fonts() -> Vec<(Vec<u8>, String)> {
    let mut files = Vec::new();
    if cfg!(target_os = "android") {
        for name in [
            "Roboto-Regular.ttf",
            "NotoNaskhArabic-Regular.ttf",
            "NotoNaskhArabic-Bold.ttf",
            "NotoSerif-Regular.ttf",
            "NotoSerif-Bold.ttf",
            "NotoSerif-Italic.ttf",
            "NotoSerif-BoldItalic.ttf",
        ] {
            if let Ok(data) = std::fs::read(format!("/system/fonts/{name}")) {
                files.push((data, name.split('-').next().unwrap_or(name).to_string()));
            }
        }
    }
    files.push((hc_pdf::arabic_font().to_vec(), "Noto Sans Arabic".into()));
    files.push((hc_pdf::signs_font().to_vec(), "Hypercube Signs".into()));
    files
}

pub(crate) fn fonts() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        FontDb::global().add_document_fonts(own_fonts());
    });
    crate::fonts::load();
}

pub(crate) fn base64(data: &[u8]) -> String {
    const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for part in data.chunks(3) {
        let n = u32::from(part[0]) << 16
            | u32::from(*part.get(1).unwrap_or(&0)) << 8
            | u32::from(*part.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= part.len() {
                out.push(char::from(SET[(n >> (18 - 6 * i)) as usize & 63]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

impl Word {
    /// Opens a Word file from its bytes: .docx, or an old .doc (which is
    /// only ever saved as a .docx). `name` tells which by its extension.
    pub fn open(name: &str, bytes: &[u8]) -> Result<Self> {
        Self::open_with(name, bytes, None)
    }

    /// The same for a file with a password, which it is then saved with
    /// again. [`crate::asks_password`] tells whether an error is that one
    /// is missing or wrong.
    pub fn open_with(name: &str, bytes: &[u8], password: Option<&str>) -> Result<Self> {
        fonts();
        crate::package::check_size(bytes)?;
        // The engine opens a file with a password itself: this only looks
        // for models under it.
        let under = (password.filter(|_| craft_offcrypto::is_encrypted(bytes)))
            .and_then(|p| craft_offcrypto::decrypt(bytes, Some(p)).ok());
        let ready = crate::models::parts::open(under.as_deref().unwrap_or(bytes));
        let (doc, locked) = match &ready {
            Some(ready) => {
                io::open_bytes_with(name, ready, None).map(|(d, _)| (d, under.is_some()))
            }
            None => io::open_bytes_with(name, bytes, password),
        }
        .map_err(|e| {
            if io::needs_password(&e) {
                OfficeError(NEEDS_PASSWORD.into())
            } else if io::wrong_password(&e) {
                OfficeError(WRONG_PASSWORD.into())
            } else {
                crate::unreadable(&e)
            }
        })?;
        let mut w = Self::from_doc(doc);
        w.s.password = password.filter(|_| locked).map(io::Password::new);
        Ok(w)
    }

    /// Signs what is written from now on with the person's name as it is
    /// now ([`crate::author`]).
    pub fn sign(&mut self) {
        self.s.author = crate::author::name();
    }

    /// Whether changes to the file are marked, with who made them.
    pub fn tracks(&self) -> bool {
        self.s.doc.settings.track_changes
    }

    /// Whether the file is saved with a password.
    pub fn locked(&self) -> bool {
        self.s.password.is_some()
    }

    fn from_doc(doc: Document) -> Self {
        let mut s = Session::new(doc);
        s.author = crate::author::name();
        // The spelling check is this module's own, off until switched on:
        // without added dictionaries there is only English.
        s.view.proofing = false;
        s.prefs.check_spelling = false;
        Self {
            s,
            split: false,
            grip: None,
            drag: None,
            hand: None,
            grasp: None,
            outside: Copied::default(),
            found: spelling::Found::default(),
        }
    }

    /// The file as .docx bytes, locked with its password if it has one.
    pub fn to_docx(&self) -> Result<Vec<u8>> {
        let password = self.s.password.as_ref().map(io::Password::as_str);
        let options = io::ExportOptions::default();
        let save = |password| {
            io::save_bytes_with("document.docx", &self.s.doc, password, &options)
                .map_err(OfficeError)
        };
        if !(self.s.doc.media.values()).any(|m| crate::models::is_model(m)) {
            return save(password);
        }
        let plain = crate::models::parts::save(save(None)?)?;
        match password {
            Some(p) => craft_offcrypto::encrypt(&plain, p).map_err(|e| OfficeError(e.to_string())),
            None => Ok(plain),
        }
    }

    /// The pages as a PDF file.
    pub fn to_pdf(&self) -> Result<Vec<u8>> {
        let pdf = io::save_bytes("document.pdf", &self.s.doc).map_err(OfficeError)?;
        hc_pdf::name_joined_shapes(pdf).map_err(|e| OfficeError(e.to_string()))
    }

    /// The text, a paragraph a line.
    pub fn text(&self) -> String {
        io::save_bytes("document.txt", &self.s.doc)
            .map(|b| {
                String::from_utf8_lossy(&b)
                    .trim_start_matches('\u{feff}')
                    .replace("\r\n", "\n")
            })
            .unwrap_or_default()
    }

    /// Counts up with every change to the document.
    pub fn revision(&self) -> u64 {
        self.s.rev()
    }

    /// Whether there are changes since the file was opened or last marked
    /// as saved.
    pub fn changed(&self) -> bool {
        self.s.dirty
    }

    /// The document as it is now is saved.
    pub fn mark_saved(&mut self) {
        self.s.dirty = false;
    }

    fn run(&mut self, id: &str, params: Value) -> Result<Value> {
        self.grip = None;
        let done = self.s.run(id, &params).map_err(fail);
        // Requests to open the engine's own windows mean nothing here.
        self.s.ui_requests.clear();
        done
    }

    fn layout(&mut self) -> Arc<DocLayout> {
        self.s.layout()
    }

    /// The size of every page, in points.
    pub fn pages(&mut self) -> Vec<(f32, f32)> {
        self.layout().pages.iter().map(|p| (p.w, p.h)).collect()
    }

    /// Draws a page at `scale` pixels to the point.
    pub fn draw(&mut self, page: usize, scale: f32) -> Option<Picture> {
        let layout = self.layout();
        let options = self.drawing();
        let r = render_page(&self.s.doc, layout.pages.get(page)?, scale, &options);
        Some(Picture {
            width: r.width,
            height: r.height,
            rgba: r.pixels,
        })
    }

    /// Draws only the part of a page that is `height` points tall from
    /// `top`: the views that run on have the whole file on one page.
    pub fn draw_part(&mut self, page: usize, top: f32, height: f32, scale: f32) -> Option<Picture> {
        let layout = self.layout();
        let options = self.drawing();
        let page = layout.pages.get(page)?;
        let mut area = page.body;
        (area.x, area.y, area.w, area.h) = (0.0, top, page.w, height);
        let pixels = |points: f32| (points * scale).round().max(1.0) as u32;
        let (w, h) = (pixels(area.w), pixels(area.h));
        let r = render_area_to(&self.s.doc, page, area, w, h, &options);
        Some(Picture {
            width: r.width,
            height: r.height,
            rgba: r.pixels,
        })
    }

    /// The caret, as a thin upright line. None when it cannot be seen.
    pub fn caret(&mut self) -> Option<Rect> {
        if self.in_equation() {
            return self.equation_caret();
        }
        let layout = self.layout();
        let c = layout.caret_on(&self.s.sel.focus, self.s.page_hint)?;
        Some(Rect {
            page: c.page,
            x: c.x,
            y: c.top,
            w: c.width,
            h: c.height,
        })
    }

    /// The carets at the selection's start and end. None when nothing is
    /// selected or an end cannot be seen.
    pub fn ends(&mut self) -> Option<(Rect, Rect)> {
        if !self.has_selection() {
            return None;
        }
        let layout = self.layout();
        let (a, b) = self.s.sel.ordered();
        let at = |p: &Pos| {
            layout.caret_on(p, self.s.page_hint).map(|c| Rect {
                page: c.page,
                x: c.x,
                y: c.top,
                w: c.width,
                h: c.height,
            })
        };
        Some((at(&a)?, at(&b)?))
    }

    /// The marked areas behind the selected text.
    pub fn selection(&mut self) -> Vec<Rect> {
        if !self.has_selection() {
            return Vec::new();
        }
        let layout = self.layout();
        let (a, b) = self.s.sel.ordered();
        layout
            .selection_rects(&self.s.doc, &a, &b, self.s.page_hint)
            .into_iter()
            .map(|(page, r)| Rect {
                page,
                x: r.x,
                y: r.y,
                w: r.w,
                h: r.h,
            })
            .collect()
    }

    /// Whether some text is selected.
    pub fn has_selection(&self) -> bool {
        !self.s.sel.is_collapsed()
    }

    /// The selected text.
    pub fn selected_text(&self) -> String {
        self.s.selected_text()
    }

    fn at(&mut self, page: usize, x: f32, y: f32) -> Option<Pos> {
        let layout = self.layout();
        let mut story = self.s.sel.focus.story;
        // Text boxes are gone into and left with a plain press.
        let under = layout.story_at(page, x, y).unwrap_or(StoryRef::Body);
        if self.is_box(under) {
            story = under;
        } else if self.is_box(story) {
            story = match story {
                StoryRef::Part(id) => layout.text_box_story(id, page),
                StoryRef::Body => None,
            }
            .unwrap_or(StoryRef::Body);
        }
        layout.hit(page, x, y, story)
    }

    /// A press on a page: puts the caret there, or with `extend` selects
    /// up to there.
    pub fn press(&mut self, page: usize, x: f32, y: f32, extend: bool) {
        self.grip = None;
        if !extend && !self.reading() && self.enter_equation(page, x, y) {
            return;
        }
        let to = if extend {
            let layout = self.layout();
            layout.hit(page, x, y, self.s.sel.anchor.story)
        } else {
            self.at(page, x, y)
        };
        let Some(to) = to else {
            return;
        };
        self.s.set_page_hint(page);
        let anchor = if extend {
            self.s.sel.anchor.clone()
        } else {
            to.clone()
        };
        self.set(anchor, to);
    }

    fn set(&mut self, anchor: Pos, focus: Pos) {
        self.leave_equation();
        self.s.close_typing();
        self.s.goal_x = None;
        self.s.set_selection(Selection { anchor, focus });
    }

    /// The pointer moved while pressed: the selection follows it, by whole
    /// words or paragraphs when it began with one.
    pub fn drag(&mut self, page: usize, x: f32, y: f32) {
        if self.in_equation() {
            return;
        }
        let layout = self.layout();
        let Some(to) = layout.hit(page, x, y, self.s.sel.anchor.story) else {
            return;
        };
        self.s.set_page_hint(page);
        match self.grip.clone() {
            None => self.set(self.s.sel.anchor.clone(), to),
            Some((a, b)) => {
                if to < a {
                    self.set(b, to);
                } else {
                    self.set(a, to.max(b));
                }
            }
        }
    }

    /// A double press: selects the word there. In the margin above or
    /// below the text it goes into the header or footer, and back.
    pub fn press_word(&mut self, page: usize, x: f32, y: f32) {
        let layout = self.layout();
        let story = layout.story_at(page, x, y).unwrap_or(StoryRef::Body);
        if story != self.s.sel.focus.story && !self.is_box(story) {
            if let Some(to) = layout.hit(page, x, y, story) {
                self.s.set_page_hint(page);
                self.set(to.clone(), to);
            }
            return;
        }
        self.press(page, x, y, false);
        if self.in_equation() {
            return;
        }
        self.select("select.word");
    }

    /// A triple press: selects the paragraph there.
    pub fn press_paragraph(&mut self, page: usize, x: f32, y: f32) {
        self.press(page, x, y, false);
        self.select("select.paragraph");
    }

    fn select(&mut self, how: &str) {
        if self.run(how, json!({})).is_ok() {
            self.grip = Some(self.s.sel.ordered());
        }
    }

    /// Takes hold of one end of the selection, the start with `start`,
    /// for a drag to move.
    pub fn hold(&mut self, start: bool) {
        self.grip = None;
        let (a, b) = self.s.sel.ordered();
        if start {
            self.set(b, a);
        } else {
            self.set(a, b);
        }
    }

    /// Selects the whole document.
    pub fn select_all(&mut self) {
        self.run("select.all", json!({})).ok();
    }

    /// Moves the caret; with `extend` the selection grows to it.
    pub fn go(&mut self, to: Move, extend: bool) {
        if self.in_equation() && self.go_in_equation(to) {
            return;
        }
        let id = match to {
            Move::Left => "caret.left",
            Move::Right => "caret.right",
            Move::Up => "caret.up",
            Move::Down => "caret.down",
            Move::WordLeft => "caret.wordLeft",
            Move::WordRight => "caret.wordRight",
            Move::LineStart => "caret.home",
            Move::LineEnd => "caret.end",
            Move::Start => "caret.docStart",
            Move::End => "caret.docEnd",
            Move::PageUp => "caret.pageUp",
            Move::PageDown => "caret.pageDown",
        };
        self.run(id, json!({ "extend": extend })).ok();
    }

    /// Makes a change. On an error the document is as it was.
    pub fn edit(&mut self, edit: &Edit) -> Result<()> {
        let none = || json!({});
        if let Some(done) = self.edit_equation(edit) {
            return done;
        }
        if self.has_thing() {
            match edit {
                // Goes into the text box, or beside the picture: writing
                // never takes a picked thing's place.
                Edit::Paragraph if self.enter_box() => return Ok(()),
                Edit::Type(_) | Edit::Paragraph | Edit::Line | Edit::Tab | Edit::PageBreak
                    if !self.enter_box() =>
                {
                    self.leave_thing();
                }
                _ => {}
            }
        }
        if let Edit::Style(name) = edit {
            self.define_style(name);
        }
        if let Edit::Table(..) = edit {
            // The style that draws a table's lines.
            self.define_style("Table Grid");
        }
        let (id, params) = match edit {
            Edit::Type(t) if t.contains(['\n', '\r']) => (
                "text.insert",
                json!({ "text": t.replace("\r\n", "\n").replace('\r', "\n"), "paragraphs": true }),
            ),
            Edit::Type(t) => ("text.insert", json!({ "text": t })),
            Edit::Paragraph => ("text.newParagraph", none()),
            Edit::Line => ("text.lineBreak", none()),
            Edit::PageBreak => ("insert.pageBreak", none()),
            Edit::Tab => ("text.tab", none()),
            Edit::BackTab => ("text.backTab", none()),
            Edit::Backspace => ("text.backspace", none()),
            Edit::Delete => ("text.delete", none()),
            Edit::BackspaceWord => ("text.deleteWordBack", none()),
            Edit::DeleteWord => ("text.deleteWordForward", none()),
            Edit::Bold => ("format.bold", none()),
            Edit::Italic => ("format.italic", none()),
            Edit::Underline => ("format.underline", none()),
            Edit::Strike => ("format.strikethrough", none()),
            Edit::Subscript => ("format.subscript", none()),
            Edit::Superscript => ("format.superscript", none()),
            Edit::Font(name) => ("format.font", json!({ "name": name })),
            Edit::Size(size) => ("format.size", json!({ "size": size })),
            Edit::Larger => ("format.growFont", none()),
            Edit::Smaller => ("format.shrinkFont", none()),
            Edit::Color(c) => ("format.color", json!({ "color": c })),
            Edit::Highlight(c) => ("format.highlight", json!({ "color": c })),
            Edit::ClearFormat => ("format.clear", none()),
            Edit::Style(name) => ("para.style", json!({ "style": name })),
            Edit::Align(a) => (
                match a {
                    Align::Left => "para.alignLeft",
                    Align::Center => "para.alignCenter",
                    Align::Right => "para.alignRight",
                    Align::Justify => "para.justify",
                },
                none(),
            ),
            Edit::RightToLeft(on) => ("para.rtl", json!({ "value": on })),
            Edit::Bullets => ("para.bullets", none()),
            Edit::Numbers => ("para.numbering", none()),
            Edit::Indent => ("para.indent", none()),
            Edit::Outdent => ("para.outdent", none()),
            Edit::LineSpacing(n) => ("para.lineSpacing", json!({ "value": n })),
            Edit::Table(rows, cols) => ("insert.table", json!({ "rows": rows, "cols": cols })),
            Edit::RowAbove => ("table.insertRowAbove", none()),
            Edit::RowBelow => ("table.insertRowBelow", none()),
            Edit::ColumnLeft => ("table.insertColumnLeft", none()),
            Edit::ColumnRight => ("table.insertColumnRight", none()),
            Edit::DeleteRow => ("table.deleteRow", none()),
            Edit::DeleteColumn => ("table.deleteColumn", none()),
            Edit::DeleteTable => ("table.deleteTable", none()),
            Edit::Picture(data) if crate::svg::is_svg(data) => {
                let made = crate::svg::draw(data)?;
                let told = json!({ "data": base64(&made.png), "width": made.width });
                ("insert.picture", told)
            }
            Edit::Picture(data) => ("insert.picture", json!({ "data": base64(data) })),
            Edit::Link(url) => ("insert.link", json!({ "url": url })),
        };
        self.run(id, params).map(|_| ())
    }

    /// Every tool the engine has for Word files, in its order.
    pub fn tools() -> &'static [Tool] {
        static ALL: OnceLock<Vec<Tool>> = OnceLock::new();
        ALL.get_or_init(|| {
            let mut all = tools::offered(
                wordcraft_engine::cmd::registry().all().iter().map(|c| Raw {
                    engine: 'W',
                    id: c.id,
                    label: c.label,
                    place: c.location.to_string(),
                    params: c.params,
                }),
                tools::WORD_LEFT_OUT,
            );
            if let Some(t) = all.iter_mut().find(|t| t.id == "review.proofing") {
                t.tab = "Review".into();
                t.group = "Proofing".into();
            }
            // "Split" is also a transition, which has another name in Arabic.
            if let Some(t) = all.iter_mut().find(|t| t.id == views::SPLIT) {
                t.label = "Split Window";
            }
            all.extend(zotero::tools());
            all.extend(crate::models::tools());
            all.extend(crate::languages::tools());
            all.extend(crate::fonts::tools());
            all.extend(crate::outside::tool());
            tools::settled(all)
        })
    }

    /// The tabs of [`tools::PASSING`] that are of use now.
    pub fn passing_tabs(&self) -> Vec<&'static str> {
        let can = |id: &str| self.tool_off(id).is_none();
        tools::PASSING
            .into_iter()
            .filter(|tab| match *tab {
                "Table Design" | "Table Layout" => can("table.insertRowAbove"),
                "Picture Format" => can("picture.style"),
                crate::models::TAB => can("model3d.view"),
                "Shape Format" => can("shape.fill"),
                "Diagram Design" => can("smartArt.layout"),
                "Chart Design" => can("chart.type"),
                "Equation" => can("equation.display"),
                "Header & Footer" => self.s.in_header_footer(),
                "Outlining" => can("outline.close"),
                "Reading" => self.reading(),
                _ => false,
            })
            .collect()
    }

    /// Why a tool cannot be used right now, if it cannot.
    pub fn tool_off(&self, id: &str) -> Option<String> {
        if crate::languages::is_tool(id) {
            return crate::languages::tool_off(id);
        }
        if crate::fonts::is_tool(id) {
            return crate::fonts::tool_off(id);
        }
        if crate::models::is_tool(id) {
            return self.model_off(id);
        }
        let all = wordcraft_engine::cmd::registry();
        all.get(id)
            .and_then(|c| (c.enabled)(&self.s))
            .map(str::to_string)
    }

    /// What can be given for one of a tool's asks, where the document
    /// decides it: its styles, themes, bookmarks. Empty for any text.
    pub fn choices(&mut self, id: &str, key: &str) -> Vec<String> {
        let part = |v: Value, name: &str| -> Vec<String> {
            v.as_array().map_or_else(Vec::new, |all| {
                all.iter()
                    .filter_map(|i| i[name].as_str().or(i.as_str()))
                    .map(str::to_string)
                    .collect()
            })
        };
        match (id, key) {
            ("languages.remove", _) => crate::languages::choices(id),
            ("fonts.remove", _) => crate::fonts::choices(id),
            ("design.theme" | "design.themeColors", "name") => self
                .run("design.themes", json!({}))
                .map(|v| part(v, "name"))
                .unwrap_or_default(),
            (_, "font" | "eastAsia" | "heading" | "body") | ("format.font", "name") => font_names(),
            ("styles.delete" | "styles.rename", "style") => self
                .run("styles.manage", json!({}))
                .map(|v| {
                    v.as_array().map_or_else(Vec::new, |all| {
                        all.iter()
                            .filter(|s| s["builtIn"] == false)
                            .filter_map(|s| s["name"].as_str().map(str::to_string))
                            .collect()
                    })
                })
                .unwrap_or_default(),
            ("table.style" | "insert.table" | "insert.spreadsheet" | "table.fromText", "style")
            | ("table.newStyle" | "table.modifyStyle", "basedOn")
            | ("table.modifyStyle", "style") => self.table_styles(true),
            ("table.deleteStyle", "style") => self.table_styles(false),
            ("format.charStyle", "style") => {
                let own = &self.s.doc.styles.styles;
                let known = StyleSheet::builtin();
                names_of(own.iter().chain(&known.styles), StyleKind::Character)
            }
            ("insert.icon", "id") => self
                .run("insert.icon", json!({}))
                .map(|v| ids(&v, "id"))
                .unwrap_or_default(),
            ("equation.insertStructure", "id") => self
                .run("equation.gallery", json!({}))
                .map(|v| {
                    let groups = v["structures"].as_array().cloned().unwrap_or_default();
                    groups
                        .iter()
                        .flat_map(|g| ids(&g["sections"], "id"))
                        .collect()
                })
                .unwrap_or_default(),
            ("review.reply" | "review.editComment" | "review.resolveComment", "id")
            | ("edit.pasteClipboardItem" | "edit.deleteClipboardItem", "index") => self.listed(id),
            ("equation.structure", "action") => {
                let all = self.run_quiet("equation.structureActions");
                ids(&all["actions"], "action")
            }
            ("references.citation", "tag") | ("references.sources", "remove") => {
                self.s.doc.sources.iter().map(|s| s.tag.clone()).collect()
            }
            ("insert.link" | "edit.goto" | "references.markEntry", "bookmark")
            | ("insert.deleteBookmark", "name") => self
                .run("link.targets", json!({}))
                .map(|v| part(v["bookmarks"].clone(), "name"))
                .unwrap_or_default(),
            ("insert.quickParts" | "insert.autoText", "insert" | "delete") => self
                .run(id, json!({}))
                .map(|v| part(v["parts"].clone(), "name"))
                .unwrap_or_default(),
            ("tools.macros", "run" | "delete") => self.s.macros.keys().cloned().collect(),
            (id, "style" | "basedOn" | "next")
                if id.starts_with("styles.") || id == "para.style" =>
            {
                self.styles()
            }
            ("mailings.insertField", "field") => self
                .run("mailings.editRecipients", json!({}))
                .map(|v| part(v["headers"].clone(), "name"))
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// The names of the table styles: with `known` also those that every
    /// file can use, else only the person's own.
    fn table_styles(&mut self, known: bool) -> Vec<String> {
        let builtin = StyleSheet::builtin();
        let own = self.s.doc.styles.styles.iter();
        if known {
            names_of(own.chain(&builtin.styles), StyleKind::Table)
        } else {
            names_of(
                own.filter(|s| builtin.find(&s.name).is_none()),
                StyleKind::Table,
            )
        }
    }

    /// Uses a tool, told what `given` says. Returns what it answered, for
    /// people to read; empty when there is nothing to say.
    pub fn use_tool(&mut self, id: &str, given: &[(String, String)]) -> Result<String> {
        let tool = tools::find(Self::tools(), id)?;
        if zotero::is_tool(id) {
            return self.use_zotero(id);
        }
        if crate::models::is_tool(id) {
            return self.use_model(tool, given);
        }
        if crate::languages::is_tool(id) {
            let told = crate::languages::use_tool(id, given)?;
            self.check_again();
            return Ok(told);
        }
        if crate::fonts::is_tool(id) {
            let told = crate::fonts::use_tool(id, given)?;
            // Text already set in it is drawn with it now.
            self.s.relayout();
            return Ok(told);
        }
        match id {
            spelling::AS_TYPED => {
                self.check_spelling(!self.checks_spelling());
                let on = if self.checks_spelling() { "On" } else { "Off" };
                return Ok(on.into());
            }
            spelling::NEXT => return self.next_doubt(),
            views::SPLIT => {
                self.set_split(!self.split());
                return Ok(String::new());
            }
            _ => {}
        }
        let mut params = tools::params(tool, given)?;
        if matches!(id, "review.addToDictionary" | "review.ignoreAll") {
            if params["word"].as_str().is_none_or(str::is_empty) {
                params["word"] = json!(self.picked_word()?);
            }
            self.check_again();
        }
        self.complete(id, &mut params)?;
        // Styles the file does not list yet are written in on first use.
        match id {
            "para.heading1" => self.define_style("Heading 1"),
            "para.heading2" => self.define_style("Heading 2"),
            "para.heading3" => self.define_style("Heading 3"),
            "insert.table" | "table.quick" | "table.fromText" => self.define_style("Table Grid"),
            _ => {}
        }
        if let Some(name) = params["style"].as_str() {
            self.define_style(name);
        }
        if id == views::READ {
            self.leave_thing();
        }
        // How to read is asked while reading.
        if id.starts_with("view.read") && id != views::READ && !self.reading() {
            self.run(views::READ, json!({}))?;
        }
        let before = self.revision();
        let answer = self.run(id, params).map_err(tools::plainly)?;
        if id == "review.addToDictionary" {
            crate::languages::keep_own_words()?;
        }
        // The pages themselves show which view is on.
        if tool.group == "Views"
            || tool.tab == "Reading"
            || matches!(id, "view.paperColor" | "draw.replay")
        {
            return Ok(String::new());
        }
        Ok(tools::tell(&answer, self.revision() != before))
    }

    /// Word lists its own styles only in the files that use them: the
    /// first use of one here writes it into the file.
    fn define_style(&mut self, name: &str) {
        if self.s.doc.styles.find(name).is_none()
            && let Some(style) = StyleSheet::builtin().find(name)
        {
            Arc::make_mut(&mut self.s.doc.styles).upsert(style.clone());
        }
    }

    /// Takes the last change back. False when there is none.
    pub fn undo(&mut self) -> bool {
        self.s.can_undo() && self.run("edit.undo", json!({})).is_ok()
    }

    /// Makes the change taken back again. False when there is none.
    pub fn redo(&mut self) -> bool {
        self.s.can_redo() && self.run("edit.redo", json!({})).is_ok()
    }

    /// Whether there is a change to take back.
    pub fn can_undo(&self) -> bool {
        self.s.can_undo()
    }

    /// Whether there is a change to make again.
    pub fn can_redo(&self) -> bool {
        self.s.can_redo()
    }

    /// Copies the selected text (and with `cut` deletes it). None when
    /// nothing is selected.
    pub fn copy(&mut self, cut: bool) -> Option<Copied> {
        if !self.has_selection() {
            return None;
        }
        let id = if cut { "edit.cut" } else { "edit.copy" };
        self.run(id, json!({})).ok()?;
        Some(Copied {
            text: self.s.clipboard_text.clone(),
            html: self.s.clipboard_html.clone(),
        })
    }

    /// Pastes what the system clipboard holds: text copied here with all
    /// its looks, anything else as its HTML or plain text gives it.
    pub fn paste(&mut self, from: &Copied) -> Result<()> {
        let params = self.pasted(from)?;
        self.run("edit.paste", params).map(|_| ())
    }

    /// The looks of the selected text.
    pub fn looks(&mut self) -> Looks {
        let state = self.run_quiet("format.state");
        let on = |k: &str| state[k].as_bool().unwrap_or_default();
        let layout = self.layout();
        let focus = self.s.sel.focus.clone();
        let para = layout.para_props_at(&focus, self.s.page_hint);
        let rtl = para.is_some_and(|p| p.bidi);
        // The engine keeps alignment by the reading direction.
        let align = match para.map(|p| p.align).unwrap_or_default() {
            EngineAlign::Left if rtl => Align::Right,
            EngineAlign::Right if rtl => Align::Left,
            EngineAlign::Left => Align::Left,
            EngineAlign::Right => Align::Right,
            EngineAlign::Center => Align::Center,
            EngineAlign::Justify | EngineAlign::Distribute => Align::Justify,
        };
        let list = para
            .and_then(|p| p.numbering.as_ref())
            .filter(|n| n.num != 0)
            .map(|_| self.list_kind())
            .unwrap_or_default();
        Looks {
            bold: on("bold"),
            italic: on("italic"),
            underline: on("underline"),
            strike: on("strike"),
            font: state["font"].as_str().map(str::to_string),
            size: state["size"].as_f64().map(|n| n as f32),
            style: state["styleName"].as_str().unwrap_or_default().to_string(),
            align,
            rtl,
            list,
            table: focus.path.cell().is_some(),
        }
    }

    /// Runs a command that only answers a question.
    fn run_quiet(&mut self, id: &str) -> Value {
        self.s.run(id, &json!({})).unwrap_or_default()
    }

    /// Bullets or numbers, for a caret known to be in a list.
    fn list_kind(&mut self) -> List {
        let list = self.run_quiet("list.get");
        match list["levels"][0]["format"].as_str() {
            Some("bullet") => List::Bullets,
            Some(_) => List::Numbers,
            None => List::None,
        }
    }

    /// The paragraph styles offered, by name: Word's basic ones, then the
    /// file's own.
    pub fn styles(&mut self) -> Vec<String> {
        let mut names: Vec<String> = BASIC_STYLES.iter().map(|s| s.to_string()).collect();
        let all = self.run_quiet("styles.list");
        for style in all.as_array().into_iter().flatten() {
            let paragraph = style["kind"]
                .as_str()
                .is_some_and(|k| k.eq_ignore_ascii_case("paragraph"));
            if let Some(name) = style["name"].as_str()
                && paragraph
                && style["quick"].as_bool() == Some(true)
                && !names.iter().any(|n| n.eq_ignore_ascii_case(name))
            {
                names.push(name.to_string());
            }
        }
        names
    }

    /// Selects the next place `text` is found, from the caret on and then
    /// from the start (backwards with `back`). Returns which of how many
    /// it is, from 1; None when it is nowhere.
    pub fn find(&mut self, text: &str, back: bool) -> Option<(usize, usize)> {
        if text.is_empty() {
            return None;
        }
        let id = if back {
            "edit.findPrevious"
        } else {
            "edit.findNext"
        };
        // Taken as it is typed: ^ and * mean themselves.
        self.run(id, json!({ "text": text, "special": false }))
            .ok()?;
        let count = self.s.find_results().len();
        if count == 0 {
            return None;
        }
        let start = self.s.sel.ordered().0;
        let at = self
            .s
            .find_results()
            .iter()
            .position(|(a, _)| *a == start)
            .unwrap_or(0);
        Some((at + 1, count))
    }

    /// Replaces the selected find and goes to the next one. The first
    /// call only finds.
    pub fn replace(&mut self, text: &str, with: &str) -> Result<()> {
        self.run(
            "edit.replace",
            json!({ "text": text, "with": with, "special": false }),
        )
        .map(|_| ())
    }

    /// Replaces every find in the document. Returns how many.
    pub fn replace_all(&mut self, text: &str, with: &str) -> Result<usize> {
        if text.is_empty() {
            return Ok(0);
        }
        let done = self.run(
            "edit.replaceAll",
            json!({ "text": text, "with": with, "special": false }),
        )?;
        Ok(["replaced", "count"]
            .iter()
            .find_map(|k| done[*k].as_u64())
            .unwrap_or_default() as usize)
    }

    /// How many words the document has.
    pub fn words(&self) -> usize {
        self.s.word_count()
    }
}

/// The words that mean the same as this one, in Word's own short list of
/// English ones.
pub(crate) fn synonyms(word: &str) -> Vec<String> {
    Session::new(Document::default())
        .run("review.thesaurus", &json!({ "word": word }))
        .ok()
        .and_then(|v| serde_json::from_value(v["synonyms"].clone()).ok())
        .unwrap_or_default()
}

/// The names of the fonts text can be set in, A to Z.
pub fn font_names() -> Vec<String> {
    fonts();
    let mut names: Vec<String> = FontDb::global().families();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names
}

#[cfg(test)]
mod tests;
