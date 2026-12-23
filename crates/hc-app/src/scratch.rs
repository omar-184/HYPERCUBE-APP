//! Files the app makes for itself while it works: scanned pages, new files
//! not saved yet, copies for printing. They can show a patient's data, so
//! they go away when the app closes, and what an app that crashed left
//! behind goes away on the next start ([`hc_ui::leftovers`]).
//!
//! Every running app has a folder of its own ([`hc_core::claim`]).

use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;

use hc_core::claim::Claim;
use hc_ui::leftovers;

static OWN: OnceLock<Claim> = OnceLock::new();

/// Clears what earlier runs left; called once when the app starts.
pub fn start() {
    std::thread::spawn(|| {
        leftovers::delete(&leftovers::find());
        #[cfg(target_os = "android")]
        for photo in crate::android::documents()
            .and_then(|d| fs::read_dir(d.join("Camera")).ok())
            .into_iter()
            .flatten()
            .flatten()
        {
            if hc_core::claim::untouched_for(
                &photo.path(),
                std::time::Duration::from_secs(24 * 3600),
            ) {
                fs::remove_file(photo.path()).ok();
            }
        }
    });
}

/// Clears this run's own files; called when the window has closed.
pub fn end() {
    if let Some(own) = OWN.get() {
        own.clear();
    }
}

/// A folder named `what` for this run's files.
pub fn dir(what: &str) -> Result<PathBuf, String> {
    let own = match OWN.get() {
        Some(own) => own,
        None => {
            let made = Claim::new(&leftovers::work()).map_err(|e| e.to_string())?;
            OWN.get_or_init(|| made)
        }
    };
    let dir = own.dir().join(what);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Deletes those of `files` that the app made for itself; a person's own
/// files are never touched.
pub fn forget(files: &[PathBuf]) {
    for file in files {
        let ours = OWN.get().is_some_and(|own| file.starts_with(own.dir()));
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
