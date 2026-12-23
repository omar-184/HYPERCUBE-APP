//! `hc settings`: the choices of the app's Settings menu, read from and
//! written to the same settings file.

use std::path::Path;

use hc_ui::settings::{CHOICES, Settings, file_in};

/// `hc settings [NAME [VALUE]]` on the app's own settings file.
pub fn run(args: &[String]) -> Result<String, String> {
    let dir = dirs::config_dir().ok_or("this system has no settings folder\n")?;
    let file = file_in(&dir);
    if args.len() > 1 {
        closed(&file)?;
    }
    run_on(&file, args)
}

/// The open app keeps its settings itself, and would write them over a
/// change made beside it.
pub fn closed(file: &Path) -> Result<(), String> {
    match file.parent() {
        Some(folder) if hc_platform::single::is_open(folder) => {
            Err("Hypercube is open: close it first, or change this in its Settings menu\n".into())
        }
        _ => Ok(()),
    }
}

fn run_on(file: &Path, args: &[String]) -> Result<String, String> {
    let mut settings = Settings::load(file);
    let line = |s: &Settings, name: &str| format!("{name:<9} {}\n", s.get(name).unwrap_or("?"));
    match args {
        [] => Ok(CHOICES.iter().map(|(n, _)| line(&settings, n)).collect()),
        [name] if settings.get(name).is_some() => Ok(line(&settings, name)),
        [name, value] if settings.set(name, value) => {
            settings
                .save(file)
                .map_err(|e| format!("{}: {e}\n", file.display()))?;
            Ok(line(&settings, name))
        }
        _ => {
            let mut usage = String::from("usage: hc settings [NAME [VALUE]]\n");
            for (name, values) in CHOICES {
                let values = match values {
                    [] => "WORDS".to_string(),
                    _ => values.join("|"),
                };
                usage.push_str(&format!("  {name:<9} {values}\n"));
            }
            Err(usage)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_and_changes_settings_and_keeps_recent_files() {
        let dir = std::env::temp_dir().join(format!("hc-cli-settings-{}", std::process::id()));
        let file = file_in(&dir);
        let hc = |list: &[&str]| {
            let args: Vec<String> = list.iter().map(|s| s.to_string()).collect();
            run_on(&file, &args)
        };
        assert_eq!(
            hc(&[]).unwrap(),
            "theme     system\nlanguage  system\ndates     system\nname      \nupdates   on\nzotero    off\nlanguages off\noutside   off\n"
        );
        let mut s = Settings::default();
        s.opened(Path::new("تقرير.pdf"));
        s.save(&file).unwrap();

        assert_eq!(hc(&["language", "ar"]).unwrap(), "language  ar\n");
        assert_eq!(hc(&["language", "system"]).unwrap(), "language  system\n");
        assert_eq!(hc(&["language", "ar"]).unwrap(), "language  ar\n");
        assert_eq!(
            hc(&["dates", "month-first"]).unwrap(),
            "dates     month-first\n"
        );
        assert_eq!(hc(&["name", "د. عمر"]).unwrap(), "name      د. عمر\n");
        assert_eq!(hc(&["updates", "off"]).unwrap(), "updates   off\n");
        assert_eq!(hc(&["updates"]).unwrap(), "updates   off\n");
        assert_eq!(hc(&["zotero", "on"]).unwrap(), "zotero    on\n");
        assert_eq!(hc(&["languages", "on"]).unwrap(), "languages on\n");
        assert_eq!(hc(&["outside", "on"]).unwrap(), "outside   on\n");
        assert_eq!(hc(&["outside", "off"]).unwrap(), "outside   off\n");
        let saved = Settings::load(&file);
        assert!(saved.zotero && saved.languages && !saved.outside);
        assert!(!saved.check_updates && saved.language == Some(hc_ui::Language::Arabic));
        assert_eq!(saved.recent, s.recent);

        for wrong in [&["theme", "purple"][..], &["font"], &["theme", "dark", "x"]] {
            assert!(hc(wrong).unwrap_err().starts_with("usage: hc settings"));
        }
        assert_eq!(Settings::load(&file), saved);

        // Nothing is changed beside the open app.
        let folder = file.parent().unwrap();
        assert!(closed(&file).is_ok());
        let hc_platform::single::Start::First(door) = hc_platform::single::start(folder, &[])
        else {
            panic!("no app is open yet");
        };
        assert!(closed(&file).unwrap_err().contains("close it first"));
        drop(door);
        std::fs::remove_dir_all(&dir).ok();
    }
}
