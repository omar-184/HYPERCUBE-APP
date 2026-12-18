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

/// Something that finds handwriting on a page: a mask of the page's size,
/// non-zero on handwriting. The model lives in `hc-ocr` (it needs ONNX
/// Runtime); programs hand it in with [`set_handwriting_finder`].
pub type HandwritingFinder = fn(&RgbImage) -> Option<image::GrayImage>;

static FINDER: std::sync::OnceLock<HandwritingFinder> = std::sync::OnceLock::new();

/// Hands in the handwriting finder. Only the first one counts.
pub fn set_handwriting_finder(f: HandwritingFinder) {
    let _ = FINDER.set(f);
}

/// Whether handwriting can be removed in this program.
pub fn can_remove_handwriting() -> bool {
    FINDER.get().is_some()
}

/// The page with its handwriting turned into paper; `None` when no
/// finder is set or it failed.
pub fn remove_handwriting(img: &RgbImage) -> Option<RgbImage> {
    let mask = (FINDER.get()?)(img)?;
    Some(paint_paper(img, &mask))
}

/// Paints the pixels `mask` marks (non-zero), and one pixel around them,
/// with the paper colour there. `mask` is the picture's size.
///
/// Printed rules (long straight lines across or down the page, as in
/// tables) are never painted, even where a pen stroke crosses them: the
/// finder sometimes takes a stretch of rule along with the stroke.
pub fn paint_paper(img: &RgbImage, mask: &image::GrayImage) -> RgbImage {
    let (w, h) = img.dimensions();
    let mut out = img.clone();
    if mask.dimensions() != (w, h) {
        return out;
    }
    let bg = Background::of(img);
    let rules = rules(img, &bg);
    let on = |x: i64, y: i64| {
        x >= 0
            && y >= 0
            && x < w as i64
            && y < h as i64
            && mask.get_pixel(x as u32, y as u32)[0] > 0
    };
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let near = (-1..=1).any(|dy| (-1..=1).any(|dx| on(x + dx, y + dy)));
            if near && !rules[y as usize * w as usize + x as usize] {
                out.put_pixel(x as u32, y as u32, paper(&bg, x as u32, y as u32));
            }
        }
    }
    out
}

/// Marks the pixels of printed rules: dark runs along one row or one
/// column at least a thirtieth of the page long (gaps of two pixels
/// allowed), plus one pixel either side for their soft edges.
fn rules(img: &RgbImage, bg: &Background) -> Vec<bool> {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let luma = |p: [f32; 3]| 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2];
    let dark: Vec<bool> = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as u32, (i / w) as u32);
            let p = img.get_pixel(x, y).0.map(f32::from);
            luma(p) < luma(bg.at(x, y)) * 0.65
        })
        .collect();
    let long = (w.max(h) / 30).max(48);
    let mut rule = vec![false; w * h];
    // One line of pixels: `at(k)` is the k-th pixel's index.
    let scan = |len: usize, at: &dyn Fn(usize) -> usize, rule: &mut Vec<bool>| {
        let mut k = 0;
        while k < len {
            if !dark[at(k)] {
                k += 1;
                continue;
            }
            let (start, mut end, mut gap) = (k, k, 0);
            while k < len && gap <= 2 {
                if dark[at(k)] {
                    end = k;
                    gap = 0;
                } else {
                    gap += 1;
                }
                k += 1;
            }
            if end + 1 - start >= long {
                for j in start..=end {
                    rule[at(j)] = true;
                }
            }
        }
    };
    for y in 0..h {
        scan(w, &|x| y * w + x, &mut rule);
    }
    for x in 0..w {
        scan(h, &|y| y * w + x, &mut rule);
    }
    // Widen by one pixel across the line, for the grey edge of the ink.
    let core = rule.clone();
    for y in 0..h {
        for x in 0..w {
            if core[y * w + x] {
                for (dx, dy) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
                    let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                    if nx >= 0 && ny >= 0 && (nx as usize) < w && (ny as usize) < h {
                        rule[ny as usize * w + nx as usize] = true;
                    }
                }
            }
        }
    }
    rule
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

    #[test]
    fn marked_pixels_become_paper() {
        let mut img = RgbImage::from_pixel(60, 40, Rgb([240, 236, 228]));
        let mut mask = image::GrayImage::new(60, 40);
        for x in 10..30 {
            img.put_pixel(x, 20, Rgb([10, 10, 10]));
            mask.put_pixel(x, 20, image::Luma([255]));
        }
        // print the mask leaves alone
        img.put_pixel(45, 5, Rgb([0, 0, 0]));
        let out = paint_paper(&img, &mask);
        assert!(out.get_pixel(20, 20)[0] > 200);
        assert_eq!(out.get_pixel(45, 5)[0], 0);
        // a printed rule under the mask stays
        let mut ruled = RgbImage::from_pixel(300, 60, Rgb([240, 236, 228]));
        let mut over = image::GrayImage::new(300, 60);
        for x in 0..300 {
            ruled.put_pixel(x, 30, Rgb([20, 20, 20]));
        }
        for x in 100..160 {
            for y in 26..34 {
                over.put_pixel(x, y, image::Luma([255]));
            }
        }
        let kept = paint_paper(&ruled, &over);
        assert_eq!(kept.get_pixel(130, 30)[0], 20);
        assert!(kept.get_pixel(130, 27)[0] > 200);
        // a mask of the wrong size changes nothing
        assert_eq!(paint_paper(&img, &image::GrayImage::new(5, 5)), img);
    }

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
