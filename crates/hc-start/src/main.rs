//! The `hc` command of a download.
//!
//! The app holds every engine, and so would `hc`: the download would carry
//! them twice. So the `hc` that people get is this small program, which
//! starts the app beside it with `--hc` and the same words. The app then
//! runs the command without a window, and its answer, its messages and its
//! exit code are those of `hc`. (`cargo run --bin hc` runs the whole command
//! line in one program instead.)

use std::io::IsTerminal;
use std::path::Path;
use std::process::{Command, ExitCode};

const APP: &str = if cfg!(windows) {
    "hypercube.exe"
} else {
    "hypercube"
};

fn main() -> ExitCode {
    let app = std::env::current_exe()
        .and_then(|me| me.canonicalize())
        .ok()
        .as_deref()
        .and_then(Path::parent)
        .map(|folder| folder.join(APP));
    let Some(app) = app else {
        eprintln!("hc: cannot tell which folder it is in");
        return ExitCode::from(2);
    };
    let mut command = Command::new(&app);
    command.arg("--hc").args(std::env::args_os().skip(1));
    // hc_platform::console reads this on Windows.
    let streams = [
        ("in", std::io::stdin().is_terminal()),
        ("out", std::io::stdout().is_terminal()),
        ("err", std::io::stderr().is_terminal()),
    ];
    let shown: Vec<&str> = streams.iter().filter(|s| s.1).map(|s| s.0).collect();
    command.env("HC_TEXT_WINDOW", shown.join(" "));
    run(command).unwrap_or_else(|e| {
        eprintln!("hc: cannot start {}: {e}", app.display());
        ExitCode::from(2)
    })
}

/// The app takes this program's place.
#[cfg(unix)]
fn run(mut command: Command) -> std::io::Result<ExitCode> {
    use std::os::unix::process::CommandExt;
    Err(command.exec())
}

#[cfg(not(unix))]
fn run(mut command: Command) -> std::io::Result<ExitCode> {
    let code = command.status()?.code().unwrap_or(2);
    Ok(ExitCode::from(u8::try_from(code).unwrap_or(2)))
}
