//! PDF engine: rendering, search, page operations, editing and writing.
//!
//! Phase 0 compares PDFium (through `pdfium-render`) with the pure-Rust
//! `hayro`, `lopdf` and `krilla` on the 20-file test set before any of
//! them is added here.

use hc_core::{ComponentInfo, Readiness};

/// This component's description, shown by `hc doctor`.
pub fn info() -> ComponentInfo {
    ComponentInfo {
        name: "hc-pdf",
        purpose: "open, render, search, edit and build PDF files",
        phase: 1,
        readiness: Readiness::Planned,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn info_names_this_crate() {
        assert_eq!(super::info().name, env!("CARGO_PKG_NAME"));
    }
}
