//! `hc`: the Hypercube command line.
//!
//! Every tool in the app will also be a command here (`hc merge`, `hc ocr`,
//! ...), so each feature can be tested and run in batches without the
//! interface. For now it reports the version and the state of each component.

use std::process::ExitCode;

use hc_core::ComponentInfo;

const HELP: &str = "\
hc - Hypercube command line

Usage:
  hc doctor      Show this build and the state of each component
  hc --version   Print the version
  hc --help      Print this help
";

fn components() -> Vec<ComponentInfo> {
    vec![
        hc_core::info(),
        hc_pdf::info(),
        hc_ocr::info(),
        hc_imaging::info(),
        hc_office::info(),
        hc_ui::info(),
        hc_platform::info(),
    ]
}

fn doctor() -> String {
    let mut out = format!(
        "Hypercube {} on {} ({})\n\n",
        hc_core::VERSION,
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    out.push_str(&format!(
        "{:<12} {:<8} {:<6} {}\n",
        "component", "state", "phase", "purpose"
    ));
    for c in components() {
        out.push_str(&format!(
            "{:<12} {:<8} {:<6} {}\n",
            c.name,
            c.readiness.to_string(),
            c.phase,
            c.purpose
        ));
    }
    out
}

fn run(args: &[String]) -> Result<String, String> {
    match args.first().map(String::as_str) {
        None | Some("-h" | "--help" | "help") => Ok(HELP.to_string()),
        Some("-V" | "--version") => Ok(format!("hc {}\n", hc_core::VERSION)),
        Some("doctor") => Ok(doctor()),
        Some(other) => Err(format!("unknown command `{other}`\n\n{HELP}")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(text) => {
            eprint!("{text}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn doctor_lists_every_component_once() {
        let report = run(&args(&["doctor"])).unwrap();
        for c in components() {
            assert_eq!(
                report.matches(&format!("{} ", c.name)).count(),
                1,
                "{}",
                c.name
            );
        }
    }

    #[test]
    fn version_matches_workspace() {
        assert_eq!(
            run(&args(&["--version"])).unwrap(),
            format!("hc {}\n", hc_core::VERSION)
        );
    }

    #[test]
    fn unknown_command_is_an_error() {
        assert!(run(&args(&["frobnicate"])).is_err());
    }
}
