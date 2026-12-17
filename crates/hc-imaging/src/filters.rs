//! The looks a scanned page can have.

use image::{GrayImage, Luma, Rgb, RgbImage, imageops};

use crate::Page;
use crate::background::{Background, box_mean};

/// A look for a scanned page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    /// As photographed (flattened only).
    Original,
    /// Contrast and colour stretched, a little sharper.
    AutoColour,
    /// White paper, no shadow, darker and sharper text, colour kept.
    Clean,
    /// A lighter page, colour kept.
    Brighter,
    /// Even light, everything else kept.
    NoShadow,
    /// Clean, in grey.
    Grey,
    /// Pure black on white.
    BlackWhite,
    /// Black & white with lighter text, to print with less toner.
    InkSaver,
}

impl Filter {
    /// Every filter, in the order they are offered.
    pub const ALL: [Filter; 8] = [
        Filter::Original,
        Filter::AutoColour,
        Filter::Clean,
        Filter::Brighter,
        Filter::NoShadow,
        Filter::Grey,
        Filter::BlackWhite,
        Filter::InkSaver,
    ];

    /// The name used by `hc scan --filter`.
    pub fn code(self) -> &'static str {
        match self {
            Filter::Original => "original",
            Filter::AutoColour => "auto",
            Filter::Clean => "clean",
            Filter::Brighter => "brighter",
            Filter::NoShadow => "no-shadow",
            Filter::Grey => "grey",
            Filter::BlackWhite => "bw",
            Filter::InkSaver => "ink-saver",
        }
    }

    /// Reads a code (also "gray" and "black-white").
    pub fn from_code(s: &str) -> Option<Filter> {
        let s = s.to_ascii_lowercase();
        match s.as_str() {
            "gray" => return Some(Filter::Grey),
            "black-white" | "blackwhite" => return Some(Filter::BlackWhite),
            _ => {}
        }
        Filter::ALL.into_iter().find(|f| f.code() == s)
    }

    /// Gives `img` this look.
    pub fn apply(self, img: &RgbImage) -> Page {
        match self {
            Filter::Original => Page::Colour(img.clone()),
            Filter::AutoColour => Page::Colour(auto_colour(img)),
            Filter::Clean => Page::Colour(clean(img)),
            Filter::Brighter => Page::Colour(map(img, |v| levels(v, 0.0, 205.0, 0.8))),
            Filter::NoShadow => Page::Colour(no_shadow(img)),
            Filter::Grey => Page::Grey(imageops::grayscale(&clean(img))),
            Filter::BlackWhite => Page::Bits(black_white(img)),
            Filter::InkSaver => {
                let mut g = black_white(img);
                for p in g.pixels_mut() {
                    if p[0] == 0 {
                        p[0] = 110;
                    }
                }
                Page::Grey(g)
            }
        }
    }
}

/// Maps `v` from `lo..hi` to `0..255` with a gamma (above 1 darkens).
pub(crate) fn levels(v: f32, lo: f32, hi: f32, gamma: f32) -> f32 {
    ((v - lo) / (hi - lo)).clamp(0.0, 1.0).powf(gamma) * 255.0
}

fn map(img: &RgbImage, f: impl Fn(f32) -> f32) -> RgbImage {
    let mut out = img.clone();
    for p in out.pixels_mut() {
        for c in 0..3 {
            p[c] = f(p[c] as f32).round() as u8;
        }
    }
    out
}

/// Each pixel divided by the paper under it: shadows and uneven light go,
/// the ink stays.
pub(crate) fn no_shadow(img: &RgbImage) -> RgbImage {
    let bg = Background::of(img);
    let mut out = img.clone();
    for (x, y, p) in out.enumerate_pixels_mut() {
        let b = bg.at(x, y);
        for c in 0..3 {
            p[c] = (p[c] as f32 / b[c] * 250.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

/// White paper and dark text, colour kept.
pub(crate) fn clean(img: &RgbImage) -> RgbImage {
    let even = no_shadow(img);
    let levelled = map(&even, |v| levels(v, 40.0, 232.0, 1.4));
    imageops::unsharpen(&levelled, 1.2, 4)
}

fn auto_colour(img: &RgbImage) -> RgbImage {
    let mut out = img.clone();
    for c in 0..3 {
        let mut hist = [0usize; 256];
        for p in img.pixels() {
            hist[p[c] as usize] += 1;
        }
        let n = (img.width() * img.height()) as usize;
        let cut = n / 100;
        let mut acc = 0;
        let lo = hist
            .iter()
            .position(|&h| {
                acc += h;
                acc > cut
            })
            .unwrap_or(0);
        acc = 0;
        let hi = 255
            - hist
                .iter()
                .rev()
                .position(|&h| {
                    acc += h;
                    acc > cut
                })
                .unwrap_or(0);
        if hi > lo + 10 {
            for p in out.pixels_mut() {
                p[c] = levels(p[c] as f32, lo as f32, hi as f32, 1.0).round() as u8;
            }
        }
    }
    // A little more colour.
    for p in out.pixels_mut() {
        let g = (p[0] as f32 + p[1] as f32 + p[2] as f32) / 3.0;
        *p = Rgb([0, 1, 2].map(|c| (g + (p[c] as f32 - g) * 1.15).round().clamp(0.0, 255.0) as u8));
    }
    imageops::unsharpen(&out, 1.0, 4)
}

/// Black where the ink is darker than the page around it.
pub(crate) fn black_white(img: &RgbImage) -> GrayImage {
    let grey = imageops::grayscale(&clean(img));
    let (w, h) = grey.dimensions();
    let v: Vec<f32> = grey.pixels().map(|p| p[0] as f32).collect();
    let r = (w.min(h) / 60).max(8) as usize;
    let mean = box_mean(&v, w as usize, h as usize, r);
    GrayImage::from_fn(w, h, |x, y| {
        let i = (y * w + x) as usize;
        let g = v[i];
        let ink = g < 70.0 || (g < mean[i] * 0.82 && g < 190.0);
        Luma([if ink { 0 } else { 255 }])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Paper with a shadow over its right part and a black bar.
    fn shaded() -> RgbImage {
        RgbImage::from_fn(400, 300, |x, y| {
            let light = if x > 250 { 0.55 } else { 1.0 };
            let v = if (100..110).contains(&y) && (50..350).contains(&x) {
                20.0
            } else {
                235.0
            };
            let v = (v * light) as u8;
            Rgb([v, v, (v as f32 * 0.95) as u8])
        })
    }

    #[test]
    fn codes_round_trip() {
        for f in Filter::ALL {
            assert_eq!(Filter::from_code(f.code()), Some(f));
        }
        assert_eq!(Filter::from_code("gray"), Some(Filter::Grey));
        assert_eq!(Filter::from_code("sepia"), None);
    }

    #[test]
    fn clean_makes_the_shadowed_paper_white_and_keeps_ink() {
        let Page::Colour(out) = Filter::Clean.apply(&shaded()) else {
            panic!("colour expected");
        };
        for x in [100, 300] {
            assert!(out.get_pixel(x, 40)[0] > 240, "paper at {x}");
            assert!(out.get_pixel(x, 105)[0] < 60, "ink at {x}");
        }
    }

    #[test]
    fn black_white_is_only_black_and_white() {
        let Page::Bits(out) = Filter::BlackWhite.apply(&shaded()) else {
            panic!("bits expected");
        };
        assert!(out.pixels().all(|p| p[0] == 0 || p[0] == 255));
        assert_eq!(out.get_pixel(300, 40)[0], 255, "shadow is not ink");
        assert_eq!(out.get_pixel(300, 105)[0], 0);
    }
}
