//! Thin per-system glue: camera on Android and iOS, screenshots on
//! desktop, share sheets and file pickers. All image maths stays in
//! `hc-imaging`.
//!
//! The webcam ([`camera`]) and scanners ([`scanner`]) use Windows' own
//! services through their safe calls, so they need no `unsafe`.
//!
//! `unsafe` is allowed in two places only, the Windows parts of [`print`]
//! and [`update`]: the print dialog, the printer's drawing surface and
//! Windows' web client (WinHTTP) exist only as Win32 functions, which are
//! `unsafe` to call. See those modules' notes.

use hc_core::{ComponentInfo, Readiness};

pub mod camera;
pub mod print;
pub mod scanner;
pub mod screenshot;
pub mod update;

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
