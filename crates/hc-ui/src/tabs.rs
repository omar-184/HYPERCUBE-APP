//! The open files, one tab each, and new files that have not been saved
//! anywhere yet. Each tab holds whatever its screen needs to come back as
//! it was (`T`): the app keeps edits there while another tab is in view.

use std::path::{Path, PathBuf};

use crate::Language;

/// One open file.
#[derive(Debug)]
pub struct Tab<T> {
    /// The file shown (a saved copy once the file was saved as a copy).
    pub path: PathBuf,
    /// The name on the tab.
    pub name: String,
    /// It has edits not saved yet.
    pub unsaved: bool,
    /// A new file, not saved anywhere yet: the first Save asks where.
    pub fresh: bool,
    /// Save may write over the file: the app made it, or a backup of what
    /// was in it before is already kept.
    pub own: bool,
    /// Some of the file was damaged and is not shown.
    pub damaged: bool,
    /// What the screen left when another tab came into view.
    pub parked: T,
}

/// The tabs, in order, and which one is in view (none on Home).
#[derive(Debug)]
pub struct Tabs<T> {
    list: Vec<Tab<T>>,
    active: Option<usize>,
}

impl<T> Default for Tabs<T> {
    fn default() -> Self {
        Self {
            list: Vec::new(),
            active: None,
        }
    }
}

impl<T: Default> Tabs<T> {
    /// The tabs, in order.
    pub fn list(&self) -> &[Tab<T>] {
        &self.list
    }

    /// How many tabs there are.
    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// Whether no file is open.
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// The tab in view, if any (none on Home).
    pub fn active(&self) -> Option<usize> {
        self.active
    }

    /// Puts tab `i` in view, or none (Home).
    pub fn set_active(&mut self, i: Option<usize>) {
        self.active = i.filter(|&i| i < self.list.len());
    }

    /// A tab, to read or change.
    pub fn get_mut(&mut self, i: usize) -> Option<&mut Tab<T>> {
        self.list.get_mut(i)
    }

    /// A tab.
    pub fn get(&self, i: usize) -> Option<&Tab<T>> {
        self.list.get(i)
    }

    /// The tab showing `path`, if one does.
    pub fn find(&self, path: &Path) -> Option<usize> {
        self.list.iter().position(|t| t.path == path)
    }

    /// Whether `path` is a new file not saved anywhere yet.
    pub fn is_fresh(&self, path: &Path) -> bool {
        self.list.iter().any(|t| t.fresh && t.path == path)
    }

    /// Opens a tab for `path` just after the one in view (at the end from
    /// Home) and puts it in view. Returns its place.
    pub fn add(&mut self, path: PathBuf, name: String, fresh: bool) -> usize {
        let at = self.active.map_or(self.list.len(), |a| a + 1);
        self.list.insert(
            at,
            Tab {
                path,
                name,
                unsaved: false,
                fresh,
                own: fresh,
                damaged: false,
                parked: T::default(),
            },
        );
        self.active = Some(at);
        at
    }

    /// Closes tab `i`. Returns it and, when it was in view, the tab to show
    /// next: the one after it, else the one before; `None` means Home.
    pub fn close(&mut self, i: usize) -> Option<(Tab<T>, Option<usize>)> {
        if i >= self.list.len() {
            return None;
        }
        let tab = self.list.remove(i);
        let next = match self.active {
            Some(a) if a == i => {
                if self.list.is_empty() {
                    None
                } else {
                    Some(i.min(self.list.len() - 1))
                }
            }
            Some(a) if a > i => Some(a - 1),
            other => other,
        };
        self.active = next;
        Some((tab, next))
    }

    /// The tab `step` places from the one in view, going round; from Home
    /// the first (or last) tab.
    pub fn step(&self, step: isize) -> Option<usize> {
        let n = self.list.len() as isize;
        if n == 0 {
            return None;
        }
        let from = match self.active {
            Some(a) => a as isize,
            None if step > 0 => -1,
            None => n,
        };
        Some((from + step).rem_euclid(n) as usize)
    }
}

/// The kinds of new file Home makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewKind {
    /// Word document.
    Word,
    /// Excel workbook.
    Excel,
    /// PowerPoint presentation.
    PowerPoint,
    /// Markdown note.
    Markdown,
    /// PDF, one blank A4 page.
    Pdf,
}

impl NewKind {
    /// Every kind, in Home's order.
    pub const ALL: [NewKind; 5] = [
        NewKind::Word,
        NewKind::Excel,
        NewKind::PowerPoint,
        NewKind::Markdown,
        NewKind::Pdf,
    ];

    /// The word the interface and `hc new` use for it.
    pub fn id(self) -> &'static str {
        match self {
            NewKind::Word => "word",
            NewKind::Excel => "excel",
            NewKind::PowerPoint => "powerpoint",
            NewKind::Markdown => "markdown",
            NewKind::Pdf => "pdf",
        }
    }

    /// The kind named by `id`.
    pub fn from_id(id: &str) -> Option<NewKind> {
        Self::ALL.into_iter().find(|k| k.id() == id)
    }

    /// The file extension.
    pub fn extension(self) -> &'static str {
        match self {
            NewKind::Word => "docx",
            NewKind::Excel => "xlsx",
            NewKind::PowerPoint => "pptx",
            NewKind::Markdown => "md",
            NewKind::Pdf => "pdf",
        }
    }

    /// The new file's name, before it is saved.
    pub fn file_name(self, lang: Language) -> String {
        let stem = match (self, lang) {
            (NewKind::Word, Language::English) => "Untitled document",
            (NewKind::Excel, Language::English) => "Untitled sheet",
            (NewKind::PowerPoint, Language::English) => "Untitled slides",
            (NewKind::Markdown, Language::English) => "Untitled notes",
            (NewKind::Pdf, Language::English) => "Untitled",
            (NewKind::Word, Language::Arabic) => "مستند جديد",
            (NewKind::Excel, Language::Arabic) => "جدول جديد",
            (NewKind::PowerPoint, Language::Arabic) => "عرض جديد",
            (NewKind::Markdown, Language::Arabic) => "ملاحظات جديدة",
            (NewKind::Pdf, Language::Arabic) => "PDF جديد",
        };
        format!("{stem}.{}", self.extension())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs(names: &[&str]) -> Tabs<u8> {
        let mut t = Tabs::default();
        for n in names {
            t.add(PathBuf::from(n), n.to_string(), false);
        }
        t
    }

    #[test]
    fn new_tabs_open_after_the_one_in_view() {
        let mut t = tabs(&["a", "b", "c"]);
        assert_eq!(t.active(), Some(2));
        t.set_active(Some(0));
        t.add(PathBuf::from("d"), "d".into(), true);
        let names: Vec<&str> = t.list().iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["a", "d", "b", "c"]);
        assert_eq!(t.active(), Some(1));
        assert!(t.is_fresh(Path::new("d")));
        assert!(!t.is_fresh(Path::new("a")));
        assert_eq!(t.find(Path::new("c")), Some(3));
        // From Home a new tab goes at the end.
        t.set_active(None);
        assert_eq!(t.add(PathBuf::from("e"), "e".into(), false), 4);
    }

    #[test]
    fn closing_shows_the_next_tab_then_home() {
        let mut t = tabs(&["a", "b", "c"]);
        t.set_active(Some(1));
        let (gone, next) = t.close(1).unwrap();
        assert_eq!(gone.name, "b");
        assert_eq!(next, Some(1));
        assert_eq!(t.get(1).unwrap().name, "c");
        // Closing the last one shows the one before it.
        assert_eq!(t.close(1).unwrap().1, Some(0));
        // Closing a tab not in view keeps the one in view.
        let mut t = tabs(&["a", "b", "c"]);
        t.set_active(Some(2));
        assert_eq!(t.close(0).unwrap().1, Some(1));
        assert_eq!(t.get(1).unwrap().name, "c");
        let mut t = tabs(&["a"]);
        assert_eq!(t.close(0).unwrap().1, None);
        assert!(t.is_empty());
        assert!(t.close(0).is_none());
    }

    #[test]
    fn stepping_goes_round() {
        let mut t = tabs(&["a", "b", "c"]);
        assert_eq!(t.step(1), Some(0));
        assert_eq!(t.step(-1), Some(1));
        t.set_active(None);
        assert_eq!(t.step(1), Some(0));
        assert_eq!(t.step(-1), Some(2));
        assert_eq!(Tabs::<u8>::default().step(1), None);
    }

    #[test]
    fn new_files_have_names_in_both_languages() {
        for k in NewKind::ALL {
            assert_eq!(NewKind::from_id(k.id()), Some(k));
            assert!(k.file_name(Language::English).ends_with(k.extension()));
            assert!(k.file_name(Language::Arabic).ends_with(k.extension()));
        }
        assert_eq!(
            NewKind::Word.file_name(Language::English),
            "Untitled document.docx"
        );
        assert_eq!(NewKind::from_id("video"), None);
    }
}
