//! `hc settings`: the choices of the app's Settings menu, read from and
//! written to the same settings file.

use std::path::Path;

use hc_ui::settings::{CHOICES, Settings, file_in};

/// `hc settings [NAME [VALUE]]` on the app's own settings file.
pub fn run(args: &[String]) -> Result<String, String> {
    let dir = dirs::config_dir().ok_or("this system has no settings folder\n")?;
    run_on(&file_in(&dir), args)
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
                usage.push_str(&format!("  {name:<9} {}\n", values.join("|")));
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
            "theme     light\nlanguage  en\nupdates   on\nzotero    off\nlanguages off\noutside   off\n"
        );
        let mut s = Settings::default();
        s.opened(Path::new("تقرير.pdf"));
        s.save(&file).unwrap();

        assert_eq!(hc(&["language", "ar"]).unwrap(), "language  ar\n");
        assert_eq!(hc(&["updates", "off"]).unwrap(), "updates   off\n");
        assert_eq!(hc(&["updates"]).unwrap(), "updates   off\n");
        assert_eq!(hc(&["zotero", "on"]).unwrap(), "zotero    on\n");
        assert_eq!(hc(&["languages", "on"]).unwrap(), "languages on\n");
        assert_eq!(hc(&["outside", "on"]).unwrap(), "outside   on\n");
        assert_eq!(hc(&["outside", "off"]).unwrap(), "outside   off\n");
        let saved = Settings::load(&file);
        assert!(saved.zotero && saved.languages && !saved.outside);
        assert!(!saved.check_updates && saved.language.is_rtl());
        assert_eq!(saved.recent, s.recent);

        for wrong in [&["theme", "purple"][..], &["font"], &["theme", "dark", "x"]] {
            assert!(hc(wrong).unwrap_err().starts_with("usage: hc settings"));
        }
        assert_eq!(Settings::load(&file), saved);
        std::fs::remove_dir_all(&dir).ok();
    }
}
