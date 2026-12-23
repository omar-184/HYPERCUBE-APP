//! Office documents and Markdown: read, edit, and convert to and from PDF.
//! Markdown, Word, Excel, CSV and PowerPoint are read and edited.

pub mod book;
pub mod convert;
pub mod damage;
pub mod deck;
pub mod docx;
pub mod kinds;
pub mod languages;
pub mod legacy;
pub mod markdown;
pub mod new;
pub mod outside;
pub mod package;
pub mod steps;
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

use hc_core::{ComponentInfo, Readiness};

/// This component's description, shown by `hc doctor`.
pub fn info() -> ComponentInfo {
    ComponentInfo {
        name: "hc-office",
        purpose: "Markdown, Word, Excel, CSV and PowerPoint: read, edit, convert",
        phase: 6,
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
