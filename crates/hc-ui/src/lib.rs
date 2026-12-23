//! Interface state shared by every screen, kept free of drawing code so it
//! can be tested without a window: which edge bars show, zoom steps, the
//! settings file, recent files and the catalogue of tools. The Slint
//! interface that draws it lives in `hc-app`.

use hc_core::{ComponentInfo, Readiness};

pub mod arrange;
pub mod bars;
pub mod checks;
pub mod counted;
pub mod form;
pub mod grid;
pub mod leftovers;
pub mod links;
pub mod marks;
pub mod outside;
pub mod pages;
pub mod place;
pub mod recovery;
pub mod scan;
pub mod settings;
pub mod stage;
pub mod tabs;
pub mod tool_words;
pub mod tools;
pub mod undo;
pub mod zoom;

/// This component's description, shown by `hc doctor`.
pub fn info() -> ComponentInfo {
    ComponentInfo {
        name: "hc-ui",
        purpose: "interface state, settings, recent files and the tool catalogue",
        readiness: Readiness::Beta,
    }
}

/// Interface language. Text runs right to left in Arabic, and every row,
/// panel and chevron mirrors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Language {
    /// English, left to right.
    #[default]
    English,
    /// Arabic, right to left.
    Arabic,
}

impl Language {
    /// The language's code, as used for translations and the settings file.
    pub fn code(self) -> &'static str {
        match self {
            Language::English => "en",
            Language::Arabic => "ar",
        }
    }

    /// Reads a code written by [`Language::code`].
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "en" => Some(Language::English),
            "ar" => Some(Language::Arabic),
            _ => None,
        }
    }

    /// Whether text and layout run right to left.
    pub fn is_rtl(self) -> bool {
        self == Language::Arabic
    }
}

/// Light or dark appearance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    /// Grey ground, white groups.
    #[default]
    Light,
    /// Black ground, dark grey groups.
    Dark,
}

impl Theme {
    /// The theme's name in the settings file.
    pub fn code(self) -> &'static str {
        match self {
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }

    /// Reads a name written by [`Theme::code`].
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "light" => Some(Theme::Light),
            "dark" => Some(Theme::Dark),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_names_this_crate() {
        assert_eq!(super::info().name, env!("CARGO_PKG_NAME"));
    }

    #[test]
    fn codes_round_trip() {
        for l in [Language::English, Language::Arabic] {
            assert_eq!(Language::from_code(l.code()), Some(l));
        }
        for t in [Theme::Light, Theme::Dark] {
            assert_eq!(Theme::from_code(t.code()), Some(t));
        }
        assert!(Language::Arabic.is_rtl() && !Language::English.is_rtl());
        assert_eq!(Language::from_code("fr"), None);
    }
}
