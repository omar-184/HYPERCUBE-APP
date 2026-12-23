//! `hypercube`, the desktop program: the app in `lib.rs`, started with the
//! program's arguments.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    // started only to put a downloaded update in place
    if let Some(code) = hc_platform::update::finish_if_asked() {
        return code;
    }
    // started by the `hc` beside this program (hc-start) to run a command
    #[cfg(not(target_os = "android"))]
    {
        let mut words = std::env::args_os().skip(1);
        if words.next().is_some_and(|w| w == "--hc") {
            hc_platform::console::join();
            return hc_cli::main(words.map(|w| w.to_string_lossy().into_owned()));
        }
    }
    // before any thread starts: keeps ONNX Runtime from reporting usage
    hc_ocr::offline();
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    match hc_app::run(args, dirs::config_dir()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}
