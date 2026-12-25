//! What the app keeps for itself in the system's temporary folders: scanned
//! pages, new files not saved yet, copies for printing, downloaded updates.
//! They can show a patient's data. The app clears them when it closes and
//! when it starts; `Delete temporary files` in Settings and `hc clean
//! temporary` do it at once.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hc_core::claim::{left, untouched_for};

/// Where every running app has a folder of its own ([`hc_core::claim`]).
pub fn work() -> PathBuf {
    std::env::temp_dir().join("Hypercube work")
}

/// Where the app keeps the updates it downloads, given the system's folder
/// for such things.
pub fn updates(cache: Option<PathBuf>) -> PathBuf {
    cache
        .unwrap_or_else(std::env::temp_dir)
        .join("Hypercube")
        .join("updates")
}

/// What no running app needs any more.
pub fn find() -> Vec<PathBuf> {
    let mut out = left(&work());
    out.extend(older_versions(&std::env::temp_dir()));
    out
}

/// What versions up to 0.3.0 left in the temporary folder. Only things
/// untouched for a day, as such a version may be running beside this one.
fn older_versions(temp: &Path) -> Vec<PathBuf> {
    let day = Duration::from_secs(24 * 3600);
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let entries = fs::read_dir(temp).into_iter().flatten().flatten();
    entries
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name == "Hypercube scan"
                || name == "Hypercube scanner"
                || name.strip_prefix("Hypercube new ").is_some_and(number)
                || name
                    .strip_prefix("hc-ocr-")
                    .and_then(|n| n.strip_suffix(".pdf"))
                    .is_some_and(number)
        })
        .map(|entry| entry.path())
        .filter(|path| untouched_for(path, day))
        .collect()
}

/// How many bytes files and folders hold.
pub fn size(paths: &[PathBuf]) -> u64 {
    paths.iter().map(|p| size_of(p)).sum()
}

fn size_of(path: &Path) -> u64 {
    // A link is not followed: what it leads to is not ours.
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| size_of(&e.path()))
            .sum(),
        Ok(m) => m.len(),
        Err(_) => 0,
    }
}

/// Deletes them, and says how many bytes that freed. What another program
/// holds stays.
pub fn delete(paths: &[PathBuf]) -> u64 {
    paths
        .iter()
        .map(|path| {
            let before = size_of(path);
            let folder = fs::symlink_metadata(path).is_ok_and(|m| m.is_dir());
            if folder {
                hc_core::claim::delete(path);
            } else {
                fs::remove_file(path).ok();
            }
            before.saturating_sub(size_of(path))
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hc_core::claim::Claim;

    #[test]
    fn what_a_crashed_app_left_goes_and_a_running_ones_stays() {
        let base = std::env::temp_dir().join(format!("hc-leftovers-{}", std::process::id()));
        let running = Claim::new(&base).unwrap();
        fs::write(running.dir().join("page.png"), "x").unwrap();
        let crashed = Claim::new(&base).unwrap();
        assert_ne!(running.dir(), crashed.dir());
        fs::create_dir(crashed.dir().join("scan")).unwrap();
        fs::write(crashed.dir().join("scan").join("page.png"), "four").unwrap();
        let gone = crashed.dir().to_path_buf();
        drop(crashed);
        let found = left(&base);
        assert_eq!(size(&found), 4);
        assert_eq!(delete(&found), 4);
        assert!(!gone.exists());
        assert!(running.dir().join("page.png").exists());
        assert_eq!(delete(&left(&base)), 0);
        fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn older_versions_files_are_known_by_name_and_age() {
        let temp = std::env::temp_dir().join(format!("hc-older-{}", std::process::id()));
        fs::create_dir_all(&temp).unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(48 * 3600);
        for (name, aged) in [
            ("hc-ocr-12.pdf", true),
            ("hc-ocr-13.pdf", false),
            ("hc-ocr-results.pdf", true),
            ("report.pdf", true),
        ] {
            let file = fs::File::create(temp.join(name)).unwrap();
            if aged {
                file.set_modified(old).unwrap();
            }
        }
        assert_eq!(older_versions(&temp), [temp.join("hc-ocr-12.pdf")]);
        fs::remove_dir_all(&temp).ok();
    }
}
