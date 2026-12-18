//! The Scan screen's state: the photos added, what is done to each, and
//! which one is shown. No window code, so it is tested on its own.

use std::path::PathBuf;

use hc_imaging::{Colours, Filter, Quad, Settings};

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
}

impl ScanSession {
    /// No photos yet.
    pub fn new() -> Self {
        Self::default()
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
        self.current
    }

    /// Adds pages that are already flat (pages of a PDF): not flattened,
    /// but levelled, with the look of the page shown. Shows the first.
    pub fn add_flat(&mut self, paths: impl IntoIterator<Item = PathBuf>) -> std::ops::Range<usize> {
        let range = self.add(paths);
        for p in &mut self.pages[range.clone()] {
            p.settings.flatten = false;
        }
        range
    }

    /// Puts the page shown's corners, as shares of its photo, on every
    /// page. `size` gives each photo's size in pixels (None while it is
    /// still loading: that page is left as it is).
    pub fn corners_to_all(&mut self, size: impl Fn(&std::path::Path) -> Option<(u32, u32)>) {
        let Some(here) = self.pages.get(self.current) else {
            return;
        };
        let (Some(q), Some((w, h))) = (here.settings.corners, size(&here.path)) else {
            return;
        };
        let share = q.0.map(|c| [c[0] / w as f32, c[1] / h as f32]);
        for p in &mut self.pages {
            if let Some((pw, ph)) = size(&p.path) {
                let mine = Quad(share.map(|c| [c[0] * pw as f32, c[1] * ph as f32]));
                if p.settings.corners != Some(mine) {
                    p.settings.corners = Some(mine);
                    p.settings.erase.clear();
                }
                p.settings.flatten = true;
            }
        }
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
        if self.pages.is_empty() {
            return None;
        }
        let gone = self.pages.remove(self.current);
        if self.current >= self.pages.len() && self.current > 0 {
            self.current -= 1;
        }
        Some(gone)
    }

    /// Moves the page shown one place earlier (`-1`) or later (`1`).
    pub fn move_current(&mut self, by: isize) -> bool {
        let to = self.current as isize + by;
        if to < 0 || to as usize >= self.pages.len() {
            return false;
        }
        self.pages.swap(self.current, to as usize);
        self.current = to as usize;
        true
    }

    /// Sets the corners of the page shown, found or dragged. Erased boxes
    /// are dropped when the corners really change, as they no longer sit
    /// on the same marks.
    pub fn set_corners(&mut self, q: Quad) {
        if let Some(s) = self.settings_mut() {
            if s.corners != Some(q) {
                s.corners = Some(q);
                s.erase.clear();
            }
            // A screenshot cropped to an area is cut out like a page.
            s.flatten = true;
        }
    }

    /// Turns the page shown a quarter turn: clockwise when `right`.
    /// Erased boxes are dropped (they were placed on the page as it lay).
    pub fn turn(&mut self, right: bool) {
        if let Some(s) = self.settings_mut() {
            s.quarter_turns = (s.quarter_turns + if right { 1 } else { 3 }) % 4;
            s.erase.clear();
        }
    }

    /// Paints a box of the page shown (`[x, y, w, h]`, pixels of the
    /// finished page) with the paper around it.
    pub fn add_erase(&mut self, area: [u32; 4]) {
        if let Some(s) = self.settings_mut() {
            s.erase.push(area);
        }
    }

    /// Takes back the last erased box; false when there was none.
    pub fn undo_erase(&mut self) -> bool {
        self.settings_mut().and_then(|s| s.erase.pop()).is_some()
    }

    /// Gives the page shown a look; with `all`, every page.
    pub fn set_filter(&mut self, f: Filter, all: bool) {
        self.each(all, |s| s.filter = f);
    }

    /// Turns coloured-ink removal on or off.
    pub fn set_remove_ink(&mut self, on: bool, all: bool) {
        self.each(all, |s| s.remove_ink = on.then_some(Colours::ALL));
    }

    /// Turns faint-mark removal on or off.
    pub fn set_remove_faint(&mut self, on: bool, all: bool) {
        self.each(all, |s| s.remove_faint = on);
    }

    /// Turns handwriting removal on or off.
    pub fn set_remove_handwriting(&mut self, on: bool, all: bool) {
        self.each(all, |s| s.remove_handwriting = on);
    }

    /// Straightens bent text lines on the page shown always (`true`) or
    /// never (`false`), instead of only when they clearly bend.
    pub fn set_curved(&mut self, on: bool) {
        self.each(false, |s| s.curved = Some(on));
    }

    /// Gives every page the look of the page shown (filter and marks).
    pub fn look_to_all(&mut self) {
        if let Some(s) = self.settings().cloned() {
            for p in &mut self.pages {
                p.settings.filter = s.filter;
                p.settings.remove_ink = s.remove_ink;
                p.settings.remove_faint = s.remove_faint;
                p.settings.remove_handwriting = s.remove_handwriting;
            }
        }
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

/// A filter's name on screen.
pub fn filter_label(f: Filter, lang: Language) -> &'static str {
    match (f, lang) {
        (Filter::Original, Language::English) => "Original",
        (Filter::Original, Language::Arabic) => "الأصل",
        (Filter::AutoColour, Language::English) => "Auto colour",
        (Filter::AutoColour, Language::Arabic) => "ألوان تلقائية",
        (Filter::Clean, Language::English) => "Clean",
        (Filter::Clean, Language::Arabic) => "نظيف",
        (Filter::Brighter, Language::English) => "Brighter",
        (Filter::Brighter, Language::Arabic) => "أفتح",
        (Filter::NoShadow, Language::English) => "No shadow",
        (Filter::NoShadow, Language::Arabic) => "بلا ظل",
        (Filter::Grey, Language::English) => "Grey",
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
    fn pictures_are_known_by_extension() {
        assert!(is_picture(std::path::Path::new("a/B.JPG")));
        assert!(is_picture(std::path::Path::new("scan.webp")));
        assert!(!is_picture(std::path::Path::new("a.pdf")));
        assert!(!is_picture(std::path::Path::new("noext")));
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
    fn erased_boxes_go_with_the_page_as_it_lies() {
        let mut s = ScanSession::new();
        s.add([PathBuf::from("a.jpg")]);
        let q = Quad([[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
        s.set_corners(q);
        s.add_erase([1, 2, 3, 4]);
        s.add_erase([5, 5, 2, 2]);
        assert!(s.undo_erase());
        // The same corners again keep the box.
        s.set_corners(q);
        assert_eq!(s.settings().unwrap().erase, vec![[1, 2, 3, 4]]);
        s.turn(true);
        assert!(s.settings().unwrap().erase.is_empty());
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
