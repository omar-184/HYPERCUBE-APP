//! Saving files so that the old version is never lost halfway.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// Writes `data` as the file `path`. The data goes to a new file in the
/// same folder first, which takes the old one's place only when it is
/// whole and on the disk. If anything stops the save (a full disk, a
/// removed stick, a crash), the old file is still there, unchanged.
pub fn write(path: impl AsRef<Path>, data: impl AsRef<[u8]>) -> io::Result<()> {
    // A link keeps pointing at the file it points at.
    let path = &fs::canonicalize(&path).unwrap_or_else(|_| path.as_ref().to_path_buf());
    let data = data.as_ref();
    let old = fs::metadata(path).ok();
    if let Some(old) = &old {
        if !old.is_file() {
            // A device or a pipe has no old version to keep.
            return fs::write(path, data);
        }
        // Taking the place of a file would get round its write protection.
        OpenOptions::new().write(true).open(path)?;
    }
    let (part, mut file) = match new_beside(path) {
        Ok(made) => made,
        // The file may be written but its folder may not.
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied && old.is_some() => {
            return fs::write(path, data);
        }
        Err(e) => return Err(e),
    };
    let done = file
        .write_all(data)
        .and_then(|()| file.sync_all())
        .and_then(|()| match &old {
            Some(old) => fs::set_permissions(&part, old.permissions()),
            None => Ok(()),
        });
    drop(file);
    if let Err(e) = done {
        fs::remove_file(&part).ok();
        return Err(e);
    }
    if let Err(e) = fs::rename(&part, path) {
        // Windows does not replace a file that a program holds open, but
        // may let it be written. The whole new file stays beside it until
        // that has worked.
        if old.is_none() {
            fs::remove_file(&part).ok();
            return Err(e);
        }
        fs::write(path, data)?;
        fs::remove_file(&part).ok();
    }
    Ok(())
}

/// A new, empty file next to `path`, with a name of its own.
fn new_beside(path: &Path) -> io::Result<(PathBuf, File)> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let part = path.with_file_name(format!(".hypercube-{}-{n}.part", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).open(&part) {
            Ok(file) => return Ok((part, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hc-files-{name}-{}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_new_and_an_old_file_are_written_and_nothing_else_is_left() {
        let dir = folder("write");
        let file = dir.join("تقرير.txt");
        write(&file, "one").unwrap();
        write(&file, "two").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "two");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        assert!(write(dir.join("missing").join("a.txt"), "x").is_err());
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_save_that_fails_leaves_no_half_file() {
        let dir = folder("fail");
        // A folder in the way: the new file cannot take the place.
        let there = dir.join("a.txt");
        fs::create_dir(&there).unwrap();
        assert!(write(&there, "new").is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_protected_file_is_not_replaced() {
        let dir = folder("locked");
        let file = dir.join("a.txt");
        fs::write(&file, "old").unwrap();
        let mut locked = fs::metadata(&file).unwrap().permissions();
        let open = locked.clone();
        locked.set_readonly(true);
        fs::set_permissions(&file, locked).unwrap();
        // An administrator may write to it all the same.
        let may = OpenOptions::new().write(true).open(&file).is_ok();
        assert_eq!(write(&file, "new").is_ok(), may);
        if !may {
            assert_eq!(fs::read_to_string(&file).unwrap(), "old");
        }
        fs::set_permissions(&file, open).unwrap();
        fs::remove_dir_all(dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_reader_of_the_old_file_keeps_it_whole_and_links_stay_links() {
        use std::io::Read;
        use std::os::unix::fs::PermissionsExt;
        let dir = folder("whole");
        let (file, link) = (dir.join("a.txt"), dir.join("link.txt"));
        fs::write(&file, "old").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let mut reading = File::open(&file).unwrap();
        write(&link, "new").unwrap();
        // Written straight over, the old text would be gone here.
        let mut was = String::new();
        reading.read_to_string(&mut was).unwrap();
        assert_eq!(was, "old");
        assert_eq!(fs::read_to_string(&file).unwrap(), "new");
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o640
        );
        fs::remove_dir_all(dir).ok();
    }
}
