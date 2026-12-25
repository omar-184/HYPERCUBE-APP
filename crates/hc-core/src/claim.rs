//! Folders that belong to one running app, and that anybody can tell are
//! left over when that app is gone, however it ended.
//!
//! Such a folder holds a lock file which its app keeps hold of. The system
//! lets go of the lock when the app ends, also after a crash, so a folder
//! whose lock is free belongs to nobody.

use std::fs::{self, File, TryLockError};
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
        Self::with(base, try_lock)
    }

    fn with(base: &Path, hold: impl Fn(&File) -> Result<(), TryLockError>) -> io::Result<Self> {
        fs::create_dir_all(base)?;
        let mut n = 0;
        loop {
            let dir = base.join(format!("{}-{n}", std::process::id()));
            n += 1;
            match private_folder(&dir) {
                Ok(()) => {}
                // Another claim of this app, or left by an earlier app that
                // had the same number: what is in it may still be wanted.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
            let held = File::create(dir.join(LOCK)).and_then(|lock| match hold(&lock) {
                Ok(()) => Ok(Some(lock)),
                // Somebody who looks for left folders has it.
                Err(TryLockError::WouldBlock) => Ok(None),
                Err(TryLockError::Error(e)) => Err(e),
            });
            match held {
                // Not when it was deleted as a left one just before.
                Ok(Some(lock)) if dir.join(LOCK).exists() => {
                    return Ok(Self { dir, _lock: lock });
                }
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                // Another folder would do no better.
                Err(e) => {
                    fs::remove_dir_all(&dir).ok();
                    return Err(e);
                }
            }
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

/// Locks a file, unless another has it. The standard library's own
/// `File::try_lock` always fails on Android, though Android has these locks.
#[cfg(unix)]
fn try_lock(file: &File) -> Result<(), TryLockError> {
    use rustix::fs::{FlockOperation, flock};
    flock(file, FlockOperation::NonBlockingLockExclusive).map_err(|e| match io::Error::from(e) {
        e if e.kind() == io::ErrorKind::WouldBlock => TryLockError::WouldBlock,
        e => TryLockError::Error(e),
    })
}

#[cfg(not(unix))]
fn try_lock(file: &File) -> Result<(), TryLockError> {
    file.try_lock()
}

/// Makes a folder that, where the system can say so, only its owner reads.
/// It must be a new one.
fn private_folder(dir: &Path) -> io::Result<()> {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut how = fs::DirBuilder::new();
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
            Ok(lock) => try_lock(&lock).is_ok(),
            // Being made at this moment, or half deleted before.
            Err(_) => untouched_for(dir, Duration::from_secs(600)),
        })
        .collect()
}

/// Deletes a folder [`left`] gave, unless an app has it after all. True when
/// it is gone.
pub fn delete(dir: &Path) -> bool {
    // Held meanwhile, so that no app takes it.
    let lock = File::open(dir.join(LOCK));
    if lock.as_ref().is_ok_and(|lock| try_lock(lock).is_err()) {
        return false;
    }
    let gone = fs::remove_dir_all(dir).is_ok();
    drop(lock);
    // Windows may keep the lock file while it is open.
    gone || (cfg!(windows) && fs::remove_dir_all(dir).is_ok())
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
    fn a_system_that_cannot_lock_is_an_error_and_not_a_loop() {
        let base = std::env::temp_dir().join(format!("hc-claim-none-{}", std::process::id()));
        let cannot = |_: &File| Err(TryLockError::Error(io::ErrorKind::Unsupported.into()));
        assert!(Claim::with(&base, cannot).is_err());
        assert!(fs::read_dir(&base).unwrap().count() <= 1);
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn a_folder_that_was_there_before_is_not_taken_again() {
        let base = std::env::temp_dir().join(format!("hc-claim-again-{}", std::process::id()));
        let crashed = Claim::new(&base).unwrap();
        fs::write(crashed.dir().join("0.xlsx"), "work").unwrap();
        let old = crashed.dir().to_path_buf();
        drop(crashed);
        // The same process number again, as after a restart of the device.
        let next = Claim::new(&base).unwrap();
        assert_ne!(next.dir(), old);
        assert_eq!(fs::read(old.join("0.xlsx")).unwrap(), b"work");
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn only_a_folder_nobody_holds_is_deleted() {
        let base = std::env::temp_dir().join(format!("hc-claim-del-{}", std::process::id()));
        let running = Claim::new(&base).unwrap();
        assert!(!delete(running.dir()));
        assert!(running.dir().exists());
        let gone = running.dir().to_path_buf();
        drop(running);
        assert!(delete(&gone));
        assert!(!gone.exists());
        fs::remove_dir_all(&base).ok();
    }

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
