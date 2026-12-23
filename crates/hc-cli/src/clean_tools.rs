//! `hc clean`: what "Delete" and "Clear" in the app's Settings menu do.

use std::path::Path;

use hc_ui::leftovers;
use hc_ui::settings::{Settings, file_in};

use crate::settings_tools::closed;

const USAGE: &str = "usage: hc clean recent|temporary\n";

/// `hc clean recent|temporary`.
pub fn run(args: &[String]) -> Result<String, String> {
    let folder = dirs::config_dir().ok_or("this system has no settings folder\n")?;
    let file = file_in(&folder);
    match args {
        [what] if what == "recent" => {
            closed(&file)?;
            recent(&file)
        }
        [what] if what == "temporary" => {
            let mut found = leftovers::find();
            // The open app may be about to install its download.
            if closed(&file).is_ok() {
                found.push(leftovers::updates(dirs::cache_dir()));
            }
            let freed = leftovers::delete(&found);
            Ok(match freed {
                0 => "no temporary files\n".into(),
                n => format!("deleted {:.1} MB\n", n as f64 / f64::from(1 << 20)),
            })
        }
        _ => Err(USAGE.into()),
    }
}

fn recent(file: &Path) -> Result<String, String> {
    let mut settings = Settings::load(file);
    let count = settings.recent.len();
    if count > 0 {
        settings.recent.clear();
        settings
            .save(file)
            .map_err(|e| format!("{}: {e}\n", file.display()))?;
    }
    Ok(format!(
        "{} taken off the list; the files stay where they are\n",
        hc_ui::counted::english(count, "file", "files")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_of_recent_files_is_cleared_and_the_rest_stays() {
        let dir = std::env::temp_dir().join(format!("hc-cli-clean-{}", std::process::id()));
        let file = file_in(&dir);
        let mut s = Settings::default();
        s.set("theme", "dark");
        s.opened(Path::new("تقرير.pdf"));
        s.opened(Path::new("b.pdf"));
        s.save(&file).unwrap();
        assert!(recent(&file).unwrap().starts_with("2 files"));
        let after = Settings::load(&file);
        assert!(after.recent.is_empty());
        assert_eq!(after.get("theme"), Some("dark"));
        assert!(recent(&file).unwrap().starts_with("0 files"));
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(run(&["all".into()]).unwrap_err(), USAGE);
    }
}
