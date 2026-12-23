//! `hc` for development: the commands in `lib.rs`, in one program.

use std::process::ExitCode;

fn main() -> ExitCode {
    hc_cli::main(std::env::args().skip(1))
}
