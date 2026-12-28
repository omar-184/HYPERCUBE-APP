//! Office documents and Markdown: read, edit, and convert to and from PDF.
//! Markdown, Word, Excel, CSV and PowerPoint are read and edited.

pub mod author;
pub mod book;
pub mod convert;
pub mod damage;
pub mod deck;
pub mod docx;
pub mod fonts;
pub mod kinds;
pub mod languages;
pub mod legacy;
pub mod markdown;
pub mod models;
pub mod new;
pub mod outside;
pub mod package;
mod query;
pub mod steps;
pub mod svg;
pub mod tools;
pub mod word;

use std::fmt;

/// What went wrong reading or writing an office file, in plain words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficeError(pub String);

impl fmt::Display for OfficeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for OfficeError {}

/// Result type of this crate.
pub type Result<T> = std::result::Result<T, OfficeError>;

const NEEDS_PASSWORD: &str = "This file has a password.";
const WRONG_PASSWORD: &str = "That is not the file's password.";

/// Whether a file did not open because its password is missing or, with
/// `Some(true)`, because the one given is wrong. None for other errors.
pub fn asks_password(error: &OfficeError) -> Option<bool> {
    match error.0.as_str() {
        NEEDS_PASSWORD => Some(false),
        WRONG_PASSWORD => Some(true),
        _ => None,
    }
}

/// A file that could not be read, from what its engine said. The engines
/// speak of zip archives and streams; people are told what it means, and
/// the engine's words go to the log.
fn unreadable(engine: &str) -> OfficeError {
    const RAW: [&str; 7] = [
        "zip",
        "compound file",
        "EOCD",
        "XML",
        "xml",
        "DeckCraft",
        "not an RTF",
    ];
    if RAW.iter().any(|r| engine.contains(r)) {
        // Which kind of trouble, never the file's name.
        let what = engine.rsplit(": ").next().unwrap_or_default();
        hc_core::raw::note(what);
        return OfficeError(DAMAGED.into());
    }
    OfficeError(engine.into())
}

const DAMAGED: &str = "The file is damaged, or it is of another kind than its name says.";

use hc_core::{ComponentInfo, Readiness};

/// This component's description, shown by `hc doctor`.
pub fn info() -> ComponentInfo {
    ComponentInfo {
        name: "hc-office",
        purpose: "Markdown, Word, Excel, CSV and PowerPoint: read, edit, convert",
        readiness: Readiness::Beta,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn info_names_this_crate() {
        assert_eq!(super::info().name, env!("CARGO_PKG_NAME"));
    }
}
