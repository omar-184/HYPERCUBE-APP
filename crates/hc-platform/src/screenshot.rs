//! Screenshots of the whole screen or of one window, as pictures for the
//! Scan screen and `hc screenshot`. Taken on this computer only; nothing
//! is sent anywhere.

use image::RgbImage;

/// A window that can be captured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowInfo {
    /// Its title bar text.
    pub title: String,
    /// The program it belongs to.
    pub app: String,
}

/// Why a screenshot could not be taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenshotError {
    /// This system has no screenshot support in Hypercube yet.
    NotHere,
    /// No window's title or program matched.
    NoWindow(String),
    /// The system refused or failed.
    Failed(String),
}

impl std::fmt::Display for ScreenshotError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScreenshotError::NotHere => {
                write!(f, "screenshots work on Windows for now")
            }
            ScreenshotError::NoWindow(w) => write!(f, "no open window matches `{w}`"),
            ScreenshotError::Failed(e) => write!(f, "the screenshot failed: {e}"),
        }
    }
}

impl std::error::Error for ScreenshotError {}

/// True where screenshots can be taken.
pub fn available() -> bool {
    cfg!(windows)
}

#[cfg(windows)]
mod system {
    use super::{ScreenshotError, WindowInfo};
    use image::{DynamicImage, RgbImage};
    use xcap::{Monitor, Window};

    fn failed(e: impl std::fmt::Display) -> ScreenshotError {
        ScreenshotError::Failed(e.to_string())
    }

    pub fn screen() -> Result<RgbImage, ScreenshotError> {
        let monitors = Monitor::all().map_err(failed)?;
        let m = monitors
            .iter()
            .find(|m| m.is_primary().unwrap_or(false))
            .or(monitors.first())
            .ok_or_else(|| failed("no screen found"))?;
        let img = m.capture_image().map_err(failed)?;
        Ok(DynamicImage::ImageRgba8(img).to_rgb8())
    }

    fn open() -> Result<Vec<Window>, ScreenshotError> {
        Ok(Window::all()
            .map_err(failed)?
            .into_iter()
            .filter(|w| !w.is_minimized().unwrap_or(true))
            .filter(|w| !w.title().unwrap_or_default().trim().is_empty())
            .collect())
    }

    pub fn windows() -> Result<Vec<WindowInfo>, ScreenshotError> {
        Ok(open()?
            .iter()
            .map(|w| WindowInfo {
                title: w.title().unwrap_or_default(),
                app: w.app_name().unwrap_or_default(),
            })
            .collect())
    }

    pub fn window(name: &str) -> Result<RgbImage, ScreenshotError> {
        let want = name.to_lowercase();
        let all = open()?;
        let w = all
            .iter()
            .find(|w| {
                w.title().unwrap_or_default().to_lowercase().contains(&want)
                    || w.app_name()
                        .unwrap_or_default()
                        .to_lowercase()
                        .contains(&want)
            })
            .ok_or_else(|| ScreenshotError::NoWindow(name.to_string()))?;
        let img = w.capture_image().map_err(failed)?;
        Ok(DynamicImage::ImageRgba8(img).to_rgb8())
    }
}

#[cfg(not(windows))]
mod system {
    use super::{ScreenshotError, WindowInfo};
    use image::RgbImage;

    pub fn screen() -> Result<RgbImage, ScreenshotError> {
        Err(ScreenshotError::NotHere)
    }

    pub fn windows() -> Result<Vec<WindowInfo>, ScreenshotError> {
        Err(ScreenshotError::NotHere)
    }

    pub fn window(_name: &str) -> Result<RgbImage, ScreenshotError> {
        Err(ScreenshotError::NotHere)
    }
}

/// The main screen as it looks now.
pub fn screen() -> Result<RgbImage, ScreenshotError> {
    system::screen()
}

/// The open windows (not minimised, with a title), front first.
pub fn windows() -> Result<Vec<WindowInfo>, ScreenshotError> {
    system::windows()
}

/// The first open window whose title or program contains `name` (any
/// case).
pub fn window(name: &str) -> Result<RgbImage, ScreenshotError> {
    system::window(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn screen_is_captured() {
        let img = screen().unwrap();
        assert!(img.width() > 0 && img.height() > 0);
        // A name no window has.
        assert_eq!(
            window("no window is called this 8c1f").unwrap_err(),
            ScreenshotError::NoWindow("no window is called this 8c1f".into())
        );
    }

    #[test]
    #[cfg(not(windows))]
    fn other_systems_say_so() {
        assert!(!available());
        assert_eq!(screen().unwrap_err(), ScreenshotError::NotHere);
        assert_eq!(
            window("x").unwrap_err().to_string(),
            "screenshots work on Windows for now"
        );
    }
}
