//! Changing the open PDF: its text on the page itself, with tabs and tools
//! over it as in the Office editors.
//!
//! The PDF thread draws ([`draw`]); [`typing`] holds the text while someone
//! types in it. When a block is left, its page is written into a new file in
//! the app's own folder, and the pages are shown from that file: going back
//! is showing the file from before. Save puts the last one in the place of
//! the opened file, which is kept as a backup.

mod certificate;
#[cfg(test)]
pub use certificate::sheet_example as certificate_example;
pub use certificate::{folder, keep_private};

pub mod draw;
mod fields;
mod holding;
mod note_list;
pub mod notes;
pub mod pick;
#[cfg(test)]
pub use pick::tests::open as open_for_tests;
pub mod placed;
pub mod scan;
mod typing;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use hc_pdf::Document;
use hc_pdf::editor::{Align, Content, Drawn, Look, Restyle, TextBlock, Things};
use hc_ui::Language;
use slint::{
    ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel,
};

use crate::keys::latin;
use crate::ui::{AppWindow, PdfBridge, PdfPiece, ToolsBridge, WordItem};
use crate::word::{size_label, swatch};
use crate::{Job, file_name, language, reader, ribbon, tabs, with_state};
use draw::{Ask, Told};
use typing::{Go, Typing, What};

/// The PDF as it was after a change.
struct Step {
    file: PathBuf,
    /// The page that changed.
    page: usize,
}

/// Whether the file may be changed, once that is known.
#[derive(Clone, Copy, PartialEq, Eq)]
enum May {
    Unknown,
    Asked,
    Yes,
}

/// The open PDF.
pub struct PdfState {
    /// The file its tab shows.
    path: PathBuf,
    /// The file as it was opened and after each change; empty until it is
    /// changed.
    steps: Vec<Step>,
    at: usize,
    /// The step that is saved.
    saved: Option<usize>,
    may: May,
    /// It was signed here since it was opened.
    signs: bool,
    /// Its signatures were told about, if it has any.
    greeted: bool,
    /// Text is changed, not only read.
    on: bool,
    /// The next press begins new text.
    adding: bool,
    blocks: HashMap<usize, Rc<Vec<TextBlock>>>,
    asked: HashSet<usize>,
    hover: Option<(usize, usize)>,
    typing: Option<Typing>,
    /// Where the block was pressed that is not drawn yet.
    aim: Option<(f32, f32)>,
    /// Counts the drawings asked for, and which came last.
    turn: u64,
    drawn: u64,
    /// Where the block was when it was drawn.
    drawn_at: (f32, f32),
    /// What was said about the fonts and the room.
    told: Vec<(String, String)>,
    warned: bool,
    /// The look of the last text that was added.
    look: Option<Look>,
    /// The file read for its pictures and shapes, and which file that was.
    drawn_file: Option<(PathBuf, Arc<Drawn>)>,
    /// The file that is being read for them.
    reading: Option<PathBuf>,
    things: HashMap<usize, Rc<Things>>,
    /// The thing under the pointer.
    over: Option<(usize, usize)>,
    held: Option<pick::Held>,
    band: Option<pick::Band>,
    /// The pages are shown anew, and what is picked comes back at once.
    changing: bool,
    notes: notes::Notes,
    placed: placed::Placed,
}

impl PdfState {
    fn new(path: PathBuf) -> PdfState {
        PdfState {
            path,
            steps: Vec::new(),
            at: 0,
            saved: Some(0),
            may: May::Unknown,
            signs: false,
            greeted: false,
            on: false,
            adding: false,
            blocks: HashMap::new(),
            asked: HashSet::new(),
            hover: None,
            typing: None,
            aim: None,
            turn: 0,
            drawn: 0,
            drawn_at: (0.0, 0.0),
            told: Vec::new(),
            warned: false,
            look: None,
            drawn_file: None,
            reading: None,
            things: HashMap::new(),
            over: None,
            held: None,
            band: None,
            changing: false,
            notes: notes::Notes::default(),
            placed: placed::Placed::default(),
        }
    }

    /// The file with all changes.
    fn file(&self) -> &Path {
        self.steps.get(self.at).map_or(&self.path, |s| &s.file)
    }

    fn unsaved(&self) -> bool {
        self.saved != Some(self.at)
    }

    /// What recovery is to keep: the file with the changes, and a number
    /// that is another after each change.
    pub fn work(&self) -> Option<(PathBuf, u64)> {
        let step = self.steps.get(self.at).filter(|_| self.unsaved())?;
        // Each version has a folder of its own, with a number for a name.
        let own = step.file.parent()?.file_name()?.to_str()?.parse();
        Some((step.file.clone(), own.unwrap_or(0)))
    }

    /// Whether the text around a place of a page reads right to left.
    pub fn reads_rtl(&self, page: usize, area: &[f32; 4]) -> bool {
        let (x, y) = ((area[0] + area[2]) / 2.0, (area[1] + area[3]) / 2.0);
        let block = block_at(self, page, x, y);
        block.is_some_and(|i| self.blocks[&page][i].content.rtl)
    }

    fn forget_pages(&mut self) {
        self.blocks.clear();
        self.asked.clear();
        self.hover = None;
        self.drawn_file = None;
        self.reading = None;
        self.things.clear();
        self.over = None;
        self.held = None;
        self.band = None;
        self.notes.forget();
    }
}

/// The files that stand for the opened ones while their changes are not
/// saved. Tools on other threads ask here.
static NOW: Mutex<Vec<(PathBuf, PathBuf)>> = Mutex::new(Vec::new());

/// The file to read for the opened file `path`: with the changes made here.
pub fn now(path: &Path) -> PathBuf {
    let list = NOW.lock().unwrap_or_else(|e| e.into_inner());
    (list.iter().find(|(p, _)| p == path)).map_or_else(|| path.to_path_buf(), |(_, f)| f.clone())
}

fn stands_for(path: &Path, file: Option<PathBuf>) {
    let mut list = NOW.lock().unwrap_or_else(|e| e.into_inner());
    list.retain(|(p, _)| p != path);
    if let Some(file) = file {
        list.push((path.to_path_buf(), file));
    }
}

/// The tab of `path` was closed: its changes go with it.
pub fn forget(path: &Path) {
    stands_for(path, None);
}

fn words(english: &str, arabic: &str) -> String {
    match language() {
        Language::English => english,
        Language::Arabic => arabic,
    }
    .to_string()
}

fn say(ui: &AppWindow, text: &str) {
    ui.global::<ToolsBridge>()
        .set_answer(crate::errors::told(text));
}

fn with<R>(f: impl FnOnce(&mut PdfState) -> R) -> Option<R> {
    with_state(|s| s.pdf.as_mut().map(f))
}

pub fn is_open() -> bool {
    with_state(|s| s.pdf.is_some())
}

/// Whether text is being changed: presses on the page are for that.
fn is_on() -> bool {
    with(|p| p.on).unwrap_or(false)
}

fn send(ask: Ask) {
    with_state(|s| {
        let _ = s.jobs.send(Job::Edit {
            generation: s.generation,
            ask,
        });
    });
}

/// A PDF comes into view. Gives the file to show for it.
pub fn open(ui: &AppWindow, path: &Path) -> PathBuf {
    if with(|p| p.path == path) != Some(true) {
        with_state(|s| s.pdf = Some(PdfState::new(path.to_path_buf())));
    }
    // From the copy an earlier run left: a change that is not saved.
    if crate::recovery::waits(path)
        && let Ok((_, bytes)) = crate::recovery::read(path)
    {
        // A file without a place of its own begins with the copy: there is
        // nothing before it to go back to.
        let kept = if tabs::is_fresh(path) {
            std::fs::write(path, &bytes).map_err(|e| e.to_string())
        } else {
            keep(path, &bytes, 0)
        };
        if let Err(e) = kept {
            say(ui, &e);
        }
        crate::recovery::opened(ui, path);
    }
    with(|p| {
        p.forget_pages();
        p.file().to_path_buf()
    })
    .unwrap_or_default()
}

/// Its pages are there.
pub fn opened(ui: &AppWindow) {
    ui.global::<PdfBridge>().set_open(true);
    ribbon::refresh(ui);
    show(ui);
    certificate::greet(ui);
}

/// Another kind of file comes into view, or Home.
pub fn close(ui: &AppWindow) {
    with_state(|s| s.pdf = None);
    let b = ui.global::<PdfBridge>();
    if b.get_open() {
        b.set_open(false);
        b.set_menu("".into());
        b.set_bar("".into());
        show(ui);
        ribbon::close(ui);
    }
}

/// A free place for the next version of `path`, under the same name: tools
/// name their results by it.
fn place(path: &Path) -> Result<PathBuf, String> {
    let dir = crate::scratch::dir("pdf")?;
    let mut n = 1;
    let own = loop {
        let own = dir.join(n.to_string());
        match std::fs::create_dir(&own) {
            Ok(()) => break own,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e.to_string()),
        }
    };
    Ok(own.join(path.file_name().unwrap_or_default()))
}

/// Takes `bytes` as the next version of the open PDF `path`.
fn keep(path: &Path, bytes: &[u8], page: usize) -> Result<(), String> {
    let first = with(|p| p.steps.is_empty()).unwrap_or(true);
    if first {
        // Save writes over the opened file; this one is for going back.
        let copy = place(path)?;
        std::fs::copy(path, &copy).map_err(|e| e.to_string())?;
        with(|p| p.steps.push(Step { file: copy, page }));
    }
    let file = place(path)?;
    std::fs::write(&file, bytes).map_err(|e| e.to_string())?;
    with(|p| {
        for old in p.steps.drain(p.at + 1..) {
            std::fs::remove_file(&old.file).ok();
        }
        if p.saved.is_some_and(|s| s > p.at) {
            p.saved = None;
        }
        p.steps.push(Step {
            file: file.clone(),
            page,
        });
        p.at += 1;
        p.notes.fresh = None;
    });
    stands_for(path, Some(file));
    Ok(())
}

/// Shows the pages from the file that stands for the open one now.
fn reopen(ui: &AppWindow) {
    let unsaved = with_state(|s| {
        let Some(p) = &mut s.pdf else { return false };
        p.forget_pages();
        p.typing = None;
        p.aim = None;
        s.generation += 1;
        let _ = s.jobs.send(Job::Open {
            generation: s.generation,
            path: p.file().to_path_buf(),
            password: None,
            refresh: true,
        });
        p.unsaved()
    });
    ui.set_md_unsaved(unsaved);
    show(ui);
}

/// Another part of the app changed the open PDF: `bytes` are its pages now.
pub fn changed(ui: &AppWindow, bytes: &[u8], page: usize) -> Result<(), String> {
    let path = with(|p| p.path.clone()).ok_or("no PDF is open")?;
    keep(&path, bytes, page)?;
    reopen(ui);
    Ok(())
}

/// Changes the open file by `make` and shows it.
fn change<R>(
    ui: &AppWindow,
    page: usize,
    make: impl FnOnce(&mut Document) -> hc_pdf::Result<R>,
) -> Result<R, String> {
    let from = with(|p| p.file().to_path_buf()).unwrap_or_default();
    let (bytes, made) = (|| {
        let mut doc = Document::open(&from)?;
        let made = make(&mut doc)?;
        Ok((doc.to_bytes()?, made))
    })()
    .map_err(|e: hc_pdf::PdfError| e.to_string())?;
    changed(ui, &bytes, page)?;
    Ok(made)
}

/// Leaves the block that is open and keeps its text. False when it could
/// not be written; it then stays open.
pub fn finish(ui: &AppWindow) -> bool {
    if !pick::write_nudge(ui) || !notes::finish(ui) {
        return false;
    }
    let Some(Some((page, what, changed, content))) = with(|p| {
        let t = p.typing.as_ref()?;
        Some((t.page, t.what, t.changed(), t.result()))
    }) else {
        return true;
    };
    if !changed {
        drop_typing(ui);
        return true;
    }
    let done = change(ui, page, |doc| match what {
        What::Block(i) => doc.write_block(page + 1, i, &content),
        What::New(at) => doc.write_new(page + 1, at, &content),
    });
    match done {
        Ok(_) => true,
        Err(e) => {
            say(
                ui,
                &format!(
                    "{} {e}",
                    words("This text could not be kept:", "تعذّر حفظ هذا النص:")
                ),
            );
            false
        }
    }
}

/// Leaves the open block as the file has it.
fn drop_typing(ui: &AppWindow) {
    let page = with(|p| {
        p.aim = None;
        p.typing.take().map(|t| t.page)
    });
    if let Some(Some(page)) = page {
        send(Ask::End);
        // The page is drawn from the file again.
        with_state(|s| {
            if let Some(a) = s.asked.get_mut(page) {
                *a = 0;
            }
        });
        crate::refresh_view(ui);
    }
    show(ui);
}

/// Before the file goes out of view, is saved or is used by a tool.
pub fn settle(ui: &AppWindow) {
    if !finish(ui) {
        drop_typing(ui);
    }
}

/// Goes one change back or on.
fn step(ui: &AppWindow, by: isize) {
    let page = with(|p| {
        let to = p.at.checked_add_signed(by)?;
        let page = p.steps.get(to.max(p.at))?.page;
        p.at = to;
        if p.signs {
            // This version may be signed, or no longer.
            p.may = May::Unknown;
        }
        stands_for(&p.path, Some(p.file().to_path_buf()));
        Some(page)
    });
    if let Some(Some(page)) = page {
        reopen(ui);
        if with_state(|s| s.current) != page {
            crate::go_to(ui, page);
        }
    }
}

/// Save: the changes go into the opened file, which is kept as a backup.
pub fn save(ui: &AppWindow) -> bool {
    if !finish(ui) {
        return false;
    }
    let Some((path, from, unsaved)) =
        with(|p| (p.path.clone(), p.file().to_path_buf(), p.unsaved()))
    else {
        return false;
    };
    if !unsaved && !tabs::is_fresh(&path) {
        return true;
    }
    // The PDF thread lets go of the opened file when it shows the new one.
    let (done, wait) = std::sync::mpsc::channel();
    with_state(|s| s.jobs.send(Job::Wait(done)).ok());
    wait.recv_timeout(std::time::Duration::from_secs(20)).ok();
    let make = |_: &str| std::fs::read(&from).map_err(|e| e.to_string());
    let Some(out) = tabs::save_office(ui, &path, make, || {}) else {
        return false;
    };
    stands_for(&path, None);
    with(|p| {
        p.path = out.clone();
        p.saved = Some(p.at);
        if !p.steps.is_empty() {
            stands_for(&out, Some(p.file().to_path_buf()));
        }
    });
    true
}

/// Saves the PDF as it is now under another name; this one stays open.
fn save_copy(ui: &AppWindow) {
    if !finish(ui) {
        return;
    }
    let Some((path, from)) = with(|p| (p.path.clone(), p.file().to_path_buf())) else {
        return;
    };
    let mut dialog = crate::dialog::FileDialog::new()
        .add_filter("PDF", &["pdf"])
        .set_file_name(file_name(&path));
    if let Some(dir) = path.parent() {
        dialog = dialog.set_directory(dir);
    }
    let Some(out) = dialog.save_file() else {
        return;
    };
    let written = std::fs::read(&from).and_then(|b| hc_core::files::write(&out, b));
    let name = file_name(&out);
    match written {
        Ok(()) => {
            crate::dialog::written(&out, true);
            say(ui, &words(&format!("Saved {name}"), &format!("حُفظ {name}")));
        }
        Err(e) => say(
            ui,
            &words(&format!("Could not save: {e}"), &format!("تعذّر الحفظ: {e}")),
        ),
    }
}

/// Does `then` if the file may be changed. A file with a password or limits
/// has to be unlocked first; changing one with a certificate signature is
/// asked about once.
pub fn allowed<F: FnOnce(&AppWindow) + Send + 'static>(ui: &AppWindow, then: F) {
    guarded(ui, false, then);
}

/// Does `then` when the file has no password. Signing asks this: another
/// signature does not break those that are there.
fn unlocked(ui: &AppWindow, then: Box<dyn FnOnce(&AppWindow) + Send>) {
    guarded(ui, true, then);
}

fn guarded(ui: &AppWindow, signs: bool, then: impl FnOnce(&AppWindow) + Send + 'static) {
    match with(|p| p.may) {
        Some(May::Yes) => return then(ui),
        Some(May::Unknown) => {}
        _ => return,
    }
    let Some((path, file)) = with(|p| {
        p.may = May::Asked;
        (p.path.clone(), p.file().to_path_buf())
    }) else {
        return;
    };
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let bytes = std::fs::read(&file).unwrap_or_default();
        let locked = hc_pdf::secure::is_protected(&bytes)
            || hc_pdf::secure::limits(&bytes) != hc_pdf::secure::Limits::default();
        let signed = hc_pdf::secure::is_signed(&bytes);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if with(|p| p.path == path) != Some(true) {
                return;
            }
            with(|p| p.may = May::Unknown);
            if locked {
                say(
                    &ui,
                    &words(
                        "This PDF is protected. Take the protection off first: Protect tab, Unlock PDF. It asks for the password.",
                        "هذا الملف محمي. أزل الحماية أولًا: تبويب «حماية» ثم «فتح قفل PDF»، وسيطلب كلمة المرور.",
                    ),
                );
            } else if signs {
                then(&ui);
            } else if signed {
                ask_signed(&ui, then);
            } else {
                with(|p| p.may = May::Yes);
                then(&ui);
            }
        });
    });
}

fn ask_signed(ui: &AppWindow, then: impl FnOnce(&AppWindow) + 'static) {
    let (title, text, answers) = match language() {
        Language::English => (
            "This PDF is signed",
            "It has a certificate signature. Changing the file breaks it: other programs will then say that the signature is not valid.",
            ["Cancel", "Change it anyway"],
        ),
        Language::Arabic => (
            "هذا الملف موقّع",
            "فيه توقيع بشهادة رقمية. تغيير الملف يبطل التوقيع، وستقول البرامج الأخرى إنه غير صالح.",
            ["إلغاء", "تغييره رغم ذلك"],
        ),
    };
    crate::ask::ask(ui, title, text, &answers, move |ui, answer| {
        if answer == 1 {
            with(|p| p.may = May::Yes);
            then(ui);
        }
    });
}

/// Begins or ends changing text.
fn set_on(ui: &AppWindow, on: bool) {
    if !on {
        settle(ui);
        with(|p| {
            p.on = false;
            p.adding = false;
            p.hover = None;
            p.over = None;
            p.held = None;
            p.band = None;
            p.drawn_file = None;
        });
        show(ui);
        return;
    }
    notes::put_away(ui);
    allowed(ui, |ui| {
        ui.global::<crate::ui::ReadBridge>()
            .invoke_action("clear".into());
        with(|p| p.on = true);
        show(ui);
    });
}

/// Edit PDF, from "All tools" or for a file picked just now.
pub fn start(ui: &AppWindow) {
    crate::marking::leave(ui);
    ribbon::refresh(ui);
    ribbon::go(ui, "Home");
    set_on(ui, true);
}

/// New text on the page, where the next press is.
fn start_adding(ui: &AppWindow) {
    crate::marking::leave(ui);
    notes::put_away(ui);
    allowed(ui, |ui| {
        if finish(ui) {
            with(|p| {
                p.on = true;
                p.adding = true;
                p.held = None;
            });
            show(ui);
        }
    });
}

/// A new, blank PDF: typing begins at once.
pub fn start_new(ui: &AppWindow) {
    with(|p| {
        p.may = May::Yes;
        p.on = true;
    });
    let rtl = language().is_rtl();
    begin_new(ui, 0, if rtl { 0.88 } else { 0.12 }, 0.09);
}

/// The size of a page in points.
fn size_of(page: usize) -> (f32, f32) {
    with_state(|s| s.sizes.get(page).copied()).unwrap_or((595.0, 842.0))
}

fn begin_new(ui: &AppWindow, page: usize, x: f32, y: f32) {
    let look = with(|p| p.look.clone())
        .flatten()
        .unwrap_or_else(|| Look::plain(12.0));
    let mut content = Content::new(look, 0.0);
    if language().is_rtl() {
        content.rtl = true;
        content.align = Align::Right;
    }
    let size = size_of(page);
    // The first line stands in the middle of where the press was.
    let y = y - 0.6 * content.look_at(0).size / size.1;
    let at = new_at(&mut content, x, size.0);
    let t = Typing::new(page, What::New((at, y)), content, None, size);
    open_typing(ui, t);
}

/// Sets how wide new text gets when it begins at `x` of a page `wide`
/// points wide, and gives where its left edge is.
fn new_at(content: &mut Content, x: f32, wide: f32) -> f32 {
    const EDGE: f32 = 0.06;
    let room = if content.rtl {
        x - EDGE
    } else {
        1.0 - EDGE - x
    };
    let room = room.max(0.12);
    content.width = room * wide;
    if content.rtl { x - room } else { x }
}

/// New text that turns out to read the other way begins at the same point,
/// on its other side.
fn turn_new(ui: &AppWindow) {
    let turned = with(|p| {
        let t = p.typing.as_mut()?;
        let What::New((left, y)) = t.what else {
            return None;
        };
        let text = t.now.text();
        let rtl = t.now.reads_rtl();
        // Only the first letter decides.
        if text.chars().filter(|c| c.is_alphabetic()).count() != 1 || rtl == t.now.rtl {
            return None;
        }
        let wide = t.size().0;
        let x = if t.now.rtl {
            left + t.now.width / wide
        } else {
            left
        };
        t.now.rtl = rtl;
        t.now.align = if rtl { Align::Right } else { Align::Left };
        t.what = What::New((new_at(&mut t.now, x, wide), y));
        Some(())
    });
    if turned.flatten().is_some() {
        begin_drawing();
    }
    draw(ui);
}

fn open_typing(ui: &AppWindow, t: Typing) {
    with(|p| {
        p.adding = false;
        p.held = None;
        p.told.clear();
        p.warned = false;
        p.drawn = p.turn;
        p.drawn_at = (0.0, 0.0);
        p.typing = Some(t);
    });
    begin_drawing();
    draw(ui);
    focus(ui);
}

fn begin_drawing() {
    let ask = with(|p| {
        let t = p.typing.as_ref()?;
        Some(Ask::Begin {
            path: p.file().to_path_buf(),
            page: t.page,
            what: t.what,
            content: t.now.clone(),
            locked: t.locked.is_some(),
        })
    });
    if let Some(Some(ask)) = ask {
        send(ask);
    }
}

/// Has the page drawn with the text as it is now.
fn draw(ui: &AppWindow) {
    let ask = with_state(|s| {
        let p = s.pdf.as_mut()?;
        let t = p.typing.as_ref()?;
        p.turn += 1;
        let mut content = t.result();
        // See `draw::Open::show`.
        if t.gone && t.locked.is_some() {
            content.width = 0.0;
        }
        let width = s.asked.get(t.page).copied().filter(|w| *w > 0);
        Some(Ask::Show {
            turn: p.turn,
            content,
            width: width.unwrap_or(900),
        })
    });
    if let Some(ask) = ask {
        send(ask);
    }
    show(ui);
}

/// The PDF thread answered.
pub fn told(ui: &AppWindow, generation: u64, told: Told) {
    if with_state(|s| s.generation) != generation {
        return;
    }
    match told {
        Told::Blocks(page, blocks) => {
            with(|p| p.blocks.insert(page, Rc::new(blocks)));
            show(ui);
        }
        Told::Closed(e) => {
            say(ui, &e);
            drop_typing(ui);
        }
        Told::Drawn {
            turn,
            page,
            width,
            pixels,
            result,
        } => drawn(ui, turn, (page, width, pixels), result),
    }
}

fn drawn(
    ui: &AppWindow,
    turn: u64,
    (page, width, pixels): (usize, u32, Option<hc_pdf::Bitmap>),
    result: Result<hc_pdf::editor::Outcome, String>,
) {
    if with(|p| p.typing.as_ref().is_some_and(|t| t.page == page)) != Some(true) {
        return;
    }
    let outcome = match result {
        Ok(outcome) => outcome,
        Err(e) => {
            // The page cannot be drawn so: the change is taken back.
            say(ui, &e);
            if with(|p| p.typing.as_mut().is_some_and(Typing::undo)) == Some(true) {
                draw(ui);
            }
            return;
        }
    };
    with_state(|s| {
        if s.asked.get(page) == Some(&width)
            && let Some(bitmap) = pixels
            && let Some(mut item) = s.pages.row_data(page)
        {
            item.image = Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                &bitmap.rgba,
                bitmap.width,
                bitmap.height,
            ));
            item.loaded = true;
            s.pages.set_row_data(page, item);
        }
    });
    let mut notes = Vec::new();
    // `language` cannot be asked while the PDF is held.
    let lang = language();
    let words = |english: &str, arabic: &str| match lang {
        Language::English => english.to_string(),
        Language::Arabic => arabic.to_string(),
    };
    with(|p| {
        let Some(t) = &mut p.typing else { return };
        for (from, to) in &outcome.replaced {
            if !p.told.contains(&(from.clone(), to.clone())) {
                p.told.push((from.clone(), to.clone()));
                notes.push(words(
                    &format!(
                        "{from} in this PDF does not have these letters. {to} is used for them."
                    ),
                    &format!("خط {from} في هذا الملف لا يحوي هذه الحروف. يُستخدم لها خط {to}."),
                ));
            }
        }
        if outcome.overflows && !p.warned {
            notes.push(words(
                "The text now runs over what is below it. Move it, make it smaller, or shorten it.",
                "النص الآن يغطي ما تحته. انقله أو صغّره أو اختصره.",
            ));
        }
        p.warned = outcome.overflows;
        // A locked text that did not move is where the page has it.
        if !(t.locked.is_some() && outcome.bounds == [0.0; 4]) {
            t.seen = outcome;
        }
        p.drawn = p.drawn.max(turn);
        p.drawn_at = t.now.moved;
        if let Some((x, y)) = p.aim.take() {
            let at = t.nearest(x, y);
            t.pick(at, at);
        }
    });
    if !notes.is_empty() {
        say(ui, &notes.join("\n"));
    }
    show(ui);
}

/// The block under a point of a page: the smallest, when they overlap.
fn block_at(p: &PdfState, page: usize, x: f32, y: f32) -> Option<usize> {
    let blocks = p.blocks.get(&page)?;
    (blocks.iter().enumerate())
        .filter(|(_, b)| {
            let [l, t, r, bottom] = b.bounds;
            x >= l - 0.004 && x <= r + 0.004 && y >= t - 0.002 && y <= bottom + 0.002
        })
        .min_by(|a, b| {
            let size = |b: &TextBlock| (b.bounds[2] - b.bounds[0]) * (b.bounds[3] - b.bounds[1]);
            size(a.1).total_cmp(&size(b.1))
        })
        .map(|(i, _)| i)
}

/// Whether a point is in the block that is open.
fn in_typing(p: &PdfState, page: usize, x: f32, y: f32) -> bool {
    p.typing.as_ref().is_some_and(|t| {
        let [l, top, r, b] = t.seen.bounds;
        t.page == page && x >= l - 0.012 && x <= r + 0.012 && y >= top - 0.006 && y <= b + 0.006
    })
}

/// A press on a page (from 1), at a point in parts of it.
fn press(ui: &AppWindow, page: i32, x: f32, y: f32, shift: bool) {
    let page = page.max(1) as usize - 1;
    if notes::is_held() {
        return notes::press_held(ui, page, x, y);
    }
    let within = with(|p| {
        if p.adding || !in_typing(p, page, x, y) {
            return false;
        }
        if let Some(t) = p.typing.as_mut() {
            let at = t.nearest(x, y);
            let from = if shift { t.anchor } else { at };
            t.pick(from, at);
        }
        true
    });
    if within == Some(true) {
        show(ui);
        focus(ui);
        return;
    }
    if with(|p| p.adding) == Some(true) {
        begin_new(ui, page, x, y);
        return;
    }
    if pick::press_held(ui, page, x, y, shift) {
        return;
    }
    // Where blocks stand, and their order, is the same after the one that
    // was open is written, but not always: the block is found again then.
    let had = with(|p| p.typing.is_some()) == Some(true);
    if had {
        let changed = with(|p| p.typing.as_ref().is_some_and(Typing::changed)) == Some(true);
        if !finish(ui) {
            return;
        }
        if changed {
            let from = with(|p| p.file().to_path_buf()).unwrap_or_default();
            let blocks = Document::open(&from).and_then(|d| d.text_blocks(page + 1));
            with(|p| p.blocks.insert(page, Rc::new(blocks.unwrap_or_default())));
        }
    }
    let found = with(|p| {
        let i = block_at(p, page, x, y)?;
        let b = p.blocks.get(&page)?.get(i)?.clone();
        p.aim = Some((x, y));
        Some((i, b))
    });
    let Some(Some((i, block))) = found else {
        pick::press(ui, page, x, y);
        focus(ui);
        return;
    };
    let mut content = block.content;
    if block.locked.is_some() {
        content.replace(0, content.len(), "", None);
    }
    let mut t = Typing::new(
        page,
        What::Block(i),
        content,
        block.locked.clone(),
        size_of(page),
    );
    t.seen.bounds = block.bounds;
    open_typing(ui, t);
    if let Some(why) = block.locked {
        say(
            ui,
            &format!(
                "{} {}",
                crate::errors::told(why),
                words("It can be moved and deleted.", "يمكن نقله وحذفه.")
            ),
        );
    }
}

fn drag(ui: &AppWindow, page: i32, x: f32, y: f32) {
    if notes::is_held() {
        return notes::drag(ui, page.max(1) as usize - 1, x, y);
    }
    if pick::drag(ui, page.max(1) as usize - 1, x, y) {
        return;
    }
    with(|p| {
        if let Some(t) = p.typing.as_mut()
            && t.page + 1 == page.max(1) as usize
            && p.aim.is_none()
        {
            let at = t.nearest(x, y);
            t.pick(t.anchor, at);
        }
    });
    show(ui);
}

/// What the pointer is over: 0 nothing, 1 text that is open, 2 a block, more
/// for what is not text (see [`pick::hover`]).
fn hover(ui: &AppWindow, page: i32, x: f32, y: f32) -> i32 {
    let page = page.max(1) as usize - 1;
    if notes::is_held() {
        return notes::hover(ui, page, x, y);
    }
    let other = pick::hover(ui, page, x, y);
    let Some((new, over)) = with(|p| {
        if p.adding {
            return (false, 1);
        }
        let inside = in_typing(p, page, x, y);
        let at = block_at(p, page, x, y)
            .filter(|_| !inside)
            .map(|i| (page, i));
        // The frame of what is picked goes before the text in it.
        let framed = p.held.as_ref().is_some_and(|h| h.page == page) && other.0 >= 3;
        let thing = other.1.filter(|_| !inside && at.is_none() && !framed);
        let thing = thing.map(|n| (page, n));
        let new = p.hover != at || p.over != thing;
        p.hover = at;
        p.over = thing;
        let over = match () {
            () if inside => 1,
            () if framed => other.0,
            () if at.is_some() => 2,
            () => other.0,
        };
        (new, over)
    }) else {
        return 0;
    };
    if new {
        show_pieces(ui);
    }
    over
}

/// Changes the open text by `f`, and draws it.
fn edit(ui: &AppWindow, f: impl FnOnce(&mut Typing)) {
    let done = with(|p| match p.typing.as_mut() {
        Some(t) if t.locked.is_none() => {
            f(t);
            true
        }
        _ => false,
    });
    if done == Some(true) {
        draw(ui);
    }
}

/// Moves the caret by `f`; the page stays as it is.
fn look(ui: &AppWindow, f: impl FnOnce(&mut Typing)) {
    with(|p| p.typing.as_mut().map(f));
    show(ui);
}

fn restyle(ui: &AppWindow, change: &Restyle) {
    let whole = with(|p| p.typing.as_ref().is_some_and(|t| t.now.is_empty())) == Some(true);
    edit(ui, |t| t.restyle(change));
    if whole {
        with(|p| p.look = p.typing.as_ref().map(Typing::look));
    }
    focus(ui);
}

fn toggle(ui: &AppWindow, test: fn(&Look) -> bool, make: fn(bool) -> Restyle) {
    let on = with(|p| p.typing.as_ref().is_some_and(|t| t.all(test))) == Some(true);
    restyle(ui, &make(!on));
}

const SIZES: [f32; 16] = [
    6.0, 8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 20.0, 24.0, 28.0, 36.0, 48.0, 60.0, 72.0,
];

/// A button, a menu's line or a shortcut.
fn act(ui: &AppWindow, id: &str) {
    if notes::act(ui, id) || pick::act(ui, id) {
        return;
    }
    if let Some(font) = id.strip_prefix("font:") {
        let font = Some(font.to_string());
        return restyle(
            ui,
            &Restyle {
                font,
                ..Restyle::default()
            },
        );
    }
    if let Some(size) = id.strip_prefix("size:").and_then(|n| n.parse().ok()) {
        return restyle(
            ui,
            &Restyle {
                size: Some(size),
                ..Restyle::default()
            },
        );
    }
    if let Some(color) = id.strip_prefix("color:") {
        let n = u32::from_str_radix(color, 16).unwrap_or(0);
        let [_, r, g, b] = n.to_be_bytes();
        return restyle(
            ui,
            &Restyle {
                color: Some([r, g, b]),
                ..Restyle::default()
            },
        );
    }
    if let Some(lines) = id.strip_prefix("spacing:").and_then(|n| n.parse().ok()) {
        edit(ui, |t| t.set_spacing(lines));
        return focus(ui);
    }
    if let Some(tool) = id.strip_prefix("pdf:").and_then(placed::tool) {
        return placed::start(ui, tool);
    }
    if let Some(tool) = id.strip_prefix("pdf:") {
        return use_tool(ui, tool);
    }
    let align = |a: Align| {
        edit(ui, |t| t.set_align(a));
        focus(ui);
    };
    match id {
        "edit-text" => {
            crate::marking::leave(ui);
            set_on(ui, !is_on());
        }
        "add-text" => start_adding(ui),
        "undo" | "redo" => undo(ui, id == "undo"),
        "bold" => toggle(
            ui,
            |l| l.bold,
            |on| Restyle {
                bold: Some(on),
                ..Restyle::default()
            },
        ),
        "italic" => toggle(
            ui,
            |l| l.italic,
            |on| Restyle {
                italic: Some(on),
                ..Restyle::default()
            },
        ),
        "underline" => toggle(
            ui,
            |l| l.underline,
            |on| Restyle {
                underline: Some(on),
                ..Restyle::default()
            },
        ),
        "strike" => toggle(
            ui,
            |l| l.strike,
            |on| Restyle {
                strike: Some(on),
                ..Restyle::default()
            },
        ),
        "larger" | "smaller" => {
            let now = with(|p| p.typing.as_ref().map(|t| t.look().size)).flatten();
            let next = now.and_then(|n| match id {
                "larger" => SIZES.iter().find(|s| **s > n + 0.05),
                _ => SIZES.iter().rev().find(|s| **s < n - 0.05),
            });
            if let Some(size) = next {
                act(ui, &format!("size:{size}"));
            }
        }
        "left" => align(Align::Left),
        "center" => align(Align::Center),
        "right" => align(Align::Right),
        "justify" => align(Align::Justify),
        "rtl" | "ltr" => {
            edit(ui, |t| t.set_rtl(id == "rtl"));
            focus(ui);
        }
        "cut" | "copy" => {
            let text = with(|p| {
                let t = p.typing.as_ref()?;
                let picked = t.picked();
                (!picked.is_empty()).then(|| t.now.slice(picked.start, picked.end))
            });
            match text.flatten() {
                Some(text) => {
                    crate::clip::copy(&text);
                    if id == "cut" {
                        edit(ui, |t| t.erase(true, false));
                    }
                    focus(ui);
                }
                None if id == "copy" => ui
                    .global::<crate::ui::ReadBridge>()
                    .invoke_action("copy".into()),
                None => {}
            }
        }
        "paste" if with(|p| p.typing.is_none()) == Some(true) => pick::paste(ui),
        "paste" => {
            let text = crate::clip::text()
                .unwrap_or_default()
                .replace("\r\n", "\n");
            if !text.is_empty() {
                edit(ui, |t| t.write(&text));
            }
            focus(ui);
        }
        "select-all" => look(ui, |t| t.pick(0, t.now.len())),
        "delete-text" => {
            // Not `edit`: a text that cannot be written can still go.
            if with(|p| p.typing.as_mut().map(Typing::delete))
                .flatten()
                .is_some()
            {
                draw(ui);
                finish(ui);
            }
        }
        "find" => {
            let b = ui.global::<PdfBridge>();
            let open = b.get_bar() == "find";
            b.set_bar(if open { "" } else { "find" }.into());
            b.set_focus_bar(b.get_focus_bar() + 1);
            if open {
                ui.global::<crate::ui::ReadBridge>()
                    .invoke_action("close".into());
                focus(ui);
            }
        }
        "close-bar" => {
            ui.global::<PdfBridge>().set_bar("".into());
            ui.global::<crate::ui::ReadBridge>()
                .invoke_action("close".into());
            focus(ui);
        }
        "save-copy" => save_copy(ui),
        "done" => {
            finish(ui);
            ui.invoke_page_keys();
        }
        _ => {}
    }
}

fn undo(ui: &AppWindow, back: bool) {
    if back && notes::undo(ui) {
        return focus(ui);
    }
    let typed = with(|p| {
        let t = p.typing.as_mut()?;
        Some(if back { t.undo() } else { t.redo() })
    });
    match typed.flatten() {
        Some(true) => draw(ui),
        // Nothing left to undo in the open text: it is as in the file.
        Some(false) if back => {
            drop_typing(ui);
            step(ui, -1);
        }
        Some(false) => {}
        None if back && pick::drop_nudge(ui) => {}
        None => step(ui, if back { -1 } else { 1 }),
    }
    focus(ui);
}

/// A tool of the tabs that works on the whole file or draws on its pages.
fn use_tool(ui: &AppWindow, id: &str) {
    settle(ui);
    notes::put_away(ui);
    set_on(ui, false);
    ui.invoke_pick_tool(id.into());
}

/// Finds the next place of the text in the bar.
fn find(ui: &AppWindow, back: bool) {
    let what = ui.global::<PdfBridge>().get_find_text().to_string();
    if !finish(ui) {
        return;
    }
    reader::find(ui, &what, back);
}

/// Puts the new words in the place found, or in all of them.
fn replace(ui: &AppWindow, all: bool) {
    let b = ui.global::<PdfBridge>();
    let (what, with_text) = (
        b.get_find_text().to_string(),
        b.get_replace_text().to_string(),
    );
    if what.trim().is_empty() || !finish(ui) {
        return;
    }
    allowed(ui, move |ui| {
        if all {
            replace_all(ui, what, with_text);
            return;
        }
        let Some((page, x, y)) = reader::found_now(&what) else {
            find(ui, false);
            return;
        };
        let done = change(ui, page, |doc| {
            match doc.replace_near(page + 1, (x, y), &what, &with_text, false)? {
                Some(out) => Ok(out),
                None => Err(hc_pdf::PdfError::Invalid(
                    "this text cannot be replaced here".into(),
                )),
            }
        });
        match done {
            // The search goes on once the new pages are there.
            Ok(_) => reader::find_again(ui, &what),
            Err(e) => say(ui, &e),
        }
    });
}

fn replace_all(ui: &AppWindow, what: String, with_text: String) {
    let Some((path, from)) = with(|p| (p.path.clone(), p.file().to_path_buf())) else {
        return;
    };
    say(ui, &words("Replacing…", "جارٍ الاستبدال…"));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let done = (|| {
            let mut doc = Document::open(&from)?;
            let pages: Vec<usize> = (1..=doc.page_count()).collect();
            let (count, replaced) =
                doc.replace_everywhere(&pages, &what, &with_text, false, false)?;
            let bytes = if count > 0 {
                doc.to_bytes()?
            } else {
                Vec::new()
            };
            Ok((count, replaced, bytes))
        })();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let same = with(|p| p.path == path && p.file() == from && p.typing.is_none());
            if same != Some(true) {
                // The file was changed or left meanwhile.
                say(
                    &ui,
                    &words(
                        "Nothing was replaced, because the file changed meanwhile. Try again.",
                        "لم يُستبدل شيء لأن الملف تغيّر في هذه الأثناء. حاول ثانية.",
                    ),
                );
                return;
            }
            let done = done.map_err(|e: hc_pdf::PdfError| e.to_string());
            let page = with_state(|s| s.current);
            match done.and_then(|(n, fonts, bytes)| {
                if n > 0 {
                    changed(&ui, &bytes, page)?;
                }
                Ok((n, fonts))
            }) {
                Ok((n, fonts)) => {
                    let mut text = words(&format!("Replaced: {n}"), &format!("استُبدل: {n}"));
                    for (from, to) in fonts {
                        text.push('\n');
                        text.push_str(&words(
                            &format!(
                                "{from} does not have all the letters. {to} is used for them."
                            ),
                            &format!("خط {from} لا يحوي كل الحروف. يُستخدم لها خط {to}."),
                        ));
                    }
                    say(&ui, &text);
                }
                Err(e) => say(&ui, &e),
            }
        });
    });
}

/// What a menu of the tools offers.
fn menu(kind: &str) -> Vec<WordItem> {
    let lang = language();
    let item = |id: String, label: String, on: bool| WordItem {
        id: id.into(),
        label: label.into(),
        on,
        color: slint::Brush::default(),
    };
    let mut own = notes::menu(kind);
    if own.is_empty() {
        own = pick::menu(kind);
    }
    if !own.is_empty() {
        return own;
    }
    let look = with(|p| p.typing.as_ref().map(Typing::look)).flatten();
    match kind {
        "font" => {
            let own = with(|p| {
                let mut fonts: Vec<String> = (p.blocks.values())
                    .flat_map(|b| b.iter())
                    .map(|b| b.content.look_at(0).font.clone())
                    .collect();
                fonts.sort();
                fonts.dedup();
                fonts
            })
            .unwrap_or_default();
            let mut fonts = own;
            for name in ["Helvetica", "Times", "Courier"]
                .into_iter()
                .map(str::to_string)
                .chain(hc_pdf::editor::families())
            {
                if !fonts.contains(&name) {
                    fonts.push(name);
                }
            }
            (fonts.into_iter())
                .map(|name| {
                    let on = look.as_ref().is_some_and(|l| l.font == name);
                    item(format!("font:{name}"), name, on)
                })
                .collect()
        }
        "size" => (SIZES.iter())
            .map(|n| {
                let on = look.as_ref().is_some_and(|l| (l.size - n).abs() < 0.05);
                item(format!("size:{n}"), size_label(*n), on)
            })
            .collect(),
        "spacing" => {
            let now = with(|p| p.typing.as_ref().map(Typing::spacing)).flatten();
            (crate::word::SPACINGS.iter())
                .map(|n| {
                    let on = now.is_some_and(|s| (s - n).abs() < 0.03);
                    item(format!("spacing:{n}"), format!("{n}"), on)
                })
                .collect()
        }
        "color" => COLORS
            .iter()
            .map(|c| WordItem {
                color: swatch(u32::from_str_radix(c, 16).unwrap_or(0)),
                ..item(format!("color:{c}"), crate::colours::name(c, lang), false)
            })
            .collect(),
        _ => Vec::new(),
    }
}

const COLORS: [&str; 12] = [
    "000000", "44546A", "7F7F7F", "C00000", "FF0000", "ED7D31", "FFC000", "00B050", "70AD47",
    "00B0F0", "0070C0", "7030A0",
];

fn shortcut(key: &str, shift: bool) -> Option<&'static str> {
    Some(match (latin(key).as_str(), shift) {
        ("z", false) => "undo",
        ("z", true) | ("y", _) => "redo",
        ("c", _) => "copy",
        ("x", false) => "cut",
        ("x", true) => "strike",
        ("v", _) => "paste",
        ("a", _) => "select-all",
        ("b", _) => "bold",
        ("i", _) => "italic",
        ("u", _) => "underline",
        ("e", _) => "center",
        ("l", _) => "left",
        ("r", _) => "right",
        ("j", _) => "justify",
        ("h", _) => "find",
        (">" | "." | "]", _) => "larger",
        ("<" | "," | "[", _) => "smaller",
        _ => return None,
    })
}

/// A key while text is open. False when it is not for the text.
fn key(ui: &AppWindow, text: &str, ctrl: bool, shift: bool) -> bool {
    use slint::platform::Key;
    let is = |k: Key| text == SharedString::from(k).as_str();
    let moves = [
        (Key::LeftArrow, Go::Left, Go::WordLeft),
        (Key::RightArrow, Go::Right, Go::WordRight),
        (Key::UpArrow, Go::Up, Go::Up),
        (Key::DownArrow, Go::Down, Go::Down),
        (Key::Home, Go::LineStart, Go::Start),
        (Key::End, Go::LineEnd, Go::End),
    ];
    let locked = with(|p| p.typing.as_ref().is_some_and(|t| t.locked.is_some())) == Some(true);
    if let Some((_, plain, with_ctrl)) = moves.into_iter().find(|(k, ..)| is(*k)) {
        if locked {
            let step = if ctrl { 0.001 } else { 0.005 };
            let (x, y) = match plain {
                Go::Left => (-step, 0.0),
                Go::Right => (step, 0.0),
                Go::Up => (0.0, -step),
                Go::Down => (0.0, step),
                _ => return true,
            };
            pull(ui, x, y);
            return true;
        }
        look(ui, |t| t.go(if ctrl { with_ctrl } else { plain }, shift));
        return true;
    }
    if is(Key::Backspace) || is(Key::Delete) {
        if locked {
            act(ui, "delete-text");
        } else {
            edit(ui, |t| t.erase(is(Key::Backspace), ctrl));
        }
    } else if is(Key::Return) {
        edit(ui, |t| t.write("\n"));
    } else if is(Key::Escape) {
        act(ui, "done");
    } else if ctrl {
        if latin(text) == "s" {
            tabs::save_in_view(ui);
            focus(ui);
            return true;
        }
        let Some(id) = shortcut(text, shift) else {
            return false;
        };
        act(ui, id);
    } else {
        return false;
    }
    true
}

/// A key while no text is open: for what is picked, undo, redo and replace.
pub fn page_key(ui: &AppWindow, text: &str, ctrl: bool, shift: bool) -> bool {
    if !is_open() {
        return false;
    }
    if notes::key(ui, text, ctrl, shift) || pick::key(ui, text, ctrl, shift) {
        return true;
    }
    if !ctrl {
        return false;
    }
    match shortcut(text, shift) {
        Some("paste") if is_on() => act(ui, "paste"),
        Some(id @ ("undo" | "redo" | "find")) => act(ui, id),
        _ => return false,
    }
    true
}

fn pull(ui: &AppWindow, x: f32, y: f32) {
    if with(|p| p.typing.as_mut().map(|t| t.pull(x, y)))
        .flatten()
        .is_some()
    {
        draw(ui);
    }
}

/// The keys go to the open text, or to the pages.
fn focus(ui: &AppWindow) {
    if with(|p| p.typing.is_some()) == Some(true) {
        let b = ui.global::<PdfBridge>();
        b.set_focus(b.get_focus() + 1);
        crate::window::raise_keyboard();
    } else {
        ui.invoke_page_keys();
    }
}

/// Asks for the blocks of the pages in view.
fn ask_blocks(ui: &AppWindow) {
    let wanted = with_state(|s| {
        let current = s.current;
        let count = s.sizes.len();
        let p = s.pdf.as_mut().filter(|p| p.on)?;
        let from = current.saturating_sub(1);
        let new: Vec<usize> = (from..(current + 3).min(count))
            .filter(|page| p.asked.insert(*page))
            .collect();
        Some((new, from..(current + 3).min(count)))
    });
    let Some((blocks, pages)) = wanted else {
        return;
    };
    for page in blocks {
        send(Ask::Blocks { page });
    }
    pick::ask(ui, pages);
}

/// After scrolling or zooming: the blocks of the pages in view are wanted,
/// and what lies over the page follows it.
pub fn moved(ui: &AppWindow) {
    if is_open() {
        ask_blocks(ui);
        show_place(ui);
        pick::show_held(ui);
        notes::show_hots(ui);
    }
}

/// The frames of the blocks that can be changed.
fn show_pieces(ui: &AppWindow) {
    let pieces: Vec<PdfPiece> = with(|p| {
        if !p.on || p.adding {
            return Vec::new();
        }
        let open = p.typing.as_ref().map(|t| (t.page, t.what));
        (p.blocks.iter())
            .flat_map(|(page, blocks)| blocks.iter().enumerate().map(|(i, b)| (*page, i, b)))
            .filter(|(page, i, _)| open != Some((*page, What::Block(*i))))
            .map(|(page, i, b)| PdfPiece {
                page: page as i32 + 1,
                x: b.bounds[0],
                y: b.bounds[1],
                w: b.bounds[2] - b.bounds[0],
                h: b.bounds[3] - b.bounds[1],
                over: p.hover == Some((page, i)),
            })
            .chain(pick::pieces(p))
            .collect()
    })
    .unwrap_or_default();
    ui.global::<PdfBridge>()
        .set_pieces(ModelRc::new(VecModel::from(pieces)));
}

/// Where the page of the open text, or of what is picked, is among the
/// pages.
fn show_place(ui: &AppWindow) {
    let view = ui.get_view_width();
    let place = with_state(|s| {
        let p = s.pdf.as_ref()?;
        let page = (p.typing.as_ref().map(|t| t.page))
            .or(p.band.as_ref().map(|b| b.page))
            .or(p.held.as_ref().map(|h| h.page))
            .or(p.placed.page())
            .or(p.notes.page())?;
        reader::page_place(s, page, view)
    });
    if let Some([x, y, w, h]) = place {
        let b = ui.global::<PdfBridge>();
        b.set_page_x(x);
        b.set_page_y(y);
        b.set_page_w(w);
        b.set_page_h(h);
    }
}

/// Lines through points given in parts of the page, on a drawing 1000 wide.
fn path(points: &[f32], tall: f32, closed: bool) -> String {
    let mut out = String::new();
    for (i, p) in points.chunks_exact(2).enumerate() {
        out.push(if i == 0 { 'M' } else { 'L' });
        out.push_str(&format!("{:.2} {:.2} ", p[0] * 1000.0, p[1] * tall));
    }
    if closed {
        out.push_str("Z ");
    }
    out
}

/// Hands everything about the open text to the window.
fn show(ui: &AppWindow) {
    let b = ui.global::<PdfBridge>();
    ask_blocks(ui);
    show_pieces(ui);
    show_place(ui);
    pick::show_held(ui);
    notes::show_all(ui);
    placed::show(ui);
    let (on, adding, back, on_again) = with(|p| {
        let t = p.typing.as_ref();
        (
            p.on,
            p.adding,
            t.is_some_and(Typing::can_undo) || p.at > 0,
            match t {
                Some(t) => t.can_redo(),
                None => p.at + 1 < p.steps.len(),
            },
        )
    })
    .unwrap_or_default();
    b.set_on(on);
    b.set_adding(adding);
    b.set_can_undo(back);
    b.set_can_redo(on_again);
    let typed = with(|p| {
        let t = p.typing.as_ref()?;
        // The frame and the caret follow a pull at once, the letters when
        // they are drawn.
        let (w, h) = t.size();
        let off = (
            (t.now.moved.0 - p.drawn_at.0) / w,
            (t.now.moved.1 - p.drawn_at.1) / h,
        );
        let tall = 1000.0 * h / w;
        let shift = |points: &[f32]| -> Vec<f32> {
            (points.chunks_exact(2))
                .flat_map(|p| [p[0] + off.0, p[1] + off.1])
                .collect()
        };
        let caret = t.caret_at(t.caret).map(|c| shift(&c));
        let washes: String = (t.washes().iter())
            .map(|q| path(&shift(q), tall, true))
            .collect();
        let bounds = shift(&t.seen.bounds);
        Some((t.changed(), t.locked.is_some(), caret, washes, bounds, tall))
    })
    .flatten();
    b.set_typing(typed.is_some());
    let Some((changed, locked, caret, washes, bounds, tall)) = typed else {
        b.set_picked(false);
        return;
    };
    if changed {
        ui.set_md_unsaved(true);
    } else {
        ui.set_md_unsaved(with(|p| p.unsaved()) == Some(true));
    }
    b.set_locked(locked);
    b.set_over(with(|p| p.warned && p.typing.is_some()) == Some(true));
    b.set_tall(tall);
    b.set_picked(!washes.is_empty());
    b.set_wash(washes.into());
    b.set_caret(
        caret
            .as_ref()
            .filter(|_| !locked)
            .map(|c| path(c, tall, false))
            .unwrap_or_default()
            .into(),
    );
    if let Some(c) = caret {
        b.set_caret_x(c[0].min(c[2]));
        b.set_caret_y(c[1].min(c[3]));
        b.set_caret_h((c[3] - c[1]).abs());
    }
    b.set_blink(b.get_blink() + 1);
    b.set_frame_x(bounds[0]);
    b.set_frame_y(bounds[1]);
    b.set_frame_w((bounds[2] - bounds[0]).max(0.0));
    b.set_frame_h((bounds[3] - bounds[1]).max(0.0));
    show_looks(&b);
}

/// Another tab of the tools is open.
pub fn refresh(ui: &AppWindow) {
    show(ui);
}

/// How the buttons stand for the text at the caret.
fn show_looks(b: &PdfBridge) {
    let Some(Some((look, all, align, rtl))) = with(|p| {
        let t = p.typing.as_ref()?;
        let all = [
            t.all(|l| l.bold),
            t.all(|l| l.italic),
            t.all(|l| l.underline),
            t.all(|l| l.strike),
        ];
        Some((t.look(), all, t.now.align, t.now.rtl))
    }) else {
        return;
    };
    b.set_font(look.font.into());
    b.set_size(size_label(look.size).into());
    b.set_bold(all[0]);
    b.set_italic(all[1]);
    b.set_underline(all[2]);
    b.set_strike(all[3]);
    b.set_align(match align {
        Align::Left => 0,
        Align::Center => 1,
        Align::Right => 2,
        Align::Justify => 3,
    });
    b.set_text_rtl(rtl);
}

pub fn wire(ui: &AppWindow) {
    notes::wire(ui);
    note_list::wire(ui);
    placed::wire(ui);
    certificate::wire(ui);
    let b = ui.global::<PdfBridge>();
    let w = ui.as_weak();
    b.on_pressed(move |page, x, y, shift| press(&w.unwrap(), page, x, y, shift));
    let w = ui.as_weak();
    b.on_dragged(move |page, x, y| drag(&w.unwrap(), page, x, y));
    let w = ui.as_weak();
    b.on_released(move || {
        let ui = w.unwrap();
        if notes::is_held() {
            notes::release(&ui);
        } else {
            pick::release(&ui);
        }
    });
    let w = ui.as_weak();
    b.on_hovered(move |page, x, y| hover(&w.unwrap(), page, x, y));
    let w = ui.as_weak();
    b.on_word(move |x, y| {
        look(&w.unwrap(), |t| {
            let at = t.nearest(x, y);
            t.pick_word(at);
        });
    });
    let w = ui.as_weak();
    b.on_pulled(move |x, y| pull(&w.unwrap(), x, y));
    let w = ui.as_weak();
    b.on_widened(move |by| edit(&w.unwrap(), |t| t.widen(by)));
    let w = ui.as_weak();
    b.on_let_go(move || {
        with(|p| p.typing.as_mut().map(Typing::let_go));
        focus(&w.unwrap());
    });
    let w = ui.as_weak();
    b.on_typed(move |text| {
        let ui = w.unwrap();
        // See the Word editor: the field keeps an unseen mark in front.
        if text.is_empty() {
            edit(&ui, |t| t.erase(true, false));
            return;
        }
        let text: String = text.chars().filter(|c| *c != '\u{200b}').collect();
        if text.is_empty() {
            return;
        }
        with(|p| {
            if let Some(t) = p.typing.as_mut().filter(|t| t.locked.is_none()) {
                t.write(&text);
            }
        });
        turn_new(&ui);
    });
    let w = ui.as_weak();
    b.on_key(move |text, ctrl, shift| key(&w.unwrap(), &text, ctrl, shift));
    let w = ui.as_weak();
    b.on_action(move |id| act(&w.unwrap(), &id));
    let w = ui.as_weak();
    b.on_fill_menu(move |kind| {
        let items = menu(&kind);
        w.unwrap()
            .global::<PdfBridge>()
            .set_items(ModelRc::new(VecModel::from(items)));
    });
    let w = ui.as_weak();
    b.on_find(move |back| find(&w.unwrap(), back));
    let w = ui.as_weak();
    b.on_replace(move |all| replace(&w.unwrap(), all));
}
