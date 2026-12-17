//! Office documents: view first, then edit, and convert to and from PDF.

pub mod markdown;

use hc_core::{ComponentInfo, Readiness};

/// This component's description, shown by `hc doctor`.
pub fn info() -> ComponentInfo {
    ComponentInfo {
        name: "hc-office",
        purpose: "read, write and convert Word, Excel and PowerPoint files",
        phase: 6,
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
