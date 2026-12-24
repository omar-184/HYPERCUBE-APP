//! Recovery copies: files being worked on are copied every minute, so that
//! a crash, a dead battery or a phone that stops the app costs a minute of
//! work, not all of it. The next start offers them.
//!
//! The copies can show a patient's data. They are in the app's own folder,
//! go away when the file is saved or closed, and a file with a password is
//! copied with that password.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use hc_core::claim::{self, Claim};

/// This run's copies.
#[derive(Debug)]
pub struct Copies {
    own: Claim,
    /// The files copied, each at the number its copy is named by.
    files: Vec<Option<PathBuf>>,
}

/// A copy an earlier run left behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Left {
    /// The copy itself.
    pub copy: PathBuf,
    /// The file it is a newer version of.
    pub from: PathBuf,
    /// The file was new, not saved anywhere yet.
    pub fresh: bool,
    /// When the copy was made.
    pub when: Option<SystemTime>,
}

/// Where the copies are, in the app's settings folder.
fn base(app: &Path) -> PathBuf {
    app.join("Recovery")
}

fn note_of(copy: &Path) -> PathBuf {
    copy.with_extension("from")
}

impl Copies {
    /// A place for this run's copies in the app's folder.
    pub fn new(app: &Path) -> io::Result<Self> {
        Ok(Self {
            own: Claim::new(&base(app))?,
            files: Vec::new(),
        })
    }

    /// Copies `data`, what `from` would be if it were saved now, in the
    /// format `ext`.
    pub fn keep(&mut self, from: &Path, fresh: bool, ext: &str, data: &[u8]) -> io::Result<()> {
        let i = match self.files.iter().position(|f| f.as_deref() == Some(from)) {
            Some(i) => i,
            None => {
                self.files.push(Some(from.to_path_buf()));
                self.files.len() - 1
            }
        };
        let copy = self.own.dir().join(format!("{i}.{ext}"));
        hc_core::files::write(&copy, data)?;
        let state = if fresh { "new" } else { "saved" };
        hc_core::files::write(note_of(&copy), format!("{state}\n{}", from.display()))
    }

    /// The file is saved or closed: its copy goes.
    pub fn forget(&mut self, from: &Path) {
        for (i, f) in self.files.iter_mut().enumerate() {
            if f.as_deref() == Some(from) {
                *f = None;
                let start = format!("{i}.");
                for e in fs::read_dir(self.own.dir()).into_iter().flatten().flatten() {
                    if e.file_name().to_string_lossy().starts_with(&start) {
                        fs::remove_file(e.path()).ok();
                    }
                }
            }
        }
    }

    /// The app closes and nothing is to be kept.
    pub fn clear(&mut self) {
        self.files.clear();
        self.own.clear();
    }
}

/// What earlier runs left, newest first. Takes a while when there are many
/// folders, so not for the window's thread.
pub fn left(app: &Path) -> Vec<Left> {
    let mut found = Vec::new();
    for dir in claim::left(&base(app)) {
        for note in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let copy = note.path();
            if copy.extension().is_none_or(|e| e == "from") {
                continue;
            }
            let Ok(text) = fs::read_to_string(note_of(&copy)) else {
                continue;
            };
            let Some((state, from)) = text.split_once('\n') else {
                continue;
            };
            found.push(Left {
                from: PathBuf::from(from),
                fresh: state == "new",
                when: fs::metadata(&copy).and_then(|m| m.modified()).ok(),
                copy,
            });
        }
    }
    found.sort_by_key(|l| std::cmp::Reverse(l.when));
    found
}

/// Takes away the folders of earlier runs that hold no copies. Version 0.4.0
/// could leave a very great number of them on Android, which takes minutes.
pub fn tidy(app: &Path) {
    for dir in claim::left(&base(app)) {
        let copies = fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| e.path().extension().is_some());
        if !copies {
            claim::delete(&dir);
        }
    }
}

/// Deletes a copy an earlier run left.
pub fn delete(left: &Left) {
    fs::remove_file(note_of(&left.copy)).ok();
    fs::remove_file(&left.copy).ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidying_keeps_copies_and_running_apps() {
        let app = std::env::temp_dir().join(format!("hc-tidy-{}", std::process::id()));
        fs::remove_dir_all(&app).ok();
        // As 0.4.0 left them on Android.
        for i in 0..300 {
            let dir = base(&app).join(format!("1-{i}"));
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("in use"), "").unwrap();
        }
        let mut crashed = Copies::new(&app).unwrap();
        crashed
            .keep(Path::new("a.xlsx"), false, "xlsx", b"a")
            .unwrap();
        drop(crashed);
        let _running = Copies::new(&app).unwrap();
        assert_eq!(left(&app).len(), 1);
        tidy(&app);
        assert_eq!(left(&app).len(), 1);
        assert_eq!(fs::read_dir(base(&app)).unwrap().count(), 2);
        fs::remove_dir_all(&app).ok();
    }

    #[test]
    fn copies_are_offered_only_after_their_app_is_gone() {
        let app = std::env::temp_dir().join(format!("hc-recovery-{}", std::process::id()));
        fs::remove_dir_all(&app).ok();
        let mut run = Copies::new(&app).unwrap();
        let labs = Path::new("/files/نتائج.xlsx");
        run.keep(labs, false, "xlsx", b"one").unwrap();
        run.keep(labs, false, "xlsx", b"two").unwrap();
        run.keep(Path::new("new.docx"), true, "docx", b"n").unwrap();
        run.keep(Path::new("saved.docx"), false, "docx", b"s")
            .unwrap();
        run.forget(Path::new("saved.docx"));
        assert_eq!(left(&app), [], "the app still runs");
        drop(run);
        let mut all = left(&app);
        all.sort_by_key(|l| l.fresh);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].from, labs);
        assert_eq!(fs::read(&all[0].copy).unwrap(), b"two");
        assert!(all[1].fresh);
        for l in &all {
            delete(l);
        }
        assert_eq!(left(&app), []);
        tidy(&app);
        assert_eq!(fs::read_dir(base(&app)).unwrap().count(), 0);

        let mut run = Copies::new(&app).unwrap();
        run.keep(labs, false, "xlsx", b"x").unwrap();
        run.clear();
        drop(run);
        assert_eq!(left(&app), []);
        fs::remove_dir_all(&app).ok();
    }
}
