//! Asks for the password of a locked file, and opens it with that. The
//! password of an Office file is kept only until the file is read; the open
//! file then holds it, to be saved with it again. That of a PDF is kept while
//! the app runs, because going back to its tab reads the file again. None is
//! ever written down.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use slint::ComponentHandle;

use crate::ui::{AppWindow, PasswordBridge};

thread_local! {
    /// The file asked about, and what was given for it.
    static ASKED: RefCell<Option<(PathBuf, Option<String>)>> = const { RefCell::new(None) };
    /// The passwords of the PDFs opened so far.
    static PDFS: RefCell<HashMap<PathBuf, String>> = RefCell::new(HashMap::new());
}

/// Shows the question for a file that did not open.
pub fn ask(ui: &AppWindow, path: &Path, wrong: bool) {
    ASKED.set(Some((path.to_path_buf(), None)));
    let bridge = ui.global::<PasswordBridge>();
    bridge.set_wrong(wrong);
    bridge.set_asked(bridge.get_asked() + 1);
    bridge.set_name(crate::file_name(path).into());
}

/// The password given for the file that is opening now, once.
pub fn take(path: &Path) -> Option<String> {
    let (asked, given) = ASKED.take()?;
    given.filter(|_| asked == path)
}

/// The password of a PDF: the one just given, or the one it opened with
/// before.
pub fn of_pdf(path: &Path) -> Option<String> {
    PDFS.with_borrow_mut(|known| {
        if let Some(given) = take(path) {
            known.insert(path.to_path_buf(), given);
        }
        known.get(path).cloned()
    })
}

/// The password of a PDF did not fit; whether there was one.
pub fn forget(path: &Path) -> bool {
    PDFS.with_borrow_mut(|known| known.remove(path)).is_some()
}

pub fn wire(ui: &AppWindow) {
    let bridge = ui.global::<PasswordBridge>();
    let w = ui.as_weak();
    bridge.on_give(move |given| {
        let ui = w.unwrap();
        ui.global::<PasswordBridge>().set_name("".into());
        let path = ASKED.with_borrow_mut(|a| {
            let (path, slot) = a.as_mut()?;
            *slot = Some(given.to_string());
            Some(path.clone())
        });
        if let Some(path) = path {
            crate::open(&ui, path);
        }
    });
    let w = ui.as_weak();
    bridge.on_cancel(move || {
        ASKED.set(None);
        w.unwrap().global::<PasswordBridge>().set_name("".into());
    });
}
