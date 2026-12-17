//! Thin per-system glue: camera on Android and iOS, screenshots on
//! desktop, share sheets and file pickers. All image maths stays in
//! `hc-imaging`.
//!
//! `unsafe` is allowed in one place only, the Windows part of [`print`]:
//! the print dialog and the printer's drawing surface exist only as Win32
//! functions, which are `unsafe` to call. See that module's notes.

use hc_core::{ComponentInfo, Readiness};

pub mod print;
pub mod screenshot;

/// This component's description, shown by `hc doctor`.
pub fn info() -> ComponentInfo {
    ComponentInfo {
        name: "hc-platform",
        purpose: "camera, screenshots, sharing and file access per system",
        phase: 4,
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
