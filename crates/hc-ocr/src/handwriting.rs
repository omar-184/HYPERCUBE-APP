//! Finds handwriting on a page: signatures, ticks, notes and circles in
//! any pen colour, black included, next to and over printed text. Gives a
//! mask the caller paints with the paper colour (`hc-imaging`'s
//! `marks::paint_paper`).
//!
//! The model is our own: a small U-Net (about 270 thousand numbers, about
//! 1 MB) trained only on made-up pages (`tools/handwriting`), run on the
//! CPU by the ONNX Runtime the OCR already ships. The page is looked at
//! about 150 dots per inch, in overlapping squares, so memory stays small.

mod print;

use std::sync::Mutex;

use image::{GrayImage, RgbImage, imageops};
use ort::session::Session;

use crate::engine::{Models, OcrError};

/// The model, built into the program.
const MODEL: &[u8] = include_bytes!("../models/handwriting.onnx");

/// Width the page is looked at (an A4 page at about 150 dots per inch).
const WORK_WIDTH: u32 = 1240;
/// Side of the squares the page is cut into, and how much they overlap.
const TILE: u32 = 512;
const OVERLAP: u32 = 48;
/// How far the second look is moved (across, down).
const SHIFT: (u32, u32) = (7, 5);

fn engine(e: impl std::fmt::Display) -> OcrError {
    OcrError::Engine(e.to_string())
}

/// The handwriting finder, ready to use.
pub struct Handwriting {
    session: Mutex<Session>,
}

impl Handwriting {
    /// Loads the model on the ONNX Runtime in `models`.
    pub fn load(models: &Models) -> Result<Self, OcrError> {
        crate::offline();
        if !models.runtime.is_file() {
            return Err(OcrError::Missing(models.runtime.display().to_string()));
        }
        crate::ocria::init_runtime(Some(&models.runtime), 0).map_err(engine)?;
        let env =
            crate::ocria::environment().ok_or_else(|| engine("ONNX Runtime is not loaded"))?;
        let cpu = ort::ep::CPU::default().with_arena_allocator(false).build();
        let session = Session::builder(env)
            .map_err(engine)?
            .with_auto_device(ort::session::builder::AutoDevicePolicy::PreferCPU)
            .map_err(engine)?
            .with_execution_providers([cpu])
            .map_err(engine)?
            .commit_from_memory(MODEL)
            .map_err(engine)?;
        Ok(Handwriting {
            session: Mutex::new(session),
        })
    }

    /// The handwriting on `page`: a mask of its size, 255 where there is
    /// handwriting.
    pub fn find(&self, page: &RgbImage) -> Result<GrayImage, OcrError> {
        let (w, h) = page.dimensions();
        if w == 0 || h == 0 {
            return Ok(GrayImage::new(w, h));
        }
        // The model learnt print and pens at this size, so smaller pages
        // (previews) are enlarged as well as big ones shrunk.
        let work = if w != WORK_WIDTH {
            let wh = ((h as f64) * WORK_WIDTH as f64 / w as f64).round().max(1.0) as u32;
            imageops::resize(page, WORK_WIDTH, wh, imageops::FilterType::Triangle)
        } else {
            page.clone()
        };
        // Looked at three times: as is, moved by a few pixels, and a tenth
        // bigger. A pen stroke is found every time, while the odd bit of
        // print the model takes for handwriting seldom is, so only pixels
        // found all three times count.
        let (ww, wh) = work.dimensions();
        let moved = RgbImage::from_fn(ww + SHIFT.0, wh + SHIFT.1, |x, y| {
            *work.get_pixel(x.saturating_sub(SHIFT.0), y.saturating_sub(SHIFT.1))
        });
        let bigger = imageops::resize(
            &work,
            ww * 11 / 10,
            wh * 11 / 10,
            imageops::FilterType::Triangle,
        );
        let first = self.find_at(&work)?;
        let second = self.find_at(&moved)?;
        let third = imageops::resize(
            &self.find_at(&bigger)?,
            ww,
            wh,
            imageops::FilterType::Triangle,
        );
        let mut small = GrayImage::from_fn(ww, wh, |x, y| {
            let all = first.get_pixel(x, y)[0] > 0
                && second.get_pixel(x + SHIFT.0, y + SHIFT.1)[0] > 0
                && third.get_pixel(x, y)[0] >= 128;
            image::Luma([if all { 255 } else { 0 }])
        });
        print::keep(&work, &mut small);
        if small.dimensions() == (w, h) {
            return Ok(small);
        }
        let big = imageops::resize(&small, w, h, imageops::FilterType::Triangle);
        Ok(GrayImage::from_fn(w, h, |x, y| {
            image::Luma([if big.get_pixel(x, y)[0] >= 128 {
                255
            } else {
                0
            }])
        }))
    }

    fn find_at(&self, page: &RgbImage) -> Result<GrayImage, OcrError> {
        let (w, h) = page.dimensions();
        let mut mask = GrayImage::new(w, h);
        let step = TILE - 2 * OVERLAP;
        let mut y0 = 0u32;
        loop {
            let mut x0 = 0u32;
            loop {
                let tw = (w - x0).min(TILE);
                let th = (h - y0).min(TILE);
                let logits = self.run(page, x0, y0, tw, th)?;
                // Keep each square's middle; its edges see too little.
                let keep_x = if x0 == 0 { 0 } else { OVERLAP };
                let keep_y = if y0 == 0 { 0 } else { OVERLAP };
                let end_x = if x0 + tw >= w { tw } else { tw - OVERLAP };
                let end_y = if y0 + th >= h { th } else { th - OVERLAP };
                let pw = tw.div_ceil(16) * 16;
                for y in keep_y..end_y {
                    for x in keep_x..end_x {
                        if logits[(y * pw + x) as usize] > 0.0 {
                            mask.put_pixel(x0 + x, y0 + y, image::Luma([255]));
                        }
                    }
                }
                if x0 + tw >= w {
                    break;
                }
                x0 += step;
            }
            if y0 + (h - y0).min(TILE) >= h {
                break;
            }
            y0 += step;
        }
        Ok(mask)
    }

    /// The model's numbers for one square, padded to a multiple of 16 with
    /// the edge pixels; row by row, `ceil16(tw)` wide.
    fn run(
        &self,
        page: &RgbImage,
        x0: u32,
        y0: u32,
        tw: u32,
        th: u32,
    ) -> Result<Vec<f32>, OcrError> {
        let (pw, ph) = (tw.div_ceil(16) * 16, th.div_ceil(16) * 16);
        let plane = (pw * ph) as usize;
        let mut x = vec![0f32; 3 * plane];
        for y in 0..ph {
            for xx in 0..pw {
                let p = page.get_pixel(x0 + xx.min(tw - 1), y0 + y.min(th - 1));
                let i = (y * pw + xx) as usize;
                for c in 0..3 {
                    x[c * plane + i] = p[c] as f32 / 255.0;
                }
            }
        }
        let shape = [1usize, 3, ph as usize, pw as usize];
        let input = ort::value::Tensor::from_array((shape, x)).map_err(engine)?;
        let mut s = self
            .session
            .lock()
            .map_err(|_| engine("the model failed earlier"))?;
        let out = s.run(ort::inputs!["page" => input]).map_err(engine)?;
        let (_, d) = out["handwriting"]
            .try_extract_tensor::<f32>()
            .map_err(engine)?;
        Ok(d.to_vec())
    }
}

/// The handwriting on `page`, with the model and ONNX Runtime the program
/// ships ([`Models::find`]), loaded on first use; `None` when they are
/// missing or the model failed. Fits `hc_imaging::marks::set_handwriting_finder`.
pub fn find_bundled(page: &RgbImage) -> Option<GrayImage> {
    static LOADED: std::sync::OnceLock<Handwriting> = std::sync::OnceLock::new();
    // Only a success is kept: a phone unpacks the models on its first start.
    if LOADED.get().is_none() {
        let hw = Models::find()
            .and_then(|m| Handwriting::load(&m))
            .map_err(|e| eprintln!("handwriting remover: {e}"))
            .ok()?;
        LOADED.set(hw).ok();
    }
    LOADED.get()?.find(page).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn models() -> Option<Models> {
        let m = Models::find().ok();
        if m.is_none() && std::env::var_os("HC_OCR_REQUIRE").is_some() {
            panic!("HC_OCR_REQUIRE is set but the OCR models are missing");
        }
        m
    }

    #[test]
    fn the_model_is_small() {
        assert!(MODEL.len() < 5 << 20, "{} bytes", MODEL.len());
    }

    #[test]
    fn a_blank_page_has_no_handwriting() {
        let Some(m) = models() else { return };
        let hw = Handwriting::load(&m).unwrap();
        let page = RgbImage::from_pixel(700, 900, image::Rgb([245, 243, 238]));
        let mask = hw.find(&page).unwrap();
        assert_eq!(mask.dimensions(), (700, 900));
        assert!(mask.pixels().all(|p| p[0] == 0));
    }

    /// Signs the model takes for pen strokes (≤, ×, arrows) stay.
    #[test]
    fn printed_signs_are_left() {
        let Some(m) = models() else { return };
        let hw = Handwriting::load(&m).unwrap();
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/pages/arabic-signs.png"
        );
        let page = image::open(path).unwrap().to_rgb8();
        let mask = hw.find(&page).unwrap();
        let dark = |x: u32, y: u32| page.get_pixel(x, y)[0] < 128;
        let print = page.enumerate_pixels().filter(|(x, y, _)| dark(*x, *y));
        let taken = (mask.enumerate_pixels())
            .filter(|(x, y, p)| p[0] > 0 && dark(*x, *y))
            .count();
        // A few pixels at the edge of a dot are no loss.
        assert!(taken * 100 < print.count(), "{taken} pixels of print taken");
    }

    /// A printed test page with a thick pen squiggle across its empty
    /// lower half: the squiggle is found, the print is left.
    #[test]
    fn a_pen_squiggle_is_found_and_print_left() {
        let Some(m) = models() else { return };
        let hw = Handwriting::load(&m).unwrap();
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/pages/lab-en__clean.png"
        );
        let mut page = image::open(path).unwrap().to_rgb8();
        let (w, h) = page.dimensions();
        let print: Vec<(u32, u32)> = page
            .enumerate_pixels()
            .filter(|(_, _, p)| p[0] < 100)
            .map(|(x, y, _)| (x, y))
            .collect();
        let mut pen = Vec::new();
        let r = (w / 300).max(2) as i64;
        for i in 0..2000 {
            let t = i as f32 / 2000.0;
            let x = (w as f32 * (0.2 + 0.5 * t)) as i64;
            let y = (h as f32 * 0.7 + (t * 25.0).sin() * h as f32 * 0.02) as i64;
            for dy in -r..=r {
                for dx in -r..=r {
                    let (px, py) = ((x + dx) as u32, (y + dy) as u32);
                    page.put_pixel(px, py, image::Rgb([20, 30, 120]));
                    pen.push((px, py));
                }
            }
        }
        let mask = hw.find(&page).unwrap();
        let on = |v: &[(u32, u32)]| {
            v.iter()
                .filter(|&&(x, y)| mask.get_pixel(x, y)[0] > 0)
                .count() as f64
                / v.len() as f64
        };
        assert!(on(&pen) > 0.6, "pen found {:.2}", on(&pen));
        assert!(on(&print) < 0.002, "print taken {:.4}", on(&print));
    }
}
