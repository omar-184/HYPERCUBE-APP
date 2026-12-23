//! Saving files so that the old version is never lost halfway.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// The one path a file is known by: whole, links followed, and on Windows
/// written the way people write it (`C:\a.pdf`, not `\\?\C:\a.pdf`), so
/// that a file is recognized however it was opened. A file that is not there
/// keeps the path it was given.
pub fn real(path: impl AsRef<Path>) -> PathBuf {
    let path = path.as_ref();
    match fs::canonicalize(path) {
        Ok(real) => plain(&real),
        Err(_) => plain(path),
    }
}

/// A Windows path without the `\\?\` in front, unless it needs that: a very
/// long path, or a name Windows would otherwise read as something else.
pub fn plain(path: &Path) -> PathBuf {
    let short = path.to_str().and_then(short);
    short.map_or_else(|| path.to_path_buf(), PathBuf::from)
}

fn short(path: &str) -> Option<String> {
    let rest = path.strip_prefix(r"\\?\")?;
    let (short, names) = if let Some(share) = rest.strip_prefix(r"UNC\") {
        (format!(r"\\{share}"), share)
    } else {
        let mut start = rest.chars();
        let drive = start.next()?.is_ascii_alphabetic() && start.as_str().starts_with(r":\");
        if !drive {
            return None;
        }
        (rest.to_string(), &rest[3..])
    };
    let odd = |name: &str| {
        let stem = name.split('.').next().unwrap_or_default().trim_end();
        let device = ["CON", "PRN", "AUX", "NUL"]
            .iter()
            .any(|d| stem.eq_ignore_ascii_case(d))
            || stem.len() == 4
                && stem.is_char_boundary(3)
                && ["COM", "LPT"]
                    .iter()
                    .any(|d| stem[..3].eq_ignore_ascii_case(d))
                && stem.ends_with(|c: char| c.is_ascii_digit());
        device || name.ends_with(['.', ' ']) || name.contains('/')
    };
    let fits = short.encode_utf16().count() < 248;
    (fits && !names.split('\\').any(odd)).then_some(short)
}

/// Whether a new file in `folder` can be written and will still be there
/// tomorrow: not in a folder that is read only, and not where a mail
/// program or the system puts what it later throws away.
pub fn keeps(folder: &Path) -> bool {
    let folder = real(folder);
    let passing = ["INetCache", "Content.Outlook", "Temporary Internet Files"];
    let passes = folder.starts_with(real(std::env::temp_dir()))
        || (folder.components()).any(|c| {
            passing
                .iter()
                .any(|p| c.as_os_str().eq_ignore_ascii_case(p))
        });
    !passes && writable(&folder)
}

fn writable(folder: &Path) -> bool {
    match new_beside(&folder.join("try")) {
        Ok((part, file)) => {
            drop(file);
            fs::remove_file(part).ok();
            true
        }
        Err(_) => false,
    }
}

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
    let part = match new_beside(path) {
        Ok((part, file)) => fill(part, file, data, old.as_ref())?,
        // The file may be written but its folder may not.
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied && old.is_some() => {
            return fs::write(path, data);
        }
        Err(e) => return Err(e),
    };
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

/// Writes `data` to the new file `part`, which gets the permissions of
/// `like` before anything is in it. A file that failed is taken away.
fn fill(
    part: PathBuf,
    mut file: File,
    data: &[u8],
    like: Option<&Metadata>,
) -> io::Result<PathBuf> {
    let done = match like {
        Some(like) => fs::set_permissions(&part, like.permissions()),
        None => Ok(()),
    }
    .and_then(|()| file.write_all(data))
    .and_then(|()| file.sync_all());
    drop(file);
    match done {
        Ok(()) => Ok(part),
        Err(e) => {
            fs::remove_file(&part).ok();
            Err(e)
        }
    }
}

/// `path`, or `name (2).ext`, `name (3).ext` and so on when it is taken.
pub fn unused(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let text = |s: Option<&std::ffi::OsStr>| {
        s.map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let stem = text(path.file_stem());
    let ext = match text(path.extension()) {
        ext if ext.is_empty() => ext,
        ext => format!(".{ext}"),
    };
    (2..)
        .map(|n| path.with_file_name(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .unwrap_or_else(|| path.to_path_buf())
}

/// Where [`back_up`] keeps the old version of `path`: beside it, with a
/// name that says whose copy it is, so that it takes no other file's place.
pub fn backup_path(path: &Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    path.with_file_name(format!("{stem} (Hypercube backup){ext}"))
}

/// Keeps `path` as it is now in a copy beside it, before it is changed for
/// the first time. The copy replaces the one of an earlier day. Gives the
/// copy's place, or `None` when there is no file at `path` any more.
pub fn back_up(path: &Path) -> io::Result<Option<PathBuf>> {
    keep(path, backup_path)
}

/// The same for a file that lost something on opening: every copy of it
/// stays, as the file itself no longer holds what was lost.
pub fn back_up_for_good(path: &Path) -> io::Result<Option<PathBuf>> {
    keep(path, |real| {
        let first = backup_path(real);
        (1..)
            .map(|n| match n {
                1 => first.clone(),
                n => backup_path(&real.with_file_name(format!(
                    "{} {n}{}",
                    real.file_stem().unwrap_or_default().to_string_lossy(),
                    real.extension()
                        .map(|e| format!(".{}", e.to_string_lossy()))
                        .unwrap_or_default()
                ))),
            })
            .find(|p| !p.exists())
            .unwrap_or(first)
    })
}

fn keep(path: &Path, place: impl Fn(&Path) -> PathBuf) -> io::Result<Option<PathBuf>> {
    let real = match fs::canonicalize(path) {
        Ok(real) => real,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let copy = place(&real);
    let data = fs::read(&real)?;
    let like = fs::metadata(&real)?;
    let (part, file) = new_beside(&copy)?;
    let part = fill(part, file, &data, Some(&like))?;
    if let Err(e) = fs::rename(&part, &copy) {
        fs::remove_file(&part).ok();
        return Err(e);
    }
    Ok(Some(copy))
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

    #[test]
    fn the_old_version_is_kept_beside_the_file() {
        let dir = folder("backup");
        let file = dir.join("labs.xlsx");
        assert_eq!(back_up(&file).unwrap(), None);
        fs::write(&file, "one").unwrap();
        let copy = back_up(&file).unwrap().unwrap();
        assert!(copy.ends_with("labs (Hypercube backup).xlsx"));
        write(&file, "two").unwrap();
        assert_eq!(fs::read(&copy).unwrap(), b"one");
        // The next day's copy takes its place.
        assert_eq!(back_up(&file).unwrap().unwrap(), copy);
        assert_eq!(fs::read(&copy).unwrap(), b"two");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        // A damaged file's copy takes nobody's place.
        let good = back_up_for_good(&file).unwrap().unwrap();
        assert!(good.ends_with("labs 2 (Hypercube backup).xlsx"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_private_files_backup_is_private_too() {
        use std::os::unix::fs::PermissionsExt;
        let dir = folder("private");
        let file = dir.join("a.docx");
        fs::write(&file, "x").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        let copy = back_up(&file).unwrap().unwrap();
        assert_eq!(
            fs::metadata(copy).unwrap().permissions().mode() & 0o777,
            0o600
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn windows_paths_look_the_way_people_write_them() {
        let is = |long: &str, want: &str| {
            assert_eq!(plain(Path::new(long)), Path::new(want), "{long}");
        };
        is(r"\\?\C:\Users\Mona\a.pdf", r"C:\Users\Mona\a.pdf");
        is(r"\\?\UNC\ward\files\تقرير.docx", r"\\ward\files\تقرير.docx");
        is(r"C:\a.pdf", r"C:\a.pdf");
        is("/home/a.pdf", "/home/a.pdf");
        // These mean something else, or nothing, without it.
        for keep in [
            r"\\?\C:\nul.txt",
            r"\\?\C:\a\com1",
            r"\\?\C:\dots.",
            r"\\?\Volume{1}\a",
        ] {
            is(keep, keep);
        }
        let long = format!(r"\\?\C:\{}\a.pdf", "x".repeat(250));
        is(&long, &long);
    }

    #[test]
    fn results_do_not_go_where_they_get_lost() {
        let mail = Path::new("/home/a/INetCache/Content.Outlook/X1");
        assert!(!keeps(mail) && !keeps(&std::env::temp_dir()));
        assert!(!keeps(Path::new("/no/such/folder")));
        assert!(keeps(Path::new(env!("CARGO_MANIFEST_DIR"))));
        assert!(writable(&std::env::temp_dir()));
    }

    #[test]
    fn a_file_has_one_path() {
        let dir = std::env::temp_dir().join(format!("hc-real-{}", std::process::id()));
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("a.txt"), "a").unwrap();
        let round = dir.join("sub").join("..").join("a.txt");
        assert_eq!(real(&round), real(dir.join("a.txt")));
        assert!(!real(&round).to_string_lossy().contains("?"));
        let missing = dir.join("none.txt");
        assert_eq!(real(&missing), missing);
        fs::remove_dir_all(&dir).ok();
    }
}
