//! SVG pictures: drawings kept as shapes, sharp at any size.
//!
//! The editors hold pictures of dots, so an SVG file goes in as a PNG drawn
//! from it, finer than it is shown. A presentation is saved with the SVG
//! beside the PNG, as PowerPoint does, which then shows the SVG itself.
//! Nothing a drawing names outside itself is read: no files and no links.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use resvg::{tiny_skia, usvg};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::{OfficeError, Result};

/// The largest SVG file that is read.
const MOST: usize = 32 * 1024 * 1024;
/// The longer side of the PNG, in dots: sharp across a whole slide.
const FINE: std::ops::RangeInclusive<f32> = 1200.0..=3000.0;

/// An SVG picture drawn as a PNG, and the size it asks for in points.
pub struct Drawing {
    /// The PNG file.
    pub png: Vec<u8>,
    /// In points.
    pub width: f32,
    /// In points.
    pub height: f32,
}

/// Whether a file's bytes are an SVG picture.
pub fn is_svg(data: &[u8]) -> bool {
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    let start = data.trim_ascii_start();
    let head = &start[..start.len().min(64 * 1024)];
    // `<svg` or, with a name of its own for the kind, `<s:svg`.
    head.starts_with(b"<")
        && (head.windows(4).any(|w| w == b"<svg") || head.windows(4).any(|w| w == b":svg"))
}

/// Families that are there on every computer, tried last.
const CARRIED: [&str; 3] = ["Source Sans 3", "Source Serif 4", "JetBrains Mono"];

/// Finds a font for words of the drawing: the one it names, one that looks
/// like it, or one the app carries. The drawer itself would leave words out
/// whose font is missing.
fn font_for(font: &usvg::Font, db: &usvg::fontdb::Database) -> Option<usvg::fontdb::ID> {
    use usvg::fontdb::{Family, Query, Stretch, Style, Weight};
    let mut names: Vec<&str> = Vec::new();
    for family in font.families() {
        let name = match family {
            usvg::FontFamily::Named(name) => name,
            usvg::FontFamily::Serif => "Times New Roman",
            usvg::FontFamily::Monospace => "Courier New",
            _ => "Arial",
        };
        names.push(name);
        names.extend(deckcraft_fonts::substitutes(name));
    }
    names.extend(match font.families().last() {
        Some(usvg::FontFamily::Serif) => ["Source Serif 4", "Source Sans 3"],
        Some(usvg::FontFamily::Monospace) => ["JetBrains Mono", "Source Sans 3"],
        _ => ["Source Sans 3", "Noto Sans Arabic"],
    });
    let families: Vec<Family> = names.into_iter().map(Family::Name).collect();
    db.query(&Query {
        families: &families,
        weight: Weight(font.weight()),
        stretch: Stretch::Normal,
        style: match font.style() {
            usvg::FontStyle::Normal => Style::Normal,
            _ => Style::Italic,
        },
    })
}

fn fonts() -> Arc<usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    let load = || {
        let mut db = usvg::fontdb::Database::new();
        for (data, _) in crate::word::own_fonts() {
            db.load_font_data(data);
        }
        // The ones that come with the Word editor.
        let carried = wordcraft_fonts::FontDb::global();
        for family in CARRIED {
            for style in ["Regular", "Bold"] {
                db.load_font_data(carried.face(family, style).data().to_vec());
            }
        }
        if cfg!(target_os = "android") {
            db.load_fonts_dir("/system/fonts");
        } else {
            db.load_system_fonts();
        }
        Arc::new(db)
    };
    FONTS.get_or_init(load).clone()
}

/// Draws an SVG picture.
pub fn draw(data: &[u8]) -> Result<Drawing> {
    let fail = |why: String| OfficeError(format!("The SVG picture cannot be read: {why}"));
    if data.len() > MOST {
        return Err(OfficeError("The SVG picture is too large.".into()));
    }
    let mut options = usvg::Options {
        // A picture inside the drawing may be in the file only.
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|_, _| None),
        },
        font_family: "Arial".into(),
        font_resolver: usvg::FontResolver {
            select_font: Box::new(|font, db| font_for(font, db)),
            select_fallback: usvg::FontResolver::default_fallback_selector(),
        },
        ..Default::default()
    };
    // Reading every font of the computer takes a moment.
    if data.windows(5).any(|w| w == b"<text" || w == b":text") {
        options.fontdb = fonts();
    }
    let tree = usvg::Tree::from_data(data, &options).map_err(|e| fail(e.to_string()))?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let long = w.max(h);
    let scale = (long * 2.0).clamp(*FINE.start(), *FINE.end()) / long;
    let dots = |side: f32| (side * scale).ceil().max(1.0) as u32;
    let mut paper = tiny_skia::Pixmap::new(dots(w), dots(h))
        .ok_or_else(|| OfficeError("The SVG picture is too large.".into()))?;
    let to = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&tree, to, &mut paper.as_mut());
    let png = paper.encode_png().map_err(|e| fail(e.to_string()))?;
    // 96 of its units are an inch.
    Ok(Drawing {
        png,
        width: w * 0.75,
        height: h * 0.75,
    })
}

type Sources = Mutex<HashMap<[u8; 32], Arc<Vec<u8>>>>;

/// The SVG files of the PNGs drawn for presentations while the program runs.
fn sources() -> &'static Sources {
    static SOURCES: OnceLock<Sources> = OnceLock::new();
    SOURCES.get_or_init(Sources::default)
}

/// Draws an SVG picture and remembers what its PNG was drawn from.
pub(crate) fn draw_and_remember(data: &[u8]) -> Result<Drawing> {
    let made = draw(data)?;
    let key = Sha256::digest(&made.png).into();
    let mut known = sources().lock().unwrap_or_else(|e| e.into_inner());
    known.insert(key, Arc::new(data.to_vec()));
    Ok(made)
}

/// What a PNG was drawn from in [`draw_and_remember`].
pub(crate) fn source_of(png: &[u8]) -> Option<Arc<Vec<u8>>> {
    let known = sources().lock().unwrap_or_else(|e| e.into_inner());
    if known.is_empty() {
        return None;
    }
    let key: [u8; 32] = Sha256::digest(png).into();
    known.get(&key).cloned()
}

/// The size on a sheet of a drawing `w` by `h` points, in the sheet's dots, 96
/// to the inch: what was asked for, or its own, no wider than Excel makes one.
pub(crate) fn on_sheet(made: &Drawing, wide: Option<f64>, high: Option<f64>) -> (f64, f64) {
    let (w, h) = (f64::from(made.width) / 0.75, f64::from(made.height) / 0.75);
    match (wide, high) {
        (Some(wide), Some(high)) => (wide, high),
        (Some(wide), None) => (wide, h * wide / w),
        (None, Some(high)) => (w * high / h, high),
        (None, None) => {
            let k = (640.0 / w).min(1.0);
            (w * k, h * k)
        }
    }
}

/// Puts a PNG in place of an SVG file that a tool was given by its path, and
/// the size the drawing asks for where the tool takes one.
pub(crate) fn in_place_of_path(tool: &str, given: &mut Map<String, Value>) -> Result<()> {
    if !["insert.picture", "picture.change"].contains(&tool) {
        return Ok(());
    }
    let Some(path) = given.get("path").and_then(Value::as_str) else {
        return Ok(());
    };
    let path = std::path::Path::new(path);
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
    {
        return Ok(());
    }
    let data = std::fs::read(path).map_err(|e| OfficeError(format!("{}: {e}", path.display())))?;
    let made = draw_and_remember(&data)?;
    let name = path.file_stem().map(|n| n.to_string_lossy().into_owned());
    given.remove("path");
    given.insert("data".into(), json!(crate::word::base64(&made.png)));
    given.entry("name").or_insert_with(|| json!(name));
    if tool == "insert.picture" {
        given.entry("width").or_insert_with(|| json!(made.width));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const RED: &[u8] = br##"<?xml version="1.0"?>
<!-- a drawing --><svg xmlns="http://www.w3.org/2000/svg" width="96" height="48">
<rect width="48" height="48" fill="#c00000"/></svg>"##;

    #[test]
    fn a_drawing_is_known_and_drawn_finely() {
        assert!(is_svg(RED) && is_svg(b"\xEF\xBB\xBF <s:svg xmlns:s='x'/>"));
        assert!(!is_svg(b"\x89PNG\r\n") && !is_svg(b"<html/>") && !is_svg(b"about <svg>"));
        let made = draw(RED).unwrap();
        assert_eq!((made.width, made.height), (72.0, 36.0));
        let dots = image::load_from_memory(&made.png).unwrap().to_rgba8();
        assert_eq!(dots.dimensions(), (1200, 600));
        assert_eq!(dots.get_pixel(300, 300).0, [0xC0, 0, 0, 255]);
        assert_eq!(dots.get_pixel(900, 300).0[3], 0);
        assert!(draw(b"<svg").is_err());
    }

    #[test]
    fn its_words_are_drawn_and_other_files_are_not_read() {
        let dark = |svg: &str| {
            let made = draw(svg.as_bytes()).unwrap();
            let dots = image::load_from_memory(&made.png).unwrap().to_rgba8();
            dots.pixels().filter(|p| p.0[3] > 128).count()
        };
        let head = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="50">"#;
        let words = format!(r#"{head}<text x="10" y="30" font-size="24">Lab نتائج</text></svg>"#);
        assert!(dark(&words) > 1000);
        // Also when their font is not there.
        let words = words.replace("<text", "<text font-family='No Such Font'");
        assert!(dark(&words) > 1000);
        let file = std::env::temp_dir().join(format!("hc-svg-{}.png", std::process::id()));
        std::fs::write(&file, draw(RED).unwrap().png).unwrap();
        let link = format!(
            r#"{head}<image width="50" height="50" href="{}"/></svg>"#,
            file.display()
        );
        assert_eq!(dark(&link), 0);
        std::fs::remove_file(&file).ok();
    }
}
