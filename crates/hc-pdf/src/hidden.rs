//! An invisible text layer over a scanned page, so it can be searched,
//! selected and copied while it looks the same (PDF text render mode 3).
//!
//! Each line is written with the same code as visible text (Arabic shaped,
//! with a map back to the letters), then stretched to the width of the box
//! where OCR found it and turned to its angle.

use pdfium_render::prelude::*;

use crate::edit::Frame;
use crate::writing::can_write;
use crate::{Document, PdfError, Result};

/// One line of read text to lay over a page.
#[derive(Debug, Clone, PartialEq)]
pub struct HiddenLine {
    /// The text in reading order.
    pub text: String,
    /// The line's corners on the page as the reader sees it, as fractions
    /// of the visible page from its top-left corner: left-top, right-top,
    /// right-bottom, left-bottom (turned with the text on a tilted page).
    pub quad: [[f32; 2]; 4],
}

fn engine(e: PdfiumError) -> PdfError {
    PdfError::Render(e.to_string())
}

/// Letters no font here can write are left out of the hidden text.
fn writable(text: &str) -> String {
    text.chars()
        .map(|c| {
            let mut b = [0; 4];
            if can_write(c.encode_utf8(&mut b)) {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

impl Document {
    /// Lays `lines` invisibly over page `page` (counted from 1). The page
    /// looks the same; its text can then be searched and copied.
    pub fn add_hidden_text(&mut self, page: usize, lines: &[HiddenLine]) -> Result<()> {
        if lines.is_empty() {
            return Ok(());
        }
        self.prepare_to_draw()?;
        let latin = self.doc.fonts_mut().helvetica();
        let mut pg = self.page(page)?;
        pg.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
        let frame = Frame::of(&pg)?;
        let (vw, vh) = frame.visible();
        // a point of the picture (fractions from the top-left) in page space
        let at = |[fx, fy]: [f32; 2]| frame.to_page(fx * vw, vh - fy * vh);
        for l in lines {
            let text = writable(&l.text);
            if text.is_empty() {
                continue;
            }
            let [lt, rt, _, lb] = l.quad;
            // sizes in points, as the reader sees them
            let (dx, dy) = ((rt[0] - lt[0]) * vw, (rt[1] - lt[1]) * vh);
            let width = dx.hypot(dy);
            let height = ((lb[0] - lt[0]) * vw).hypot((lb[1] - lt[1]) * vh);
            if width < 1.0 || height < 1.0 {
                continue;
            }
            // reader's angle, counter-clockwise (picture y grows down)
            let angle = (-dy).atan2(dx).to_degrees();
            let size = height * 0.8;
            let mut written =
                self.write_line(&mut pg, &text, size, latin, PdfColor::new(0, 0, 0, 255))?;
            let stretch = if written.width > 0.0 {
                width / written.width
            } else {
                1.0
            };
            let (x, y) = at(lb);
            let turn = angle + frame.turn as f32;
            // the baseline sits a fifth of the box above its bottom edge
            let lift = height * 0.2;
            written.each(|o| {
                if let Some(t) = o.as_text_object_mut() {
                    t.set_render_mode(PdfPageTextRenderMode::Invisible)?;
                }
                o.scale(stretch, 1.0)?;
                o.translate(PdfPoints::ZERO, PdfPoints::new(lift))?;
                o.rotate_counter_clockwise_degrees(turn)?;
                o.translate(PdfPoints::new(x), PdfPoints::new(y))
            })?;
        }
        pg.regenerate_content().map_err(engine)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PageSize;

    fn quad(x0: f32, y0: f32, x1: f32, y1: f32) -> [[f32; 2]; 4] {
        [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
    }

    #[test]
    fn hidden_text_reads_back_and_draws_nothing() {
        if !crate::available() {
            return;
        }
        let mut doc = Document::blank(&[PageSize {
            width: 595.0,
            height: 842.0,
        }])
        .unwrap();
        let before = doc.render(1, 200).unwrap();
        doc.add_hidden_text(
            1,
            &[
                HiddenLine {
                    text: "Potassium 5.3 mmol/L".into(),
                    quad: quad(0.1, 0.1, 0.6, 0.13),
                },
                HiddenLine {
                    text: "البوتاسيوم 5.3 ملمول/ل".into(),
                    quad: quad(0.3, 0.2, 0.9, 0.23),
                },
            ],
        )
        .unwrap();
        let after = doc.render(1, 200).unwrap();
        assert_eq!(before.rgba, after.rgba, "the page looks the same");
        let doc = Document::from_bytes(doc.to_bytes().unwrap()).unwrap();
        let text = doc.page_text(1).unwrap();
        assert!(text.contains("Potassium 5.3 mmol/L"), "{text}");
        assert!(text.contains("البوتاسيوم"), "{text}");
        assert!(text.contains("ملمول/ل"), "{text}");
    }

    #[test]
    fn hidden_text_sits_where_the_box_is() {
        if !crate::available() {
            return;
        }
        let mut doc = Document::blank(&[PageSize {
            width: 600.0,
            height: 800.0,
        }])
        .unwrap();
        doc.add_hidden_text(
            1,
            &[HiddenLine {
                text: "Glucose 104".into(),
                quad: quad(0.5, 0.5, 0.75, 0.525),
            }],
        )
        .unwrap();
        let pg = doc.page(1).unwrap();
        let obj = pg.objects().iter().next().expect("one object");
        let b = obj.bounds().unwrap();
        // x 300..450, y (from the bottom) 380..400
        assert!((b.left().value - 300.0).abs() < 6.0, "{b:?}");
        assert!((b.right().value - 450.0).abs() < 6.0, "{b:?}");
        assert!(b.bottom().value > 375.0 && b.top().value < 405.0, "{b:?}");
    }
}
