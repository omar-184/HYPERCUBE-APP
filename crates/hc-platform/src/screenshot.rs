//! Screenshots of the whole screen or of one window, as pictures for the
//! Scan screen, the Office editors and `hc scan screenshot`. Taken on this computer only; nothing
//! is sent anywhere.

use image::RgbImage;

/// A window that can be captured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowInfo {
    /// What the system calls it by, while it is open.
    pub id: u32,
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
        let mut shots = Vec::new();
        for m in &monitors {
            let img = m.capture_image().map_err(failed)?;
            let at = (m.x().map_err(failed)?, m.y().map_err(failed)?);
            shots.push((at, DynamicImage::ImageRgba8(img).to_rgb8()));
        }
        super::side_by_side(shots).ok_or_else(|| failed("no screen found"))
    }

    fn open() -> Result<Vec<Window>, ScreenshotError> {
        Ok(Window::all()
            .map_err(failed)?
            .into_iter()
            // The program's own window is not one to take.
            .filter(|w| w.pid().is_ok_and(|p| p != std::process::id()))
            .filter(|w| !w.is_minimized().unwrap_or(true))
            .filter(|w| !w.title().unwrap_or_default().trim().is_empty())
            .collect())
    }

    pub fn windows() -> Result<Vec<WindowInfo>, ScreenshotError> {
        Ok(open()?
            .iter()
            .filter_map(|w| {
                Some(WindowInfo {
                    id: w.id().ok()?,
                    title: w.title().unwrap_or_default(),
                    app: w.app_name().unwrap_or_default(),
                })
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
        taken(w)
    }

    pub fn window_of(it: &WindowInfo) -> Result<RgbImage, ScreenshotError> {
        let all = open()?;
        let w = all
            .iter()
            .find(|w| w.id().is_ok_and(|id| id == it.id))
            .ok_or_else(|| ScreenshotError::NoWindow(it.title.clone()))?;
        taken(w)
    }

    fn taken(w: &Window) -> Result<RgbImage, ScreenshotError> {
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

    pub fn window_of(_it: &WindowInfo) -> Result<RgbImage, ScreenshotError> {
        Err(ScreenshotError::NotHere)
    }
}

/// A screen's picture and where its corner stands.
#[cfg(any(windows, test))]
type Shot = ((i32, i32), RgbImage);

/// Pictures of several screens as one, each where it stands (`x`, `y`,
/// which may be below zero) beside the others.
#[cfg(any(windows, test))]
fn side_by_side(mut shots: Vec<Shot>) -> Option<RgbImage> {
    if shots.len() < 2 {
        return shots.pop().map(|s| s.1);
    }
    let left = shots.iter().map(|s| s.0.0).min()?;
    let top = shots.iter().map(|s| s.0.1).min()?;
    let place = |(x, y): (i32, i32)| (i64::from(x - left), i64::from(y - top));
    let size = |far: &dyn Fn(&Shot) -> i64| {
        let most = shots.iter().map(far).max().unwrap_or(0);
        u32::try_from(most).unwrap_or(0)
    };
    let w = size(&|(at, i)| place(*at).0 + i64::from(i.width()));
    let h = size(&|(at, i)| place(*at).1 + i64::from(i.height()));
    let mut all = RgbImage::new(w, h);
    for (at, shot) in &shots {
        let (x, y) = place(*at);
        image::imageops::replace(&mut all, shot, x, y);
    }
    Some(all)
}

/// All screens as they look now, as one picture.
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

/// One of the windows that [`windows`] told of, if it is still open.
pub fn window_of(it: &WindowInfo) -> Result<RgbImage, ScreenshotError> {
    system::window_of(it)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screens_stand_beside_each_other() {
        let shot = |w, h, c| RgbImage::from_pixel(w, h, image::Rgb([c; 3]));
        assert_eq!(side_by_side(vec![]), None);
        assert_eq!(
            side_by_side(vec![((5, 5), shot(3, 2, 9))]).unwrap().width(),
            3
        );
        // The second one stands left of the main one, a little lower.
        let all = side_by_side(vec![((0, 0), shot(4, 3, 100)), ((-2, 1), shot(2, 3, 200))]);
        let all = all.unwrap();
        assert_eq!(all.dimensions(), (6, 4));
        assert_eq!(all.get_pixel(0, 1).0, [200; 3]);
        assert_eq!(all.get_pixel(0, 0).0, [0; 3]);
        assert_eq!(all.get_pixel(5, 0).0, [100; 3]);
    }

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
        // The windows there are can be told apart.
        let all = windows().unwrap();
        let mut ids: Vec<u32> = all.iter().map(|w| w.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), all.len());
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
