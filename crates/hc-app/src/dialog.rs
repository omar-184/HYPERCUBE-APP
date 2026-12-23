//! Choosing files, the same way on every system.
//!
//! On desktops this is the system's file dialog (through `rfd`), which
//! answers at once. On Android the system file picker answers later, after
//! the app has gone to the background and come back, so picking takes what
//! to do with the answer (`then`) instead of returning it. Saving on
//! Android goes to the app's own Documents folder first, so it still answers
//! at once; [`written`] then puts the file where the person wants it.

use std::path::{Path, PathBuf};

#[cfg(not(target_os = "android"))]
use hc_ui::Language;

/// A file dialog being set up.
pub struct FileDialog {
    #[cfg(not(target_os = "android"))]
    inner: rfd::FileDialog,
    /// The endings a saved file may have, the usual one first.
    #[cfg(not(target_os = "android"))]
    endings: Vec<String>,
    #[cfg(target_os = "android")]
    extensions: Vec<String>,
    #[cfg(target_os = "android")]
    name: Option<String>,
}

#[cfg(not(target_os = "android"))]
thread_local! {
    /// The window dialogs belong to.
    static PARENT: std::cell::RefCell<Option<slint::Weak<crate::ui::AppWindow>>> =
        const { std::cell::RefCell::new(None) };
}

/// Makes `ui` the window every dialog belongs to.
#[cfg(not(target_os = "android"))]
pub fn set_parent(ui: &crate::ui::AppWindow) {
    use slint::ComponentHandle;
    PARENT.with(|p| *p.borrow_mut() = Some(ui.as_weak()));
}

/// Shows `dialog` (with `show`) as a dialog of the app's window when there
/// is one.
#[cfg(not(target_os = "android"))]
fn shown<T>(dialog: rfd::FileDialog, show: impl FnOnce(rfd::FileDialog) -> T) -> T {
    use slint::ComponentHandle;
    use slint::winit_030::WinitWindowAccessor;
    let ui = PARENT.with(|p| p.borrow().as_ref().and_then(|w| w.upgrade()));
    let mut parts = Some((dialog, show));
    if let Some(ui) = ui
        && let Some(answer) = ui.window().with_winit_window(|w| {
            let (dialog, show) = parts.take().expect("used once");
            show(dialog.set_parent(w))
        })
    {
        return answer;
    }
    let (dialog, show) = parts.take().expect("not used yet");
    show(dialog)
}

/// `path` with the first of `endings`, unless it has one of them. The
/// dialog asked about replacing the name as typed only, so a file that has
/// the full name already is never replaced.
#[cfg(not(target_os = "android"))]
fn with_ending(path: PathBuf, endings: &[String]) -> PathBuf {
    let has = |p: &Path| {
        p.extension()
            .is_some_and(|e| endings.contains(&e.to_string_lossy().to_lowercase()))
    };
    let (Some(first), Some(name)) = (endings.first(), path.file_name()) else {
        return path;
    };
    if has(&path) {
        return path;
    }
    let mut name = name.to_os_string();
    name.push(format!(".{first}"));
    let full = path.with_file_name(name);
    match (full.exists(), full.parent(), full.file_name()) {
        (true, Some(dir), Some(name)) => free_name(dir, &name.to_string_lossy()),
        _ => full,
    }
}

/// The name of a kind of file in the language of the app.
#[cfg(not(target_os = "android"))]
fn kind(name: &str, lang: Language) -> &str {
    match (lang, name) {
        (Language::Arabic, "Pictures") => "صور",
        (Language::Arabic, "PDF / pictures") => "ملفات PDF وصور",
        (_, name) => name,
    }
}

#[cfg(not(target_os = "android"))]
impl FileDialog {
    pub fn new() -> Self {
        FileDialog {
            inner: rfd::FileDialog::new(),
            endings: Vec::new(),
        }
    }

    pub fn add_filter(mut self, name: &str, extensions: &[&str]) -> Self {
        self.endings
            .extend(extensions.iter().map(|e| e.to_lowercase()));
        // Linux tells `.pdf` and `.PDF` apart.
        self.inner = self
            .inner
            .add_filter(kind(name, crate::language()), &both_cases(extensions));
        self
    }

    pub fn set_directory(mut self, dir: &Path) -> Self {
        self.inner = self.inner.set_directory(dir);
        self
    }

    pub fn set_file_name(mut self, name: impl Into<String>) -> Self {
        let name = name.into();
        // The suggested name's own ending is the usual one.
        if let Some(e) = Path::new(&name).extension() {
            self.endings.insert(0, e.to_string_lossy().to_lowercase());
        }
        self.inner = self.inner.set_file_name(name);
        self
    }

    pub fn set_title(mut self, title: &str) -> Self {
        self.inner = self.inner.set_title(title);
        self
    }

    /// Where to save; `None` when cancelled. A name typed without an ending
    /// gets one (Windows does that itself, Linux does not).
    pub fn save_file(self) -> Option<PathBuf> {
        let endings = self.endings;
        shown(self.inner, |d| d.save_file()).map(|p| with_ending(p, &endings))
    }

    /// A folder to save into; `None` when cancelled.
    pub fn pick_folder(self) -> Option<PathBuf> {
        shown(self.inner, |d| d.pick_folder())
    }

    /// One file; `then` runs only if one was chosen.
    pub fn pick_file(self, then: impl FnOnce(PathBuf) + 'static) {
        let inner = self.inner;
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            if let Some(p) = shown(inner, |d| d.pick_file()) {
                then(p);
            }
        });
    }

    /// Several files; `then` runs only if some were chosen.
    pub fn pick_files(self, then: impl FnOnce(Vec<PathBuf>) + 'static) {
        let inner = self.inner;
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            if let Some(p) = shown(inner, |d| d.pick_files()).filter(|p| !p.is_empty()) {
                then(p);
            }
        });
    }
}

#[cfg(target_os = "android")]
impl FileDialog {
    pub fn new() -> Self {
        FileDialog {
            extensions: Vec::new(),
            name: None,
        }
    }

    pub fn add_filter(mut self, _name: &str, extensions: &[&str]) -> Self {
        self.extensions
            .extend(extensions.iter().map(|e| e.to_lowercase()));
        self
    }

    pub fn set_directory(self, _dir: &Path) -> Self {
        self
    }

    pub fn set_file_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn set_title(self, _title: &str) -> Self {
        self
    }

    /// A free name in the app's Documents folder.
    pub fn save_file(self) -> Option<PathBuf> {
        let dir = crate::android::documents()?;
        let name = self.name.unwrap_or_else(|| "Hypercube".into());
        Some(free_name(&dir, &name))
    }

    /// The app's Documents folder.
    pub fn pick_folder(self) -> Option<PathBuf> {
        crate::android::documents()
    }

    pub fn pick_file(self, then: impl FnOnce(PathBuf) + 'static) {
        crate::android::pick(&self.extensions, false, move |mut files| {
            if !files.is_empty() {
                then(files.remove(0));
            }
        });
    }

    pub fn pick_files(self, then: impl FnOnce(Vec<PathBuf>) + 'static) {
        crate::android::pick(&self.extensions, true, move |files| {
            if !files.is_empty() {
                then(files);
            }
        });
    }
}

/// Call when a file is written where [`FileDialog::save_file`] said, or
/// saved again. On Android that is inside the app: the file goes on to the
/// document it was opened from, or (`new`) to where the person picks.
pub fn written(path: &Path, new: bool) {
    #[cfg(target_os = "android")]
    crate::android::save_back(path, new);
    #[cfg(not(target_os = "android"))]
    let _ = (path, new);
}

#[cfg(not(target_os = "android"))]
fn both_cases(extensions: &[&str]) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for e in extensions {
        for e in [e.to_string(), e.to_uppercase()] {
            if !all.contains(&e) {
                all.push(e);
            }
        }
    }
    all
}

/// `dir/name`, or `dir/stem (2).ext` and so on when that exists.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn free_name(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let p = Path::new(name);
    let stem = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = p
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (2..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_os = "android"))]
    #[test]
    fn endings_are_found_in_small_and_big_letters() {
        assert_eq!(
            both_cases(&["pdf", "PDF", "md"]),
            ["pdf", "PDF", "md", "MD"]
        );
    }

    #[test]
    fn free_names_count_up() {
        let dir = std::env::temp_dir().join(format!("hc-dialog-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_name(&dir, "مسح.pdf"), dir.join("مسح.pdf"));
        std::fs::write(dir.join("مسح.pdf"), b"x").unwrap();
        std::fs::write(dir.join("مسح (2).pdf"), b"x").unwrap();
        assert_eq!(free_name(&dir, "مسح.pdf"), dir.join("مسح (3).pdf"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
