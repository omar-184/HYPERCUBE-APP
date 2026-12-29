//! PowerPoint files edited on the slide: text typed where it stands, and
//! everything on a slide moved, sized, turned and coloured in place.
//!
//! The work is done by DeckCraft's engine (see docs/specs/v0.4.md). This
//! module is the only place that knows it: the app and the `hc` command
//! speak of slides, points, and the plain actions named in [`Deck::act`].
//! Positions and sizes are in points (1/72 inch) from the top left corner
//! of the slide. Left and right always mean the sides of the slide,
//! whichever way its text reads.

mod equations;
mod hands;
mod ink;
mod media;
mod models;
mod present;
mod record;
mod show;
mod video;
mod zooms;

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::{Arc, Once, OnceLock};

use deckcraft_engine::cmd::{self, file};
use deckcraft_engine::geom::{Point, Rect};
use deckcraft_engine::model::{
    Presentation, ShapeId, ShapeKind, TextBody, Theme, defaults, resolve,
    text::Align as EngineAlign,
};
use deckcraft_engine::render::{RenderOpts, render_slide};
use deckcraft_engine::tools::{Hit, box_handles};
use deckcraft_engine::{Mods, PointerEvent, PointerKind, Session, TextSel, ToolKind};
use deckcraft_fonts::FontDb;
use serde_json::{Value, json};

use crate::tools::{self, Raw, Tool};
use crate::word::{Align, Copied, List, Picture, base64};
use crate::{NEEDS_PASSWORD, OfficeError, Result, WRONG_PASSWORD};

pub use hands::{Hand, Paint, Points};
pub use media::{Clip, Shot, SoundOut};
pub use present::{Left, PRESENTER, REHEARSE, Screen, Standing, Stroke, is_tool as is_show_tool};
pub use record::{RECORD, Voice};
pub use show::{Beat, Go, Went};
pub use video::{Film, HEIGHTS, VIDEO};

/// A place on the slide, in points: across, down.
pub type Spot = (f32, f32);

/// What a press, a drag or a click does; see [`Deck::pointer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// The button or finger goes down.
    Down,
    /// It moves while down.
    Drag,
    /// It is lifted.
    Up,
    /// The second press of a double click.
    Double,
    /// The third press in a row.
    Triple,
    /// The other mouse button: picks what is there.
    Other,
}

/// The keys held during a press or with another key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Held {
    /// Shift.
    pub shift: bool,
    /// Ctrl.
    pub ctrl: bool,
    /// Alt.
    pub alt: bool,
}

impl Held {
    fn mods(self) -> Mods {
        Mods {
            shift: self.shift,
            alt: self.alt,
            cmd: self.ctrl,
        }
    }
}

/// What the pointer would do at a place, for its shape on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grip {
    /// Nothing: a press starts picking several things.
    Nothing,
    /// Move what is there.
    Move,
    /// Put the caret in text.
    Text,
    /// Size by a corner or side: 0 to 7 from the top left corner, clockwise.
    Size(u8),
    /// Turn.
    Turn,
    /// Change the shape's own form, a line's end, or a table's border.
    Form,
    /// Draw a new shape.
    Draw,
}

/// What is shown over the slide while editing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Marks {
    /// The corners of each picked thing.
    pub frames: Vec<[Spot; 4]>,
    /// The points that size it.
    pub handles: Vec<Spot>,
    /// The point that turns it.
    pub turn: Option<Spot>,
    /// The points that change its form (how round the corners are, ...).
    pub forms: Vec<Spot>,
    /// Lines that show what a moving thing is in line with.
    pub guides: Vec<(Spot, Spot)>,
    /// The box of a shape being drawn, or around the things being picked.
    pub drawing: Option<[Spot; 4]>,
    /// The areas behind selected text and picked table cells.
    pub text: Vec<[Spot; 4]>,
    /// The caret, from its top to its foot.
    pub caret: Option<(Spot, Spot)>,
    /// The points of the shape whose form is being changed.
    pub points: Option<Points>,
    /// The person's own lines to put things along.
    pub rulers: Vec<(Spot, Spot)>,
}

/// The looks of what is selected, for the toolbar.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Looks {
    /// Its text is bold.
    pub bold: bool,
    /// Its text is italic.
    pub italic: bool,
    /// Its text is underlined.
    pub underline: bool,
    /// Its text is struck through.
    pub strike: bool,
    /// Its font.
    pub font: Option<String>,
    /// Its text size in points.
    pub size: Option<f32>,
    /// Where its text stands.
    pub align: Align,
    /// Its text reads from right to left.
    pub rtl: bool,
    /// The list it is in.
    pub list: List,
    /// Text is being typed or selected.
    pub typing: bool,
    /// How many things are picked.
    pub picked: usize,
    /// It is a table, or the caret is in one.
    pub table: bool,
    /// It is a picture.
    pub picture: bool,
    /// It is several things joined in a group.
    pub group: bool,
}

/// Something on a slide.
#[derive(Debug, Clone, PartialEq)]
pub struct Thing {
    /// Its number, which stays the same while the file is open.
    pub id: u32,
    /// Its name in the file.
    pub name: String,
    /// What it is: `title`, `text`, `picture`, `table`, `chart`, `shape`,
    /// `line`, `group` or `other`.
    pub kind: &'static str,
    /// Its text, a paragraph a line.
    pub text: String,
    /// Left, top, width and height.
    pub rect: [f32; 4],
}

/// What a slide's picture was drawn from. Two are equal when a new drawing
/// would look the same.
#[derive(Clone)]
pub struct Seen {
    at: usize,
    slide: Arc<deckcraft_engine::model::Slide>,
    masters: Vec<Arc<deckcraft_engine::model::Master>>,
}

impl Seen {
    /// Whether both are the same unchanged slide, wherever it stands.
    pub fn same_slide(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.slide, &other.slide)
    }
}

impl PartialEq for Seen {
    fn eq(&self, other: &Self) -> bool {
        self.at == other.at
            && Arc::ptr_eq(&self.slide, &other.slide)
            && self.masters.len() == other.masters.len()
            && self
                .masters
                .iter()
                .zip(&other.masters)
                .all(|(a, b)| Arc::ptr_eq(a, b))
    }
}

/// The names [`Deck::act`] knows, for help texts and tests. Those that end
/// in a colon take a value after it.
pub const ACTIONS: &[&str] = &[
    "bold",
    "italic",
    "underline",
    "strike",
    "subscript",
    "superscript",
    "larger",
    "smaller",
    "clear-format",
    "font:",
    "size:",
    "color:",
    "highlight:",
    "left",
    "center",
    "right",
    "justify",
    "rtl",
    "ltr",
    "bullets",
    "numbers",
    "indent",
    "outdent",
    "spacing:",
    "top",
    "middle",
    "bottom",
    "type:",
    "link:",
    "shape:",
    "text-box",
    "table:",
    "row-above",
    "row-below",
    "column-left",
    "column-right",
    "delete-row",
    "delete-column",
    "fill:",
    "line:",
    "line-width:",
    "front",
    "forward",
    "backward",
    "back",
    "group",
    "ungroup",
    "flip-across",
    "flip-down",
    "turn-left",
    "turn-right",
    "line-up:",
    "spread:",
    "duplicate",
    "delete",
    "select-all",
    "add",
    "add:",
    "copy-slide",
    "delete-slide",
    "hide",
    "show",
    "layout:",
    "reset",
    "theme:",
    "background:",
];

/// The shapes offered, as `shape:` takes them, with English names.
pub const SHAPES: [(&str, &str); 16] = [
    ("rect", "Rectangle"),
    ("roundRect", "Rounded rectangle"),
    ("ellipse", "Oval"),
    ("triangle", "Triangle"),
    ("diamond", "Diamond"),
    ("hexagon", "Hexagon"),
    ("line", "Line"),
    ("straightConnector1", "Arrow"),
    ("rightArrow", "Arrow to the right"),
    ("leftArrow", "Arrow to the left"),
    ("upArrow", "Arrow up"),
    ("downArrow", "Arrow down"),
    ("star5", "Star"),
    ("heart", "Heart"),
    ("wedgeRoundRectCallout", "Speech bubble"),
    ("mathPlus", "Plus"),
];

/// An open presentation.
pub struct Deck {
    s: Session,
    /// The change count at the last save.
    saved: u64,
    /// The password the file is saved with.
    password: Option<String>,
    /// What the last copy put on the system clipboard.
    copied: Option<String>,
    /// What the next press takes a colour for.
    dropper: Option<Paint>,
    /// Whether the eraser took something since it went down.
    rubbed: bool,
    /// Where the eraser was last.
    wiped: Spot,
    /// The line the table pen draws in a table.
    ruled: Option<(Spot, Spot)>,
    /// The sounds, films and moving pictures.
    playing: media::Playing,
    /// The slide show, while it is on.
    show: Option<show::Show>,
    /// What the last show left when it ended.
    left: Left,
    /// Whether the show is being recorded.
    recording: bool,
    zooms: zooms::Zooms,
}

/// Bytes a slide may take in a PDF before its pictures are made coarser.
const MOST_A_SLIDE: usize = 3 << 20;

fn fail(e: impl std::fmt::Display) -> OfficeError {
    OfficeError(e.to_string())
}

fn spot(p: Point) -> Spot {
    (p.x as f32, p.y as f32)
}

/// Gives the engine the Arabic font the app carries, and on Android the
/// system's fonts (the engine does not know where Android keeps them).
pub(crate) fn fonts() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        for data in crate::word::own_fonts() {
            FontDb::global().add_font(data.0);
        }
        crate::fonts::load_for_slides();
        equations::known();
    });
}

/// The presentation with the SVG files its pictures were drawn from.
fn with_svgs(doc: &Presentation) -> Cow<'_, Presentation> {
    let pictures = doc.media.iter().filter(|m| m.content_type == "image/png");
    let found: Vec<_> = pictures
        .filter_map(|m| Some((m.id, crate::svg::source_of(&m.data)?)))
        .collect();
    if found.is_empty() {
        return Cow::Borrowed(doc);
    }
    let mut doc = doc.clone();
    for (png, svg) in found {
        deckcraft_pptx::svg::add_svg(&mut doc, png, svg);
    }
    Cow::Owned(doc)
}

impl Deck {
    /// Opens a presentation from its bytes: .pptx, or an old .ppt (which
    /// is only ever saved as a .pptx).
    pub fn open(name: &str, bytes: &[u8]) -> Result<Self> {
        Self::open_with(name, bytes, None)
    }

    /// The same for a file with a password, which it is then saved with
    /// again. [`crate::asks_password`] tells whether an error is that one
    /// is missing or wrong.
    pub fn open_with(name: &str, bytes: &[u8], password: Option<&str>) -> Result<Self> {
        fonts();
        let locked = craft_offcrypto::is_encrypted(bytes);
        let opened = if locked {
            use craft_offcrypto::Error;
            let password = password.filter(|p| !p.is_empty());
            let given = password.ok_or_else(|| OfficeError(NEEDS_PASSWORD.into()))?;
            craft_offcrypto::decrypt(bytes, Some(given)).map_err(|e| match e {
                Error::PasswordRequired => OfficeError(NEEDS_PASSWORD.into()),
                Error::WrongPassword => OfficeError(WRONG_PASSWORD.into()),
                other => fail(other),
            })?
        } else {
            Vec::new()
        };
        let bytes = if locked { &opened } else { bytes };
        crate::package::check_size(bytes)?;
        let ready = crate::models::parts::open(bytes);
        let bytes = ready.as_deref().unwrap_or(bytes);
        let (mut doc, _) = file::open_checked(name, bytes).map_err(|e| {
            let text = e.to_string();
            // Only a .ppt comes here locked.
            if text.contains("password") {
                OfficeError(
                    "This old .ppt file has a password. Take it off in PowerPoint first.".into(),
                )
            } else {
                crate::unreadable(&text)
            }
        })?;
        if doc.slides.is_empty() {
            return Err(OfficeError("There are no slides in this file.".into()));
        }
        ink::wet(&mut doc);
        let mut deck = Self::of(name, doc)?;
        deck.password = password.filter(|_| locked).map(str::to_string);
        Ok(deck)
    }

    /// Whether the file is saved with a password.
    pub fn locked(&self) -> bool {
        self.password.is_some()
    }

    /// The password the file is saved with; `None` takes it off.
    pub fn set_password(&mut self, password: Option<&str>) {
        self.password = password.filter(|p| !p.is_empty()).map(str::to_string);
        self.saved = u64::MAX;
    }

    fn of(name: &str, doc: Presentation) -> Result<Self> {
        let mut s = Session::new();
        file::add_opened(&mut s, name, None, doc);
        // It would change words as they are typed (1/2, two capitals), and
        // knows no medical ones.
        s.prefs.autocorrect = false;
        s.prefs.author = crate::author::name();
        s.mac_keys = cfg!(target_os = "macos");
        let mut deck = Self {
            s,
            saved: 0,
            password: None,
            copied: None,
            dropper: None,
            rubbed: false,
            wiped: (0.0, 0.0),
            ruled: None,
            playing: media::Playing::default(),
            show: None,
            left: Left::default(),
            recording: false,
            zooms: zooms::Zooms::default(),
        };
        deck.zooms
            .note(&deck.s.active().expect("a deck has its document").doc);
        deck.mark_saved();
        Ok(deck)
    }

    /// A new presentation: one title slide to type in, widescreen, with
    /// PowerPoint's usual layouts. With `rtl` its text reads from right to
    /// left.
    pub fn blank(rtl: bool) -> Result<Self> {
        fonts();
        // Fonts every PowerPoint has, as in new Word files.
        let mut theme = Theme {
            name: "Hypercube".into(),
            ..Theme::default()
        };
        theme.fonts.name = "Hypercube".into();
        for set in [&mut theme.fonts.major, &mut theme.fonts.minor] {
            set.latin = "Calibri".into();
            set.cs = "Arial".into();
        }
        let mut doc = defaults::blank_presentation(
            deckcraft_engine::geom::Size::new(960.0, 540.0),
            theme,
            true,
        );
        if rtl {
            for master in &mut doc.masters {
                let master = Arc::make_mut(master);
                for style in [
                    &mut master.title_style,
                    &mut master.body_style,
                    &mut master.other_style,
                ] {
                    for i in 0..9 {
                        let mut level = style.level(i).cloned().unwrap_or_default();
                        level.para.rtl = Some(true);
                        if matches!(level.para.align, None | Some(EngineAlign::Left)) {
                            level.para.align = Some(EngineAlign::Right);
                        }
                        style.set(i, level);
                    }
                }
            }
        }
        Self::of("new.pptx", doc)
    }

    /// The file as .pptx bytes, with its password when it has one.
    pub fn to_pptx(&self) -> Result<Vec<u8>> {
        let doc = self.with_zooms();
        let doc = with_svgs(&doc);
        let plain = file::save_bytes(&doc, "pptx").map_err(fail)?;
        let plain = crate::models::parts::save(plain)?;
        match &self.password {
            Some(password) => craft_offcrypto::encrypt(&plain, password).map_err(fail),
            None => Ok(plain),
        }
    }

    /// The slides as a PDF file, a page each; hidden slides are left out.
    pub fn to_pdf(&self) -> Result<Vec<u8>> {
        // The engine draws each slide as a picture with its words, unseen,
        // over it. 300 dots to the inch is what printers want; slides full
        // of photos would make a huge file and get 150.
        let doc = self.with_zooms();
        let doc = equations::spelled_out(&doc);
        let made = |dpi: u32| file::pdf_bytes(&doc, &json!({ "dpi": dpi }));
        let mut pdf = made(300).map_err(fail)?;
        if pdf.len() > self.count() * MOST_A_SLIDE {
            pdf = made(150).map_err(fail)?;
        }
        hc_pdf::name_joined_shapes(pdf).map_err(|e| OfficeError(e.to_string()))
    }

    fn state(&self) -> &deckcraft_engine::DocState {
        // A session is only made with a document in it, and never closes it.
        self.s.active().expect("a deck has its document")
    }

    fn run(&mut self, id: &str, params: Value) -> Result<Value> {
        let (slide, revision) = (self.current(), self.revision());
        let done = self.s.execute(id, &params).map_err(fail);
        if self.revision() != revision {
            if let ("insert.zoom", Ok(answer)) = (id, &done) {
                self.zooms_added(answer);
            }
            let doc = &self.s.active().expect("a deck has its document").doc;
            self.zooms.note(doc);
        }
        // Seen again, a zoom shows what its slide has become.
        if self.current() != slide {
            self.draw_zooms();
        }
        // Of what it asks of its own window only playing means something
        // here.
        self.asked_to_play();
        // Only its own window would play these back.
        self.s.journal.clear();
        done
    }

    /// Counts up with every change to the presentation.
    pub fn revision(&self) -> u64 {
        self.state().revision
    }

    /// Whether there are changes since the file was opened or last marked
    /// as saved.
    pub fn changed(&self) -> bool {
        self.saved == u64::MAX || self.state().is_dirty() && self.revision() != self.saved
    }

    /// The presentation as it is now is saved.
    pub fn mark_saved(&mut self) {
        file::mark_saved(&mut self.s, None).ok();
        self.saved = self.revision();
    }

    /// How many slides there are.
    pub fn count(&self) -> usize {
        self.state().doc.slides.len()
    }

    /// The size of every slide: width and height.
    pub fn size(&self) -> (f32, f32) {
        let size = self.state().doc.slide_size;
        (size.width as f32, size.height as f32)
    }

    /// The slide being edited, from 0.
    pub fn current(&self) -> usize {
        self.state().selection.slide
    }

    /// Goes to a slide.
    pub fn go_to(&mut self, i: usize) {
        if i != self.current() && i < self.count() {
            self.run("slide.go", json!({ "index": i })).ok();
        }
    }

    /// Whether the slide show leaves a slide out.
    pub fn hidden(&self, i: usize) -> bool {
        self.state().doc.slides.get(i).is_some_and(|s| s.hidden)
    }

    /// A slide's title, empty when it has none.
    pub fn title(&self, i: usize) -> String {
        self.state()
            .doc
            .slides
            .get(i)
            .map(equations::title)
            .unwrap_or_default()
    }

    /// A slide's speaker notes.
    pub fn notes(&self, i: usize) -> String {
        self.state()
            .doc
            .slides
            .get(i)
            .map(|s| equations::spelled(&s.notes))
            .unwrap_or_default()
    }

    /// Changes a slide's speaker notes. Typing in a row is one step to undo.
    pub fn set_notes(&mut self, i: usize, text: &str) -> Result<()> {
        self.run(
            "slide.notes",
            json!({ "index": i, "text": text, "coalesce": true }),
        )
        .map(|_| ())
    }

    /// What stands on a slide, from the back to the front.
    pub fn things(&self, i: usize) -> Vec<Thing> {
        let st = self.state();
        let Some(slide) = st.doc.slides.get(i) else {
            return Vec::new();
        };
        let mut sel = st.selection.clone();
        sel.slide = i;
        let mut found = Vec::new();
        deckcraft_engine::model::walk(&slide.shapes, &mut |sh, _| {
            let title = sh.ph_type().is_some_and(|p| p.is_title());
            let kind = match &sh.kind {
                ShapeKind::Picture { .. } => "picture",
                ShapeKind::Table(_) => "table",
                ShapeKind::Chart(_) => "chart",
                ShapeKind::Group { .. } => "group",
                _ if title => "title",
                _ if sh.is_line() => "line",
                ShapeKind::Shape if sh.text_box || sh.is_placeholder() => "text",
                ShapeKind::Shape => "shape",
                _ => "other",
            };
            let text = match &sh.kind {
                ShapeKind::Table(t) => t
                    .rows
                    .iter()
                    .map(|r| {
                        r.cells
                            .iter()
                            .map(|c| equations::spelled(&c.text))
                            .collect::<Vec<_>>()
                            .join("\t")
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => sh.text.as_ref().map(equations::spelled).unwrap_or_default(),
            };
            let x = cmd::xfrm_of(&st.doc, &sel, sh);
            found.push(Thing {
                id: sh.id.0,
                name: sh.name.clone(),
                kind,
                text: text.replace('\u{b}', "\n"),
                rect: [x.x as f32, x.y as f32, x.w as f32, x.h as f32],
            });
        });
        found
    }

    /// All the text, slide by slide, with the notes.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for i in 0..self.count() {
            out.push_str(&format!("--- {} ---\n", i + 1));
            for t in self.things(i) {
                if !t.text.trim().is_empty() {
                    out.push_str(&t.text);
                    out.push('\n');
                }
            }
            let notes = self.notes(i);
            if !notes.trim().is_empty() {
                out.push_str(&format!("[{notes}]\n"));
            }
            out.push('\n');
        }
        out
    }

    /// What a picture of a slide is drawn from now, to tell later whether
    /// it must be drawn again.
    pub fn seen(&self, i: usize) -> Option<Seen> {
        let doc = &self.state().doc;
        Some(Seen {
            at: i,
            slide: doc.slides.get(i)?.clone(),
            masters: doc.masters.clone(),
        })
    }

    /// Draws a slide at `scale` pixels to the point, as it is shown and
    /// printed.
    pub fn draw(&self, i: usize, scale: f32) -> Option<Picture> {
        self.picture(i, scale, None)
    }

    /// Draws a slide as it is edited: empty boxes say what goes in them,
    /// in the words `prompt` gives for the engine's English ones
    /// (`Click to add title`).
    pub fn draw_editing(
        &self,
        i: usize,
        scale: f32,
        prompt: &dyn Fn(&str) -> String,
    ) -> Option<Picture> {
        self.picture(i, scale, Some(prompt))
    }

    fn picture(
        &self,
        i: usize,
        scale: f32,
        prompt: Option<&dyn Fn(&str) -> String>,
    ) -> Option<Picture> {
        let st = self.state();
        st.doc.slides.get(i)?;
        let typing = st.selection.text.as_ref().filter(|t| !t.notes);
        let gif_times = self.turned(i);
        let r = render_slide(
            &st.doc,
            i,
            &RenderOpts {
                scale: f64::from(scale),
                edit: prompt.is_some(),
                prompt,
                gif_times: &gif_times,
                editing_text: typing.filter(|_| i == st.selection.slide).map(|t| t.shape),
                ..RenderOpts::default()
            },
        );
        (r.width > 0 && r.height > 0).then_some(Picture {
            width: r.width,
            height: r.height,
            rgba: r.pixels,
        })
    }

    /// A press, drag or click at a place on the slide being edited. `near`
    /// is how close to an edge or handle still takes hold of it.
    pub fn pointer(&mut self, what: Press, at: Spot, near: f32, held: Held) {
        if self.handled(what, at, near) {
            return;
        }
        let kind = match what {
            Press::Down => PointerKind::Down,
            Press::Drag => PointerKind::Drag,
            Press::Up => PointerKind::Up,
            Press::Double => PointerKind::DoubleClick,
            Press::Triple => PointerKind::TripleClick,
            Press::Other => PointerKind::ContextClick,
        };
        self.send(kind, at, near, held);
    }

    fn send(&mut self, kind: PointerKind, at: Spot, near: f32, held: Held) {
        self.s
            .pointer(PointerEvent {
                kind,
                x: f64::from(at.0),
                y: f64::from(at.1),
                mods: held.mods(),
                tol: f64::from(near),
                ..PointerEvent::default()
            })
            .ok();
        self.asked_to_play();
        self.s.journal.clear();
    }

    /// Lets go of what is being dragged and puts it back.
    pub fn cancel(&mut self) {
        self.s.cancel_drag();
    }

    /// What a press at a place would take hold of.
    pub fn grip(&self, at: Spot, near: f32) -> Grip {
        if self.drawing() {
            return Grip::Draw;
        }
        let p = Point::new(f64::from(at.0), f64::from(at.1));
        match self.s.hit_test(p, f64::from(near)) {
            None => Grip::Nothing,
            Some(Hit::Resize { handle, .. }) => Grip::Size(handle),
            Some(Hit::Rotate { .. }) => Grip::Turn,
            Some(Hit::Frame { .. }) => Grip::Move,
            Some(Hit::Shape { text, id }) => {
                let typing = self
                    .state()
                    .selection
                    .text
                    .as_ref()
                    .is_some_and(|t| t.shape == id);
                if text || typing {
                    Grip::Text
                } else {
                    Grip::Move
                }
            }
            Some(_) => Grip::Form,
        }
    }

    /// The next drag draws this shape (a name from [`SHAPES`]); a click
    /// draws it at its usual size. None goes back to picking.
    pub fn draw_next(&mut self, shape: Option<&str>) {
        self.put_down();
        self.s.set_tool(match shape {
            None => ToolKind::Select,
            Some("text-box") => ToolKind::TextBox,
            Some(name) => ToolKind::Shape {
                preset: name.to_string(),
            },
        });
    }

    /// Whether the next drag draws a shape.
    pub fn drawing(&self) -> bool {
        self.dropper.is_some() || self.s.tool.kind != ToolKind::Select
    }

    /// A key by its name (`Enter`, `Escape`, `Backspace`, `Delete`, `Tab`,
    /// `ArrowLeft`, `Home`, `PageUp`, ...) or letter. False when it means
    /// nothing here. Letters are typed with [`Deck::type_text`].
    pub fn key(&mut self, key: &str, held: Held) -> bool {
        if key == "Escape" && self.drawing() && !self.s.tool.drawing_freeform() {
            self.draw_next(None);
            return true;
        }
        let done = self.s.key(key, held.mods());
        self.asked_to_play();
        self.s.journal.clear();
        done.is_ok_and(|v| v["handled"].as_bool() == Some(true))
    }

    /// Types text at the caret, or in place of the text of the one picked
    /// shape. The first letter typed in an empty paragraph sets which way
    /// it reads. False when there is nowhere to type.
    pub fn type_text(&mut self, text: &str) -> bool {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let one = self.state().selection.shapes.len() == 1;
        if self.state().selection.text.is_none() && !one {
            return false;
        }
        let empty = match &self.state().selection.text {
            Some(t) => t.caret.1 == 0 && self.paragraph_is_empty(t),
            None => true,
        };
        // The first words in a drawn shape go in its middle, as PowerPoint
        // has them; the engine leaves them at the side.
        let bare = empty && self.in_bare_shape();
        let steps = self.state().history.undo.len();
        let before = self.looks();
        let done = self.s.type_text(&text);
        let now = self.looks();
        if bare && now.align == Align::Left {
            self.run("format.align", json!({ "align": "center" })).ok();
            self.join_steps(steps + 1);
        }
        // The engine turns a paragraph that starts in Arabic around, but
        // leaves it at the left when the theme says so.
        if !bare && empty && !before.rtl && now.rtl && now.align == Align::Left {
            self.run("format.align", json!({ "align": "right" })).ok();
            self.join_steps(steps + 1);
        }
        self.s.journal.clear();
        done.is_ok_and(|v| v["handled"].as_bool() != Some(false))
    }

    /// Whether what is typed goes in a drawn shape without text yet.
    fn in_bare_shape(&self) -> bool {
        let st = self.state();
        let id = match &st.selection.text {
            Some(t) => Some(t.shape),
            None => st.selection.shapes.first().copied(),
        };
        let mut bare = false;
        if let (Some(id), Some(slide)) = (id, st.current_slide()) {
            deckcraft_engine::model::walk(&slide.shapes, &mut |sh, _| {
                bare |= sh.id == id
                    && matches!(sh.kind, ShapeKind::Shape)
                    && !sh.text_box
                    && !sh.is_placeholder()
                    && sh.text.as_ref().is_none_or(|t| t.text().is_empty());
            });
        }
        bare
    }

    /// Makes the changes since there were `steps` to undo part of the last
    /// of those.
    fn join_steps(&mut self, steps: usize) {
        if let Some(st) = self.s.active_mut() {
            st.history.undo.truncate(steps.max(1));
        }
    }

    fn paragraph_is_empty(&self, t: &TextSel) -> bool {
        let Some(shape) = self.state().shape(t.shape) else {
            return false;
        };
        let body = match (&shape.kind, t.cell) {
            (ShapeKind::Table(table), Some((r, c))) => table
                .rows
                .get(r)
                .and_then(|row| row.cells.get(c))
                .map(|cell| &cell.text),
            _ => shape.text.as_ref(),
        };
        body.and_then(|b| b.paragraphs.get(t.caret.0))
            .is_none_or(|p| p.runs.iter().all(|r| r.text.is_empty()))
    }

    /// Picks one thing on the slide by its number. False when it is not
    /// there.
    pub fn pick(&mut self, id: u32) -> bool {
        self.run("edit.select", json!({ "ids": [id] })).is_ok()
            && self.state().selection.shapes == [ShapeId(id)]
    }

    /// Picks nothing.
    pub fn pick_nothing(&mut self) {
        self.run("text.exit", json!({})).ok();
        self.run("edit.deselect", json!({})).ok();
    }

    /// Puts something at a place and a size, given as left, top, width
    /// and height.
    pub fn place(&mut self, id: u32, rect: [f32; 4]) -> Result<()> {
        if rect.iter().any(|v| !v.is_finite()) || rect[2] < 1.0 || rect[3] < 1.0 {
            return Err(OfficeError("The size is too small.".into()));
        }
        self.run(
            "shape.setBounds",
            json!({ "id": id, "x": rect[0], "y": rect[1], "w": rect[2], "h": rect[3] }),
        )
        .map(|_| ())
    }

    /// Replaces the whole text of a box, a paragraph a line, keeping the
    /// looks of its first words.
    pub fn set_text(&mut self, id: u32, text: &str) -> Result<()> {
        self.run("text.set", json!({ "id": id, "text": text }))
            .map(|_| ())
    }

    /// Every tool the engine has for presentations, in its order.
    pub fn tools() -> &'static [Tool] {
        static ALL: OnceLock<Vec<Tool>> = OnceLock::new();
        ALL.get_or_init(|| {
            let mut all = tools::offered(
                hands::OWN.into_iter().chain(equations::own()).chain(
                    Session::new().commands().into_iter().map(|c| Raw {
                        engine: 'D',
                        id: c.id,
                        label: c.label,
                        place: c.menu.join(" › "),
                        params: c.params,
                    }),
                ),
                tools::DECK_LEFT_OUT,
            );
            all.extend(present::tools());
            all.extend(record::tools());
            all.push(video::tool());
            all.push(zooms::tool());
            all.extend(crate::models::tools());
            all.extend(crate::languages::tools());
            all.extend(crate::fonts::tools());
            all.extend(crate::outside::tool());
            tools::settled(all)
        })
    }

    /// The tabs of [`tools::PASSING`] that are of use now.
    pub fn passing_tabs(&self) -> Vec<&'static str> {
        use deckcraft_engine::Target;
        let commands = self.s.commands();
        let can = |id: &str| {
            let command = commands.iter().find(|c| c.id == id);
            command.is_some_and(|c| c.disabled_reason.is_none())
        };
        let on = self.s.active().map(|d| d.selection.target);
        let st = self.state();
        let text = st.selection.text.as_ref().map(|t| t.shape);
        let picked: Vec<_> = (st.selection.shapes.iter().copied())
            .chain(text)
            .filter_map(|id| st.shape(id))
            .map(|s| &s.kind)
            .collect();
        let is = |what: fn(&ShapeKind) -> bool| picked.iter().any(|k| what(k));
        tools::PASSING
            .into_iter()
            .filter(|tab| match *tab {
                "Table Design" | "Table Layout" => is(|k| matches!(k, ShapeKind::Table(_))),
                crate::models::TAB => {
                    !picked.is_empty() && self.model_off("model3d.view").is_none()
                }
                "Picture Format" => is(|k| matches!(k, ShapeKind::Picture { .. })),
                "Shape Format" => is(|k| {
                    use ShapeKind::{Connector, Group, Shape};
                    matches!(k, Shape | Group { .. } | Connector { .. })
                }),
                "Diagram Design" => deckcraft_engine::cmd::smartart::selected(st).is_some(),
                "Chart Design" => is(|k| matches!(k, ShapeKind::Chart(_))),
                "Playback" => is(|k| matches!(k, ShapeKind::Media(_))),
                "Slide Master" => {
                    matches!(on, Some(Target::Master { .. } | Target::Layout { .. }))
                }
                "Handout Master" => can("handout.placeholders"),
                "Notes Master" => can("notes.placeholders"),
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
        if record::is_tool(id) || id == VIDEO {
            return None;
        }
        if equations::is_tool(id) {
            return self.equation_off(id);
        }
        if zooms::is_tool(id) {
            return self.zoom_off();
        }
        if crate::models::is_tool(id) {
            return self.model_off(id);
        }
        self.s
            .commands()
            .into_iter()
            .find(|c| c.id == id)
            .and_then(|c| c.disabled_reason)
            .or_else(|| self.point_off(id))
    }

    /// What can be given for one of a tool's asks, where the engine or the
    /// presentation has a list of it: effects, themes, shapes, layouts.
    /// Empty for any text.
    pub fn choices(&mut self, id: &str, key: &str) -> Vec<String> {
        let (list, name) = match (id, key) {
            ("languages.remove", _) => return crate::languages::choices(id),
            ("fonts.remove", _) => return crate::fonts::choices(id),
            ("transition.set", "kind") => ("transition.list", "id"),
            ("animation.set" | "animation.add", "effect") => ("animation.list", "id"),
            ("picture.style", "style") => ("picture.styles", "id"),
            ("picture.recolor", "preset") => ("picture.recolors", "id"),
            ("shape.insert" | "shape.change", "preset") => ("shape.presets", "name"),
            ("insert.icon", "name") => ("insert.icons", "name"),
            ("slide.new" | "slide.layout", "layout") => return self.layouts(),
            ("design.theme", "name") => return self.themes(),
            ("format.font" | "format.fontDialog", "family" | "eastAsia" | "complexScript")
            | ("font.replace", "to")
            | ("design.fonts", "major" | "minor") => return font_names(),
            ("font.replace", "from") => ("font.used", ""),
            ("design.colors", "name") => return self.schemes("colorSchemes"),
            ("design.fonts", "name") => return self.schemes("fontSchemes"),
            ("selection.select" | "arrange.reorder", "id") | ("shape.connect", "from" | "to") => {
                return self.listed();
            }
            ("design.applyIdea", "id") => ("design.ideas", "id"),
            ("design.effects", "name") => return self.schemes("effectSchemes"),
            _ => return Vec::new(),
        };
        self.run(list, json!({}))
            .ok()
            .and_then(|v| {
                Some(
                    v.as_array()?
                        .iter()
                        .filter_map(|i| i[name].as_str().or(i.as_str()))
                        .map(str::to_string)
                        .collect(),
                )
            })
            .unwrap_or_default()
    }

    fn schemes(&mut self, which: &str) -> Vec<String> {
        self.run("design.themes", json!({}))
            .ok()
            .and_then(|v| {
                Some(
                    v[which]
                        .as_array()?
                        .iter()
                        .filter_map(|i| i.as_str().or(i["name"].as_str()))
                        .map(str::to_string)
                        .collect(),
                )
            })
            .unwrap_or_default()
    }

    /// The languages its text is marked with.
    fn languages(&self) -> BTreeSet<String> {
        let mut found = BTreeSet::from(["en-US".to_string()]);
        let mut add = |t: &TextBody| {
            let runs = t.paragraphs.iter().flat_map(|p| &p.runs);
            found.extend(runs.filter_map(|r| r.props.lang.clone()));
        };
        let slides = &self.state().doc.slides;
        for slide in slides {
            add(&slide.notes);
            deckcraft_engine::model::walk(&slide.shapes, &mut |shape, _| {
                if let Some(t) = &shape.text {
                    add(t);
                }
                if let ShapeKind::Table(table) = &shape.kind {
                    table
                        .rows
                        .iter()
                        .flat_map(|r| &r.cells)
                        .for_each(|c| add(&c.text));
                }
            });
        }
        found
    }

    /// Uses a tool, told what `given` says. Returns what it answered, for
    /// people to read; empty when there is nothing to say.
    pub fn use_tool(&mut self, id: &str, given: &[(String, String)]) -> Result<String> {
        let tool = tools::find(Self::tools(), id)?;
        if let Some(done) = self.use_by_hand(id, given) {
            return done;
        }
        if present::is_tool(id) || id == VIDEO {
            return Err(OfficeError(format!("{id}: used in the app only")));
        }
        if crate::languages::is_tool(id) {
            return crate::languages::use_tool(id, given);
        }
        if crate::fonts::is_tool(id) {
            return crate::fonts::use_tool(id, given);
        }
        if record::is_tool(id) {
            return self.use_narration(id, given);
        }
        if equations::is_tool(id) {
            return self.use_equation(id, given);
        }
        if zooms::is_tool(id) {
            return self.use_zoom(given);
        }
        if crate::models::is_tool(id) {
            return self.use_model(tool, given);
        }
        if id == "insert.picture"
            && let Some((_, path)) = given.iter().find(|(k, _)| k == "path")
            && path.to_ascii_lowercase().ends_with(".svg")
        {
            let data = std::fs::read(path).map_err(|e| OfficeError(format!("{path}: {e}")))?;
            let name = given.iter().find(|(k, v)| k == "name" && !v.is_empty());
            let stem = std::path::Path::new(path).file_stem();
            let stem = stem.unwrap_or_default().to_string_lossy();
            self.add_picture(&data, name.map_or(&*stem, |(_, v)| v))?;
            return Ok(String::new());
        }
        if id == "review.spelling" {
            crate::languages::for_slides(self.languages());
        }
        let mut params = tools::params(tool, given)?;
        self.complete(id, &mut params)?;
        let before = self.revision();
        let answer = if id == "picture.change" {
            self.with_cover(|d| d.run(id, params))
        } else {
            self.run(id, params)
        };
        let answer = answer.map_err(tools::plainly)?;
        Ok(tools::tell(&answer, self.revision() != before))
    }

    /// Does what a toolbar button or an `hc office deck` step names: one
    /// of [`ACTIONS`], with its value after the colon (`size:24`,
    /// `table:3x4`, `layout:Two Content`). On an error the presentation is
    /// as it was.
    pub fn act(&mut self, name: &str) -> Result<()> {
        let none = || json!({});
        let unknown = || OfficeError(format!("{name}: no such action"));
        let (id, params) = if let Some((kind, value)) = name.split_once(':') {
            let number = || {
                value
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| OfficeError(format!("{name}: give a number")))
            };
            let paint = || match value {
                "none" => json!({ "none": true }),
                c => json!({ "color": color(c) }),
            };
            let known = |names: &[String], value: &str| {
                if names.iter().any(|n| n == value) {
                    return Ok(());
                }
                let names = names.join(", ");
                Err(OfficeError(format!("{name}: give one of {names}")))
            };
            match kind {
                "font" => (
                    "format.font",
                    json!({ "family": value, "complexScript": value }),
                ),
                "size" => ("format.size", json!({ "size": number()? })),
                "color" => ("format.color", json!({ "color": color(value) })),
                "highlight" if value == "none" => ("format.highlight", none()),
                "highlight" => ("format.highlight", json!({ "color": color(value) })),
                "spacing" => ("format.lineSpacing", json!({ "lines": number()? })),
                "type" => {
                    return if self.type_text(value) {
                        Ok(())
                    } else {
                        Err(OfficeError("Pick a box to type in first.".into()))
                    };
                }
                "link" => ("insert.hyperlink", json!({ "url": value })),
                "shape" => {
                    let (w, h) = self.size();
                    let line = matches!(value, "line" | "straightConnector1");
                    let (sw, sh) = (w / 5.0, if line { 0.0 } else { h / 5.0 });
                    (
                        "shape.insert",
                        json!({ "preset": value, "rect": [(w - sw) / 2.0, (h - sh) / 2.0, sw, sh] }),
                    )
                }
                "table" => {
                    let size = value
                        .split_once('x')
                        .and_then(|(r, c)| Some((r.parse::<u32>().ok()?, c.parse::<u32>().ok()?)))
                        .filter(|(r, c)| (1..=75).contains(r) && (1..=75).contains(c))
                        .ok_or_else(|| OfficeError(format!("{name}: give rows x columns")))?;
                    ("insert.table", json!({ "rows": size.0, "cols": size.1 }))
                }
                "fill" => match self.state().selection.cells {
                    Some(_) => ("table.cellFill", paint()),
                    None if self.looks().table => ("table.cellFill", paint()),
                    None => ("shape.fill", paint()),
                },
                "line" => ("shape.line", paint()),
                "line-width" => ("shape.line", json!({ "width": number()? })),
                "line-up" => ("arrange.align", json!({ "edge": value })),
                "spread" => (
                    "arrange.distribute",
                    json!({ "dir": if value == "down" { "vertical" } else { "horizontal" } }),
                ),
                "add" => ("slide.new", json!({ "layout": value })),
                "layout" => {
                    known(&self.layouts(), value)?;
                    ("slide.layout", json!({ "layout": value }))
                }
                "theme" => {
                    known(&self.themes(), value)?;
                    ("design.theme", json!({ "name": value }))
                }
                "background" if value == "none" => ("design.background", json!({ "reset": true })),
                "background" => ("design.background", json!({ "color": color(value) })),
                _ => return Err(unknown()),
            }
        } else {
            let align = |a: &str| ("format.align", json!({ "align": a }));
            match name {
                "bold" => ("format.bold", none()),
                "italic" => ("format.italic", none()),
                "underline" => ("format.underline", none()),
                "strike" => ("format.strikethrough", none()),
                "subscript" => ("format.subscript", none()),
                "superscript" => ("format.superscript", none()),
                "larger" => ("format.grow", none()),
                "smaller" => ("format.shrink", none()),
                "clear-format" => ("format.clear", none()),
                "left" => align("left"),
                "center" => align("center"),
                "right" => align("right"),
                "justify" => align("justify"),
                "rtl" => ("format.rtl", json!({ "on": true })),
                "ltr" => ("format.rtl", json!({ "on": false })),
                "bullets" => ("format.bullets", none()),
                "numbers" => ("format.numbering", none()),
                "indent" => ("format.indent", none()),
                "outdent" => ("format.outdent", none()),
                "top" | "middle" | "bottom" => ("format.anchor", json!({ "anchor": name })),
                "text-box" => ("insert.textBox", none()),
                "row-above" => ("table.insertRowAbove", none()),
                "row-below" => ("table.insertRowBelow", none()),
                "column-left" => ("table.insertColumnLeft", none()),
                "column-right" => ("table.insertColumnRight", none()),
                "delete-row" => ("table.deleteRow", none()),
                "delete-column" => ("table.deleteColumn", none()),
                "front" => ("arrange.bringToFront", none()),
                "forward" => ("arrange.bringForward", none()),
                "backward" => ("arrange.sendBackward", none()),
                "back" => ("arrange.sendToBack", none()),
                "group" => ("arrange.group", none()),
                "ungroup" => ("arrange.ungroup", none()),
                "flip-across" => ("arrange.flipHorizontal", none()),
                "flip-down" => ("arrange.flipVertical", none()),
                "turn-left" => ("arrange.rotateLeft", none()),
                "turn-right" => ("arrange.rotateRight", none()),
                "duplicate" => ("edit.duplicate", none()),
                "delete" => {
                    let ids: Vec<u32> = self.picked();
                    ("edit.delete", json!({ "ids": ids }))
                }
                "select-all" => ("edit.selectAll", none()),
                "add" => ("slide.new", none()),
                "copy-slide" => ("slide.duplicate", none()),
                "delete-slide" if self.count() < 2 => {
                    return Err(OfficeError("The last slide cannot be deleted.".into()));
                }
                "delete-slide" => ("slide.delete", json!({ "index": self.current() })),
                "hide" => ("slide.hide", json!({ "hidden": true })),
                "show" => ("slide.hide", json!({ "hidden": false })),
                "reset" => ("slide.reset", none()),
                _ => return Err(unknown()),
            }
        };
        self.run(id, params)?;
        // A new table is ready to be typed in, from its first cell.
        if id == "insert.table" {
            self.run("text.edit", json!({ "cell": [0, 0] }))?;
        }
        Ok(())
    }

    /// The numbers of the picked things.
    pub fn picked(&self) -> Vec<u32> {
        self.state().selection.shapes.iter().map(|i| i.0).collect()
    }

    /// Moves a slide to another place in the order.
    pub fn move_slide(&mut self, from: usize, to: usize) -> Result<()> {
        if from >= self.count() || to >= self.count() {
            return Err(OfficeError("There is no such slide.".into()));
        }
        self.run("slide.move", json!({ "from": from, "to": to }))?;
        self.go_to(to);
        Ok(())
    }

    /// Adds a picture (PNG, JPEG, GIF, ...) to the slide. Returns its
    /// number.
    pub fn add_picture(&mut self, data: &[u8], name: &str) -> Result<u32> {
        let before = self.picked();
        let told = if crate::svg::is_svg(data) {
            let made = crate::svg::draw_and_remember(data)?;
            let mut told = json!({ "data": base64(&made.png), "name": name });
            // In a place meant for it, it fills that; else it has its size.
            if before.is_empty() {
                let (w, h) = self.size();
                let k = (w * 0.9 / made.width).min(h * 0.9 / made.height).min(1.0);
                let (wide, high) = (made.width * k, made.height * k);
                told["rect"] = json!([(w - wide) / 2.0, (h - high) / 2.0, wide, high]);
            }
            told
        } else {
            json!({ "data": base64(data), "name": name })
        };
        self.run("insert.picture", told)?;
        self.picked()
            .into_iter()
            .find(|id| !before.contains(id))
            .or_else(|| self.things(self.current()).last().map(|t| t.id))
            .ok_or_else(|| OfficeError("The picture could not be added.".into()))
    }

    /// Takes the last change back. False when there is none.
    pub fn undo(&mut self) -> bool {
        self.can_undo() && self.run("edit.undo", json!({})).is_ok()
    }

    /// Makes the change taken back again. False when there is none.
    pub fn redo(&mut self) -> bool {
        self.can_redo() && self.run("edit.redo", json!({})).is_ok()
    }

    /// Whether there is a change to take back.
    pub fn can_undo(&self) -> bool {
        !self.state().history.undo.is_empty()
    }

    /// Whether there is a change to make again.
    pub fn can_redo(&self) -> bool {
        !self.state().history.redo.is_empty()
    }

    /// Copies the selected text or the picked things (and with `cut`
    /// deletes them). None when nothing is selected. What it returns goes
    /// on the system clipboard; things without text go by their names.
    pub fn copy(&mut self, cut: bool) -> Option<Copied> {
        let sel = &self.state().selection;
        let caret_only = sel.text.as_ref().is_some_and(|t| !t.is_range());
        if caret_only || (sel.text.is_none() && sel.shapes.is_empty()) {
            return None;
        }
        let names = self
            .state()
            .selected_shapes()
            .iter()
            .map(|s| s.name.clone())
            .collect::<Vec<_>>()
            .join(", ");
        let equations = self.with_equations();
        let id = if cut { "edit.cut" } else { "edit.copy" };
        let done = self.run(id, json!({})).ok()?;
        let plain = equations::filled(done["text"].as_str().unwrap_or_default(), &equations);
        let text = if plain.trim().is_empty() {
            names
        } else {
            plain
        };
        self.copied = Some(text.clone());
        let safe = |t: &String| t.replace('&', "&amp;").replace('<', "&lt;");
        let html_safe: Vec<String> = equations.iter().map(safe).collect();
        Some(Copied {
            text,
            html: equations::filled(done["html"].as_str().unwrap_or_default(), &html_safe),
        })
    }

    /// Pastes what the system clipboard holds: things copied here as they
    /// were, anything else as its HTML or plain text gives it.
    pub fn paste(&mut self, from: &Copied) -> Result<()> {
        let plain = |t: &str| t.replace("\r\n", "\n").trim_end_matches('\n').to_string();
        let ours = self
            .copied
            .as_ref()
            .is_some_and(|c| plain(c) == plain(&from.text));
        let params = if ours {
            json!({})
        } else if from.text.is_empty() {
            return Err(OfficeError("There is nothing to paste.".into()));
        } else if from.html.is_empty() {
            json!({ "text": from.text })
        } else {
            json!({ "text": from.text, "html": from.html })
        };
        self.run("edit.paste", params).map(|_| ())
    }

    /// The selected text; empty when none is.
    pub fn selected_text(&self) -> String {
        let st = self.state();
        let Some(t) = st.selection.text.as_ref().filter(|t| t.is_range()) else {
            return String::new();
        };
        let (a, b) = t.ordered();
        let Some(shape) = st.shape(t.shape) else {
            return String::new();
        };
        let body = match (&shape.kind, t.cell) {
            (ShapeKind::Table(table), Some((r, c))) => table
                .rows
                .get(r)
                .and_then(|row| row.cells.get(c))
                .map(|cell| &cell.text),
            _ => shape.text.as_ref(),
        };
        body.map(|b2| equations::spelled(&deckcraft_engine::model::edit::slice(b2, a, b)))
            .unwrap_or_default()
    }

    /// The looks of what is selected.
    pub fn looks(&self) -> Looks {
        let st = self.state();
        let sel = &st.selection;
        let first = sel
            .text
            .as_ref()
            .map(|t| t.shape)
            .or_else(|| sel.shapes.first().copied())
            .and_then(|id| st.shape(id));
        let Some(shape) = first else {
            return Looks::default();
        };
        let mut looks = Looks {
            typing: sel.text.is_some(),
            picked: sel.shapes.len(),
            table: matches!(shape.kind, ShapeKind::Table(_)),
            picture: matches!(shape.kind, ShapeKind::Picture { .. }),
            group: shape.is_group(),
            ..Looks::default()
        };
        let Some(slide) = st.current_slide() else {
            return looks;
        };
        let Some(ctx) = resolve::Ctx::for_slide(&st.doc, slide) else {
            return looks;
        };
        let (at, cell) = sel.text.as_ref().map_or((0, None), |t| (t.caret.0, t.cell));
        let body = match &shape.kind {
            ShapeKind::Table(table) => {
                let (r, c) = cell.unwrap_or_default();
                table
                    .rows
                    .get(r)
                    .and_then(|row| row.cells.get(c))
                    .map(|cell| &cell.text)
            }
            _ => shape.text.as_ref(),
        };
        let para = body
            .and_then(|b| b.paragraphs.get(at))
            .cloned()
            .unwrap_or_default();
        let props = resolve::para(&ctx, shape, &para);
        looks.rtl = props.rtl.unwrap_or_default();
        looks.align = match props.align {
            Some(EngineAlign::Center) => Align::Center,
            Some(EngineAlign::Right) => Align::Right,
            Some(EngineAlign::Left) => Align::Left,
            None if looks.rtl => Align::Right,
            None => Align::Left,
            Some(_) => Align::Justify,
        };
        looks
    }

    /// The looks of what is selected, its font and letters too. (These the
    /// engine only tells through a command.)
    pub fn full_looks(&mut self) -> Looks {
        let mut looks = self.looks();
        if looks.picked == 0 && !looks.typing {
            return looks;
        }
        let state = self.run("format.state", json!({})).unwrap_or_default();
        let on = |k: &str| state[k].as_bool().unwrap_or_default();
        looks.bold = on("bold");
        looks.italic = on("italic");
        looks.underline = on("underline");
        looks.strike = on("strike");
        looks.font = state["font"]
            .as_str()
            .filter(|f| !f.is_empty())
            .map(str::to_string);
        looks.size = state["size"].as_f64().map(|n| n as f32);
        looks.list = if on("bullets") {
            List::Bullets
        } else if on("numbering") {
            List::Numbers
        } else {
            List::None
        };
        looks
    }

    /// What to show over the slide: frames, handles, guides, the selected
    /// text and the caret.
    pub fn marks(&self) -> Marks {
        let st = self.state();
        let sel = &st.selection;
        let mut marks = Marks::default();
        let one = sel.shapes.len() == 1;
        marks.points = self.points();
        let (wide, high) = (st.doc.slide_size.width, st.doc.slide_size.height);
        let shown = self.s.tool.guides_visible;
        for g in st.doc.guides.iter().filter(|_| shown) {
            let pos = g.pos as f32;
            marks.rulers.push(if g.vertical {
                ((pos, 0.0), (pos, high as f32))
            } else {
                ((0.0, pos), (wide as f32, pos))
            });
        }
        for id in &sel.shapes {
            let Some(shape) = st.shape(*id) else { continue };
            let x = cmd::xfrm_of(&st.doc, sel, shape);
            let a = x.affine();
            let corner = |px: f64, py: f64| spot(a * Point::new(px, py));
            marks.frames.push([
                corner(0.0, 0.0),
                corner(x.w, 0.0),
                corner(x.w, x.h),
                corner(0.0, x.h),
            ]);
            if shape.locked || marks.points.is_some() {
                continue;
            }
            if shape.is_line() {
                marks.handles.push(corner(0.0, 0.0));
                marks.handles.push(corner(x.w, x.h));
                continue;
            }
            let (points, turn) = box_handles(&x);
            marks.handles.extend(points.map(spot));
            if one && sel.text.is_none() {
                marks.turn = Some(spot(turn));
                let form = deckcraft_engine::render::shape_geometry(shape, x.w, x.h);
                marks
                    .forms
                    .extend(form.handles.iter().map(|h| spot(a * h.pos)));
            }
        }
        marks.guides = self
            .s
            .tool
            .guides
            .iter()
            .map(|g| {
                let (pos, from, to) = (g.pos as f32, g.from as f32, g.to as f32);
                if g.vertical {
                    ((pos, from), (pos, to))
                } else {
                    ((from, pos), (to, pos))
                }
            })
            .collect();
        let square = |r: Rect| {
            [
                spot(Point::new(r.x0, r.y0)),
                spot(Point::new(r.x1, r.y0)),
                spot(Point::new(r.x1, r.y1)),
                spot(Point::new(r.x0, r.y1)),
            ]
        };
        marks.drawing = self
            .s
            .tool
            .marquee
            .or_else(|| self.s.tool.preview.map(|x| x.bounds()))
            .map(square);
        if let Some((id, (r0, c0), (r1, c1))) = sel.cells
            && let Some(frame) = st.shape(id).and_then(|sh| cmd::table::table_frame(st, sh))
        {
            for (r, c, rect) in &frame.cells {
                if (r0.min(r1)..=r0.max(r1)).contains(r) && (c0.min(c1)..=c0.max(c1)).contains(c) {
                    marks.text.push(
                        square(*rect).map(|(x, y)| {
                            spot(frame.affine * Point::new(f64::from(x), f64::from(y)))
                        }),
                    );
                }
            }
        }
        let Some(t) = sel.text.as_ref().filter(|t| !t.notes) else {
            return marks;
        };
        if !t.is_range() {
            marks.caret = cmd::text::caret_line(st, t).map(|(a, b)| (spot(a), spot(b)));
        } else if let Some((layout, to_slide)) = cmd::text::text_frame(st, t) {
            let (a, b) = t.ordered();
            let at = |p: (usize, usize)| deckcraft_text::Pos { para: p.0, ch: p.1 };
            for r in layout.selection_rects(at(a), at(b)) {
                marks.text.push(
                    square(r).map(|(x, y)| spot(to_slide * Point::new(f64::from(x), f64::from(y)))),
                );
            }
        }
        marks
    }

    /// The layouts a slide can have, by name: which boxes it offers.
    pub fn layouts(&self) -> Vec<String> {
        let st = self.state();
        let of = st.current_slide().map(|s| s.layout);
        st.doc
            .masters
            .iter()
            .find(|m| m.layouts.iter().any(|l| Some(l.id) == of))
            .or(st.doc.masters.first())
            .map(|m| m.layouts.iter().map(|l| l.name.clone()).collect())
            .unwrap_or_default()
    }

    /// The name of the layout of the slide being edited.
    pub fn layout(&self) -> String {
        let st = self.state();
        st.current_slide()
            .and_then(|s| st.doc.layout(s.layout))
            .map(|(_, l)| l.name.clone())
            .unwrap_or_default()
    }

    /// The names of the themes offered: ready sets of colours and fonts.
    pub fn themes(&mut self) -> Vec<String> {
        let all = self.run("design.themes", json!({})).unwrap_or_default();
        all["themes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t.as_str().or_else(|| t["name"].as_str()))
            .map(str::to_string)
            .collect()
    }

    /// The colours of the presentation's own theme, `RRGGBB`: text and
    /// background, then the six accents.
    pub fn theme_colors(&self) -> Vec<String> {
        use deckcraft_engine::model::SchemeSlot as Slot;
        let Some(master) = self.state().doc.masters.first() else {
            return Vec::new();
        };
        [
            Slot::Dk1,
            Slot::Lt1,
            Slot::Dk2,
            Slot::Lt2,
            Slot::Accent1,
            Slot::Accent2,
            Slot::Accent3,
            Slot::Accent4,
            Slot::Accent5,
            Slot::Accent6,
        ]
        .into_iter()
        .map(|slot| {
            let c = master.theme.colors.get(slot);
            format!("{:02X}{:02X}{:02X}", c.r, c.g, c.b)
        })
        .collect()
    }

    /// Selects the next place `text` is found, after the selection and
    /// then from the first slide (backwards with `back`). Returns which of
    /// how many it is, from 1; None when it is nowhere.
    pub fn find(&mut self, text: &str, back: bool) -> Option<(usize, usize)> {
        if text.is_empty() {
            return None;
        }
        let all = self.run("text.find", json!({ "text": text })).ok()?;
        // Notes are not on the slide: they cannot be shown selected.
        let finds: Vec<&Value> = all
            .as_array()?
            .iter()
            .filter(|f| !f["shape"].is_null())
            .collect();
        let n = |v: &Value| v.as_u64().unwrap_or_default() as usize;
        let sel = &self.state().selection;
        let order: Vec<usize> = self
            .state()
            .current_slide()
            .map(|s| {
                let mut ids = Vec::new();
                deckcraft_engine::model::walk(&s.shapes, &mut |sh, _| ids.push(sh.id.0 as usize));
                ids
            })
            .unwrap_or_default();
        // Where a find stands against the selection: slide, thing, cell,
        // paragraph, letter.
        let rank = |id: usize| order.iter().position(|o| *o == id).unwrap_or(0);
        let key = |f: &Value| {
            (
                n(&f["slide"]),
                rank(n(&f["shape"])),
                (n(&f["cell"][0]), n(&f["cell"][1])),
                (n(&f["para"]), n(&f["start"])),
            )
        };
        let here = match &sel.text {
            Some(t) => (
                sel.slide,
                rank(t.shape.0 as usize),
                t.cell.unwrap_or_default(),
                t.ordered().0,
            ),
            None => (sel.slide, 0, (0, 0), (0, 0)),
        };
        let selected = sel.text.as_ref().is_some_and(TextSel::is_range);
        let at = if back {
            finds
                .iter()
                .rposition(|f| key(f) < here)
                .or(finds.len().checked_sub(1))?
        } else {
            finds
                .iter()
                .position(|f| {
                    if selected {
                        key(f) > here
                    } else {
                        key(f) >= here
                    }
                })
                .or((!finds.is_empty()).then_some(0))?
        };
        let f = finds[at].clone();
        let count = finds.len();
        self.go_to(n(&f["slide"]));
        let mut open = json!({ "id": f["shape"] });
        if !f["cell"].is_null() {
            open["cell"] = f["cell"].clone();
        }
        self.run("text.edit", open).ok()?;
        self.run(
            "text.select",
            json!({ "anchor": [f["para"], f["start"]], "caret": [f["para"], f["end"]] }),
        )
        .ok()?;
        Some((at + 1, count))
    }

    /// Replaces the selected find and goes to the next one. The first
    /// call only finds.
    pub fn replace(&mut self, text: &str, with: &str) -> Result<()> {
        if self.selected_text().to_lowercase() == text.to_lowercase() && !text.is_empty() {
            self.run("text.insert", json!({ "text": with }))?;
        }
        self.find(text, false);
        Ok(())
    }

    /// Replaces every find in the presentation. Returns how many.
    pub fn replace_all(&mut self, text: &str, with: &str) -> Result<usize> {
        if text.is_empty() {
            return Ok(0);
        }
        let done = self.run("text.replace", json!({ "text": text, "with": with }))?;
        Ok(done["replaced"].as_u64().unwrap_or_default() as usize)
    }
}

/// A colour as the engine takes it: `RRGGBB` gets its `#`; names of theme
/// colours (`accent1`) stay.
fn color(c: &str) -> String {
    if c.len() == 6 && c.chars().all(|c| c.is_ascii_hexdigit()) {
        format!("#{c}")
    } else {
        c.to_string()
    }
}

/// The names of the fonts text can be set in, A to Z.
pub fn font_names() -> Vec<String> {
    crate::word::font_names()
}

#[cfg(test)]
mod tests;
