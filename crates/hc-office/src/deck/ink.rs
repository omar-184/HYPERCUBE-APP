//! Ink of a saved file. PowerPoint files get each stroke as a line of its
//! own in a group, so that every program shows it; opened again the group
//! is ink once more, for the eraser and for Ink to Shape.

use deckcraft_engine::cmd::points::parse;
use deckcraft_engine::geom::Xfrm;
use deckcraft_engine::model::style::{ColorBase, Fill};
use deckcraft_engine::model::{Geom, InkStroke, Shape};

use super::*;

/// Makes ink of every group that was ink when it was saved.
pub(super) fn wet(doc: &mut Presentation) {
    let (wide, high) = (doc.slide_size.width, doc.slide_size.height);
    for slide in &mut doc.slides {
        let found: Vec<(usize, Vec<InkStroke>)> = slide
            .shapes
            .iter()
            .enumerate()
            .filter_map(|(i, s)| Some((i, strokes(s)?)))
            .collect();
        if found.is_empty() {
            continue;
        }
        let shapes = &mut Arc::make_mut(slide).shapes;
        for (i, strokes) in found {
            if let Some(shape) = shapes.get_mut(i) {
                shape.kind = ShapeKind::Ink { strokes };
                shape.xfrm = Some(Xfrm::new(0.0, 0.0, wide, high));
            }
        }
    }
}

/// The strokes of a group that holds nothing but ink, where they stand on
/// the slide.
fn strokes(group: &Shape) -> Option<Vec<InkStroke>> {
    let ShapeKind::Group { children, child } = &group.kind else {
        return None;
    };
    let at = group.xfrm?;
    let plain = at.rot == 0.0 && !at.flip_h && !at.flip_v;
    if group.name != "Ink" || !plain || children.is_empty() {
        return None;
    }
    let part = |of: f64, whole: f64| if whole > 0.0 { of / whole } else { 1.0 };
    let (sx, sy) = (part(at.w, child.w), part(at.h, child.h));
    let mut out = Vec::new();
    for s in children {
        let number = s.name.strip_prefix("Ink ")?;
        number.parse::<u32>().ok()?;
        let x = s.xfrm.filter(|x| x.rot == 0.0)?;
        let (Geom::Custom { paths }, Some(line)) = (&s.geom, &s.line) else {
            return None;
        };
        let [path] = paths.as_slice() else {
            return None;
        };
        let Some(Fill::Solid { color }) = &line.fill else {
            return None;
        };
        let ColorBase::Rgb { rgb } = color.base else {
            return None;
        };
        let (px, py) = (part(x.w, path.w), part(x.h, path.h));
        let points: Vec<(f64, f64, f32)> = parse(&path.d)
            .iter()
            .filter_map(|seg| seg.end())
            .map(|p| {
                (
                    at.x + (x.x + p.x * px - child.x) * sx,
                    at.y + (x.y + p.y * py - child.y) * sy,
                    1.0,
                )
            })
            .collect();
        if points.len() < 2 {
            return None;
        }
        out.push(InkStroke {
            points,
            color: rgb,
            width: line.width.unwrap_or(1.0),
            highlighter: !color.mods.is_empty(),
        });
    }
    Some(out)
}
