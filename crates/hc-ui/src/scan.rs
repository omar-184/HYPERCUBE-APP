//! The Scan screen's state: the photos added, what is done to each, and
//! which one is shown. No window code, so it is tested on its own.

use std::path::PathBuf;

use hc_imaging::{Colours, Filter, Quad, Settings, Shape};

use crate::Language;

/// Picture files the Scan screen takes, by extension.
pub const PICTURE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp", "tif", "tiff", "bmp"];

/// Whether `path` is a picture the Scan screen takes.
pub fn is_picture(path: &std::path::Path) -> bool {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .is_some_and(|e| PICTURE_EXTENSIONS.contains(&e.as_str()))
}

/// One photo on the Scan screen.
#[derive(Clone, Debug, PartialEq)]
pub struct ScanPage {
    /// The photo's file.
    pub path: PathBuf,
    /// What is done to it. Corners are in the photo's own pixels.
    pub settings: Settings,
}

/// The photos being scanned into one document.
#[derive(Clone, Debug, Default)]
pub struct ScanSession {
    pages: Vec<ScanPage>,
    current: usize,
    /// Crop mode: the whole photo with its corners is shown.
    pub cropping: bool,
    /// Erase mode: boxes dragged on the page become paper.
    pub erasing: bool,
    /// The pages as they were before each change, newest last (Undo).
    undo: Vec<Snapshot>,
    /// Changes taken back, newest last (Redo).
    redo: Vec<Snapshot>,
    /// The pages as they were last saved.
    saved: Option<Vec<ScanPage>>,
}

/// The pages and the page shown, at one moment.
#[derive(Clone, Debug, PartialEq)]
struct Snapshot {
    pages: Vec<ScanPage>,
    current: usize,
}

/// Changes Undo can take back.
const UNDO_STEPS: usize = 100;

impl ScanSession {
    /// No photos yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Notes that the pages, as they are now, are saved.
    pub fn mark_saved(&mut self) {
        self.saved = Some(self.pages.clone());
    }

    /// Whether there are pages that were never saved, or changed since.
    pub fn has_unsaved(&self) -> bool {
        !self.pages.is_empty() && self.saved.as_ref() != Some(&self.pages)
    }

    /// Forgets every page, so the next scan starts empty. Gives the photos'
    /// files, also of pages deleted before.
    pub fn clear(&mut self) -> Vec<PathBuf> {
        let was = std::mem::take(self);
        let mut files: Vec<PathBuf> = was
            .undo
            .iter()
            .chain(&was.redo)
            .flat_map(|s| &s.pages)
            .chain(&was.pages)
            .map(|p| p.path.clone())
            .collect();
        files.sort();
        files.dedup();
        files
    }

    /// The photos, in page order.
    pub fn pages(&self) -> &[ScanPage] {
        &self.pages
    }

    /// The page shown, if any.
    pub fn current(&self) -> Option<usize> {
        (!self.pages.is_empty()).then_some(self.current)
    }

    /// The settings of the page shown.
    pub fn settings(&self) -> Option<&Settings> {
        self.pages.get(self.current).map(|p| &p.settings)
    }

    fn settings_mut(&mut self) -> Option<&mut Settings> {
        self.pages.get_mut(self.current).map(|p| &mut p.settings)
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            pages: self.pages.clone(),
            current: self.current,
        }
    }

    /// Runs a change a person made; Undo can take it back. Changes that
    /// change nothing are not remembered.
    fn change<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let before = self.snapshot();
        let out = f(self);
        if self.pages != before.pages {
            self.undo.push(before);
            if self.undo.len() > UNDO_STEPS {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
        out
    }

    fn restore(&mut self, to: Snapshot) {
        self.pages = to.pages;
        self.current = to.current.min(self.pages.len().saturating_sub(1));
    }

    /// Takes back the last change (corners, turns, looks, erased boxes,
    /// order, deleted pages); false when there is none.
    pub fn undo(&mut self) -> bool {
        let Some(before) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.snapshot());
        self.restore(before);
        true
    }

    /// Does again the last change Undo took back; false when there is none.
    pub fn redo(&mut self) -> bool {
        let Some(after) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.snapshot());
        self.restore(after);
        true
    }

    /// Whether Undo has something to take back.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether Redo has something to do again.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// New pages go on the end of every remembered state too, so Undo
    /// never takes away a photo just added (Delete does that).
    fn added_to_history(&mut self, from: usize) {
        let added = &self.pages[from..];
        for snap in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            snap.pages.extend_from_slice(added);
        }
    }

    /// Takes out page `at`, whose photo could not be read, here and in
    /// every remembered state.
    pub fn drop_unreadable(&mut self, at: usize) {
        let Some(path) = self.pages.get(at).map(|p| p.path.clone()) else {
            return;
        };
        self.pages.remove(at);
        if self.current >= self.pages.len() && self.current > 0 {
            self.current -= 1;
        }
        for snap in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            snap.pages.retain(|p| p.path != path);
            snap.current = snap.current.min(snap.pages.len().saturating_sub(1));
        }
    }

    /// Sets the corners found for page `at` once its photo has loaded.
    /// Not a change Undo takes back: remembered states get them too.
    pub fn set_found(&mut self, at: usize, q: Quad) {
        let Some(path) = self.pages.get(at).map(|p| p.path.clone()) else {
            return;
        };
        let set = |p: &mut ScanPage| {
            if p.path == path && p.settings.corners.is_none() {
                p.settings.corners = Some(q);
            }
        };
        if let Some(p) = self.pages.get_mut(at) {
            set(p);
        }
        for snap in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            snap.pages.iter_mut().for_each(set);
        }
    }

    /// Adds photos after the last page, with the look of the page shown
    /// (Clean for the first), and shows the first one added.
    pub fn add(&mut self, paths: impl IntoIterator<Item = PathBuf>) -> std::ops::Range<usize> {
        let look = self
            .settings()
            .map(|s| (s.filter, s.remove_ink, s.remove_faint));
        let start = self.pages.len();
        for path in paths {
            let mut settings = Settings::default();
            if let Some((filter, ink, faint)) = look {
                settings.filter = filter;
                settings.remove_ink = ink;
                settings.remove_faint = faint;
            }
            self.pages.push(ScanPage { path, settings });
        }
        if self.pages.len() > start {
            self.current = start;
        }
        self.added_to_history(start);
        start..self.pages.len()
    }

    /// Adds a screenshot after the last page and shows it: kept as it is
    /// (whole, not flattened or levelled, original look). Crop picks an
    /// area of it.
    pub fn add_screenshot(&mut self, path: PathBuf) -> usize {
        self.pages.push(ScanPage {
            path,
            settings: Settings {
                flatten: false,
                straighten: false,
                curved: Some(false),
                filter: Filter::Original,
                ..Settings::default()
            },
        });
        self.current = self.pages.len() - 1;
        self.added_to_history(self.current);
        self.current
    }

    /// Adds pages that are already flat (pages of a PDF): not flattened,
    /// but levelled, with the look of the page shown. Shows the first.
    pub fn add_flat(&mut self, paths: impl IntoIterator<Item = PathBuf>) -> std::ops::Range<usize> {
        let range = self.add(paths);
        for p in &mut self.pages[range.clone()] {
            p.settings.flatten = false;
        }
        let flat: Vec<ScanPage> = self.pages[range.clone()].to_vec();
        for snap in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            let n = snap.pages.len();
            snap.pages[n - flat.len()..].clone_from_slice(&flat);
        }
        range
    }

    /// Puts the page shown's corners, as shares of its photo, on every
    /// page. `size` gives each photo's size in pixels (None while it is
    /// still loading: that page is left as it is).
    pub fn corners_to_all(&mut self, size: impl Fn(&std::path::Path) -> Option<(u32, u32)>) {
        self.change(|this| {
            let Some(here) = this.pages.get(this.current) else {
                return;
            };
            let (Some(q), Some((w, h))) = (here.settings.corners, size(&here.path)) else {
                return;
            };
            let share = q.0.map(|c| [c[0] / w as f32, c[1] / h as f32]);
            for p in &mut this.pages {
                if let Some((pw, ph)) = size(&p.path) {
                    let mine = Quad(share.map(|c| [c[0] * pw as f32, c[1] * ph as f32]));
                    p.settings.corners = Some(mine);
                    p.settings.flatten = true;
                }
            }
        })
    }

    /// True when the page is kept whole rather than found in a photo (a
    /// screenshot or a PDF page, until it is cropped).
    pub fn is_kept_whole(s: &Settings) -> bool {
        !s.flatten
    }

    /// Shows page `i`.
    pub fn select(&mut self, i: usize) {
        if i < self.pages.len() {
            self.current = i;
        }
    }

    /// Takes the page shown out; the next one (or the last) is shown.
    pub fn remove_current(&mut self) -> Option<ScanPage> {
        self.change(|this| {
            if this.pages.is_empty() {
                return None;
            }
            let gone = this.pages.remove(this.current);
            if this.current >= this.pages.len() && this.current > 0 {
                this.current -= 1;
            }
            Some(gone)
        })
    }

    /// Moves the page at `from` into the gap before place `gap` (the number
    /// of pages for the end) and shows it; gives its new place.
    pub fn move_to(&mut self, from: usize, gap: usize) -> Option<usize> {
        if from >= self.pages.len() || gap > self.pages.len() || gap == from || gap == from + 1 {
            return None;
        }
        self.change(|this| {
            let page = this.pages.remove(from);
            // Taking the page out closes its own gap.
            this.current = if gap > from { gap - 1 } else { gap };
            this.pages.insert(this.current, page);
            Some(this.current)
        })
    }

    /// Moves the page shown one place earlier (`-1`) or later (`1`).
    pub fn move_current(&mut self, by: isize) -> bool {
        self.change(|this| {
            let to = this.current as isize + by;
            if to < 0 || to as usize >= this.pages.len() {
                return false;
            }
            this.pages.swap(this.current, to as usize);
            this.current = to as usize;
            true
        })
    }

    /// Sets the corners of the page shown, found or dragged. What was
    /// erased stays erased: it is kept on the photo, not on the page.
    pub fn set_corners(&mut self, q: Quad) {
        self.change(|this| {
            if let Some(s) = this.settings_mut() {
                s.corners = Some(q);
                // A screenshot cropped to an area is cut out like a page.
                s.flatten = true;
            }
        })
    }

    /// Turns the page shown a quarter turn: clockwise when `right`.
    /// What was erased turns with it.
    pub fn turn(&mut self, right: bool) {
        self.change(|this| {
            if let Some(s) = this.settings_mut() {
                s.quarter_turns = (s.quarter_turns + if right { 1 } else { 3 }) % 4;
            }
        })
    }

    /// Paints a shape of the page shown, in its photo's pixels, with the
    /// paper around it.
    pub fn add_erase(&mut self, area: Shape) {
        self.change(|this| {
            if let Some(s) = this.settings_mut() {
                s.erase.push(area);
            }
        })
    }

    /// Takes back the last erased box; false when there was none.
    pub fn undo_erase(&mut self) -> bool {
        self.change(|this| this.settings_mut().and_then(|s| s.erase.pop()).is_some())
    }

    /// Gives the page shown a look; with `all`, every page.
    pub fn set_filter(&mut self, f: Filter, all: bool) {
        self.change(|this| {
            this.each(all, |s| s.filter = f);
        })
    }

    /// Turns coloured-ink removal on or off.
    pub fn set_remove_ink(&mut self, on: bool, all: bool) {
        self.change(|this| {
            this.each(all, |s| s.remove_ink = on.then_some(Colours::ALL));
        })
    }

    /// Turns faint-mark removal on or off.
    pub fn set_remove_faint(&mut self, on: bool, all: bool) {
        self.change(|this| {
            this.each(all, |s| s.remove_faint = on);
        })
    }

    /// Turns handwriting removal on or off.
    pub fn set_remove_handwriting(&mut self, on: bool, all: bool) {
        self.change(|this| {
            this.each(all, |s| s.remove_handwriting = on);
        })
    }

    /// Straightens bent text lines on the page shown always (`true`) or
    /// never (`false`), instead of only when they clearly bend.
    pub fn set_curved(&mut self, on: bool) {
        self.change(|this| {
            this.each(false, |s| s.curved = Some(on));
        })
    }

    /// Gives every page the look of the page shown (filter and marks).
    pub fn look_to_all(&mut self) {
        self.change(|this| {
            if let Some(s) = this.settings().cloned() {
                for p in &mut this.pages {
                    p.settings.filter = s.filter;
                    p.settings.remove_ink = s.remove_ink;
                    p.settings.remove_faint = s.remove_faint;
                    p.settings.remove_handwriting = s.remove_handwriting;
                }
            }
        })
    }

    fn each(&mut self, all: bool, f: impl Fn(&mut Settings)) {
        if all {
            self.pages.iter_mut().for_each(|p| f(&mut p.settings));
        } else if let Some(s) = self.settings_mut() {
            f(s);
        }
    }

    /// "Page 2 of 5".
    pub fn place(&self, lang: Language) -> String {
        let (at, of) = (self.current + 1, self.pages.len());
        match lang {
            Language::English => format!("Page {at} of {of}"),
            Language::Arabic => format!("صفحة {at} من {of}"),
        }
    }
}

/// The name (without its ending) a scan is saved under, from what was typed:
/// signs no file name can have become dashes.
pub fn save_name(typed: &str, lang: Language) -> String {
    let name = typed.trim();
    let name = match name
        .len()
        .checked_sub(4)
        .and_then(|at| name.split_at_checked(at))
    {
        Some((stem, end)) if end.eq_ignore_ascii_case(".pdf") => stem,
        _ => name,
    };
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"\/:*?"<>|"#.contains(c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    // Windows drops dots and spaces at the end of a name.
    match name.trim_end_matches(['.', ' ']) {
        "" => match lang {
            Language::English => "Scan".into(),
            Language::Arabic => "مسح ضوئي".into(),
        },
        name => name.into(),
    }
}

/// A filter's name on screen.
pub fn filter_label(f: Filter, lang: Language) -> &'static str {
    match (f, lang) {
        (Filter::Original, Language::English) => "Original",
        (Filter::Original, Language::Arabic) => "الأصل",
        (Filter::AutoColour, Language::English) => "Auto color",
        (Filter::AutoColour, Language::Arabic) => "ألوان تلقائية",
        (Filter::Clean, Language::English) => "Clean",
        (Filter::Clean, Language::Arabic) => "نظيف",
        (Filter::Brighter, Language::English) => "Brighter",
        (Filter::Brighter, Language::Arabic) => "أفتح",
        (Filter::NoShadow, Language::English) => "No shadow",
        (Filter::NoShadow, Language::Arabic) => "بلا ظل",
        (Filter::Grey, Language::English) => "Gray",
        (Filter::Grey, Language::Arabic) => "رمادي",
        (Filter::BlackWhite, Language::English) => "Black & white",
        (Filter::BlackWhite, Language::Arabic) => "أبيض وأسود",
        (Filter::InkSaver, Language::English) => "Ink saver",
        (Filter::InkSaver, Language::Arabic) => "موفّر الحبر",
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn pages_are_dragged_into_order() {
        let mut s = ScanSession::new();
        s.add(["a", "b", "c", "d"].map(PathBuf::from));
        let order = |s: &ScanSession| -> String {
            let names = s.pages().iter().map(|p| p.path.display().to_string());
            names.collect()
        };
        assert_eq!(s.move_to(0, 4), Some(3));
        assert_eq!((order(&s), s.current()), ("bcda".to_string(), Some(3)));
        assert_eq!(s.move_to(2, 0), Some(0));
        assert_eq!((order(&s), s.current()), ("dbca".to_string(), Some(0)));
        for (from, gap) in [(1, 1), (1, 2), (4, 0), (0, 5)] {
            assert_eq!(s.move_to(from, gap), None);
        }
        assert!(s.undo() && s.undo() && !s.can_undo());
        assert_eq!(order(&s), "abcd");
    }

    #[test]
    fn a_typed_name_is_one_a_file_can_have() {
        let name = |t: &str| save_name(t, Language::English);
        assert_eq!(name("  "), "Scan");
        assert_eq!(name("Results 12/2026.pdf"), "Results 12-2026");
        assert_eq!(name("a:b*c?"), "a-b-c-");
        assert_eq!(name("Dr. Omar."), "Dr. Omar");
        assert_eq!(save_name("", Language::Arabic), "مسح ضوئي");
        assert_eq!(save_name("نتائج.PDF", Language::Arabic), "نتائج");
    }

    #[test]
    fn a_saved_scan_leaves_nothing_for_the_next_patient() {
        let mut s = ScanSession::new();
        s.add([PathBuf::from("first-patient.jpg"), PathBuf::from("b.jpg")]);
        s.remove_current();
        assert!(s.has_unsaved());
        s.mark_saved();
        assert!(!s.has_unsaved());
        s.turn(true);
        assert!(s.has_unsaved(), "changed after saving");
        let files = s.clear();
        assert_eq!(files, ["b.jpg", "first-patient.jpg"].map(PathBuf::from));
        assert!(s.pages().is_empty() && !s.has_unsaved());
        // Nor can Undo bring a page back.
        assert!(!s.undo() && s.pages().is_empty());
    }

    #[test]
    fn pictures_are_known_by_extension() {
        assert!(is_picture(std::path::Path::new("a/B.JPG")));
        assert!(is_picture(std::path::Path::new("scan.webp")));
        assert!(!is_picture(std::path::Path::new("a.pdf")));
        assert!(!is_picture(std::path::Path::new("noext")));
    }

    #[test]
    fn undo_and_redo_take_back_changes_but_not_new_photos() {
        let mut s = ScanSession::new();
        s.add(["أ.jpg", "b.jpg"].map(PathBuf::from));
        // corners found on loading are not a change to take back
        s.set_found(0, Quad::whole(100, 100));
        assert!(!s.can_undo());
        s.select(0);
        s.turn(true);
        s.set_filter(Filter::Grey, false);
        assert_eq!(s.settings().unwrap().quarter_turns, 1);
        assert!(s.undo());
        assert_eq!(s.settings().unwrap().filter, Settings::default().filter);
        assert!(s.undo());
        assert_eq!(s.settings().unwrap().quarter_turns, 0);
        assert!(!s.undo());
        assert!(s.redo());
        assert_eq!(s.settings().unwrap().quarter_turns, 1);
        // a photo added now stays when the turn is taken back
        s.add([PathBuf::from("c.jpg")]);
        s.select(0);
        assert!(s.undo());
        assert_eq!(s.pages().len(), 3);
        assert_eq!(s.pages()[0].settings.quarter_turns, 0);
        // a deleted page comes back; a new change empties Redo
        s.select(1);
        s.remove_current();
        assert_eq!(s.pages().len(), 2);
        assert!(s.undo());
        assert_eq!(s.pages()[1].path, PathBuf::from("b.jpg"));
        assert!(s.can_redo());
        s.turn(false);
        assert!(!s.can_redo());
        // an unreadable photo leaves every remembered state
        s.drop_unreadable(2);
        assert!(s.undo());
        assert_eq!(s.pages().len(), 2);
    }

    #[test]
    fn one_pages_corners_go_on_every_page() {
        let mut s = ScanSession::new();
        s.add(["a.jpg", "b.jpg", "c.jpg"].map(PathBuf::from));
        s.select(0);
        s.set_corners(Quad([
            [10.0, 20.0],
            [90.0, 20.0],
            [90.0, 180.0],
            [10.0, 180.0],
        ]));
        // a is 100 x 200, b is 200 x 400, c still loading.
        let size = |p: &std::path::Path| match p.to_str() {
            Some("a.jpg") => Some((100, 200)),
            Some("b.jpg") => Some((200, 400)),
            _ => None,
        };
        s.corners_to_all(size);
        assert_eq!(s.pages()[1].settings.corners.unwrap().0[2], [180.0, 360.0]);
        assert_eq!(s.pages()[2].settings.corners, None);
        // Pages of a PDF stay flat.
        let r = s.add_flat([PathBuf::from("p1.png")]);
        assert!(!s.pages()[r.start].settings.flatten);
        assert!(s.pages()[r.start].settings.straighten);
    }

    #[test]
    fn screenshots_stay_as_they_are_until_cropped() {
        let mut s = ScanSession::new();
        s.add([PathBuf::from("a.jpg")]);
        assert_eq!(s.add_screenshot(PathBuf::from("shot.png")), 1);
        let shot = s.settings().unwrap().clone();
        assert!(ScanSession::is_kept_whole(&shot));
        assert_eq!(shot.filter, Filter::Original);
        assert!(!shot.straighten);
        s.set_corners(Quad([
            [10.0, 10.0],
            [90.0, 10.0],
            [90.0, 50.0],
            [10.0, 50.0],
        ]));
        assert!(s.settings().unwrap().flatten);
    }

    #[test]
    fn what_was_erased_stays_when_the_page_is_turned_or_cropped() {
        let mut s = ScanSession::new();
        s.add(["a.jpg", "b.jpg"].map(PathBuf::from));
        let name = vec![[1.0, 2.0], [4.0, 2.0], [4.0, 6.0], [1.0, 6.0]];
        for i in 0..2 {
            s.select(i);
            s.add_erase(name.clone());
        }
        s.select(0);
        s.add_erase(vec![[5.0, 5.0], [7.0, 5.0], [7.0, 7.0]]);
        assert!(s.undo_erase());
        s.turn(true);
        s.turn(false);
        s.set_corners(Quad([[0.0, 0.0], [9.0, 0.0], [9.0, 9.0], [0.0, 9.0]]));
        s.corners_to_all(|_| Some((10, 10)));
        for p in s.pages() {
            assert_eq!(p.settings.erase, vec![name.clone()], "{:?}", p.path);
        }
        assert!(s.undo_erase());
        assert!(!s.undo_erase());
    }

    use super::*;

    fn three() -> ScanSession {
        let mut s = ScanSession::new();
        s.add(["a.jpg", "b.jpg", "c.jpg"].map(PathBuf::from));
        s
    }

    #[test]
    fn added_photos_get_the_look_of_the_page_shown() {
        let mut s = ScanSession::new();
        assert_eq!(s.current(), None);
        s.add([PathBuf::from("a.jpg")]);
        assert_eq!(s.settings().unwrap().filter, Filter::Clean);
        s.set_filter(Filter::BlackWhite, false);
        s.set_remove_ink(true, false);
        let added = s.add(["b.jpg", "c.jpg"].map(PathBuf::from));
        assert_eq!(added, 1..3);
        assert_eq!(s.current(), Some(1));
        assert_eq!(s.settings().unwrap().filter, Filter::BlackWhite);
        assert_eq!(s.settings().unwrap().remove_ink, Some(Colours::ALL));
    }

    #[test]
    fn pages_move_and_go() {
        let mut s = three();
        s.select(0);
        assert!(!s.move_current(-1));
        assert!(s.move_current(1));
        assert_eq!(s.current(), Some(1));
        assert_eq!(s.pages()[1].path, PathBuf::from("a.jpg"));
        s.select(2);
        assert_eq!(s.remove_current().unwrap().path, PathBuf::from("c.jpg"));
        assert_eq!(s.current(), Some(1));
        s.remove_current();
        s.remove_current();
        assert_eq!(s.current(), None);
        assert!(s.remove_current().is_none());
    }

    #[test]
    fn turns_wrap_and_looks_spread() {
        let mut s = three();
        s.turn(false);
        assert_eq!(s.settings().unwrap().quarter_turns, 3);
        s.turn(true);
        assert_eq!(s.settings().unwrap().quarter_turns, 0);
        s.set_filter(Filter::Grey, false);
        s.set_remove_faint(true, false);
        s.look_to_all();
        assert!(
            s.pages()
                .iter()
                .all(|p| p.settings.filter == Filter::Grey && p.settings.remove_faint)
        );
        s.set_filter(Filter::Original, true);
        assert!(
            s.pages()
                .iter()
                .all(|p| p.settings.filter == Filter::Original)
        );
        assert_eq!(s.place(Language::English), "Page 1 of 3");
    }

    #[test]
    fn every_filter_has_a_name_in_both_languages() {
        for f in Filter::ALL {
            assert!(!filter_label(f, Language::English).is_empty());
            assert!(!filter_label(f, Language::Arabic).is_empty());
        }
    }
}
