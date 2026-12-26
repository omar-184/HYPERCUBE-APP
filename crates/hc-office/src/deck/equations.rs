//! Equations on slides. The engine keeps those of a file but neither draws
//! nor makes any, so its text layout asks here how one looks (see
//! vendor/deckcraft-text), and they are written with LaTeX, with plain
//! signs (`(a+b)/c`), or taken from a list. The Word editor's engine sets
//! them, so that they look the same in a document and on a slide.

use std::collections::HashMap;
use std::sync::Mutex;

use craft_math::math::{parse_linear, to_linear};
use craft_math::math_latex::{parse_latex_checked, to_latex};
use craft_math::omml::{MATH_NS, parse, read_str, write_omath_drawingml};
use craft_xml::El;
use deckcraft_engine::model::text::{Paragraph, Run, RunKind};
use deckcraft_engine::model::{Shape, Slide, edit, walk};
use deckcraft_fonts::FontFace;
use deckcraft_text::{MATH_CHAR, MathAsk, MathBar, MathBox, MathGlyphs, set_math};
use wordcraft_engine::doc::math::{Arg, Math, MathProps};
use wordcraft_engine::doc::math_edit::each_run_mut;
use wordcraft_engine::doc::props::{CharProps, Rgb, TextColor};
use wordcraft_engine::layout::math::{MItem, layout_equation};
use wordcraft_engine::math_gallery::BUILT_INS;
use wordcraft_fonts::FaceRef;

use super::*;

const INSERT: &str = "insert.equation";
const EDIT: &str = "equation.edit";

/// Asked for by the names the Word editor's equation has.
const PARAMS: &str = "{latex?: string, linear?: string, builtin?: pythagoras|area|quadratic|binomial|expansion|euler|derivative|taylor|gaussian|fourier|trig1|trig2|normal|bayes}";

/// The tools for equations.
pub(super) fn own() -> [Raw; 2] {
    let raw = |id, label| Raw {
        engine: 'D',
        id,
        label,
        place: "Insert › Symbols".into(),
        params: PARAMS,
    };
    [raw(INSERT, "Equation"), raw(EDIT, "Edit Equation")]
}

pub(super) fn is_tool(id: &str) -> bool {
    [INSERT, EDIT].contains(&id)
}

/// Lets the slides' text layout ask here for equations.
pub(super) fn known() {
    set_math(laid);
}

/// How many equations are remembered as they were laid out.
const KEPT: usize = 256;
type Asked = (String, u64, u64, bool, bool);

fn laid(ask: &MathAsk) -> Option<Arc<MathBox>> {
    static DONE: Mutex<Option<HashMap<Asked, Option<Arc<MathBox>>>>> = Mutex::new(None);
    let key = (
        ask.omml.to_string(),
        ask.size.to_bits(),
        ask.scale.to_bits(),
        ask.sized,
        ask.colored,
    );
    let mut done = DONE.lock().unwrap_or_else(|e| e.into_inner());
    let done = done.get_or_insert_default();
    if let Some(known) = done.get(&key) {
        return known.clone();
    }
    if done.len() >= KEPT {
        done.clear();
    }
    let new = lay(ask).map(Arc::new);
    done.insert(key, new.clone());
    new
}

/// Stands for the color of the text; no equation has it of itself.
const OF_TEXT: Rgb = Rgb(1, 2, 3);

fn lay(ask: &MathAsk) -> Option<MathBox> {
    crate::word::fonts();
    let read = read_str(ask.omml)?;
    // Both engines have the same tree, each as a type of its own.
    let mut nodes: Arg = serde_json::from_value(serde_json::to_value(&read.nodes).ok()?).ok()?;
    if nodes.is_empty() {
        return None;
    }
    each_run_mut(&mut nodes, &mut |r| {
        r.size = r.size.filter(|_| !ask.sized).map(|s| s * ask.scale as f32);
        r.color = r.color.filter(|_| !ask.colored);
    });
    let look = CharProps {
        font: Some("Cambria Math".into()),
        size: Some(ask.size as f32),
        color: Some(TextColor::Rgb(OF_TEXT)),
        ..CharProps::default()
    };
    let math = Math {
        nodes,
        ..Math::default()
    };
    // One that is wider than its box runs over it, as in PowerPoint.
    let wide = 1e5;
    let set = layout_equation(
        &math,
        "",
        &(&look).into(),
        on_own_line(ask.omml),
        wide,
        &MathProps::default(),
        &mut 0,
    );
    let mut made = MathBox {
        width: f64::from(set.width),
        ascent: f64::from(set.ascent),
        descent: f64::from(set.descent),
        ..MathBox::default()
    };
    for item in set.items {
        put(&mut made, item)?;
    }
    Some(made)
}

fn put(made: &mut MathBox, item: MItem) -> Option<()> {
    let paint = |c: Rgb| (c != OF_TEXT).then(|| deckcraft_engine::model::Rgba::rgb(c.0, c.1, c.2));
    let mut bar = |x0: f32, y0: f32, x1: f32, y1: f32, c: Rgb| {
        made.bars.push(MathBar {
            // Up is more there, down is more here.
            rect: Rect::new(x0.into(), (-y1).into(), x1.into(), (-y0).into()),
            color: paint(c),
        });
    };
    match item {
        MItem::Glyphs {
            face,
            size,
            color,
            synth_bold,
            synth_italic,
            glyphs,
            ..
        } => made.glyphs.push(MathGlyphs {
            face: same_face(face)?,
            size: size.into(),
            color: paint(color),
            fake_bold: synth_bold,
            fake_italic: synth_italic,
            glyphs: glyphs
                .into_iter()
                .map(|(id, x, y)| (id, x.into(), (-y).into()))
                .collect(),
        }),
        MItem::Rect { x, y, w, h, color } => bar(x, y, x + w, y + h, color),
        MItem::Line {
            x0,
            y0,
            x1,
            y1,
            width,
            color,
            dotted,
        } => {
            let half = (width / 2.0).max(0.1);
            let (dx, dy) = (x1 - x0, y1 - y0);
            if !dotted && (dx.abs() < 0.01 || dy.abs() < 0.01) {
                let (l, r) = (x0.min(x1), x0.max(x1));
                let (b, t) = (y0.min(y1), y0.max(y1));
                if dy.abs() < 0.01 {
                    bar(l, b - half, r, t + half, color);
                } else {
                    bar(l - half, b, r + half, t, color);
                }
                return Some(());
            }
            // A slope of small squares; the letters' own strokes are far
            // wider than its steps.
            let step = if dotted { half * 4.0 } else { half * 0.5 };
            let n = (dx.hypot(dy) / step).ceil().clamp(1.0, 2000.0);
            for i in 0..=n as u32 {
                let t = i as f32 / n;
                let (x, y) = (x0 + dx * t, y0 + dy * t);
                bar(x - half, y - half, x + half, y + half, color);
            }
        }
        // Empty places are only shown while one types in them.
        MItem::ScreenOnly(_) => {}
    }
    Some(())
}

/// A face of the Word editor's fonts among those of the slides: the letters
/// of an equation go by their numbers in it, so it must be the same file.
fn same_face(face: FaceRef) -> Option<Arc<FontFace>> {
    static KNOWN: Mutex<Option<HashMap<u32, Option<Arc<FontFace>>>>> = Mutex::new(None);
    let face = face.get();
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let known = known.get_or_insert_default();
    if let Some(found) = known.get(&face.id()) {
        return found.clone();
    }
    let db = FontDb::global();
    let find = || {
        let found = db.face(&face.family, &face.style);
        (found.index() == face.index() && found.data() == face.data()).then_some(found)
    };
    let found = find().or_else(|| {
        db.add_font(face.data().to_vec());
        find()
    });
    known.insert(face.id(), found.clone());
    found
}

/// Whether an equation has a line of its own, and stands larger.
fn on_own_line(omml: &str) -> bool {
    omml.trim_start().starts_with("<m:oMathPara")
}

fn omml_of(run: &Run) -> Option<&str> {
    match &run.kind {
        RunKind::Math { omml } if !omml.is_empty() => Some(omml),
        _ => None,
    }
}

/// An equation in plain letters on one line; empty when it cannot be read.
fn plain(omml: &str) -> String {
    read_str(omml)
        .map(|m| to_linear(&m.nodes))
        .unwrap_or_default()
}

fn spell(body: &mut TextBody) {
    for run in body.paragraphs.iter_mut().flat_map(|p| &mut p.runs) {
        if let Some(omml) = omml_of(run) {
            let text = plain(omml);
            if !text.is_empty() {
                run.text = text;
            }
        }
    }
}

fn has_any(body: &TextBody) -> bool {
    let mut runs = body.paragraphs.iter().flat_map(|p| &p.runs);
    runs.any(|r| omml_of(r).is_some())
}

/// A text with its equations in plain letters.
pub(super) fn spelled(body: &TextBody) -> String {
    if !has_any(body) {
        return body.text();
    }
    let mut body = body.clone();
    spell(&mut body);
    body.text()
}

/// A slide's title, with its equations in plain letters.
pub(super) fn title(slide: &Arc<Slide>) -> String {
    let title = slide.shapes.iter();
    let title = title.filter(|s| s.ph_type().is_some_and(|p| p.is_title()));
    let in_it: Vec<String> = title
        .take(1)
        .flat_map(bodies)
        .flat_map(|b| b.paragraphs.iter().flat_map(|p| &p.runs))
        .filter_map(omml_of)
        .map(plain)
        .collect();
    filled(&slide.title(), &in_it)
}

fn bodies(shape: &Shape) -> Vec<&TextBody> {
    let cells = match &shape.kind {
        ShapeKind::Table(t) => t.rows.iter().flat_map(|r| &r.cells).collect(),
        _ => Vec::new(),
    };
    let cells = cells.into_iter().map(|c| &c.text);
    shape.text.iter().chain(cells).collect()
}

/// The presentation with its equations in plain letters behind what is
/// drawn, for the words of a PDF file. They look the same.
pub(super) fn spelled_out(doc: &Arc<Presentation>) -> Arc<Presentation> {
    fn change(shapes: &mut [Shape]) {
        for shape in shapes {
            if let Some(body) = &mut shape.text {
                spell(body);
            }
            match &mut shape.kind {
                ShapeKind::Table(t) => {
                    for cell in t.rows.iter_mut().flat_map(|r| &mut r.cells) {
                        spell(&mut cell.text);
                    }
                }
                ShapeKind::Group { children, .. } => change(children),
                _ => {}
            }
        }
    }
    let mut out = doc.clone();
    for (i, slide) in doc.slides.iter().enumerate() {
        let mut any = false;
        walk(&slide.shapes, &mut |s, _| {
            any |= bodies(s).into_iter().any(has_any);
        });
        if any && let Some(slide) = Arc::make_mut(&mut out).slides.get_mut(i) {
            change(&mut Arc::make_mut(slide).shapes);
        }
    }
    out
}

/// The markup for what a person gave. `alone`: on a line of its own.
fn markup(given: &Value, alone: bool) -> Result<String> {
    let said = |key: &str| given[key].as_str().map(str::trim).filter(|t| !t.is_empty());
    let nodes = if let Some(latex) = said("latex") {
        // Copied out of a text it often still has its dollar signs.
        let latex = latex.trim_matches('$');
        parse_latex_checked(latex)
            .map_err(|what| OfficeError(format!("LaTeX: {what} is not known here")))?
    } else if let Some(linear) = said("linear") {
        parse_linear(linear)
    } else if let Some(name) = said("builtin") {
        let found = BUILT_INS.iter().find(|(id, ..)| *id == name);
        let (_, _, linear) = found.ok_or_else(|| fail(format!("{name}: no such equation")))?;
        parse_linear(linear)
    } else {
        return Err(fail("Write the equation first."));
    };
    if nodes.is_empty() {
        return Err(fail("Write the equation first."));
    }
    // The size and color are those of the text it stands in.
    let made = parse(&write_omath_drawingml(&nodes, f32::NAN));
    let mut made = made.ok_or_else(|| fail("The equation cannot be written."))?;
    slant(&mut made);
    if alone {
        let side = El::new("m:jc").with_attr("m:val", "centerGroup");
        made = El::new("m:oMathPara")
            .with_child(El::new("m:oMathParaPr").with_child(side))
            .with_child(made);
    }
    Ok(made.with_attr("xmlns:m", MATH_NS).to_xml())
}

/// PowerPoint slants a letter of an equation where its own properties say
/// so, and always writes that; the maths' own say it another way.
fn slant(e: &mut El) {
    if e.is("m:r") {
        let own = e.child("m:rPr");
        let is = |name: &str| own.is_some_and(|p| p.child(name).is_some());
        if !is("m:sty")
            && !is("m:nor")
            && let Some(look) = e.child_mut("a:rPr")
        {
            look.set_attr("i", 1);
        }
    }
    e.elements_mut().for_each(slant);
}

/// Where an equation is: its shape, and its place in the text.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Place {
    shape: ShapeId,
    paragraph: usize,
    run: usize,
}

impl Deck {
    /// The equation that is picked: the one selected or beside the caret,
    /// or the first of the shape that is picked.
    fn equation_here(&self) -> Option<(Place, &str)> {
        let st = self.state();
        let sel = &st.selection;
        let text = sel.text.as_ref();
        if text.is_some_and(|t| t.notes || t.cell.is_some()) {
            return None;
        }
        let id = text.map(|t| t.shape).or(match sel.shapes[..] {
            [one] => Some(one),
            _ => None,
        })?;
        let body = st.shape(id)?.text.as_ref()?;
        let (from, to) = text.map_or(((0, 0), (usize::MAX, 0)), TextSel::ordered);
        for (paragraph, p) in body.paragraphs.iter().enumerate() {
            let mut at = 0;
            for (run, r) in p.runs.iter().enumerate() {
                let ends = at + r.char_len();
                if let Some(omml) = omml_of(r)
                    && (paragraph, ends) >= from
                    && (paragraph, at) <= to
                {
                    let place = Place {
                        shape: id,
                        paragraph,
                        run,
                    };
                    return Some((place, omml));
                }
                at = ends;
            }
        }
        None
    }

    /// Why a tool for equations cannot be used now.
    pub(super) fn equation_off(&self, id: &str) -> Option<String> {
        let text = self.state().selection.text.as_ref();
        if id == EDIT {
            let none = self.equation_here().is_none();
            return none.then(|| "first click an equation".into());
        }
        // The file's writer has no equations there.
        if text.is_some_and(|t| t.cell.is_some()) {
            return Some("equations cannot stand in a table; click beside it first".into());
        }
        text.is_some_and(|t| t.notes)
            .then(|| "equations cannot stand in the notes".into())
    }

    /// What a form for a tool starts from: the equation or zoom that is picked.
    pub fn now(&self, id: &str, key: &str) -> String {
        if zooms::is_tool(id) {
            return self.zoom_now(key);
        }
        if id != EDIT || key != "latex" {
            return String::new();
        }
        self.equation_here()
            .and_then(|(_, omml)| read_str(omml))
            .map(|m| to_latex(&m.nodes))
            .unwrap_or_default()
    }

    pub(super) fn use_equation(&mut self, id: &str, given: &[(String, String)]) -> Result<String> {
        let mut params = tools::params(tools::find(Self::tools(), id)?, given)?;
        if let Some(why) = self.equation_off(id) {
            return Err(OfficeError(why));
        }
        if id == EDIT {
            // The form starts with the LaTeX there is. Left as it was, it
            // gives way to what was written or chosen under it.
            let other = ["linear", "builtin"].map(|k| params[k].as_str().unwrap_or_default());
            if other.iter().any(|t| !t.trim().is_empty())
                && params["latex"].as_str() == Some(&self.now(EDIT, "latex"))
            {
                params["latex"] = Value::Null;
            }
            let Some((place, old)) = self.equation_here() else {
                return Ok(String::new());
            };
            let new = markup(&params, on_own_line(old))?;
            self.in_one("Edit Equation", |d| d.write_equation(place, new))?;
        } else {
            // Read before anything is changed.
            markup(&params, true)?;
            self.in_one("Equation", |d| d.insert_equation(&params))?;
        }
        Ok(String::new())
    }

    fn insert_equation(&mut self, given: &Value) -> Result<()> {
        let typing = self.state().selection.text.is_some();
        if !typing {
            // In the middle of the slide; it grows down with its text.
            let (w, h) = self.size();
            let wide = (w * 0.6).max(120.0);
            let left = (w - wide) / 2.0;
            // Under the equations that already stand there, while there is room.
            let mut top = h / 2.0 - 30.0;
            let mut others = self.equation_boxes();
            others.sort_by(|a, b| a[1].total_cmp(&b[1]));
            for [x, y, bw, bh] in others {
                let beside = x + bw <= left || x >= left + wide;
                let apart = y + bh <= top || y >= top + 60.0;
                if !beside && !apart && y + bh + 66.0 <= h {
                    top = y + bh + 6.0;
                }
            }
            self.run(
                "insert.textBox",
                json!({ "rect": [left, top, wide, 60.0], "text": "" }),
            )?;
        }
        // It takes the place of what is selected.
        self.run("text.insert", json!({ "text": MATH_CHAR.to_string() }))?;
        let st = self.state();
        let t = st.selection.text.clone();
        let t = t.ok_or_else(|| fail("Click in a text first."))?;
        let (paragraph, after) = t.caret;
        let alone = st
            .shape(t.shape)
            .and_then(|s| s.text.as_ref())
            .and_then(|b| b.paragraphs.get(paragraph))
            .is_some_and(|p| p.char_len() == 1);
        let omml = markup(given, alone)?;
        self.s
            .edit(|doc, sel| {
                if let Some(p) = paragraph_at(doc, sel.slide, t.shape, paragraph) {
                    swap(p, after.saturating_sub(1), omml);
                    if alone {
                        p.props.align = Some(EngineAlign::Center);
                    }
                }
                Ok(())
            })
            .map_err(fail)?;
        self.settle_box()?;
        if !typing {
            self.run("text.exit", json!({}))?;
            self.pick(t.shape.0);
        }
        Ok(())
    }

    fn write_equation(&mut self, at: Place, omml: String) -> Result<()> {
        self.s
            .edit(|doc, sel| {
                if let Some(run) = paragraph_at(doc, sel.slide, at.shape, at.paragraph)
                    .and_then(|p| p.runs.get_mut(at.run))
                {
                    run.kind = RunKind::Math { omml };
                }
                Ok(())
            })
            .map_err(fail)?;
        let typing = self.state().selection.text.is_some();
        if !typing {
            self.run("text.edit", json!({ "id": at.shape.0 }))?;
        }
        self.settle_box()?;
        if !typing {
            self.run("text.exit", json!({}))?;
            self.pick(at.shape.0);
        }
        Ok(())
    }

    /// Where the boxes with an equation stand on this slide.
    fn equation_boxes(&self) -> Vec<[f32; 4]> {
        let st = self.state();
        let Some(slide) = st.doc.slides.get(st.selection.slide) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        walk(&slide.shapes, &mut |s, _| {
            let runs = s.text.iter().flat_map(|b| &b.paragraphs);
            if runs.flat_map(|p| &p.runs).any(|r| omml_of(r).is_some()) {
                let at = cmd::xfrm_of(&st.doc, &st.selection, s);
                found.push([at.x, at.y, at.w, at.h].map(|v| v as f32));
            }
        });
        found
    }

    /// Makes the box that is typed in fit its text, as after typing.
    fn settle_box(&mut self) -> Result<()> {
        self.run("text.insert", json!({ "text": "" })).map(|_| ())
    }

    /// Puts the equations of what is selected in a text the engine gives of
    /// it, where it has a sign for each.
    pub(super) fn with_equations(&self) -> Vec<String> {
        let st = self.state();
        let mut found = Vec::new();
        let mut all = |body: &TextBody| {
            let runs = body.paragraphs.iter().flat_map(|p| &p.runs);
            found.extend(runs.filter_map(omml_of).map(plain));
        };
        if let Some(t) = &st.selection.text {
            let (a, b) = t.ordered();
            if let Some(body) = st.shape(t.shape).and_then(|s| s.text.as_ref()) {
                all(&edit::slice(body, a, b));
            }
            return found;
        }
        for shape in st.selected_shapes() {
            walk(std::slice::from_ref(shape), &mut |s, _| {
                bodies(s).into_iter().for_each(&mut all);
            });
        }
        found
    }
}

/// Puts these equations where a text has a sign for each.
pub(super) fn filled(text: &str, equations: &[String]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut next = equations.iter();
    for c in text.chars() {
        match (c == MATH_CHAR).then(|| next.next()).flatten() {
            Some(equation) => out.push_str(equation),
            None => out.push(c),
        }
    }
    out
}

fn paragraph_at(
    doc: &mut Presentation,
    slide: usize,
    shape: ShapeId,
    paragraph: usize,
) -> Option<&mut Paragraph> {
    let slide = Arc::make_mut(doc.slides.get_mut(slide)?);
    let body = slide.shape_mut(shape)?.text.as_mut()?;
    body.paragraphs.get_mut(paragraph)
}

/// Makes the letter at this place of a paragraph an equation.
fn swap(p: &mut Paragraph, at: usize, omml: String) {
    let mut body = TextBody {
        paragraphs: vec![std::mem::take(p)],
        ..TextBody::default()
    };
    let props = edit::props_at(&body, (0, at + 1));
    edit::delete(&mut body, (0, at), (0, at + 1));
    let run = Run {
        text: MATH_CHAR.into(),
        props,
        kind: RunKind::Math { omml },
    };
    let made = TextBody {
        paragraphs: vec![Paragraph {
            runs: vec![run],
            ..Paragraph::default()
        }],
        ..TextBody::default()
    };
    edit::insert_body(&mut body, (0, at), &made);
    *p = body.paragraphs.swap_remove(0);
}
