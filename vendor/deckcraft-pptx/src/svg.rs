//! SVG pictures: PowerPoint keeps the SVG file beside a PNG drawn from it.
//! DeckCraft's model has a place for the PNG only, so the SVG stays among the
//! media of the presentation, and its name tells which PNG it belongs to.

use std::cell::RefCell;
use std::collections::HashMap;

use deckcraft_model::{MediaId, MediaItem, Presentation};

const TYPE: &str = "image/svg+xml";

thread_local! {
    /// PNG and SVG of the presentation that is read or written now. No SVG:
    /// pictures of the file share the PNG and have different ones.
    static PAIRS: RefCell<HashMap<u32, Option<u32>>> = RefCell::new(HashMap::new());
}

fn name_for(png: MediaId) -> String {
    format!("drawing-of-{}.svg", png.0)
}

/// The SVG file that belongs to a PNG.
pub fn svg_of(p: &Presentation, png: MediaId) -> Option<&MediaItem> {
    let name = name_for(png);
    p.media.iter().find(|m| m.content_type == TYPE && m.name == name)
}

/// Keeps an SVG file beside the PNG drawn from it.
pub fn add_svg(p: &mut Presentation, png: MediaId, svg: std::sync::Arc<Vec<u8>>) {
    if svg_of(p, png).is_some() {
        return;
    }
    if let Some(id) = p.alloc_id() {
        let (name, content_type) = (name_for(png), TYPE.into());
        p.media.push(MediaItem { id: MediaId(id), name, content_type, data: svg, link: None });
    }
}

/// Before a presentation is read.
pub(crate) fn begin() {
    PAIRS.with_borrow_mut(HashMap::clear);
}

/// A picture that is read has these two.
pub(crate) fn met(png: MediaId, svg: u32) {
    PAIRS.with_borrow_mut(|pairs| {
        let kept = pairs.entry(png.0).or_insert(Some(svg));
        if *kept != Some(svg) {
            *kept = None;
        }
    });
}

/// After a presentation is read: each SVG that was met tells its PNG.
pub(crate) fn settle(p: &mut Presentation) {
    let mut pairs: Vec<(u32, u32)> = PAIRS.take().into_iter().filter_map(|(png, svg)| Some((png, svg?))).collect();
    pairs.sort_unstable();
    for (png, svg) in pairs {
        let data = p.media.iter().find(|m| m.id.0 == svg && m.link.is_none()).map(|m| m.data.clone());
        if let Some(data) = data {
            add_svg(p, MediaId(png), data);
        }
    }
}

/// Before a presentation is written.
pub(crate) fn begin_writing(p: &Presentation) {
    let drawn = p.media.iter().filter(|m| m.content_type == TYPE).filter_map(|m| {
        let png = m.name.strip_prefix("drawing-of-")?.strip_suffix(".svg")?;
        Some((png.parse().ok()?, Some(m.id.0)))
    });
    PAIRS.set(drawn.collect());
}

/// The SVG of a picture that is written.
pub(crate) fn found(png: MediaId) -> Option<u32> {
    PAIRS.with_borrow(|pairs| pairs.get(&png.0).copied().flatten())
}
