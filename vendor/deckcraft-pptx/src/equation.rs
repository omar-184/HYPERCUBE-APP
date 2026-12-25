//! Equations as a presentation keeps them in memory. A file gives the size, the color and the
//! side of an equation inside its markup; here they are properties of the run and its paragraph,
//! so that the usual commands change them, and go back into the markup when they were changed.
//! In the text an equation is one character, so that it is deleted and stepped over as a whole.

use craft_math::math::MathJc;
use craft_xml::{El, Node};
use deckcraft_model::text::{Align, Paragraph, Run, RunKind};
use deckcraft_model::{ColorRef, Fill};

/// The character an equation stands for in its paragraph (the object replacement character).
pub const MATH_CHAR: char = '\u{FFFC}';

const MATH_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";

fn tree(omml: &str) -> Option<El> {
    craft_xml::parse(omml.as_bytes()).ok().filter(|e| matches!(e.name.as_str(), "m:oMath" | "m:oMathPara"))
}

/// The equation on one line, as it is written with plain letters: `(a)/(b)`.
pub fn plain(omml: &str) -> Option<String> {
    let math = craft_math::omml::read_str(omml)?;
    Some(craft_math::math::to_linear(&math.nodes)).filter(|t| !t.is_empty())
}

/// The size and color all letters of an equation share, if they do.
fn looks(math: &El) -> (Option<f64>, Option<ColorRef>) {
    let mut sizes = Vec::new();
    let mut colors = Vec::new();
    for r in math.find_all("m:r") {
        let pr = r.child("a:rPr");
        sizes.push(pr.and_then(|p| p.attr_f64("sz")).filter(|s| (100.0..=400_000.0).contains(s)).map(|s| s / 100.0));
        colors.push(pr.and_then(|p| p.child("a:solidFill")).and_then(craft_drawingml::read::color));
    }
    let shared_size = sizes.first().copied().flatten().filter(|s| sizes.iter().all(|x| *x == Some(*s)));
    let shared_color = colors.first().cloned().flatten().filter(|c| colors.iter().all(|x| x.as_ref() == Some(c)));
    (shared_size, shared_color.map(crate::convert::color_ref_from))
}

fn solid(run: &Run) -> Option<ColorRef> {
    match &run.props.fill {
        Some(Fill::Solid { color }) => Some(color.clone()),
        _ => None,
    }
}

/// Takes what an equation read from a file has in its markup out into the run. One that cannot
/// be read stays the text it was.
pub(crate) fn lift(run: &mut Run) {
    let RunKind::Math { omml } = &run.kind else { return };
    let Some(math) = tree(omml).filter(|_| plain(omml).is_some()) else { return };
    let (size, color) = looks(&math);
    run.props.size = size;
    run.props.fill = color.map(|color| Fill::Solid { color });
    run.text = MATH_CHAR.into();
}

/// The text and markup to write for an equation.
pub(crate) fn settle(run: &Run, omml: &str) -> (String, String) {
    let text = plain(omml).unwrap_or_else(|| run.text.clone());
    let Some(mut math) = tree(omml) else { return (text, omml.to_string()) };
    let (size, color) = looks(&math);
    let (new_size, new_color) = (run.props.size, solid(run));
    // To a hundredth of a point, as files have it.
    let same_size = size.map(|s| (s * 100.0).round()) == new_size.map(|s| (s * 100.0).round());
    if same_size && color == new_color {
        return (text, omml.to_string());
    }
    let size = (!same_size).then(|| new_size.map(|s| (s * 100.0).round().clamp(100.0, 400_000.0)));
    let color = (color != new_color).then(|| {
        new_color.map(|c| {
            let mut w = craft_xml::Writer::new();
            craft_drawingml::write::solid(&mut w, &crate::convert::color_ref_to(&c));
            craft_xml::parse(w.finish().as_bytes()).unwrap_or_default()
        })
    });
    paint(&mut math, &size, &color);
    if !math.has_attr("xmlns:m") {
        math.set_attr("xmlns:m", MATH_NS);
    }
    (text, math.to_xml())
}

/// Gives every letter of an equation a size and a color: `Some(None)` takes it away, `None`
/// leaves it.
fn paint(e: &mut El, size: &Option<Option<f64>>, color: &Option<Option<El>>) {
    if e.name == "m:r" && e.child("a:rPr").is_none() {
        // After the maths' own properties, before the text.
        let at = usize::from(matches!(e.children.first(), Some(Node::El(c)) if c.name == "m:rPr"));
        e.children.insert(at, Node::El(El::new("a:rPr")));
    }
    if e.name == "a:rPr" {
        match size {
            Some(Some(s)) => e.set_attr("sz", s),
            Some(None) => drop(e.remove_attr("sz")),
            None => {}
        }
        if let Some(color) = color {
            const FILLS: [&str; 6] = ["a:noFill", "a:solidFill", "a:gradFill", "a:blipFill", "a:pattFill", "a:grpFill"];
            e.children.retain(|c| !matches!(c, Node::El(c) if FILLS.contains(&c.name.as_str())));
            let at = usize::from(matches!(e.children.first(), Some(Node::El(c)) if c.name == "a:ln"));
            if let Some(fill) = color {
                e.children.insert(at, Node::El(fill.clone()));
            }
        }
        return;
    }
    for c in e.elements_mut() {
        paint(c, size, color);
    }
}

/// The equation of a paragraph that has nothing else and stands on a line of its own.
fn alone(p: &Paragraph) -> Option<&str> {
    let mut runs = p.runs.iter().filter(|r| !r.text.is_empty());
    let (Some(run), None) = (runs.next(), runs.next()) else { return None };
    match &run.kind {
        RunKind::Math { omml } if omml.trim_start().starts_with("<m:oMathPara") => Some(omml),
        _ => None,
    }
}

fn side(omml: &str) -> Option<Align> {
    Some(match craft_math::omml::read_str(omml)?.jc {
        MathJc::Left => Align::Left,
        MathJc::Right => Align::Right,
        MathJc::Center | MathJc::CenterGroup => Align::Center,
    })
}

/// The side an equation stands on becomes that of its paragraph.
pub(crate) fn lift_side(p: &mut Paragraph) {
    if let Some(align) = alone(p).and_then(side) {
        p.props.align = Some(align);
    }
}

/// The side of the paragraph goes back into the markup when it was changed.
pub(crate) fn settle_side(p: &Paragraph) -> Option<String> {
    let omml = alone(p)?;
    let (now, jc) = match p.props.align? {
        Align::Center => (Align::Center, "center"),
        Align::Right => (Align::Right, "right"),
        _ => (Align::Left, "left"),
    };
    if side(omml)? == now {
        return None;
    }
    let mut math = tree(omml)?;
    let jc = El::new("m:jc").with_attr("m:val", jc);
    math.children.retain(|c| !matches!(c, Node::El(c) if c.name == "m:oMathParaPr"));
    math.children.insert(0, Node::El(El::new("m:oMathParaPr").with_child(jc)));
    if !math.has_attr("xmlns:m") {
        math.set_attr("xmlns:m", MATH_NS);
    }
    Some(math.to_xml())
}
