//! Files the app makes for itself while it works: scanned pages, new files
//! not saved yet, copies for printing. They can show a patient's data, so
//! they go away when the app closes, and what an app that crashed left
//! behind goes away on the next start.
//!
//! Every running app has a folder of its own, with a lock file it keeps
//! hold of. The system lets go of the lock however the app ends, so a
//! folder whose lock is free belongs to nobody.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

const LOCK: &str = "in use";

struct Own {
    dir: PathBuf,
    /// Held open, and so locked, until the app ends.
    _lock: File,
}

static OWN: OnceLock<Own> = OnceLock::new();

fn base() -> PathBuf {
    std::env::temp_dir().join("Hypercube work")
}

/// Makes a folder of our own in `base`, locked.
fn claim(base: &Path) -> std::io::Result<Own> {
    let mut n = 0;
    loop {
        let dir = base.join(format!("{}-{n}", std::process::id()));
        fs::create_dir_all(&dir)?;
        let lock = File::create(dir.join(LOCK))?;
        if lock.try_lock().is_ok() {
            return Ok(Own { dir, _lock: lock });
        }
        n += 1;
    }
}

/// Deletes the folders in `base` that no running app holds.
fn sweep(base: &Path) {
    for dir in fs::read_dir(base).into_iter().flatten().flatten() {
        let dir = dir.path();
        let free = match File::open(dir.join(LOCK)) {
            Ok(lock) => lock.try_lock().is_ok(),
            // Being made at this moment, or half deleted before.
            Err(_) => old(&dir, Duration::from_secs(600)),
        };
        if free {
            fs::remove_dir_all(&dir).ok();
        }
    }
}

fn old(path: &Path, than: Duration) -> bool {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age > than)
}

/// What versions up to 0.3.0 left in the temporary folder. Only things
/// untouched for a day, as such a version may be running beside this one.
fn sweep_older_versions(temp: &Path) {
    let day = Duration::from_secs(24 * 3600);
    for entry in fs::read_dir(temp).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let path = entry.path();
        let ours = name == "Hypercube scan"
            || name == "Hypercube scanner"
            || name.strip_prefix("Hypercube new ").is_some_and(number)
            || name
                .strip_prefix("hc-ocr-")
                .and_then(|n| n.strip_suffix(".pdf"))
                .is_some_and(number);
        if !ours || !old(&path, day) {
            continue;
        }
        if path.is_dir() {
            fs::remove_dir_all(&path).ok();
        } else {
            fs::remove_file(&path).ok();
        }
    }
}

/// Clears what earlier runs left; called once when the app starts.
pub fn start() {
    std::thread::spawn(|| {
        sweep(&base());
        sweep_older_versions(&std::env::temp_dir());
        #[cfg(target_os = "android")]
        for photo in crate::android::documents()
            .and_then(|d| fs::read_dir(d.join("Camera")).ok())
            .into_iter()
            .flatten()
            .flatten()
        {
            if old(&photo.path(), Duration::from_secs(24 * 3600)) {
                fs::remove_file(photo.path()).ok();
            }
        }
    });
}

/// Clears this run's own files; called when the window has closed.
pub fn end() {
    if let Some(own) = OWN.get() {
        // The lock file itself may not go while it is open (Windows); the
        // next start takes it.
        for entry in fs::read_dir(&own.dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                fs::remove_dir_all(&path).ok();
            } else {
                fs::remove_file(&path).ok();
            }
        }
        fs::remove_dir(&own.dir).ok();
    }
}

/// A folder named `what` for this run's files.
pub fn dir(what: &str) -> Result<PathBuf, String> {
    let own = match OWN.get() {
        Some(own) => own,
        None => {
            let made = claim(&base()).map_err(|e| e.to_string())?;
            OWN.get_or_init(|| made)
        }
    };
    let dir = own.dir.join(what);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Deletes those of `files` that the app made for itself; a person's own
/// files are never touched.
pub fn forget(files: &[PathBuf]) {
    for file in files {
        let ours = OWN.get().is_some_and(|own| file.starts_with(&own.dir));
        #[cfg(target_os = "android")]
        let ours =
            ours || crate::android::documents().is_some_and(|d| file.starts_with(d.join("Camera")));
        if ours {
            fs::remove_file(file).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_crashed_app_left_goes_and_a_running_ones_stays() {
        let base = std::env::temp_dir().join(format!("hc-scratch-{}", std::process::id()));
        let running = claim(&base).unwrap();
        fs::write(running.dir.join("page.png"), "x").unwrap();
        let crashed = claim(&base).unwrap();
        assert_ne!(running.dir, crashed.dir);
        fs::write(crashed.dir.join("page.png"), "x").unwrap();
        let left = crashed.dir.clone();
        drop(crashed);
        sweep(&base);
        assert!(!left.exists());
        assert!(running.dir.join("page.png").exists());
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn only_the_apps_own_files_are_forgotten() {
        let mine = dir("test").unwrap().join("a.png");
        let theirs = std::env::temp_dir().join(format!("hc-theirs-{}.png", std::process::id()));
        fs::write(&mine, "x").unwrap();
        fs::write(&theirs, "x").unwrap();
        forget(&[mine.clone(), theirs.clone()]);
        assert!(!mine.exists());
        assert!(theirs.exists());
        fs::remove_file(theirs).ok();
    }
}
