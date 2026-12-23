//! Where the window was: its size and place when the app closed, kept in a
//! small file beside the settings, and fitted to the screens there are now.

use std::path::{Path, PathBuf};

/// The window's first size, in logical pixels.
const FIRST: (f32, f32) = (1200.0, 800.0);
/// Height left for the taskbar and the window's own frame, in logical
/// pixels: a screen does not say how much of it is free.
const FRAME: f32 = 96.0;
/// How much of the window must be on a screen, in device pixels.
const SEEN: i32 = 120;

/// A rectangle on the desktop, in device pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Area {
    /// Left edge; screens beside the main one can be below zero.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width.
    pub w: i32,
    /// Height.
    pub h: i32,
}

/// A screen and how much it enlarges.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
    /// The whole screen.
    pub area: Area,
    /// 1.5 for "150 %".
    pub scale: f32,
}

/// What is remembered of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    /// The window when it is not maximized; `None` before the first close.
    pub area: Option<Area>,
    /// It filled the screen.
    pub maximized: bool,
    /// The toolbar stays over a PDF.
    pub toolbar: bool,
}

impl Default for Place {
    fn default() -> Self {
        Self {
            area: None,
            maximized: false,
            toolbar: true,
        }
    }
}

impl Place {
    /// The file that keeps it, beside the settings file.
    pub fn file_beside(settings: &Path) -> PathBuf {
        settings.with_file_name("window.txt")
    }

    /// Reads the file; anything missing or odd is left as at the start.
    pub fn from_text(text: &str) -> Self {
        let mut place = Self::default();
        for line in text.lines() {
            let Some((name, value)) = line.split_once('=') else {
                continue;
            };
            match (name.trim(), value.trim()) {
                ("window", value) => {
                    let n: Vec<i32> = value
                        .split_whitespace()
                        .filter_map(|n| n.parse().ok())
                        .collect();
                    if let [x, y, w, h] = n[..]
                        && w > 0
                        && h > 0
                    {
                        place.area = Some(Area { x, y, w, h });
                    }
                }
                ("maximized", value) => place.maximized = value == "yes",
                ("toolbar", value) => place.toolbar = value != "no",
                _ => {}
            }
        }
        place
    }

    /// The text of the file.
    pub fn to_text(&self) -> String {
        let yes = |b| if b { "yes" } else { "no" };
        let mut text = String::new();
        if let Some(a) = self.area {
            text += &format!("window = {} {} {} {}\n", a.x, a.y, a.w, a.h);
        }
        text += &format!("maximized = {}\n", yes(self.maximized));
        text += &format!("toolbar = {}\n", yes(self.toolbar));
        text
    }
}

/// The free part of a screen.
fn free(screen: &Screen) -> Area {
    Area {
        h: (screen.area.h - (FRAME * screen.scale) as i32).max(1),
        ..screen.area
    }
}

/// The part of `length` at `from` that lies between `low` and `low + space`.
fn shared(from: i32, length: i32, low: i32, space: i32) -> i32 {
    (from.saturating_add(length)).min(low.saturating_add(space)) - from.max(low)
}

/// Where the window goes on the screens there are: where it was, if enough
/// of it can still be seen there, else in the middle of the first screen;
/// never larger than the screen.
pub fn fit(was: Option<Area>, screens: &[Screen]) -> Option<Area> {
    let first = screens.first()?;
    let on = was.and_then(|a| {
        (screens.iter())
            .map(|s| {
                let s0 = s.area;
                let (w, h) = (shared(a.x, a.w, s0.x, s0.w), shared(a.y, a.h, s0.y, s0.h));
                (s, w, h)
            })
            // The top must be there too: that is what moves the window.
            .filter(|(s, w, h)| *w >= SEEN && *h >= SEEN && a.y >= s.area.y - 8)
            .max_by_key(|(_, w, h)| i64::from(*w) * i64::from(*h))
            .map(|(s, ..)| (a, s))
    });
    if let Some((a, screen)) = on {
        let space = free(screen);
        let (w, h) = (a.w.min(space.w), a.h.min(space.h));
        return Some(Area {
            x: if w < a.w { space.x } else { a.x },
            y: if h < a.h { space.y } else { a.y },
            w,
            h,
        });
    }
    let space = free(first);
    let w = ((FIRST.0 * first.scale) as i32).min(space.w);
    let h = ((FIRST.1 * first.scale) as i32).min(space.h);
    Some(Area {
        x: space.x + (space.w - w) / 2,
        y: space.y + (space.h - h) / 2,
        w,
        h,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(x: i32, w: i32, h: i32, scale: f32) -> Screen {
        Screen {
            area: Area { x, y: 0, w, h },
            scale,
        }
    }

    #[test]
    fn the_first_window_fits_a_small_laptop() {
        let small = fit(None, &[screen(0, 1366, 768, 1.0)]).unwrap();
        assert!(small.y >= 0 && small.y + small.h <= 768 - 96, "{small:?}");
        // 1920 x 1080 at 150 % is a 1280 x 720 screen.
        let large = fit(None, &[screen(0, 1920, 1080, 1.5)]).unwrap();
        assert!(large.h <= 1080 - 144 && large.w == 1800, "{large:?}");
        // Room enough: the size it was made for.
        let desk = fit(None, &[screen(0, 2560, 1440, 1.0)]).unwrap();
        assert_eq!((desk.w, desk.h), (1200, 800));
    }

    #[test]
    fn it_comes_back_where_it_was() {
        let screens = [screen(0, 1920, 1080, 1.0), screen(-1280, 1280, 1024, 1.0)];
        let was = Area {
            x: -1200,
            y: 40,
            w: 900,
            h: 700,
        };
        assert_eq!(fit(Some(was), &screens), Some(was));
        // That screen is gone: the middle of the one left.
        let now = fit(Some(was), &screens[..1]).unwrap();
        assert!(now.x >= 0 && now.w == 1200);
        // Minimized windows of Windows are said to be at -32000.
        let far = Area {
            x: -32000,
            y: -32000,
            ..was
        };
        assert!(fit(Some(far), &screens).unwrap().x >= 0);
        assert_eq!(fit(Some(was), &[]), None);
    }

    #[test]
    fn a_smaller_screen_makes_it_smaller() {
        let was = Area {
            x: 100,
            y: 100,
            w: 1700,
            h: 900,
        };
        let now = fit(Some(was), &[screen(0, 1366, 768, 1.0)]).unwrap();
        assert_eq!((now.x, now.y, now.w, now.h), (0, 0, 1366, 672));
    }

    #[test]
    fn the_file_is_read_back() {
        let place = Place {
            area: Some(Area {
                x: -5,
                y: 6,
                w: 700,
                h: 800,
            }),
            maximized: true,
            toolbar: false,
        };
        assert_eq!(Place::from_text(&place.to_text()), place);
        let odd = Place::from_text("window = 1 2 three\nwindow = 0 0 0 0\nnonsense");
        assert_eq!(odd, Place::default());
    }
}
