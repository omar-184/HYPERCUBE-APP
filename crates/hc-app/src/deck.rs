//! PowerPoint files in the viewer: slides shown as pages, their text
//! edited box by box beside them, slides added, copied, moved, hidden and
//! deleted, a slide show, and Save as a copy.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use hc_office::slides::{Kept, Presentation, Role};
use hc_ui::Language;
use hc_ui::bars::Edge;
use slint::{ComponentHandle, Image, ModelRc, SharedString, Timer, TimerMode, VecModel};

use crate::ui::{AppWindow, DeckBox, DeckBridge, DeckPic};
use crate::{Job, file_name, go_to, language, save_settings, sync_bars, with_state};

/// How many earlier versions Undo keeps.
const UNDO: usize = 20;

/// The open presentation.
pub struct DeckState {
    pres: Presentation,
    undo: Vec<Presentation>,
    /// The slide whose boxes the panel shows.
    shown: Option<usize>,
    /// The box last typed in (one Undo step per box, not per letter).
    typing: Option<(usize, u32)>,
    /// The slide to go to once the slides are drawn again.
    go: Option<usize>,
    /// The slide on screen in the slide show.
    show_at: usize,
}

/// An old PowerPoint file (.ppt), shown read only: its slides' text,
/// drawn plainly.
pub struct OldDeck {
    canvases: Vec<hc_pdf::typeset::Canvas>,
    size: (f32, f32),
    show_at: usize,
}

pub fn is_slides(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        e.to_string_lossy().eq_ignore_ascii_case("pptx")
            || e.to_string_lossy().eq_ignore_ascii_case("ppt")
    })
}

fn is_old(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case("ppt"))
}

pub fn is_open() -> bool {
    with_state(|s| s.deck.is_some() || s.old_deck.is_some())
}

fn old_open() -> bool {
    with_state(|s| s.old_deck.is_some())
}

/// Says that an old file cannot be changed.
fn read_only(ui: &AppWindow) {
    say(
        ui,
        "Old PowerPoint files (.ppt) are read only. Export saves the slides as a PDF.".into(),
        "ملفات PowerPoint القديمة (.ppt) للقراءة فقط. التصدير يحفظ الشرائح ملف PDF.".into(),
    );
}

/// Opens an old .ppt file read only.
fn open_old(ui: &AppWindow, path: PathBuf) {
    let read = std::fs::read(&path)
        .map_err(|e| e.to_string())
        .and_then(|b| hc_office::legacy::ppt_slides(&b).map_err(|e| e.to_string()));
    let (slides, size) = match read {
        Ok(found) => found,
        Err(e) => {
            let text = match language() {
                Language::English => format!("Could not open {}: {e}", file_name(&path)),
                Language::Arabic => format!("تعذّر فتح {}: {e}", file_name(&path)),
            };
            ui.set_message(text.into());
            crate::tabs::failed(ui);
            ui.set_viewing(false);
            return;
        }
    };
    let canvases = hc_office::legacy::ppt_canvases(&slides, size);
    with_state(|s| {
        s.old_deck = Some(OldDeck {
            canvases: canvases.clone(),
            size,
            show_at: 0,
        });
        s.generation += 1;
        s.file = Some(path.clone());
        let _ = s.jobs.send(Job::Slides {
            generation: s.generation,
            canvases,
            refresh: false,
        });
    });
    let bridge = ui.global::<DeckBridge>();
    bridge.set_open(true);
    bridge.set_can_undo(false);
    bridge.set_pics(ModelRc::default());
    bridge.set_pic_sel(-1);
    ui.set_md_open(true);
    ui.set_md_editing(false);
    ui.set_md_unsaved(false);
}

/// Names the things slides keep but do not draw, in `lang`. (Takes the
/// language up front: the drawing happens while the state is borrowed.)
pub(crate) fn labels(lang: Language) -> impl Fn(Kept) -> String {
    move |k| match lang {
        Language::English => k.english().to_string(),
        Language::Arabic => match k {
            Kept::Chart => "مخطط",
            Kept::Diagram => "رسم تخطيطي",
            Kept::Picture => "صورة",
            Kept::Object => "عنصر",
        }
        .to_string(),
    }
}

fn say(ui: &AppWindow, english: String, arabic: String) {
    ui.set_page_label(
        match language() {
            Language::English => english,
            Language::Arabic => arabic,
        }
        .into(),
    );
}

/// Opens a presentation and asks the PDF thread to draw its slides.
pub fn open(ui: &AppWindow, path: PathBuf) {
    if is_old(&path) {
        open_old(ui, path);
        return;
    }
    let read = std::fs::read(&path)
        .map_err(|e| e.to_string())
        .and_then(|b| Presentation::open(&b).map_err(|e| e.to_string()));
    let pres = match read {
        Ok(p) => p,
        Err(e) => {
            let text = match language() {
                Language::English => format!("Could not open {}: {e}", file_name(&path)),
                Language::Arabic => format!("تعذّر فتح {}: {e}", file_name(&path)),
            };
            ui.set_message(text.into());
            crate::tabs::failed(ui);
            ui.set_viewing(false);
            return;
        }
    };
    if pres.count() == 0 {
        let text = match language() {
            Language::English => format!("{} has no slides", file_name(&path)),
            Language::Arabic => format!("لا شرائح في {}", file_name(&path)),
        };
        ui.set_message(text.into());
        crate::tabs::failed(ui);
        ui.set_viewing(false);
        return;
    }
    resume(
        ui,
        path,
        DeckState {
            pres,
            undo: Vec::new(),
            shown: None,
            typing: None,
            go: None,
            show_at: 0,
        },
    );
}

/// Shows slides already read: just opened, or back from their tab with
/// their edits.
pub fn resume(ui: &AppWindow, path: PathBuf, deck: DeckState) {
    let canvases = deck.pres.canvases(&labels(language()));
    let can_undo = !deck.undo.is_empty();
    with_state(|s| {
        s.deck = Some(deck);
        s.generation += 1;
        s.file = Some(path.clone());
        let _ = s.jobs.send(Job::Slides {
            generation: s.generation,
            canvases,
            refresh: false,
        });
    });
    let bridge = ui.global::<DeckBridge>();
    bridge.set_open(true);
    bridge.set_can_undo(can_undo);
    bridge.set_pic_sel(-1);
    show_pics(ui);
    ui.set_md_open(true);
    ui.set_md_editing(false);
    ui.set_md_unsaved(false);
}

pub fn close(ui: &AppWindow) {
    with_state(|s| {
        s.deck = None;
        s.old_deck = None;
    });
    let bridge = ui.global::<DeckBridge>();
    bridge.set_open(false);
    bridge.set_showing(false);
    bridge.set_boxes(ModelRc::default());
    bridge.set_pics(ModelRc::default());
    bridge.set_pic_sel(-1);
}

/// Hands the slides' pictures to the pages, as fractions of each slide.
fn show_pics(ui: &AppWindow) {
    let pics = with_state(|s| {
        let d = s.deck.as_ref()?;
        let (w, h) = d.pres.size();
        let mut out = Vec::new();
        for i in 0..d.pres.count() {
            for p in d.pres.pictures(i) {
                out.push(DeckPic {
                    page: i as i32 + 1,
                    id: p.id as i32,
                    x: p.rect[0] / w,
                    y: p.rect[1] / h,
                    w: p.rect[2] / w,
                    h: p.rect[3] / h,
                });
            }
        }
        Some(out)
    })
    .unwrap_or_default();
    ui.global::<DeckBridge>()
        .set_pics(ModelRc::new(VecModel::from(pics)));
}

/// Moves or sizes a picture (fractions of its slide), then draws the slide
/// again.
fn place_pic(ui: &AppWindow, page: i32, id: i32, rect: [f32; 4]) {
    let (Ok(page), Ok(id)) = (usize::try_from(page - 1), u32::try_from(id)) else {
        return;
    };
    let result = with_state(|s| {
        let d = s.deck.as_mut()?;
        let (w, h) = d.pres.size();
        let pts = [rect[0] * w, rect[1] * h, rect[2] * w, rect[3] * h];
        let mut next = d.pres.clone();
        d.typing = None;
        Some(next.place_picture(page, id, pts).map(|()| {
            remember(d);
            d.pres = next;
        }))
    });
    match result {
        Some(Ok(())) => {
            mark_unsaved(ui);
            show_pics(ui);
            redraw(None);
        }
        Some(Err(e)) => say(ui, e.0.clone(), e.0),
        None => {}
    }
}

/// Arrow keys move the picked picture by a point (ten with Shift).
fn nudge(ui: &AppWindow, dx: i32, dy: i32, far: bool) {
    let bridge = ui.global::<DeckBridge>();
    let (page, id) = (bridge.get_pic_page(), bridge.get_pic_sel());
    let step = if far { 10.0 } else { 1.0 };
    let found = with_state(|s| {
        let d = s.deck.as_ref()?;
        let (w, h) = d.pres.size();
        let p = d
            .pres
            .pictures(usize::try_from(page - 1).ok()?)
            .into_iter()
            .find(|p| i32::try_from(p.id).ok() == Some(id))?;
        let r = p.rect;
        Some([
            (r[0] + dx as f32 * step) / w,
            (r[1] + dy as f32 * step) / h,
            r[2] / w,
            r[3] / h,
        ])
    });
    if let Some(rect) = found {
        place_pic(ui, page, id, rect);
    }
}

/// Draws the slides again, keeping the place (or going to `go`).
fn redraw(go: Option<usize>) {
    let label = labels(language());
    with_state(|s| {
        let Some(d) = s.deck.as_mut() else { return };
        d.go = go;
        let canvases = d.pres.canvases(&label);
        let _ = s.jobs.send(Job::Slides {
            generation: s.generation,
            canvases,
            refresh: true,
        });
    });
}

/// Called once the slides are drawn again.
pub fn drawn(ui: &AppWindow) {
    let go = with_state(|s| s.deck.as_mut().and_then(|d| d.go.take()));
    if let Some(i) = go {
        // Slides were added, moved or removed: list the boxes afresh. (After
        // typing they stay, so the box being typed in keeps its place.)
        with_state(|s| {
            if let Some(d) = s.deck.as_mut() {
                d.shown = None;
            }
        });
        go_to(ui, i);
    }
    page_changed(ui);
}

/// The label of the page in view, for a presentation.
pub fn page_label(current: usize, count: usize) -> String {
    let hidden = with_state(|s| s.deck.as_ref().is_some_and(|d| d.pres.hidden(current)));
    match (language(), hidden) {
        (Language::English, false) => format!("Slide {} of {count}", current + 1),
        (Language::English, true) => format!("Slide {} of {count} (hidden)", current + 1),
        (Language::Arabic, false) => format!("شريحة {} من {count}", current + 1),
        (Language::Arabic, true) => format!("شريحة {} من {count} (مخفية)", current + 1),
    }
}

/// Fills the panel with the boxes of the slide in view, when it changed.
pub fn page_changed(ui: &AppWindow) {
    let Some((boxes, current, count, hidden, undo)) = with_state(|s| {
        let current = s.current;
        let d = s.deck.as_mut()?;
        if d.shown == Some(current) {
            return None;
        }
        d.shown = Some(current);
        d.typing = None;
        Some((
            d.pres.texts(current),
            current,
            d.pres.count(),
            d.pres.hidden(current),
            !d.undo.is_empty(),
        ))
    }) else {
        return;
    };
    let mut n_other = 0;
    let items: Vec<DeckBox> = boxes
        .into_iter()
        .map(|b| {
            let label = match (b.role, language()) {
                (Role::Title, Language::English) => "Title".to_string(),
                (Role::Title, Language::Arabic) => "العنوان".to_string(),
                (Role::Body, Language::English) => "Text".to_string(),
                (Role::Body, Language::Arabic) => "النص".to_string(),
                (Role::Other, lang) => {
                    n_other += 1;
                    match lang {
                        Language::English => format!("Box {n_other}"),
                        Language::Arabic => format!("مربع {n_other}"),
                    }
                }
            };
            DeckBox {
                id: i32::try_from(b.id).unwrap_or(0),
                rtl: reads_rtl(&b.text),
                label: label.into(),
                text: b.text.into(),
            }
        })
        .collect();
    let bridge = ui.global::<DeckBridge>();
    bridge.set_boxes(ModelRc::new(VecModel::from(items)));
    bridge.set_heading(page_label(current, count).into());
    bridge.set_hidden(hidden);
    bridge.set_can_up(current > 0);
    bridge.set_can_down(current + 1 < count);
    bridge.set_can_delete(count > 1);
    bridge.set_can_undo(undo);
}

fn reads_rtl(text: &str) -> bool {
    text.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(|c| matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFEFC))
}

/// Keeps a copy of the presentation for Undo.
fn remember(d: &mut DeckState) {
    d.undo.push(d.pres.clone());
    if d.undo.len() > UNDO {
        d.undo.remove(0);
    }
}

fn mark_unsaved(ui: &AppWindow) {
    ui.set_md_unsaved(true);
    ui.global::<DeckBridge>().set_can_undo(with_state(|s| {
        s.deck.as_ref().is_some_and(|d| !d.undo.is_empty())
    }));
}

/// A slide tool from the panel (or the slide show button).
fn action(ui: &AppWindow, kind: &str) {
    match kind {
        "show" => return start_show(ui),
        "save" => {
            save(ui);
            return;
        }
        "edit" => return toggle_edit(ui),
        _ => {}
    }
    // The picture is chosen before the slides are touched.
    if kind == "picture" {
        if old_open() {
            read_only(ui);
            return;
        }
        let w = ui.as_weak();
        crate::dialog::FileDialog::new()
            .add_filter("Pictures", &["png", "jpg", "jpeg", "gif"])
            .pick_file(move |file| {
                let Some(ui) = w.upgrade() else { return };
                match std::fs::read(&file) {
                    Ok(data) => {
                        let name = file
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        change(&ui, "picture", Some((data, name)));
                    }
                    Err(e) => say(&ui, e.to_string(), e.to_string()),
                }
            });
        return;
    }
    change(ui, kind, None);
}

/// Changes the slides (`picture` is the bytes and name of a picture to add).
fn change(ui: &AppWindow, kind: &str, picture: Option<(Vec<u8>, String)>) {
    let result = with_state(|s| {
        let current = s.current;
        let d = s.deck.as_mut()?;
        d.typing = None;
        if kind == "undo" {
            let before = d.undo.pop()?;
            d.pres = before;
            return Some(Ok(current.min(d.pres.count() - 1)));
        }
        let mut next = d.pres.clone();
        let done = match kind {
            "add" => next.add_slide(current),
            "copy" => next.duplicate(current),
            "picture" => {
                let (data, name) = picture.as_ref()?;
                next.add_picture(current, data, name).map(|_| current)
            }
            "up" if current > 0 => next.move_slide(current, current - 1).map(|()| current - 1),
            "down" if current + 1 < next.count() => {
                next.move_slide(current, current + 1).map(|()| current + 1)
            }
            "hide" => {
                let hidden = next.hidden(current);
                next.set_hidden(current, !hidden).map(|()| current)
            }
            "delete" => next.delete(current).map(|()| current.min(next.count() - 1)),
            _ => return None,
        };
        Some(done.inspect(|_| {
            remember(d);
            d.pres = next;
        }))
    });
    match result {
        Some(Ok(at)) => {
            mark_unsaved(ui);
            show_pics(ui);
            redraw(Some(at));
        }
        Some(Err(e)) => say(ui, e.0.clone(), e.0),
        None => {}
    }
}

/// A text box was typed in.
fn edited(ui: &AppWindow, id: i32, text: &str, timer: &Timer) {
    let Ok(id) = u32::try_from(id) else { return };
    let changed = with_state(|s| {
        let d = s.deck.as_mut()?;
        let slide = d.shown?;
        if d.typing != Some((slide, id)) {
            remember(d);
            d.typing = Some((slide, id));
        }
        Some(d.pres.set_text(slide, id, text))
    });
    match changed {
        Some(Ok(())) => {
            mark_unsaved(ui);
            // The slides follow shortly after typing stops.
            timer.start(TimerMode::SingleShot, Duration::from_millis(600), || {
                redraw(None);
            });
        }
        Some(Err(e)) => say(ui, e.0.clone(), e.0),
        None => {}
    }
}

/// Saves a copy beside the file (later saves go to the same copy).
/// Saves the slides (a copy the first time). False when not saved.
pub fn save(ui: &AppWindow) -> bool {
    if old_open() {
        read_only(ui);
        return false;
    }
    let Some(file) = with_state(|s| s.deck.as_ref().and(s.file.clone())) else {
        return false;
    };
    let usual = if file == crate::markdown::copy_path_of(&file) {
        file.clone()
    } else {
        crate::markdown::copy_path(&file)
    };
    let Some(out) = crate::tabs::save_target(&file, usual) else {
        return false;
    };
    let bytes = with_state(|s| s.deck.as_ref().map(|d| d.pres.to_pptx()));
    let Some(bytes) = bytes else { return false };
    let written = bytes
        .map_err(|e| e.0)
        .and_then(|b| std::fs::write(&out, b).map_err(|e| e.to_string()));
    match written {
        Ok(()) => {
            with_state(|s| {
                s.file = Some(out.clone());
                s.settings.opened(&out);
            });
            save_settings();
            crate::tabs::saved_as(ui, &file, &out);
            ui.set_file_name(file_name(&out).into());
            ui.set_md_unsaved(false);
            let name = file_name(&out);
            say(ui, format!("Saved {name}"), format!("حُفظ {name}"));
            true
        }
        Err(e) => {
            say(
                ui,
                format!("Could not save: {e}"),
                format!("تعذّر الحفظ: {e}"),
            );
            false
        }
    }
}

/// Exports the slides as a PDF.
pub fn export(ui: &AppWindow) {
    let Some(path) = with_state(|s| {
        (s.deck.is_some() || s.old_deck.is_some())
            .then(|| s.file.clone())
            .flatten()
    }) else {
        return;
    };
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "slides".into());
    let mut dialog = crate::dialog::FileDialog::new().add_filter("PDF", &["pdf"]);
    if let Some(dir) = path.parent() {
        dialog = dialog.set_directory(dir);
    }
    let Some(out) = dialog.set_file_name(format!("{stem}.pdf")).save_file() else {
        return;
    };
    let label = labels(language());
    let canvases = with_state(|s| match (&s.deck, &s.old_deck) {
        (Some(d), _) => Some(d.pres.canvases(&label)),
        (None, Some(o)) => Some(o.canvases.clone()),
        (None, None) => None,
    });
    let Some(canvases) = canvases else { return };
    let done = hc_pdf::Document::draw_canvases(&canvases)
        .and_then(|d| d.save(&out))
        .map_err(|e| e.to_string());
    match done {
        Ok(()) => say(
            ui,
            format!("Exported {}", file_name(&out)),
            format!("صُدّر {}", file_name(&out)),
        ),
        Err(e) => say(
            ui,
            format!("Could not export: {e}"),
            format!("تعذّر التصدير: {e}"),
        ),
    }
}

/// Starts editing: pins the toolbar and fills the panel.
pub fn toggle_edit(ui: &AppWindow) {
    if old_open() {
        read_only(ui);
        return;
    }
    let editing = !ui.get_md_editing();
    if editing {
        with_state(|s| {
            if !s.bars.pinned(Edge::Top) {
                s.bars.toggle_pin(Edge::Top);
            }
            if let Some(d) = s.deck.as_mut() {
                d.shown = None;
            }
        });
        sync_bars(ui);
    }
    ui.set_md_editing(editing);
    page_changed(ui);
}

// ----------------------------------------------------------------------
// Slide show

/// The slides the show goes through: all but the hidden ones.
fn shown_slides() -> Vec<usize> {
    with_state(|s| {
        if let Some(o) = &s.old_deck {
            return (0..o.canvases.len()).collect();
        }
        s.deck
            .as_ref()
            .map(|d| (0..d.pres.count()).filter(|&i| !d.pres.hidden(i)).collect())
            .unwrap_or_default()
    })
}

fn start_show(ui: &AppWindow) {
    let list = shown_slides();
    let current = with_state(|s| s.current);
    let Some(&first) = list.iter().find(|&&i| i >= current).or(list.first()) else {
        return;
    };
    ui.window().set_fullscreen(true);
    let bridge = ui.global::<DeckBridge>();
    bridge.set_show_image(Image::default());
    bridge.set_showing(true);
    show_slide(ui, first);
}

fn show_slide(ui: &AppWindow, i: usize) {
    with_state(|s| {
        if let Some(d) = s.deck.as_mut() {
            d.show_at = i;
        }
        if let Some(o) = s.old_deck.as_mut() {
            o.show_at = i;
        }
    });
    let size = ui.window().size();
    let (w, h) = with_state(|s| match (&s.deck, &s.old_deck) {
        (Some(d), _) => d.pres.size(),
        (None, Some(o)) => o.size,
        (None, None) => (16.0, 9.0),
    });
    // As wide as the screen allows without the slide running off it.
    let width = (size.width as f32).min(size.height as f32 * w / h.max(1.0));
    with_state(|s| {
        let _ = s.jobs.send(Job::Show {
            generation: s.generation,
            page: i,
            width: width.max(64.0) as u32,
        });
    });
}

/// The PDF thread drew a slide for the show.
pub fn show_drawn(ui: &AppWindow, generation: u64, page: usize, image: Image) {
    let fresh = with_state(|s| {
        s.generation == generation
            && (s.deck.as_ref().is_some_and(|d| d.show_at == page)
                || s.old_deck.as_ref().is_some_and(|o| o.show_at == page))
    });
    if fresh {
        ui.global::<DeckBridge>().set_show_image(image);
    }
}

fn end_show(ui: &AppWindow) {
    let at = with_state(|s| {
        s.deck
            .as_ref()
            .map(|d| d.show_at)
            .or(s.old_deck.as_ref().map(|o| o.show_at))
    });
    let bridge = ui.global::<DeckBridge>();
    bridge.set_showing(false);
    bridge.set_show_image(Image::default());
    ui.window().set_fullscreen(false);
    if let Some(at) = at {
        go_to(ui, at);
    }
    ui.invoke_focus_keys();
}

fn show_key(ui: &AppWindow, key: &str) {
    let list = shown_slides();
    let at = with_state(|s| {
        s.deck
            .as_ref()
            .map(|d| d.show_at)
            .or(s.old_deck.as_ref().map(|o| o.show_at))
            .unwrap_or(0)
    });
    let pos = list.iter().position(|&i| i == at).unwrap_or(0);
    let next = match key {
        "next" if pos + 1 < list.len() => Some(list[pos + 1]),
        // Past the last slide the show ends.
        "next" => None,
        "prev" => Some(list[pos.saturating_sub(1)]),
        "first" => list.first().copied(),
        "last" => list.last().copied(),
        _ => None,
    };
    match next {
        Some(i) => show_slide(ui, i),
        None => end_show(ui),
    }
}

pub fn wire(ui: &AppWindow) {
    let bridge = ui.global::<DeckBridge>();
    let w = ui.as_weak();
    bridge.on_action(move |kind| action(&w.unwrap(), &kind));
    let w = ui.as_weak();
    let timer = Rc::new(Timer::default());
    bridge.on_edited(move |id, text: SharedString| edited(&w.unwrap(), id, &text, &timer));
    let w = ui.as_weak();
    bridge.on_show_key(move |key| show_key(&w.unwrap(), &key));
    let w = ui.as_weak();
    bridge.on_place_pic(move |page, id, x, y, pw, ph| {
        place_pic(&w.unwrap(), page, id, [x, y, pw, ph])
    });
    let w = ui.as_weak();
    bridge.on_nudge(move |dx, dy, far| nudge(&w.unwrap(), dx, dy, far));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presentations_are_recognised() {
        assert!(is_slides(Path::new("/a/Talk.PPTX")));
        assert!(is_slides(Path::new("/a/talk.ppt")));
        assert!(is_old(Path::new("/a/talk.PPT")));
        assert!(!is_old(Path::new("/a/talk.pptx")));
        assert!(!is_slides(Path::new("/a/notes.md")));
        assert!(reads_rtl("  النتيجة"));
        assert!(!reads_rtl("1. Result"));
    }
}
