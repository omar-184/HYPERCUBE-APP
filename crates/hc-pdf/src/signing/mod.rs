//! Signing a PDF with a certificate, and telling whether a signed PDF was
//! changed since.
//!
//! A signature covers the file as it is, byte for byte, so signing only adds
//! to the end of a file: what was signed before stays signed. Whether an
//! authority vouches for a certificate is not asked, because that needs the
//! internet: [`Signature::own`] says when nobody but the signer does.

mod asn;
mod cert;
mod check;
mod identity;
mod put;
#[cfg(test)]
mod tests;

pub use check::{Later, Signature, State, signatures};
pub use identity::Identity;
pub use put::{Order, Place, sign};

fn refuse(why: impl Into<String>) -> crate::PdfError {
    crate::PdfError::Invalid(why.into())
}
