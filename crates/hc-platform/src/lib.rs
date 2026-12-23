//! Thin per-system glue: camera on Android and iOS, screenshots on
//! desktop, share sheets and file pickers. All image maths stays in
//! `hc-imaging`.
//!
//! The webcam ([`camera`]) and scanners ([`scanner`]) use Windows' own
//! services through their safe calls, so they need no `unsafe`.
//!
//! `unsafe` is allowed in six places only, the Windows parts of [`print`],
//! [`update`], [`region`], [`folder`], [`single`] and [`console`]: the print
//! dialog, the printer's drawing surface, Windows' web client (WinHTTP), its
//! regional settings, the place of its Documents folder, named pipes and
//! text windows exist only as Win32 functions, which are `unsafe` to call.
//! See those modules' notes.

use hc_core::{ComponentInfo, Readiness};

pub mod camera;
pub mod console;
pub mod folder;
pub mod print;
pub mod region;
pub mod scanner;
pub mod screenshot;
pub mod single;
pub mod update;

/// This component's description, shown by `hc doctor`.
pub fn info() -> ComponentInfo {
    ComponentInfo {
        name: "hc-platform",
        purpose: "camera, screenshots, sharing and file access per system",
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
