//! Showing a file in the system's file manager.

use std::io;
use std::path::Path;
use std::process::Command;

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
