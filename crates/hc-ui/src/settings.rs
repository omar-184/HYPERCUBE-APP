//! The settings file: theme, language, dates, the update check and recent files. It is a small text
//! file of `key=value` lines, so it needs no parser crate and survives
//! hand edits; unknown or broken lines are ignored.

use std::path::{Path, PathBuf};

use crate::{Language, Theme};

/// How many recent files are kept.
pub const MAX_RECENT: usize = 10;

/// The choices of the Settings menu, by their names in the settings file,
/// each with the values it takes; `name` takes any words.
pub const CHOICES: [(&str, &[&str]); 8] = [
    ("theme", &["system", "light", "dark"]),
    ("language", &["system", "en", "ar"]),
    ("dates", &["system", "day-first", "month-first"]),
    ("name", &[]),
    ("updates", &["on", "off"]),
    ("zotero", &["on", "off"]),
    ("languages", &["on", "off"]),
    ("outside", &["on", "off"]),
];

/// The longest name kept, in letters.
const LONGEST_NAME: usize = 80;

/// What a choice is called when it follows the computer.
const SYSTEM: &str = "system";

/// Where the settings file is, given the system's settings folder.
pub fn file_in(config_dir: &Path) -> PathBuf {
    config_dir.join("Hypercube").join("settings.txt")
}

/// Saved settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Light or dark; `None` is the same as the system.
    pub theme: Option<Theme>,
    /// English or Arabic; `None` is the same as the system.
    pub language: Option<Language>,
    /// Whether 3/4 is 4 March rather than 3 April; `None` is as the system
    /// writes dates.
    pub month_first: Option<bool>,
    /// The name on comments and changes in Office files; empty until given.
    pub name: String,
    /// Whether the app asks GitHub for a newer version when it opens
    /// (on unless switched off).
    pub check_updates: bool,
    /// Whether Word files may take citations from the Zotero program on
    /// this computer (off until switched on).
    pub zotero: bool,
    /// Whether dictionaries and fonts may be downloaded (off until switched on).
    pub languages: bool,
    /// Whether programs outside may use the open Office file (off until
    /// switched on).
    pub outside: bool,
    /// Whether unknown words in Word files are underlined.
    pub spelling: bool,
    /// The colour under the pages of Word files on screen, by its name;
    /// empty for the file's own.
    pub paper: String,
    /// Most recent first; at most [`MAX_RECENT`].
    pub recent: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: None,
            language: None,
            month_first: None,
            name: String::new(),
            check_updates: true,
            zotero: false,
            languages: false,
            outside: false,
            spelling: false,
            paper: String::new(),
            recent: Vec::new(),
        }
    }
}

impl Settings {
    /// Reads settings from text written by [`Settings::to_text`].
    pub fn from_text(text: &str) -> Self {
        let mut s = Settings::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key.trim() {
                "theme" => s.theme = Theme::from_code(value.trim()),
                "language" => s.language = Language::from_code(value.trim()),
                "dates" => s.month_first = order_from_code(value.trim()),
                "name" => s.name = tidy_name(value),
                "updates" => s.check_updates = value.trim() != "off",
                "zotero" => s.zotero = value.trim() == "on",
                "languages" => s.languages = value.trim() == "on",
                "outside" => s.outside = value.trim() == "on",
                "spelling" => s.spelling = value.trim() == "on",
                "paper" => s.paper = value.trim().to_string(),
                "recent" if s.recent.len() < MAX_RECENT && !value.is_empty() => {
                    // Earlier versions kept Windows' long form.
                    let file = hc_core::files::plain(Path::new(value));
                    if !s.recent.contains(&file) {
                        s.recent.push(file);
                    }
                }
                _ => {}
            }
        }
        s
    }

    /// Writes settings as text.
    pub fn to_text(&self) -> String {
        let mut out = format!(
            "theme={}\nlanguage={}\ndates={}\nname={}\nupdates={}\nzotero={}\nlanguages={}\noutside={}\nspelling={}\npaper={}\n",
            self.theme.map_or(SYSTEM, Theme::code),
            self.language.map_or(SYSTEM, Language::code),
            order_code(self.month_first),
            self.name,
            on_off(self.check_updates),
            on_off(self.zotero),
            on_off(self.languages),
            on_off(self.outside),
            on_off(self.spelling),
            self.paper,
        );
        for p in &self.recent {
            out.push_str(&format!("recent={}\n", p.display()));
        }
        out
    }

    /// The value of one of [`CHOICES`], as the settings file writes it.
    pub fn get(&self, name: &str) -> Option<&str> {
        match name {
            "theme" => Some(self.theme.map_or(SYSTEM, Theme::code)),
            "language" => Some(self.language.map_or(SYSTEM, Language::code)),
            "dates" => Some(order_code(self.month_first)),
            "name" => Some(&self.name),
            "updates" => Some(on_off(self.check_updates)),
            "zotero" => Some(on_off(self.zotero)),
            "languages" => Some(on_off(self.languages)),
            "outside" => Some(on_off(self.outside)),
            _ => None,
        }
    }

    /// Changes one of [`CHOICES`]; false, and no change, when there is no
    /// such name or it does not take the value.
    pub fn set(&mut self, name: &str, value: &str) -> bool {
        match (name, value) {
            ("theme", SYSTEM) => {
                self.theme = None;
                true
            }
            ("theme", _) => Theme::from_code(value)
                .map(|t| self.theme = Some(t))
                .is_some(),
            ("language", SYSTEM) => {
                self.language = None;
                true
            }
            ("language", _) => Language::from_code(value)
                .map(|l| self.language = Some(l))
                .is_some(),
            ("dates", SYSTEM) => {
                self.month_first = None;
                true
            }
            ("dates", _) => order_from_code(value)
                .map(|first| self.month_first = Some(first))
                .is_some(),
            ("name", _) => {
                self.name = tidy_name(value);
                true
            }
            ("updates" | "zotero" | "languages" | "outside", "on" | "off") => {
                let switch = match name {
                    "updates" => &mut self.check_updates,
                    "zotero" => &mut self.zotero,
                    "languages" => &mut self.languages,
                    _ => &mut self.outside,
                };
                *switch = value == "on";
                true
            }
            _ => false,
        }
    }

    /// Reads the settings file; a missing or unreadable file gives defaults.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .map(|t| Self::from_text(&t))
            .unwrap_or_default()
    }

    /// Writes the settings file, making its folder if needed.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        hc_core::files::write(path, self.to_text())
    }

    /// Puts a file at the top of the recent list, once.
    pub fn opened(&mut self, file: &Path) {
        self.recent.retain(|p| p != file);
        self.recent.insert(0, file.to_path_buf());
        self.recent.truncate(MAX_RECENT);
    }
}

/// Where added dictionaries are kept, in the app's own folder: the app and
/// `hc` share them.
pub fn languages_folder(app: &Path) -> PathBuf {
    app.join("languages")
}

/// Where added fonts are kept, in the app's own folder too.
pub fn fonts_folder(app: &Path) -> PathBuf {
    app.join("fonts")
}

/// A name as it is kept: one line, without spaces around it.
pub fn tidy_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let name: String = name.trim().chars().take(LONGEST_NAME).collect();
    name.trim_end().to_string()
}

fn order_code(month_first: Option<bool>) -> &'static str {
    match month_first {
        None => SYSTEM,
        Some(false) => "day-first",
        Some(true) => "month-first",
    }
}

fn order_from_code(code: &str) -> Option<bool> {
    match code {
        "day-first" => Some(false),
        "month-first" => Some(true),
        _ => None,
    }
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_including_arabic_and_spaces_in_paths() {
        let mut s = Settings {
            theme: Some(Theme::Dark),
            language: Some(Language::Arabic),
            month_first: Some(true),
            name: "د. عمر".into(),
            check_updates: false,
            zotero: true,
            languages: true,
            outside: true,
            spelling: true,
            paper: "cream".into(),
            recent: Vec::new(),
        };
        s.opened(Path::new("/home/omar/تقرير الأشعة.pdf"));
        s.opened(Path::new("C:\\Users\\Omar\\Lab results.pdf"));
        assert_eq!(Settings::from_text(&s.to_text()), s);
    }

    #[test]
    fn reopening_moves_a_file_to_the_top_without_duplicates() {
        let mut s = Settings::default();
        for name in ["a.pdf", "b.pdf", "a.pdf"] {
            s.opened(Path::new(name));
        }
        assert_eq!(
            s.recent,
            vec![PathBuf::from("a.pdf"), PathBuf::from("b.pdf")]
        );
    }

    #[test]
    fn keeps_at_most_ten() {
        let mut s = Settings::default();
        for i in 0..15 {
            s.opened(Path::new(&format!("{i}.pdf")));
        }
        assert_eq!(s.recent.len(), MAX_RECENT);
        assert_eq!(s.recent[0], PathBuf::from("14.pdf"));
    }

    #[test]
    fn broken_lines_fall_back_to_defaults() {
        let s = Settings::from_text("theme=purple\nnonsense\nlanguage=ar\nrecent=\n");
        assert_eq!(s.theme, None);
        assert_eq!(s.language, Some(Language::Arabic));
        assert_eq!(s.month_first, None);
        assert!(s.recent.is_empty());
        // what talks to other programs is off unless the file says on
        assert!(!s.zotero && !s.languages && !s.outside);
        // the update check is on unless the file says off
        assert!(s.check_updates);
        assert!(!Settings::from_text("updates=off\n").check_updates);
    }

    #[test]
    fn every_choice_can_be_set_read_back_and_saved() {
        for (name, values) in CHOICES {
            for value in values {
                let mut s = Settings::default();
                assert!(s.set(name, value), "{name}={value}");
                assert_eq!(s.get(name), Some(*value));
                assert_eq!(Settings::from_text(&s.to_text()).get(name), Some(*value));
            }
            if values.is_empty() {
                continue;
            }
            let mut s = Settings::default();
            assert!(!s.set(name, "purple"));
            assert_eq!(s, Settings::default());
        }
        assert!(!Settings::default().set("recent", "x.pdf"));
        assert_eq!(Settings::default().get("recent"), None);
    }

    #[test]
    fn a_choice_made_before_there_was_system_stays() {
        let s = Settings::from_text("theme=light\nlanguage=en\n");
        assert_eq!(s.theme, Some(Theme::Light));
        assert_eq!(s.language, Some(Language::English));
    }

    #[test]
    fn a_name_is_one_short_line() {
        let mut s = Settings::default();
        assert!(s.set("name", "  Dr. Omar\nrecent=x.pdf "));
        assert_eq!(s.name, "Dr. Omar recent=x.pdf");
        assert_eq!(Settings::from_text(&s.to_text()), s);
        assert!(s.set("name", &"ع".repeat(200)));
        assert_eq!(s.name.chars().count(), LONGEST_NAME);
        assert!(s.set("name", " "));
        assert_eq!(s.name, "");
    }

    #[test]
    fn save_and_load_through_a_file() {
        let dir = std::env::temp_dir().join(format!("hc-ui-settings-{}", std::process::id()));
        let path = dir.join("nested").join("settings.txt");
        let mut s = Settings::default();
        s.opened(Path::new("x.pdf"));
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path), s);
        assert_eq!(
            Settings::load(&dir.join("missing.txt")),
            Settings::default()
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
