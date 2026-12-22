//! Tools used on the slide itself: the pen and the eraser, free drawing,
//! lines of a table, the points of a shape, and taking a colour from the
//! slide. The engine draws most of them; they are picked up and put down
//! here as in the Word editor.

use deckcraft_engine::HistoryEntry;
use deckcraft_engine::model::{Rgba, Shape, walk};
use deckcraft_engine::tools::{DRAW_TABLE, TABLE_ERASER, is_freeform_tool};
use serde_json::Map;

use super::*;
use crate::word::Trace;

/// A tool in the hand: presses on the slide use it until it is put down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hand {
    /// Writes with the pen or highlighter.
    Pen,
    /// Takes out the strokes it touches.
    Eraser,
    /// Draws a shape of one's own.
    Free,
    /// Draws tables, and lines in them.
    TablePen,
    /// Takes out lines of a table.
    TableEraser,
    /// Moves the points of a shape.
    Points,
    /// Takes a colour from the slide for what is picked.
    Dropper(Paint),
}

impl Hand {
    /// The tool's name among [`Deck::tools`].
    pub fn id(self) -> &'static str {
        match self {
            Self::Pen => PEN,
            Self::Eraser => ERASER,
            Self::Free => FREE,
            Self::TablePen => LINE,
            Self::TableEraser => RUB,
            Self::Points => POINTS,
            Self::Dropper(_) => DROPPER,
        }
    }
}

/// What a colour taken from the slide is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    /// The inside of shapes.
    Fill,
    /// Their outline.
    Outline,
    /// Their text, or the selected words.
    Text,
}

const PEN: &str = "draw.pen";
const ERASER: &str = "draw.eraser";
const DROPPER: &str = "draw.eyedropper";
const FREE: &str = "shape.freeform";
const LINE: &str = "table.drawLine";
const RUB: &str = "table.eraseLine";
const POINTS: &str = "shape.editPoints";
const RULERS: &str = "view.guides";

/// Tools the engine has in its hand but not among its commands.
pub(super) const OWN: [Raw; 4] = [
    Raw {
        engine: 'D',
        id: PEN,
        label: "Draw",
        place: String::new(),
        params: "{tool?: pen|highlighter, color?, width?: pt, points: points}",
    },
    Raw {
        engine: 'D',
        id: ERASER,
        label: "Eraser",
        place: String::new(),
        params: "{points: points}",
    },
    Raw {
        engine: 'D',
        id: DROPPER,
        label: "Eyedropper",
        place: String::new(),
        params: "{use: fill|outline|text, at: points}",
    },
    Raw {
        engine: 'D',
        id: RULERS,
        label: "Guides",
        place: String::new(),
        params: "{}",
    },
];

/// The tools of the point or side of a shape pressed last.
const OF_POINT: [&str; 4] = [
    "shape.deletePoint",
    "shape.pointType",
    "shape.openPath",
    "shape.closePath",
];
const OF_SIDE: [&str; 3] = ["shape.addPoint", "shape.deleteSegment", "shape.segmentType"];

/// The point of a shape being changed, and what stands on its handles.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Points {
    /// Each point, and whether it is the one pressed last.
    pub all: Vec<(Spot, bool)>,
    /// From the pressed point to the ends that bend its sides.
    pub arms: Vec<(Spot, Spot)>,
    /// The side pressed last.
    pub side: Option<(Spot, Spot)>,
}

/// What a person gave, by its name.
fn said<'a>(given: &'a [(String, String)], key: &str) -> Option<&'a str> {
    given
        .iter()
        .find(|(k, v)| k == key && !v.is_empty())
        .map(|(_, v)| v.as_str())
}

/// How far a place is from a line between two others.
fn off_line(p: Point, a: Point, b: Point) -> f64 {
    let ab = b - a;
    let long = ab.hypot2();
    let t = if long > 0.0 {
        ((p - a).dot(ab) / long).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (a + ab * t - p).hypot()
}

impl Deck {
    /// Whether a tool of this name can be used on the slide.
    pub fn by_hand(id: &str) -> bool {
        [PEN, ERASER, DROPPER, FREE, LINE, RUB, POINTS].contains(&id)
    }

    /// Whether a tool is told this by a press on the slide or by what is
    /// picked there, so that a form need not ask for it.
    pub fn told_by_hand(id: &str, key: &str) -> bool {
        match id {
            PEN => key == "points",
            DROPPER => key == "at",
            FREE => key != "mode",
            _ if OF_POINT.contains(&id) => matches!(key, "path" | "index"),
            _ if OF_SIDE.contains(&id) => matches!(key, "path" | "segment" | "t"),
            "table.merge" => matches!(key, "from" | "to"),
            _ => Self::by_hand(id),
        }
    }

    /// The tool in the hand.
    pub fn hand(&self) -> Option<Hand> {
        if let Some(paint) = self.dropper {
            return Some(Hand::Dropper(paint));
        }
        match &self.s.tool.kind {
            ToolKind::Ink { mode, .. } if mode == "eraser" => Some(Hand::Eraser),
            ToolKind::Ink { .. } => Some(Hand::Pen),
            ToolKind::Shape { preset } if preset == DRAW_TABLE => Some(Hand::TablePen),
            ToolKind::Shape { preset } if preset == TABLE_ERASER => Some(Hand::TableEraser),
            ToolKind::Shape { preset } if is_freeform_tool(preset) => Some(Hand::Free),
            _ => self
                .s
                .tool
                .editing_points(self.state())
                .map(|_| Hand::Points),
        }
    }

    /// Picks up a tool to use on the slide, told by `given`: the pen's
    /// `tool`, `color` and `width`, the `mode` of free drawing, the `use`
    /// of a colour.
    pub fn pick_up(&mut self, id: &str, given: &[(String, String)]) -> Result<()> {
        self.put_down();
        let shape = |preset: &str| ToolKind::Shape {
            preset: preset.into(),
        };
        let kind = match id {
            PEN => {
                let marker = said(given, "tool") == Some("highlighter");
                let color = match said(given, "color") {
                    Some(c) => Rgba::from_hex(c.trim_start_matches('#'))
                        .ok_or_else(|| OfficeError("color must be a colour, RRGGBB".into()))?,
                    None if marker => Rgba::rgb(255, 230, 0),
                    None => Rgba::BLACK,
                };
                let width = match said(given, "width") {
                    Some(w) => w
                        .parse::<f64>()
                        .ok()
                        .filter(|w| (0.1..=200.0).contains(w))
                        .ok_or_else(|| OfficeError("width must be 0.1 to 200".into()))?,
                    None if marker => 10.0,
                    None => 2.0,
                };
                ToolKind::Ink {
                    mode: if marker { "highlighter" } else { "pen" }.into(),
                    color,
                    width,
                }
            }
            ERASER => ToolKind::Ink {
                mode: "eraser".into(),
                color: Rgba::BLACK,
                width: 2.0,
            },
            FREE => shape(match said(given, "mode") {
                None | Some("freeform") => "freeform",
                Some("curve") => "curve",
                Some("scribble") => "scribble",
                Some(other) => {
                    return Err(OfficeError(format!(
                        "{other}: give freeform, curve or scribble"
                    )));
                }
            }),
            LINE => shape(DRAW_TABLE),
            RUB => shape(TABLE_ERASER),
            POINTS => {
                return self
                    .run(POINTS, json!({ "on": true }))
                    .map(|_| ())
                    .map_err(tools::plainly);
            }
            DROPPER => {
                let sel = &self.state().selection;
                if sel.shapes.is_empty() && sel.text.is_none() {
                    return Err(OfficeError("first pick what gets the colour".into()));
                }
                self.dropper = Some(match said(given, "use") {
                    None | Some("fill") => Paint::Fill,
                    Some("outline") => Paint::Outline,
                    Some("text") => Paint::Text,
                    Some(other) => {
                        return Err(OfficeError(format!("{other}: give fill, outline or text")));
                    }
                });
                return Ok(());
            }
            _ => return Err(OfficeError(format!("{id}: not used on the slide"))),
        };
        self.s.set_tool(kind);
        Ok(())
    }

    /// Puts the tool down: presses pick and move again. A shape being
    /// drawn point by point ends where it is.
    pub fn put_down(&mut self) {
        self.dropper = None;
        self.rubbed = false;
        self.ruled = None;
        if self.s.tool.drawing_freeform() {
            self.s.finish_freeform(false).ok();
        }
        let tool = &mut self.s.tool;
        tool.edit_points = None;
        tool.edit_vertex = None;
        tool.edit_segment = None;
        self.s.set_tool(ToolKind::Select);
    }

    /// The pointer goes to a place without a press: a shape being drawn
    /// point by point follows it.
    pub fn hover(&mut self, at: Spot, near: f32) {
        if self.s.tool.drawing_freeform() {
            self.send(PointerKind::Move, at, near, Held::default());
        }
    }

    /// A press with a tool the engine leaves to its window. True when it
    /// is done with.
    pub(super) fn handled(&mut self, what: Press, at: Spot, near: f32) -> bool {
        let down = matches!(what, Press::Down | Press::Double | Press::Triple);
        match self.hand() {
            Some(Hand::Dropper(paint)) => {
                if down {
                    self.dropper = None;
                    self.take_color(at, paint).ok();
                }
                true
            }
            Some(Hand::Eraser) => {
                if down {
                    self.rubbed = false;
                    self.wiped = at;
                }
                if what != Press::Up {
                    // A quick wipe is told in few places: all between
                    // them is wiped too.
                    let from = std::mem::replace(&mut self.wiped, at);
                    let (dx, dy) = (at.0 - from.0, at.1 - from.1);
                    let steps = (dx.hypot(dy) / near.max(1.0)).ceil().clamp(1.0, 500.0);
                    for i in 1..=steps as u32 {
                        let t = i as f32 / steps;
                        self.rub((from.0 + dx * t, from.1 + dy * t), near);
                    }
                }
                true
            }
            Some(Hand::TablePen) => {
                match what {
                    Press::Down | Press::Double | Press::Triple => {
                        let place = (f64::from(at.0), f64::from(at.1));
                        self.ruled = self.over_table(place).then_some((at, at));
                    }
                    Press::Drag => {
                        if let Some((_, to)) = &mut self.ruled {
                            *to = at;
                        }
                    }
                    _ => self.ruled = None,
                }
                false
            }
            Some(Hand::Points) if down => {
                self.pick_side(at, near);
                false
            }
            _ => false,
        }
    }

    /// Whether a table is at a place.
    fn over_table(&self, (x, y): (f64, f64)) -> bool {
        let st = self.state();
        st.shapes().iter().any(|s| {
            let x0 = cmd::xfrm_of(&st.doc, &st.selection, s);
            let p = x0.affine().inverse() * Point::new(x, y);
            matches!(s.kind, ShapeKind::Table(_))
                && (0.0..=x0.w).contains(&p.x)
                && (0.0..=x0.h).contains(&p.y)
        })
    }

    /// Keeps the side of the shape that was pressed, for the tools that
    /// change a side.
    fn pick_side(&mut self, at: Spot, near: f32) {
        let st = self.state();
        let p = Point::new(f64::from(at.0), f64::from(at.1));
        let reach = f64::from(near) * 1.6;
        let found = self
            .s
            .tool
            .editing_points(st)
            .and_then(|id| st.shape(id))
            .and_then(|sh| {
                if cmd::points::vertex_at(&st.doc, &st.selection, sh, p, reach).is_some() {
                    return None;
                }
                cmd::points::segment_at(&st.doc, &st.selection, sh, p, reach)
            });
        let tool = &mut self.s.tool;
        tool.edit_segment = found.map(|(path, side, _)| (path, side));
        tool.edit_segment_t = found.map(|(_, _, t)| t);
        if found.is_some() {
            tool.edit_vertex = None;
        }
    }

    /// Takes out the ink strokes near a place. All that one drag takes is
    /// one step to undo.
    fn rub(&mut self, at: Spot, near: f32) {
        let p = Point::new(f64::from(at.0), f64::from(at.1));
        let reach = f64::from(near);
        let left = |s: &Shape| -> Option<Vec<bool>> {
            let ShapeKind::Ink { strokes } = &s.kind else {
                return None;
            };
            let (x, y) = s.xfrm.map_or((0.0, 0.0), |x| (x.x, x.y));
            let place = |q: &(f64, f64, f32)| Point::new(q.0 + x, q.1 + y);
            let keep: Vec<bool> = strokes
                .iter()
                .map(|stroke| {
                    let reach = reach + stroke.width / 2.0;
                    let far = |a: Point, b: Point| off_line(p, a, b) > reach;
                    let points: Vec<Point> = stroke.points.iter().map(place).collect();
                    points.windows(2).all(|w| far(w[0], w[1]))
                        && points.first().is_none_or(|q| far(*q, *q))
                })
                .collect();
            keep.contains(&false).then_some(keep)
        };
        let hit: Vec<(ShapeId, Vec<bool>)> = self
            .state()
            .shapes()
            .iter()
            .filter(|s| !s.locked)
            .filter_map(|s| Some((s.id, left(s)?)))
            .collect();
        if hit.is_empty() {
            return;
        }
        let empty: Vec<ShapeId> = hit
            .iter()
            .filter(|(_, keep)| !keep.contains(&true))
            .map(|(id, _)| *id)
            .collect();
        let before = HistoryEntry {
            label: "Erase".into(),
            doc: self.state().doc.clone(),
            selection: self.state().selection.clone(),
            vertex_kind: None,
        };
        let done = self.s.edit(|doc, sel| {
            let slide = sel.slide;
            if let Some(slide) = doc.slides.get_mut(slide) {
                let shapes = &mut std::sync::Arc::make_mut(slide).shapes;
                for (id, keep) in &hit {
                    if let Some(s) = shapes.iter_mut().find(|s| s.id == *id)
                        && let ShapeKind::Ink { strokes } = &mut s.kind
                    {
                        let mut keep = keep.iter();
                        strokes.retain(|_| keep.next().copied().unwrap_or(true));
                    }
                }
                shapes.retain(|s| !empty.contains(&s.id));
            }
            sel.shapes.retain(|id| !empty.contains(id));
            Ok(())
        });
        if done.is_ok()
            && !std::mem::replace(&mut self.rubbed, true)
            && let Some(st) = self.s.active_mut()
        {
            st.history.undo.push(before);
            st.history.redo.clear();
        }
    }

    /// Gives what is picked the colour the slide has at a place.
    fn take_color(&mut self, at: Spot, paint: Paint) -> Result<String> {
        let seen = self.run("slide.colorAt", json!({ "x": at.0, "y": at.1 }))?;
        let color = seen["color"].as_str().unwrap_or_default().to_string();
        let id = match paint {
            Paint::Fill => "shape.fill",
            Paint::Outline => "shape.outline",
            Paint::Text => "format.color",
        };
        self.run(id, json!({ "color": color }))?;
        Ok(color)
    }

    /// What a drag with a tool draws over the slide until it is let go.
    pub fn trace(&self) -> Option<Trace> {
        let tool = &self.s.tool;
        if let ToolKind::Ink { mode, color, width } = &tool.kind
            && !tool.ink_preview.is_empty()
        {
            return Some(Trace {
                lines: vec![
                    tool.ink_preview
                        .iter()
                        .map(|(x, y, _)| (*x as f32, *y as f32))
                        .collect(),
                ],
                color: Some([color.r, color.g, color.b]),
                width: *width as f32,
                clear: mode == "highlighter",
                ..Trace::default()
            });
        }
        let line = if tool.path_preview.is_empty() {
            self.ruled.map(|(a, b)| vec![a, b])?
        } else {
            tool.path_preview.iter().copied().map(spot).collect()
        };
        Some(Trace {
            lines: vec![line],
            width: 1.5,
            ..Trace::default()
        })
    }

    /// The points of the shape whose form is being changed.
    pub(super) fn points(&self) -> Option<Points> {
        let st = self.state();
        let tool = &self.s.tool;
        let shape = st.shape(tool.editing_points(st)?)?;
        let paths = cmd::points::slide_vertices(&st.doc, &st.selection, shape);
        let mut out = Points::default();
        for (n, path) in paths.iter().enumerate() {
            for (i, p) in path.iter().enumerate() {
                out.all.push((spot(*p), tool.edit_vertex == Some((n, i))));
            }
        }
        if let Some((path, i)) = tool.edit_vertex
            && let Some((a, b, at)) =
                cmd::points::slide_handles(&st.doc, &st.selection, shape, path, i)
        {
            out.arms = [a, b]
                .into_iter()
                .flatten()
                .map(|end| (spot(at), spot(end)))
                .collect();
        }
        if let Some((path, i)) = tool.edit_segment
            && let Some(from) = cmd::points::segment_start_of(shape, path, i)
            && let Some(path) = paths.get(path)
            && let (Some(a), Some(b)) = (path.get(from), path.get(i))
        {
            out.side = Some((spot(*a), spot(*b)));
        }
        Some(out)
    }

    /// Why a tool of a point or side cannot be used now.
    pub(super) fn point_off(&self, id: &str) -> Option<String> {
        let side = OF_SIDE.contains(&id);
        if !side && !OF_POINT.contains(&id) {
            return None;
        }
        let tool = &self.s.tool;
        if tool.editing_points(self.state()).is_none() {
            return Some("first use Edit Points on a shape".into());
        }
        if side && tool.edit_segment.is_none() {
            return Some("first press a side of the shape, between two points".into());
        }
        if !side && tool.edit_vertex.is_none() {
            return Some("first press a point of the shape".into());
        }
        None
    }

    /// Uses a tool of the hand along places given as numbers.
    pub(super) fn use_by_hand(
        &mut self,
        id: &str,
        given: &[(String, String)],
    ) -> Option<Result<String>> {
        // Lines that were just added or moved are shown.
        if id.starts_with("guide.") {
            self.s.tool.guides_visible = true;
        }
        if id == RULERS {
            let shown = &mut self.s.tool.guides_visible;
            *shown = !*shown;
            // With none yet there is one across the middle each way.
            if *shown && self.state().doc.guides.is_empty() {
                let done = self.run("guide.add", json!({ "defaults": true }));
                return Some(done.map(|_| String::new()));
            }
            return Some(Ok(String::new()));
        }
        if ![PEN, ERASER, DROPPER].contains(&id) {
            return None;
        }
        Some(self.along(id, given))
    }

    fn along(&mut self, id: &str, given: &[(String, String)]) -> Result<String> {
        let tool = tools::find(Self::tools(), id)?;
        let params = tools::params(tool, given)?;
        let key = if id == DROPPER { "at" } else { "points" };
        let places: Vec<Spot> = serde_json::from_value(params[key].clone())
            .map_err(|_| OfficeError(format!("{id}: give {key}")))?;
        let (Some(first), Some(last)) = (places.first(), places.last()) else {
            return Err(OfficeError(format!("{id}: give {key}")));
        };
        if id == PEN && places.len() < 2 {
            return Err(OfficeError(format!("{id}: give two points or more")));
        }
        self.pick_up(id, given)?;
        if let Some(paint) = self.dropper.take() {
            return self.take_color(*first, paint).map_err(tools::plainly);
        }
        self.pointer(Press::Down, *first, 4.0, Held::default());
        for at in &places[1..] {
            self.pointer(Press::Drag, *at, 4.0, Held::default());
        }
        self.pointer(Press::Up, *last, 4.0, Held::default());
        self.put_down();
        Ok(String::new())
    }

    /// Finishes what the form gave with what only the open presentation
    /// knows: the pressed point, the selected cells, a thing picked by its
    /// name in a list.
    pub(super) fn complete(&self, id: &str, params: &mut Value) -> Result<()> {
        let Value::Object(map) = params else {
            return Ok(());
        };
        let tool = &self.s.tool;
        if OF_POINT.contains(&id) && !map.contains_key("index") {
            let (path, i) = tool
                .edit_vertex
                .ok_or_else(|| OfficeError("first press a point of the shape".into()))?;
            map.insert("path".into(), json!(path));
            map.insert("index".into(), json!(i));
        }
        if OF_SIDE.contains(&id) && !map.contains_key("segment") {
            let (path, i) = tool.edit_segment.ok_or_else(|| {
                OfficeError("first press a side of the shape, between two points".into())
            })?;
            map.insert("path".into(), json!(path));
            map.insert("segment".into(), json!(i));
            if id == "shape.addPoint"
                && let Some(t) = tool.edit_segment_t
            {
                map.insert("t".into(), json!(t));
            }
        }
        match id {
            // How it is drawn by hand means nothing here.
            FREE => {
                map.remove("mode");
            }
            LINE | RUB => {
                for key in ["from", "to", "at"] {
                    if let Some(place) = map.get_mut(key) {
                        *place = place[0].take();
                    }
                }
            }
            "table.merge" => self.cells(map)?,
            "selection.select" | "arrange.reorder" | "shape.connect" => {
                for key in ["id", "from", "to"] {
                    if let Some(picked) = map.get_mut(key) {
                        let n = picked
                            .as_str()
                            .and_then(|t| t.split(':').next()?.trim().parse::<u32>().ok())
                            .ok_or_else(|| {
                                OfficeError("pick one from the list, by its number".into())
                            })?;
                        *picked = json!(n);
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// The cells to join: as given, `1,1` and `2,3`, or those selected.
    fn cells(&self, map: &mut Map<String, Value>) -> Result<()> {
        if let (Some(from), Some(to)) = (map.get("from"), map.get("to")) {
            let cell = |v: &Value| -> Option<[u64; 2]> {
                let (row, column) = v.as_str()?.split_once(',')?;
                let n = |t: &str| t.trim().parse::<u64>().ok()?.checked_sub(1);
                Some([n(row)?, n(column)?])
            };
            let (Some(from), Some(to)) = (cell(from), cell(to)) else {
                return Err(OfficeError(
                    "give a cell by its row and column, such as 1,2".into(),
                ));
            };
            map.insert("from".into(), json!(from));
            map.insert("to".into(), json!(to));
            return Ok(());
        }
        let (table, from, to) = self
            .state()
            .selection
            .cells
            .filter(|(_, from, to)| from != to)
            .ok_or_else(|| OfficeError("first drag over the cells to join".into()))?;
        map.insert("id".into(), json!(table));
        let least = [from.0.min(to.0), from.1.min(to.1)];
        let most = [from.0.max(to.0), from.1.max(to.1)];
        map.insert("from".into(), json!(least));
        map.insert("to".into(), json!(most));
        Ok(())
    }

    /// The things on the slide, to pick from: `12: Title 1`.
    pub(super) fn listed(&self) -> Vec<String> {
        let mut out = Vec::new();
        walk(self.state().shapes(), &mut |s, _| {
            out.push(format!("{}: {}", s.id.0, s.name));
        });
        out
    }
}
