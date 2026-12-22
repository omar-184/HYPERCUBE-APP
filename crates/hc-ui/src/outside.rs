//! Where a program outside finds the running app: a small file in the
//! app's folder with a port on this computer and a secret made anew each
//! time. Only the person's own programs can read it, and it is there only
//! while outside control is on.

use std::io::Write;
use std::path::{Path, PathBuf};

/// The port the app listens on and the secret that a program says first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Door {
    /// The port, on 127.0.0.1.
    pub port: u16,
    /// The secret.
    pub secret: String,
}

fn file(app: &Path) -> PathBuf {
    app.join("outside-control.txt")
}

impl Door {
    /// Writes the file, for this user's programs only.
    pub fn open(&self, app: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(app)?;
        Self::close(app);
        let mut how = std::fs::OpenOptions::new();
        how.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut how, 0o600);
        how.open(file(app))?
            .write_all(format!("{}\n{}\n", self.port, self.secret).as_bytes())
    }

    /// Reads the file; None when outside control is off.
    pub fn find(app: &Path) -> Option<Door> {
        let text = std::fs::read_to_string(file(app)).ok()?;
        let mut lines = text.lines();
        Some(Door {
            port: lines.next()?.parse().ok()?,
            secret: lines.next().filter(|s| !s.is_empty())?.into(),
        })
    }

    /// Takes the file away.
    pub fn close(app: &Path) {
        std::fs::remove_file(file(app)).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_found_while_open_only() {
        let app = std::env::temp_dir().join(format!("hc-door-{}", std::process::id()));
        assert_eq!(Door::find(&app), None);
        let door = Door {
            port: 4321,
            secret: "abc".into(),
        };
        door.open(&app).unwrap();
        door.open(&app).unwrap();
        assert_eq!(Door::find(&app), Some(door));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(file(&app)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        Door::close(&app);
        assert_eq!(Door::find(&app), None);
        std::fs::remove_dir_all(&app).unwrap();
    }
}
