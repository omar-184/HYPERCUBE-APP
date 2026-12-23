//! Showing a file in the system's file manager, and where documents go.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The person's Documents folder, wherever it was moved to.
pub fn documents() -> Option<PathBuf> {
    system::documents()
        .or_else(|| {
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .map(|h| PathBuf::from(h).join("Documents"))
        })
        .filter(|d| d.is_dir())
}

/// OneDrive and people move Documents; only `SHGetKnownFolderPath` knows
/// where to, which the `windows` crate exposes as `unsafe`. The text it
/// gives is copied and then freed, once, the way Windows asks.
#[cfg(windows)]
#[allow(unsafe_code)]
mod system {
    use std::path::PathBuf;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Documents, KF_FLAG_DEFAULT, SHGetKnownFolderPath};

    pub fn documents() -> Option<PathBuf> {
        // SAFETY: the id lives for ever, and no other person is asked for.
        let text = unsafe { SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None) };
        let text = text.ok()?;
        // SAFETY: Windows gave a text that ends in zero; it is ours to free
        // and not used after.
        let path = unsafe {
            let path = text.to_string();
            CoTaskMemFree(Some(text.0.cast_const().cast()));
            path
        };
        path.ok().map(PathBuf::from)
    }
}

/// Linux names the folder in the language of the computer.
#[cfg(not(windows))]
mod system {
    use std::path::PathBuf;

    pub fn documents() -> Option<PathBuf> {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        let list = std::fs::read_to_string(home.join(".config/user-dirs.dirs")).ok()?;
        let line = list
            .lines()
            .find_map(|l| l.trim().strip_prefix("XDG_DOCUMENTS_DIR="))?;
        let place = line.trim_matches('"');
        Some(match place.strip_prefix("$HOME/") {
            Some(rest) => home.join(rest),
            None => PathBuf::from(place),
        })
    }
}

/// Opens the folder of `path` with the file marked, where the system can
/// mark one; opens `path` itself when it is a folder.
pub fn show(path: &Path) -> io::Result<()> {
    if !path.exists() {
        return Err(io::ErrorKind::NotFound.into());
    }
    command(path).spawn().map(|_| ())
}

#[cfg(windows)]
fn command(path: &Path) -> Command {
    use std::os::windows::process::CommandExt;
    let mut cmd = Command::new("explorer");
    if path.is_dir() {
        cmd.arg(path);
    } else {
        // Explorer reads its own command line: the quotes go around the
        // path alone. A Windows path never holds a quote itself.
        cmd.raw_arg(format!("/select,\"{}\"", path.display()));
    }
    cmd
}

#[cfg(target_os = "macos")]
fn command(path: &Path) -> Command {
    let mut cmd = Command::new("open");
    if path.is_file() {
        cmd.arg("-R");
    }
    cmd.arg(path);
    cmd
}

#[cfg(not(any(windows, target_os = "macos")))]
fn command(path: &Path) -> Command {
    let folder = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    let mut cmd = Command::new("xdg-open");
    cmd.arg(folder);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_is_told() {
        assert!(show(Path::new("no such file.pdf")).is_err());
    }

    #[test]
    #[cfg(not(any(windows, target_os = "macos")))]
    fn the_folder_of_a_file_is_opened() {
        let dir = std::env::temp_dir();
        let cmd = command(&dir.join("a.pdf"));
        assert_eq!(cmd.get_args().next(), Some(dir.as_os_str()));
        assert_eq!(command(&dir).get_args().next(), Some(dir.as_os_str()));
    }

    #[test]
    #[cfg(windows)]
    fn a_file_is_marked() {
        let file = std::env::temp_dir().join("hc folder, show.txt");
        std::fs::write(&file, "a").unwrap();
        assert_eq!(command(&file).get_program(), "explorer");
        std::fs::remove_file(&file).ok();
    }
}
