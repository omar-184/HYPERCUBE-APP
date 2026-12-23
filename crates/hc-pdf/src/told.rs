//! What went wrong, in words for people. The engines name their errors for
//! programmers ("PdfiumLibraryInternalError(FormatError)"); those names go
//! to the log ([`hc_core::raw`]) and a plain sentence takes their place.

use std::error::Error;

use pdfium_render::prelude::{PdfiumError, PdfiumInternalError};

use crate::PdfError;

pub(crate) const DAMAGED: &str = "it is damaged, or it is not a PDF";
const PASSWORD: &str = "it needs a password, or the password is wrong";
const LOCKED: &str = "it is locked in a way Hypercube cannot open";
const PAGE: &str = "one of its pages is damaged";
const STEP: &str = "part of this file could not be handled; it may be damaged";

/// An error while a file was being opened.
pub(crate) fn opening(e: impl Into<Box<dyn Error>>) -> PdfError {
    PdfError::Open(words(e.into(), DAMAGED))
}

/// An error while pages were being drawn, changed or written.
pub(crate) fn working(e: impl Into<Box<dyn Error>>) -> PdfError {
    PdfError::Render(words(e.into(), STEP))
}

/// The plain sentence for an error, or `other` when none fits.
fn words(e: Box<dyn Error>, other: &str) -> String {
    let told = if let Some(e) = e.downcast_ref::<PdfiumError>() {
        match e {
            PdfiumError::IoError(e) => return e.to_string(),
            PdfiumError::PdfiumLibraryInternalError(e) => match e {
                PdfiumInternalError::PasswordError => PASSWORD,
                PdfiumInternalError::SecurityError => LOCKED,
                PdfiumInternalError::PageError => PAGE,
                PdfiumInternalError::FormatError => DAMAGED,
                PdfiumInternalError::FileError | PdfiumInternalError::Unknown => other,
            },
            _ => other,
        }
    } else if let Some(e) = e.downcast_ref::<lopdf::Error>() {
        match e {
            lopdf::Error::IO(e) => return e.to_string(),
            lopdf::Error::InvalidPassword | lopdf::Error::Decryption(_) => PASSWORD,
            lopdf::Error::UnsupportedSecurityHandler(_) => LOCKED,
            _ => other,
        }
    } else {
        // Our own sentences, and what the system says about files.
        return e.to_string();
    };
    hc_core::raw::note(&format!("{e:?}"));
    told.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_engine_name_reaches_people() {
        for (e, said) in [
            (PdfiumInternalError::FormatError, DAMAGED),
            (PdfiumInternalError::PasswordError, PASSWORD),
            (PdfiumInternalError::Unknown, DAMAGED),
        ] {
            let told = opening(PdfiumError::PdfiumLibraryInternalError(e)).to_string();
            assert_eq!(told, format!("the file could not be opened: {said}"));
        }
        let told = working(PdfiumError::PageObjectNotCopyable).to_string();
        assert_eq!(told, STEP);
        let told = working(lopdf::Error::DictKey("Kids".into())).to_string();
        assert_eq!(told, STEP);
        let gone = std::io::Error::from(std::io::ErrorKind::NotFound);
        let words = gone.to_string();
        assert!(
            opening(PdfiumError::IoError(gone))
                .to_string()
                .ends_with(&words)
        );
    }
}
