//! Recovery copies of the files being worked on ([`hc_ui::recovery`]): made
//! every minute and when a phone puts the app aside, offered on the next
//! start. Also what is left of a file whose engine crashed: the app and the
//! other files go on.

use std::cell::RefCell;
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hc_ui::Language;
use hc_ui::recovery::{Copies, Left, delete, left, tidy};
use slint::{ComponentHandle, Timer, TimerMode};

use crate::ui::AppWindow;
use crate::{file_name, language, tabs, with_state};

/// How often copies are made.
const EVERY: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Recovery {
    copies: Option<Copies>,
    timer: Timer,
    /// The version of each file that was copied last.
    copied: HashMap<PathBuf, u64>,
    /// Files that are to be read from a copy an earlier run left.
    from_copy: HashMap<PathBuf, Left>,
    /// Files whose engine crashed: the copy from before is the better one.
    hurt: Vec<PathBuf>,
    /// No copies before then: a very large file takes a while.
    rest: Option<Instant>,
}

thread_local! {
    static RECOVERY: RefCell<Recovery> = RefCell::default();
}

/// The app's own folder.
fn app_folder() -> Option<PathBuf> {
    with_state(|s| s.settings_path.as_deref()?.parent().map(Path::to_path_buf))
}

/// Starts making copies, and offers what an earlier run left.
pub fn start(ui: &AppWindow) {
    let w = ui.as_weak();
    RECOVERY.with_borrow(|r| {
        r.timer.start(TimerMode::Repeated, EVERY, move || {
            if let Some(ui) = w.upgrade() {
                copy(&ui, false);
            }
        });
    });
    // Beside the window: it opens whatever there is to look through.
    let Some(app) = app_folder() else { return };
    let w = ui.as_weak();
    std::thread::spawn(move || {
        let found = left(&app);
        if !found.is_empty() {
            w.upgrade_in_event_loop(|ui| offer(&ui, found)).ok();
        }
        tidy(&app);
    });
}

/// Makes the folders that version 0.4.0 left without end when it froze, for
/// the emulator check.
#[cfg(target_os = "android")]
pub fn leave_empty_folders(count: usize) {
    let Some(base) = app_folder().map(|app| app.join("Recovery")) else {
        return;
    };
    for i in 0..count {
        let dir = base.join(format!("0-{i}"));
        std::fs::create_dir_all(&dir).ok();
        std::fs::write(dir.join("in use"), []).ok();
    }
}

fn offer(ui: &AppWindow, found: Vec<Left>) {
    #[cfg(target_os = "android")]
    crate::android::note(&format!("offering {} unsaved", found.len()));
    let mut names: Vec<String> = found.iter().map(|l| file_name(&l.from)).collect();
    let more = names.len().saturating_sub(6);
    names.truncate(6);
    let mut names = names.join("\n");
    if more > 0 {
        names.push_str(&format!("\n+ {more}"));
    }
    let (title, text, answers) = match language() {
        Language::English => (
            "Your last changes were kept",
            format!(
                "Hypercube stopped before these files were saved:\n{names}\n\n\
                 Opening them changes no file until you save."
            ),
            ["Not now", "Delete them", "Open them"],
        ),
        Language::Arabic => (
            "حُفظت تغييراتك الأخيرة",
            format!(
                "توقف Hypercube قبل حفظ هذه الملفات:\n{names}\n\n\
                 فتحها لا يغيّر أي ملف حتى تحفظه."
            ),
            ["ليس الآن", "حذفها", "فتحها"],
        ),
    };
    crate::ask::ask(ui, title, &text, &answers, move |ui, answer| match answer {
        1 => found.iter().for_each(delete),
        2 => {
            for l in found {
                open(ui, l);
            }
        }
        _ => {}
    });
}

/// Opens a copy as the file it was made from, with its changes not saved.
fn open(ui: &AppWindow, l: Left) {
    let taken = with_state(|s| s.tabs.find(&l.from).is_some());
    let fresh = l.fresh || taken;
    let path = if fresh {
        let Ok(dir) = crate::scratch::dir("new") else {
            return;
        };
        crate::scan::unused(&dir.join(file_name(&l.from)))
    } else {
        l.from.clone()
    };
    if fresh {
        // The place is taken, for the next new file to have another.
        std::fs::write(&path, []).ok();
    }
    RECOVERY.with_borrow_mut(|r| r.from_copy.insert(path.clone(), Left { fresh, ..l }));
    tabs::leave(ui);
    with_state(|s| s.tabs.add(path.clone(), file_name(&path), fresh));
    tabs::show_tabs(ui);
    crate::open_in_view(ui, path);
}

/// Whether `path` is to be read from a copy an earlier run left.
pub fn waits(path: &Path) -> bool {
    RECOVERY.with_borrow(|r| r.from_copy.contains_key(path))
}

/// The bytes of a file that is being opened, and the name that says what
/// they are: from the file, or from the copy that was asked for.
pub fn read(path: &Path) -> std::io::Result<(String, Vec<u8>)> {
    let copy = RECOVERY.with_borrow(|r| r.from_copy.get(path).map(|l| l.copy.clone()));
    let from = copy.as_deref().unwrap_or(path);
    Ok((file_name(from), std::fs::read(from)?))
}

/// The file at `path` is open. Gives whether it came from a copy; its
/// changes are then still to be saved.
pub fn opened(ui: &AppWindow, path: &Path) -> bool {
    let Some(l) = RECOVERY.with_borrow_mut(|r| r.from_copy.remove(path)) else {
        return false;
    };
    with_state(|s| {
        if let Some(i) = s.tabs.find(path)
            && let Some(t) = s.tabs.get_mut(i)
        {
            // Also when it came in again with its password.
            t.fresh = l.fresh;
            t.own |= l.fresh;
        }
    });
    ui.set_md_unsaved(true);
    tabs::show_tabs(ui);
    // This run has a copy of its own before the old one goes.
    let ext = extension(&l.copy);
    let kept = std::fs::read(&l.copy)
        .map(|data| keep(path, l.fresh, &ext, &data))
        .unwrap_or(false);
    if kept {
        delete(&l);
    }
    true
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn keep(from: &Path, fresh: bool, ext: &str, data: &[u8]) -> bool {
    let app = app_folder();
    RECOVERY.with_borrow_mut(|r| {
        if r.copies.is_none() {
            r.copies = app.and_then(|app| Copies::new(&app).ok());
        }
        r.copies
            .as_mut()
            .is_some_and(|c| c.keep(from, fresh, ext, data).is_ok())
    })
}

/// Copies every file whose changes are not saved, if it changed since its
/// last copy. `now`: the app may be stopped at any moment.
pub fn copy(ui: &AppWindow, now: bool) {
    let start = Instant::now();
    if !now && RECOVERY.with_borrow(|r| r.rest.is_some_and(|t| start < t)) {
        return;
    }
    for work in tabs::unsaved_work(ui) {
        let path = work.path.clone();
        let known = RECOVERY
            .with_borrow(|r| r.hurt.contains(&path) || r.copied.get(&path) == Some(&work.version));
        if known {
            continue;
        }
        let made = catch_unwind(AssertUnwindSafe(|| tabs::bytes_of(ui, &path)));
        match made {
            Ok(Some((ext, data))) => {
                if keep(&path, work.fresh, &ext, &data) {
                    #[cfg(target_os = "android")]
                    crate::android::note("unsaved work copied");
                    RECOVERY.with_borrow_mut(|r| r.copied.insert(path, work.version));
                }
            }
            Ok(None) => {}
            Err(_) => RECOVERY.with_borrow_mut(|r| r.hurt.push(path)),
        }
    }
    // Never more than a small part of the time goes into copies.
    let took = start.elapsed();
    RECOVERY.with_borrow_mut(|r| r.rest = Some(Instant::now() + took * 30));
}

/// The file is saved, or closed: its copy goes.
pub fn forget(path: &Path) {
    RECOVERY.with_borrow_mut(|r| {
        r.copied.remove(path);
        r.from_copy.remove(path);
        r.hurt.retain(|p| p != path);
        if let Some(c) = &mut r.copies {
            c.forget(path);
        }
    });
}

/// The app ends. On a computer the person was asked about unsaved files; a
/// phone may end the app without a question, and the copies stay.
pub fn end(ui: &AppWindow) {
    if cfg!(target_os = "android") {
        copy(ui, true);
    }
    RECOVERY.with_borrow_mut(|r| {
        r.timer.stop();
        if let Some(mut c) = r.copies.take()
            && !cfg!(target_os = "android")
        {
            c.clear();
        }
    });
}

/// Runs a step of the file in view in its engine. When the engine crashes
/// the step is lost, not the app; the person is told, and gets `None`.
pub fn guard<T>(ui: &AppWindow, f: impl FnOnce() -> T) -> Option<T> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(done) => Some(done),
        Err(_) => {
            let file = with_state(|s| s.file.clone()).unwrap_or_default();
            RECOVERY.with_borrow_mut(|r| {
                if !r.hurt.contains(&file) {
                    r.hurt.push(file.clone());
                }
            });
            let name = file_name(&file);
            let (title, text, ok) = match language() {
                Language::English => (
                    "Something went wrong in this file",
                    format!(
                        "The last step in {name} could not be finished. Look at the file \
                         before you save it. Your other files are not affected."
                    ),
                    "OK",
                ),
                Language::Arabic => (
                    "حدث خطأ في هذا الملف",
                    format!(
                        "تعذّر إكمال الخطوة الأخيرة في {name}. راجع الملف قبل حفظه. \
                         ملفاتك الأخرى لم تتأثر."
                    ),
                    "حسنًا",
                ),
            };
            crate::ask::ask(ui, title, &text, &[ok], |_, _| {});
            None
        }
    }
}

/// Reads a file with its engine; a crash is an error like any other.
pub fn read_with<T>(
    f: impl FnOnce() -> Result<T, hc_office::OfficeError>,
) -> Result<T, hc_office::OfficeError> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| {
        Err(hc_office::OfficeError(
            "This file is damaged in a way Hypercube cannot read.".into(),
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A copy whose file is open already gets a new place, which is empty at
    /// first: Undo must not go back to that.
    #[test]
    fn a_kept_pdf_with_a_new_place_begins_with_its_copy() {
        let ui = crate::pdf_edit::open_for_tests("kept.pdf");
        let dir = crate::scratch::dir("test").unwrap();
        let bytes = std::fs::read(dir.join("kept.pdf")).unwrap();
        let (copy, path) = (dir.join("0.pdf"), dir.join("kept 2.pdf"));
        std::fs::write(&copy, &bytes).unwrap();
        std::fs::write(&path, []).unwrap();
        let left = Left {
            from: dir.join("kept.pdf"),
            fresh: true,
            when: None,
            copy,
        };
        RECOVERY.with_borrow_mut(|r| r.from_copy.insert(path.clone(), left));
        with_state(|s| s.tabs.add(path.clone(), file_name(&path), true));
        assert_eq!(crate::pdf_edit::open(&ui, &path), path);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert!(!waits(&path));
    }
}
