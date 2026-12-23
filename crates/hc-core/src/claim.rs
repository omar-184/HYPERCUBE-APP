//! Folders that belong to one running app, and that anybody can tell are
//! left over when that app is gone, however it ended.
//!
//! Such a folder holds a lock file which its app keeps hold of. The system
//! lets go of the lock when the app ends, also after a crash, so a folder
//! whose lock is free belongs to nobody.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const LOCK: &str = "in use";

/// A folder of this running app.
#[derive(Debug)]
pub struct Claim {
    dir: PathBuf,
    /// Held open, and so locked, until the app ends.
    _lock: File,
}

impl Claim {
    /// Makes a new folder in `base`, locked.
    pub fn new(base: &Path) -> io::Result<Self> {
        let mut n = 0;
        loop {
            let dir = base.join(format!("{}-{n}", std::process::id()));
            private_folder(&dir)?;
            let lock = File::create(dir.join(LOCK))?;
            if lock.try_lock().is_ok() {
                return Ok(Self { dir, _lock: lock });
            }
            n += 1;
        }
    }

    /// The folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Deletes what is in the folder, and the folder. The lock file itself
    /// may not go while it is open (Windows); [`left`] finds it later.
    pub fn clear(&self) {
        for entry in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                fs::remove_dir_all(&path).ok();
            } else {
                fs::remove_file(&path).ok();
            }
        }
        fs::remove_dir(&self.dir).ok();
    }
}

/// Makes a folder that, where the system can say so, only its owner reads.
fn private_folder(dir: &Path) -> io::Result<()> {
    let mut how = fs::DirBuilder::new();
    how.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        how.mode(0o700);
    }
    how.create(dir)
}

/// The folders in `base` that no running app holds.
pub fn left(base: &Path) -> Vec<PathBuf> {
    fs::read_dir(base)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|dir| match File::open(dir.join(LOCK)) {
            Ok(lock) => lock.try_lock().is_ok(),
            // Being made at this moment, or half deleted before.
            Err(_) => untouched_for(dir, Duration::from_secs(600)),
        })
        .collect()
}

/// Whether nothing has changed at `path` for that long.
pub fn untouched_for(path: &Path, time: Duration) -> bool {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age > time)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_running_apps_folder_is_not_left_over() {
        let base = std::env::temp_dir().join(format!("hc-claim-{}", std::process::id()));
        let running = Claim::new(&base).unwrap();
        let crashed = Claim::new(&base).unwrap();
        assert_ne!(running.dir(), crashed.dir());
        fs::write(crashed.dir().join("a"), "x").unwrap();
        let gone = crashed.dir().to_path_buf();
        assert!(left(&base).is_empty());
        drop(crashed);
        assert_eq!(left(&base), [gone]);
        running.clear();
        assert!(!running.dir().join("a").exists());
        fs::remove_dir_all(&base).ok();
    }
}
