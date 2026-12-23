//! Tabs: several files open at once, and new files from Home.
//!
//! One file is in view at a time; the others wait in their tabs. A Word
//! file, spreadsheet or presentation keeps its whole state (edits, undo,
//! place) in its tab; Markdown keeps its unsaved text in the editor's
//! drafts; a PDF keeps its page and zoom and is opened again. New files
//! live in a scratch folder until their first Save asks where to put them.

use std::path::{Path, PathBuf};

use hc_ui::Language;
use hc_ui::tabs::{NewKind, Tabs};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::ui::{AppWindow, DeckBridge, SheetBridge, TabItem, WordBridge};
use crate::{deck, file_name, language, markdown, save_settings, sheet, with_state, word};

/// What a tab keeps while another is in view.
#[derive(Default)]
pub struct Parked {
    word: Option<word::WordState>,
    sheet: Option<sheet::SheetState>,
    deck: Option<deck::DeckState>,
    /// The page in view and the zoom.
    place: Option<(usize, f32)>,
}

/// The app's tabs.
pub type AppTabs = Tabs<Parked>;

/// Before another file (or Home) comes into view: the file in view keeps
/// its state in its tab.
pub fn leave(ui: &AppWindow) {
    // What is being typed in a cell goes with its file.
    sheet::flush(ui);
    ui.global::<SheetBridge>().set_editing(false);
    crate::marking::park(ui);
    let unsaved = ui.get_md_unsaved();
    let name = ui.get_file_name().to_string();
    with_state(|s| {
        let Some(a) = s.tabs.active() else { return };
        let word = s.word.take();
        let sheet = s.sheet.take();
        let mut deck = s.deck.take();
        // Nothing plays in a file that is out of view.
        if let Some(d) = &mut deck {
            d.deck.silence();
        }
        let place = Some((s.current, s.zoom));
        let file = s.file.clone();
        if let Some(t) = s.tabs.get_mut(a) {
            // A file saved as a copy goes on in its copy.
            if let Some(f) = file {
                t.path = f;
            }
            if !name.is_empty() {
                t.name = name;
            }
            t.unsaved = unsaved;
            t.parked = Parked {
                word,
                sheet,
                deck,
                place,
            };
        }
    });
}

/// Opens `path` in a tab: the tab already showing it, or a new one.
/// Returns false when a tab already showed it (and it is now in view).
pub fn take(ui: &AppWindow, path: &Path) -> bool {
    leave(ui);
    if let Some(i) = with_state(|s| s.tabs.find(path)) {
        show(ui, i);
        return false;
    }
    with_state(|s| {
        s.tabs.add(path.to_path_buf(), file_name(path), false);
    });
    show_tabs(ui);
    true
}

/// Puts tab `i` in view, as it was left.
pub fn show(ui: &AppWindow, i: usize) {
    let Some((path, parked, unsaved)) = with_state(|s| {
        s.tabs.set_active(Some(i));
        let t = s.tabs.get_mut(i)?;
        Some((t.path.clone(), std::mem::take(&mut t.parked), t.unsaved))
    }) else {
        return;
    };
    ui.set_message(SharedString::new());
    if let Some(st) = parked.word {
        markdown::close(ui);
        sheet::close(ui);
        deck::close(ui);
        word::resume(ui, path, st);
        ui.set_md_unsaved(unsaved);
    } else if let Some(st) = parked.sheet {
        markdown::close(ui);
        word::close(ui);
        deck::close(ui);
        sheet::resume(ui, path, st);
        ui.set_md_unsaved(unsaved);
    } else if let Some(d) = parked.deck {
        markdown::close(ui);
        word::close(ui);
        sheet::close(ui);
        deck::resume(ui, path, d);
        ui.set_md_unsaved(unsaved);
    } else {
        with_state(|s| s.restore = parked.place);
        crate::open_in_view(ui, path.clone());
        if !markdown::is_markdown(&path) {
            ui.set_md_unsaved(unsaved);
        }
    }
    show_tabs(ui);
}

/// The next (`step` 1) or previous (-1) tab.
pub fn step(ui: &AppWindow, step: isize) {
    if let Some(i) = with_state(|s| s.tabs.step(step)) {
        leave(ui);
        show(ui, i);
    }
}

/// Home: the file in view waits in its tab.
pub fn home(ui: &AppWindow) {
    leave(ui);
    with_state(|s| s.tabs.set_active(None));
    show_tabs(ui);
}

/// Closes tab `i`, asking first when it has unsaved changes.
pub fn close(ui: &AppWindow, i: usize) {
    sheet::flush(ui);
    let active = with_state(|s| s.tabs.active());
    let unsaved = if active == Some(i) {
        ui.get_md_unsaved()
    } else {
        with_state(|s| s.tabs.get(i).is_some_and(|t| t.unsaved))
    };
    if !unsaved {
        close_now(ui, i);
        return;
    }
    // The question is about the file in view.
    if active != Some(i) {
        leave(ui);
        show(ui, i);
    }
    let name = ui.get_file_name();
    ui.set_ask_close_name(name);
    ui.set_ask_close(i as i32);
}

/// The answer to "Save changes?": 0 save, 1 don't save, 2 cancel.
pub fn answer(ui: &AppWindow, what: i32) {
    let i = ui.get_ask_close();
    ui.set_ask_close(-1);
    if i < 0 {
        return;
    }
    match what {
        0 => {
            if save_in_view(ui) {
                close_now(ui, i as usize);
            }
        }
        1 => close_now(ui, i as usize),
        _ => {}
    }
}

/// The file in view could not be opened: its tab goes, and Home shows
/// why (the caller has set the message).
pub fn failed(ui: &AppWindow) {
    with_state(|s| {
        if let Some(a) = s.tabs.active() {
            if let Some((tab, _)) = s.tabs.close(a) {
                crate::marking::forget(&tab.path);
            }
            s.tabs.set_active(None);
        }
    });
    show_tabs(ui);
}

/// Closes tab `i` without asking.
fn close_now(ui: &AppWindow, i: usize) {
    let Some((tab, next, was_active)) = with_state(|s| {
        let was_active = s.tabs.active() == Some(i);
        let (tab, next) = s.tabs.close(i)?;
        s.md.drafts.retain(|(p, _)| *p != tab.path);
        Some((tab, next, was_active))
    }) else {
        return;
    };
    crate::marking::forget(&tab.path);
    if tab.fresh {
        std::fs::remove_file(&tab.path).ok();
    }
    if was_active {
        // The closed file's state goes with it, not into another tab.
        with_state(|s| {
            s.word = None;
            s.sheet = None;
            s.deck = None;
        });
        match next {
            Some(n) => show(ui, n),
            None => {
                with_state(|s| s.tabs.set_active(None));
                crate::show_home(ui);
            }
        }
    }
    show_tabs(ui);
}

/// Saves the file in view (Save, or "Save" when closing). False when it
/// was not saved (cancelled or failed).
pub fn save_in_view(ui: &AppWindow) -> bool {
    if ui.global::<WordBridge>().get_open() {
        word::save(ui)
    } else if ui.global::<SheetBridge>().get_open() {
        sheet::save(ui)
    } else if ui.global::<DeckBridge>().get_open() {
        deck::save(ui)
    } else if ui.get_md_open() {
        markdown::save(ui)
    } else {
        save_new_pdf(ui)
    }
}

/// Whether the file in view is new, not saved anywhere yet.
pub fn is_fresh(path: &Path) -> bool {
    with_state(|s| s.tabs.is_fresh(path))
}

/// Where Save writes `path`: `usual` for a file that has a home, or, for
/// a new file, a place the person picks (`None` when they cancel).
pub fn save_target(path: &Path, usual: PathBuf) -> Option<PathBuf> {
    if !is_fresh(path) {
        return Some(usual);
    }
    let name = file_name(path);
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    let label = match ext.as_str() {
        "docx" => "Word",
        "xlsx" => "Excel",
        "pptx" => "PowerPoint",
        "md" => "Markdown",
        _ => "PDF",
    };
    let mut dialog = crate::dialog::FileDialog::new()
        .add_filter(label, &[ext.as_str()])
        .set_file_name(name);
    if let Some(dir) = documents() {
        dialog = dialog.set_directory(&dir);
    }
    dialog.save_file()
}

/// A new file changed by a tool now lives at `to`: its tab and the view
/// follow it (it is still new).
pub fn moved(from: &Path, to: &Path) {
    with_state(|s| {
        if let Some(i) = s.tabs.find(from)
            && let Some(t) = s.tabs.get_mut(i)
        {
            t.path = to.to_path_buf();
        }
        if s.file.as_deref() == Some(from) {
            s.file = Some(to.to_path_buf());
        }
    });
}

/// After the first Save of a new file: the tab is now that file.
pub fn saved_as(ui: &AppWindow, from: &Path, to: &Path) {
    let was_fresh = with_state(|s| {
        let i = s.tabs.find(from)?;
        let t = s.tabs.get_mut(i)?;
        let fresh = t.fresh;
        t.fresh = false;
        t.path = to.to_path_buf();
        t.name = file_name(to);
        t.unsaved = false;
        s.md.drafts.retain(|(p, _)| p != from);
        s.settings.opened(to);
        Some(fresh)
    });
    if was_fresh == Some(true) {
        std::fs::remove_file(from).ok();
        save_settings();
    }
    show_tabs(ui);
}

/// A new PDF's Save: the pages as they are, copied where the person picks.
fn save_new_pdf(ui: &AppWindow) -> bool {
    let Some(path) = with_state(|s| s.file.clone()) else {
        return false;
    };
    if !is_fresh(&path) {
        return true;
    }
    let Some(out) = save_target(&path, path.clone()) else {
        return false;
    };
    match std::fs::copy(&path, &out) {
        Ok(_) => {
            saved_as(ui, &path, &out);
            with_state(|s| s.file = Some(out.clone()));
            ui.set_file_name(file_name(&out).into());
            ui.set_md_unsaved(false);
            show_tabs(ui);
            true
        }
        Err(e) => {
            ui.set_page_label(
                match language() {
                    Language::English => format!("Could not save: {e}"),
                    Language::Arabic => format!("تعذّر الحفظ: {e}"),
                }
                .into(),
            );
            false
        }
    }
}

/// Where the first Save of a new file starts: the Documents folder.
fn documents() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    {
        crate::android::documents()
    }
    #[cfg(not(target_os = "android"))]
    {
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(|h| PathBuf::from(h).join("Documents"))
            .filter(|d| d.is_dir())
    }
}

/// The bytes of a new file of `kind`, right to left in Arabic.
pub fn blank(kind: NewKind, rtl: bool) -> Result<Vec<u8>, String> {
    use hc_office::new::Kind;
    let office = match kind {
        NewKind::Word => Kind::Word,
        NewKind::Excel => Kind::Excel,
        NewKind::PowerPoint => Kind::PowerPoint,
        NewKind::Markdown => Kind::Markdown,
        NewKind::Pdf => {
            let a4 = hc_pdf::PageSize {
                width: 595.28,
                height: 841.89,
            };
            return hc_pdf::Document::blank(&[a4])
                .and_then(|d| d.to_bytes())
                .map_err(|e| e.to_string());
        }
    };
    hc_office::new::blank(office, rtl).map_err(|e| e.to_string())
}

/// Home's New: makes a blank file of `id` and opens it in a new tab,
/// ready to type in.
pub fn new_file(ui: &AppWindow, id: &str) {
    let Some(kind) = NewKind::from_id(id) else {
        return;
    };
    let lang = language();
    let made = crate::scratch::dir("new")
        .and_then(|dir| Ok((dir, blank(kind, lang == Language::Arabic)?)))
        .and_then(|(dir, bytes)| {
            let path = crate::scan::unused(&dir.join(kind.file_name(lang)));
            std::fs::write(&path, bytes)
                .map(|()| path)
                .map_err(|e| e.to_string())
        });
    let path = match made {
        Ok(p) => p,
        Err(e) => {
            ui.set_message(
                match lang {
                    Language::English => format!("Could not make the file: {e}"),
                    Language::Arabic => format!("تعذّر إنشاء الملف: {e}"),
                }
                .into(),
            );
            return;
        }
    };
    leave(ui);
    with_state(|s| {
        s.tabs.add(path.clone(), file_name(&path), true);
    });
    show_tabs(ui);
    // Typing starts at once: a PDF gets Add text once its page is in.
    if kind == NewKind::Pdf {
        with_state(|s| s.after_open = Some("edit"));
    }
    crate::open_in_view(ui, path);
    match kind {
        NewKind::Markdown | NewKind::PowerPoint => {
            if !ui.get_md_editing() {
                ui.invoke_md_toggle_edit();
            }
        }
        NewKind::Word | NewKind::Excel | NewKind::Pdf => {}
    }
    // Nothing typed yet: closing it asks nothing (Save still works).
    ui.set_md_unsaved(false);
}

/// Hands the tab list to the window.
pub fn show_tabs(ui: &AppWindow) {
    let (items, active, fresh) = with_state(|s| {
        let items: Vec<TabItem> = s
            .tabs
            .list()
            .iter()
            .map(|t| TabItem {
                name: t.name.as_str().into(),
                unsaved: t.unsaved,
            })
            .collect();
        let active = s.tabs.active();
        let fresh = active.and_then(|a| s.tabs.get(a)).is_some_and(|t| t.fresh);
        (items, active, fresh)
    });
    ui.set_tabs(ModelRc::new(VecModel::from(items)));
    ui.set_active_tab(active.map_or(-1, |a| a as i32));
    ui.set_fresh(fresh);
}

/// Names of open files with unsaved changes (the file in view included).
fn unsaved_names(ui: &AppWindow) -> Vec<String> {
    let active = with_state(|s| s.tabs.active());
    let in_view = ui.get_md_unsaved();
    with_state(|s| {
        s.tabs
            .list()
            .iter()
            .enumerate()
            .filter(|(i, t)| {
                if Some(*i) == active {
                    in_view
                } else {
                    t.unsaved
                }
            })
            .map(|(_, t)| t.name.clone())
            .collect()
    })
}

/// Asks about unsaved files before the window closes, if there are any.
/// Gives whether it asked; the answer arrives in `on_quit_answer`.
pub fn ask_before_closing(ui: &AppWindow) -> bool {
    let names = unsaved_names(ui);
    if names.is_empty() || ui.get_quit_asked() {
        return false;
    }
    ui.set_quit_names(names.join(", ").into());
    ui.set_quit_open(true);
    true
}

/// Closes the window and ends the app, asking nothing.
pub fn close_window(ui: &AppWindow) {
    ui.set_quit_asked(true);
    ui.hide().ok();
    slint::quit_event_loop().ok();
}

/// Connects the tab callbacks.
pub fn wire(ui: &AppWindow) {
    // Closing the window with unsaved changes asks first.
    let w = ui.as_weak();
    ui.window().on_close_requested(move || {
        if ask_before_closing(&w.unwrap()) {
            slint::CloseRequestResponse::KeepWindowShown
        } else {
            slint::CloseRequestResponse::HideWindow
        }
    });
    let w = ui.as_weak();
    ui.on_quit_answer(move |close| {
        let ui = w.unwrap();
        ui.set_quit_open(false);
        if !crate::updates::closing_answered(&ui, close) && close {
            close_window(&ui);
        }
    });
    let w = ui.as_weak();
    ui.on_tab_pick(move |i| {
        let ui = w.unwrap();
        if with_state(|s| s.tabs.active()) == Some(i as usize) {
            return;
        }
        leave(&ui);
        show(&ui, i as usize);
    });
    let w = ui.as_weak();
    ui.on_tab_close(move |i| close(&w.unwrap(), i as usize));
    let w = ui.as_weak();
    ui.on_tab_step(move |n| step(&w.unwrap(), n as isize));
    let w = ui.as_weak();
    ui.on_tab_close_in_view(move || {
        let ui = w.unwrap();
        if let Some(a) = with_state(|s| s.tabs.active()) {
            close(&ui, a);
        }
    });
    let w = ui.as_weak();
    ui.on_ask_close_answer(move |what| answer(&w.unwrap(), what));
    let w = ui.as_weak();
    ui.on_new_file(move |id| new_file(&w.unwrap(), id.as_str()));
}
