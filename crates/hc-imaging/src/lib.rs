//! Image processing in pure Rust: page edge detection, perspective fix,
//! deskew, upside-down detection, clean-up filters and format conversion.
//!
//! These run before OCR, because a 1 degree tilt scrambles tables.

use hc_core::{ComponentInfo, Readiness};

/// This component's description, shown by `hc doctor`.
pub fn info() -> ComponentInfo {
    ComponentInfo {
        name: "hc-imaging",
        purpose: "scan geometry, deskew, rotation, filters and image conversion",
        phase: 3,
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
