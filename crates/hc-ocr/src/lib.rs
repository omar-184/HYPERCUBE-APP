//! OCR for English and Arabic: OCRia-nano-1 (ONNX, CPU only) behind the
//! [`Recognizer`] trait, a page model with headings, paragraphs and tables
//! in reading order, and the number checks.
//!
//! This crate holds no interface code and never downloads anything: the
//! models ship with the app (see [`Models::find`]).
//!
//! # Why this crate allows one `unsafe` block
//!
//! The workspace denies `unsafe`. This crate has a single exception: before
//! ONNX Runtime loads, [`ocria`] sets `ORT_DISABLE_TELEMETRY=1` in the
//! process environment so the runtime never tries to send usage data (the
//! app must stay offline). `std::env::set_var` is `unsafe` since Rust 2024
//! because other threads may read the environment at the same time. The
//! programs call [`offline`] first thing in `main`, before any thread
//! starts, and the engine calls it again (a no-op) before loading.

mod engine;
pub mod export;
pub mod handwriting;
pub mod layout;
pub mod numbers;
pub mod ocria;
pub mod source;

pub use engine::{Line, Models, OcrError, Ocria, RUNTIME_FILE, Recognizer, Word};
pub use layout::{Cell, Page, PageBlock, Table};
pub use numbers::{Flag, Number, numbers};
pub use source::{PageResult, Picture};

use hc_core::{ComponentInfo, Readiness};

/// Turn ONNX Runtime's usage reporting off for this process. Call it first
/// thing in `main`, before any thread starts.
pub fn offline() {
    ocria::telemetry_off();
}

/// Read one RGB picture into a [`Page`].
pub fn read_picture(
    rec: &dyn Recognizer,
    rgb: &[u8],
    width: u32,
    height: u32,
) -> Result<Page, OcrError> {
    let lines = rec.read(rgb, width, height)?;
    Ok(Page::build(lines, width as f32, height as f32))
}

/// This component's description, shown by `hc doctor`.
pub fn info() -> ComponentInfo {
    ComponentInfo {
        name: "hc-ocr",
        purpose: "OCR for English and Arabic with layout, tables and number checks",
        phase: 3,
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
