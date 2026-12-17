//! `hypercube`, the desktop program: the app in `lib.rs`, started with the
//! program's arguments.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::PathBuf;

fn main() -> Result<(), slint::PlatformError> {
    // before any thread starts: keeps ONNX Runtime from reporting usage
    hc_ocr::offline();
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    hc_app::run(args, dirs::config_dir())
}
