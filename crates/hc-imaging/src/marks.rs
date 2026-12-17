//! Taking marks off a page: coloured ink, faint watermarks, and areas the
//! person paints over.
//!
//! Black print is never touched by the automatic ones: a pixel counts as
//! coloured ink only when it is clearly coloured and not dark, so black
//! text under a red stamp stays.

use image::{Rgb, RgbImage};

use crate::background::Background;
use crate::filters::levels;

/// Which ink colours to take off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colours {
    /// Blue, violet and cyan pens.
    pub blue: bool,
    /// Red, pink, orange and yellow (stamps, highlighters).
    pub red: bool,
    /// Green.
    pub green: bool,
}

impl Colours {
    /// Every colour.
    pub const ALL: Colours = Colours {
        blue: true,
        red: true,
        green: true,
    };

    /// Reads `blue,red` or `all`.
    pub fn parse(s: &str) -> Option<Colours> {
        let mut c = Colours {
            blue: false,
            red: false,
            green: false,
        };
        for part in s.split(',').map(|p| p.trim().to_ascii_lowercase()) {
            match part.as_str() {
                "all" => c = Colours::ALL,
                "blue" => c.blue = true,
                "red" => c.red = true,
                "green" => c.green = true,
                _ => return None,
            }
        }
        Some(c)
    }

    fn takes(&self, hue: f32) -> bool {
        match hue {
            h if (60.0..165.0).contains(&h) => self.green,
            h if (165.0..290.0).contains(&h) => self.blue,
            _ => self.red,
        }
    }
}

/// Hue in degrees (0 red, 120 green, 240 blue) and spread of an RGB value.
fn hue(p: [f32; 3]) -> (f32, f32) {
    let (r, g, b) = (p[0], p[1], p[2]);
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    let d = mx - mn;
    if d <= 0.0 {
        return (0.0, 0.0);
    }
    let h = if mx == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if mx == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, d)
}

/// Each pixel as it looks on even, white paper.
fn evened(img: &RgbImage, bg: &Background) -> Vec<[f32; 3]> {
    img.enumerate_pixels()
        .map(|(x, y, p)| {
            let b = bg.at(x, y);
            [0, 1, 2].map(|c| levels(p[c] as f32 / b[c] * 250.0, 40.0, 232.0, 1.4))
        })
        .collect()
}

fn paper(bg: &Background, x: u32, y: u32) -> Rgb<u8> {
    Rgb(bg.at(x, y).map(|v| v.round().clamp(0.0, 255.0) as u8))
}

/// Turns pen and stamp ink of the chosen colours into the paper around it.
pub fn remove_ink(img: &RgbImage, colours: Colours) -> RgbImage {
    let (w, h) = img.dimensions();
    let bg = Background::of(img);
    let even = evened(img, &bg);
    let light = |p: [f32; 3]| p[0].max(p[1]).max(p[2]) > 120.0;
    let ink: Vec<bool> = even
        .iter()
        .map(|&p| {
            let (hue, spread) = hue(p);
            spread > 28.0 && light(p) && colours.takes(hue)
        })
        .collect();
    // Take the soft rim too, but never dark (print) pixels.
    let (wu, hu) = (w as usize, h as usize);
    let mut out = img.clone();
    for y in 0..hu {
        for x in 0..wu {
            let i = y * wu + x;
            if !light(even[i]) {
                continue;
            }
            let near = ink[i]
                || (x > 0 && ink[i - 1])
                || (x + 1 < wu && ink[i + 1])
                || (y > 0 && ink[i - wu])
                || (y + 1 < hu && ink[i + wu]);
            if near {
                out.put_pixel(x as u32, y as u32, paper(&bg, x as u32, y as u32));
            }
        }
    }
    out
}

/// Turns faint grey marks (watermarks, show-through) into paper; ink
/// darker than mid-grey stays.
pub fn remove_faint(img: &RgbImage) -> RgbImage {
    let bg = Background::of(img);
    let even = evened(img, &bg);
    let mut out = img.clone();
    for (i, (x, y, p)) in out.enumerate_pixels_mut().enumerate() {
        let e = even[i];
        let grey = (e[0] + e[1] + e[2]) / 3.0;
        if grey > 150.0 {
            *p = paper(&bg, x, y);
        }
    }
    out
}

/// Paints `[x, y, w, h]` with the paper just outside it, blended across
/// so the patch does not show.
pub fn erase(img: &mut RgbImage, area: [u32; 4]) {
    let (iw, ih) = img.dimensions();
    let [x, y, w, h] = area;
    let (x0, y0) = (x.min(iw), y.min(ih));
    let (x1, y1) = ((x + w).min(iw), (y + h).min(ih));
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let ring = 3u32;
    // Average of a few pixels just outside, at a border point.
    let around = |img: &RgbImage, px: i64, py: i64, dx: i64, dy: i64| -> Option<[f32; 3]> {
        let mut sum = [0.0f32; 3];
        let mut n = 0.0;
        for k in 1..=ring as i64 {
            let (sx, sy) = (px + dx * k, py + dy * k);
            if sx >= 0 && sy >= 0 && (sx as u32) < iw && (sy as u32) < ih {
                let p = img.get_pixel(sx as u32, sy as u32);
                for c in 0..3 {
                    sum[c] += p[c] as f32;
                }
                n += 1.0;
            }
        }
        (n > 0.0).then(|| sum.map(|s| s / n))
    };
    let src = img.clone();
    for yy in y0..y1 {
        for xx in x0..x1 {
            let (fx, fy) = (xx as i64, yy as i64);
            let sides = [
                (around(&src, x0 as i64, fy, -1, 0), (xx - x0 + 1) as f32),
                (around(&src, x1 as i64 - 1, fy, 1, 0), (x1 - xx) as f32),
                (around(&src, fx, y0 as i64, 0, -1), (yy - y0 + 1) as f32),
                (around(&src, fx, y1 as i64 - 1, 0, 1), (y1 - yy) as f32),
            ];
            let mut sum = [0.0f32; 3];
            let mut weight = 0.0;
            for (colour, d) in sides {
                if let Some(c) = colour {
                    let wgt = 1.0 / d;
                    for i in 0..3 {
                        sum[i] += c[i] * wgt;
                    }
                    weight += wgt;
                }
            }
            if weight > 0.0 {
                img.put_pixel(xx, yy, Rgb(sum.map(|s| (s / weight).round() as u8)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Off-white paper: a black bar, a blue scribble and a red bar over
    /// the black one.
    fn marked() -> RgbImage {
        RgbImage::from_fn(300, 200, |x, y| {
            let black = (50..60).contains(&y) && (20..280).contains(&x);
            let red = (45..65).contains(&y) && (100..140).contains(&x);
            let blue = (120..126).contains(&y) && (30..200).contains(&x);
            match (black, red, blue) {
                (true, _, _) => Rgb([25, 20, 20]),
                (_, true, _) => Rgb([225, 120, 120]),
                (_, _, true) => Rgb([40, 60, 190]),
                _ => Rgb([238, 236, 228]),
            }
        })
    }

    #[test]
    fn coloured_ink_goes_and_print_stays() {
        let out = remove_ink(&marked(), Colours::ALL);
        let p = out.get_pixel(100, 123);
        assert!(p[0] > 200 && p[2] > 200, "blue left: {p:?}");
        let p = out.get_pixel(120, 47);
        assert!(p[0] > 200 && p[1] > 200, "red left: {p:?}");
        assert!(out.get_pixel(120, 55)[0] < 60, "black under the red went");
        assert!(out.get_pixel(30, 55)[0] < 60);
    }

    #[test]
    fn only_the_chosen_colour_goes() {
        let out = remove_ink(&marked(), Colours::parse("red").unwrap());
        assert!(out.get_pixel(100, 123)[2] > 150 && out.get_pixel(100, 123)[0] < 100);
        assert!(Colours::parse("purple").is_none());
    }

    #[test]
    fn faint_grey_goes() {
        // Strokes as wide as a large watermark's on a page photo.
        let img = RgbImage::from_fn(1200, 400, |x, _| {
            if (100..120).contains(&x) {
                Rgb([200, 200, 200])
            } else if (600..605).contains(&x) {
                Rgb([10, 10, 10])
            } else {
                Rgb([245, 245, 245])
            }
        });
        let out = remove_faint(&img);
        assert!(out.get_pixel(110, 50)[0] > 235);
        assert!(out.get_pixel(602, 50)[0] < 40);
    }

    #[test]
    fn erase_fills_with_the_paper_around() {
        let mut img = marked();
        erase(&mut img, [20, 40, 260, 30]);
        let p = img.get_pixel(150, 55);
        assert!((p[0] as i32 - 238).abs() < 6, "{p:?}");
    }
}
