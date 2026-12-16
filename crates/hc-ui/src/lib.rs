//! The Hypercube interface. Slint is evaluated in the Phase 0 UI spike
//! (Arabic right-to-left, 200-page scrolling on a 4 GB laptop and a low-end
//! Android phone) before it is added; egui is the fallback.

use hc_core::{ComponentInfo, Readiness};

/// This component's description, shown by `hc doctor`.
pub fn info() -> ComponentInfo {
    ComponentInfo {
        name: "hc-ui",
        purpose: "the adaptive Slint interface for phone, tablet and desktop",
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
