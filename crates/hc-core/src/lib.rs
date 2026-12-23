//! Shared types used by every Hypercube crate.
//!
//! This crate has no dependencies and no interface code. It holds what the
//! document crates (`hc-pdf`, `hc-ocr`, `hc-imaging`, `hc-office`) need in
//! common: how a long job reports progress, how it is cancelled, and how a
//! component describes its own readiness.

pub mod claim;
pub mod digits;
pub mod files;
pub mod flow;
pub mod job;
pub mod raw;

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The app's version, taken from the workspace manifest.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// How far a component has come along the roadmap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readiness {
    /// Only the crate skeleton exists.
    Planned,
    /// A Phase 0 spike is evaluating engines for this component.
    Spike,
    /// Partly built and usable in the beta, with tests.
    Beta,
    /// Usable, with tests.
    Ready,
}

impl fmt::Display for Readiness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Readiness::Planned => "planned",
            Readiness::Spike => "spike",
            Readiness::Beta => "beta",
            Readiness::Ready => "ready",
        })
    }
}

/// A short, honest description of one component, shown by `hc doctor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentInfo {
    /// Crate name, for example `hc-pdf`.
    pub name: &'static str,
    /// What the component is for, in one line.
    pub purpose: &'static str,
    /// The roadmap phase that delivers it.
    pub phase: u8,
    /// Where it stands today.
    pub readiness: Readiness,
}

/// The core's own description.
pub fn info() -> ComponentInfo {
    ComponentInfo {
        name: "hc-core",
        purpose: "jobs, progress, cancellation, component status",
        phase: 0,
        readiness: Readiness::Ready,
    }
}

/// Progress of a long job, such as OCR over a 200-page scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// Units finished so far (pages, files, ...).
    pub done: u64,
    /// Total units, when known.
    pub total: Option<u64>,
}

impl Progress {
    /// Fraction finished between 0.0 and 1.0, when the total is known and not zero.
    pub fn fraction(&self) -> Option<f64> {
        match self.total {
            Some(0) | None => None,
            Some(total) => Some((self.done.min(total)) as f64 / total as f64),
        }
    }
}

/// A cheap, cloneable flag that asks a running job to stop.
///
/// Jobs check it between units of work (for example between pages) and
/// return [`Error::Cancelled`] when it is set.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    /// A token that is not cancelled.
    pub fn new() -> Self {
        Self::default()
    }

    /// Ask every holder of this token to stop.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether [`cancel`](Self::cancel) has been called.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    /// Return `Err(Error::Cancelled)` if cancelled, so jobs can use `?`.
    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }
}

/// Errors shared by all Hypercube crates.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The user cancelled the job.
    Cancelled,
    /// The feature is on the roadmap but not built yet.
    NotYetAvailable(&'static str),
    /// A file could not be read or written.
    Io(std::io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Cancelled => f.write_str("cancelled"),
            Error::NotYetAvailable(what) => write!(f, "{what} is not available yet"),
            Error::Io(err) => write!(f, "file error: {err}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Self {
        Error::Io(err)
    }
}

/// Result type used across Hypercube crates.
pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_fraction() {
        assert_eq!(
            Progress {
                done: 3,
                total: Some(4)
            }
            .fraction(),
            Some(0.75)
        );
        assert_eq!(
            Progress {
                done: 5,
                total: Some(4)
            }
            .fraction(),
            Some(1.0)
        );
        assert_eq!(
            Progress {
                done: 1,
                total: Some(0)
            }
            .fraction(),
            None
        );
        assert_eq!(
            Progress {
                done: 1,
                total: None
            }
            .fraction(),
            None
        );
    }

    #[test]
    fn cancel_token_is_shared_between_clones() {
        let token = CancelToken::new();
        let worker = token.clone();
        assert!(worker.check().is_ok());
        token.cancel();
        assert!(matches!(worker.check(), Err(Error::Cancelled)));
    }

    #[test]
    fn errors_read_plainly() {
        assert_eq!(
            Error::NotYetAvailable("OCR").to_string(),
            "OCR is not available yet"
        );
    }
}
