//! Tools used on the page itself: pens, erasers, the lasso, the table pen,
//! cropping, and a table's own lines and edges, which the pointer takes
//! hold of without a tool.

use serde_json::{Value, json};
use wordcraft_engine::cmd::draw::{self, DrawMode};
use wordcraft_engine::cmd::table_mouse::{self, Spot as Place};
use wordcraft_engine::cmd::table_resize::{self, Edge, ResizeTarget};
use wordcraft_engine::doc::para::InlineObject;

use super::things::{Hold, Spot, near};
use super::{Rect, Word};
use crate::tools;
use crate::{OfficeError, Result};

/// The most points of a stroke that are kept, a little under what the
/// engine takes.
const MOST: usize = 4900;

/// A tool in the hand: presses on the page use it until it is put down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hand {
    /// Writes with the pen, pencil or highlighter picked last.
    Pen,
    /// Takes out the strokes it touches.
    Eraser,
    /// Picks the strokes it is drawn around.
    Lasso,
    /// Draws tables, and lines in them.
    TablePen,
    /// Takes out lines of a table.
    TableEraser,
    /// Cuts the edges off the picked picture.
    Crop,
}

/// The tools that are used on the page, by the engine's names.
const HANDS: [(&str, Hand); 6] = [
    ("draw.stroke", Hand::Pen),
    ("draw.erase", Hand::Eraser),
    ("draw.lasso", Hand::Lasso),
    ("table.draw", Hand::TablePen),
    ("table.eraser", Hand::TableEraser),
    ("picture.crop", Hand::Crop),
];

impl Hand {
    /// The tool's name in the engine.
    pub fn id(self) -> &'static str {
        let mut all = HANDS.iter();
        all.find(|(_, hand)| *hand == self)
            .map_or("", |(name, _)| name)
    }
}

/// What a drag draws over the page until it is let go.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Trace {
    /// The page it is on.
    pub page: usize,
    /// Its lines, each through these points.
    pub lines: Vec<Vec<Spot>>,
    /// The ink's colour, or none for lines that only show the way.
    pub color: Option<[u8; 3]>,
    /// How thick the line is, in points.
    pub width: f32,
    /// The highlighter: what is under it shows through.
    pub clear: bool,
}

/// What a press took that is not a picture or shape.
#[derive(Debug, Clone)]
pub(super) enum Grasp {
    /// A tool draws.
    Stroke { page: usize, points: Vec<Spot> },
    /// The strokes the lasso picked are moved.
    Ink { page: usize, from: Spot, to: Spot },
    /// A table's line, edge or cells.
    Table(Box<Pulled>),
}

#[derive(Debug, Clone)]
pub(super) struct Pulled {
    hold: Hold,
    page: usize,
    from: Spot,
    to: Spot,
    reach: f32,
    more: bool,
    table: ResizeTarget,
}

/// How near, in points, a table's lines are taken: less than a picture's
/// points, since the text is close to them.
fn table_reach(reach: f32) -> f32 {
    (reach / 2.0).clamp(1.5, 6.0)
}

impl Word {
    /// The tool in the hand.
    pub fn hand(&self) -> Option<Hand> {
        self.hand
    }

    /// Whether a tool of this name can be used on the page.
    pub fn by_hand(id: &str) -> bool {
        HANDS.iter().any(|(name, _)| *name == id)
    }

    /// Picks up a tool to use on the page, told the looks of its line by
    /// `given`: a pen's `tool`, `color` and `width`.
    pub fn pick_up(&mut self, id: &str, given: &[(String, String)]) -> Result<()> {
        let (_, hand) = HANDS
            .iter()
            .find(|(name, _)| *name == id)
            .ok_or_else(|| OfficeError(format!("{id}: not used on the page")))?;
        let said = |key: &str| {
            given
                .iter()
                .find(|(k, v)| k == key && !v.is_empty())
                .map(|(_, v)| v.as_str())
        };
        self.put_down();
        match hand {
            Hand::Pen => {
                let mut looks = json!({});
                if let Some(color) = said("color") {
                    looks["color"] = json!(color);
                }
                if let Some(width) = said("width") {
                    let width: f32 = width
                        .parse()
                        .map_err(|_| OfficeError("width must be a number".into()))?;
                    looks["width"] = json!(width);
                }
                let pen = match said("tool") {
                    Some("pencil") => "draw.pencil",
                    Some("highlighter") => "draw.highlighter",
                    _ => "draw.pen",
                };
                self.run(pen, looks).map_err(tools::plainly)?;
            }
            Hand::Crop => {
                if !self.crops() {
                    return Err(OfficeError("pick a picture first".into()));
                }
            }
            _ => {}
        }
        self.hand = Some(*hand);
        Ok(())
    }

    /// Puts the tool down: presses pick and select again.
    pub fn put_down(&mut self) {
        self.hand = None;
        self.grasp = None;
        self.s.view.draw.mode = DrawMode::Select;
    }

    fn crops(&self) -> bool {
        objects_picture(self).is_some()
    }

    /// What the pointer would take of a table at a place, when it holds no
    /// tool.
    pub(super) fn over_table(&mut self, page: usize, x: f32, y: f32, reach: f32) -> Hold {
        self.table_under(page, x, y, reach)
            .map_or(Hold::Text, |(hold, _)| hold)
    }

    fn table_under(
        &mut self,
        page: usize,
        x: f32,
        y: f32,
        reach: f32,
    ) -> Option<(Hold, ResizeTarget)> {
        let layout = self.layout();
        let reach = table_reach(reach);
        let story = self.s.sel.focus.story;
        let doc = &self.s.doc;
        if let Some(mut t) = table_resize::resize_target(&layout, doc, page, x, y, reach) {
            if t.story != story {
                return None;
            }
            t.limit_to_selection(&self.s, y);
            let hold = match t.edge {
                Edge::Column(_) => Hold::Column,
                Edge::Row(_) => Hold::Row,
                Edge::Corner => Hold::Corner(t.rtl),
            };
            return Some((hold, t));
        }
        let t = table_mouse::target_at(&layout, doc, story, page, x, y, reach)?;
        let hold = match t.spot {
            Place::Handle => Hold::Table,
            Place::InsertRow(_) | Place::InsertColumn(_) => {
                let c = table_mouse::insert_mark(&t)?.center;
                Hold::Add(c.0.round() as i32, c.1.round() as i32)
            }
            Place::Column(_) | Place::Row(_) | Place::Cell(..) => Hold::Cells,
        };
        Some((hold, t.geom))
    }

    /// Whether the caret is in the table that a press there would change: a
    /// finger takes only that one, and scrolls over the others.
    pub(super) fn in_table_under(&mut self, page: usize, x: f32, y: f32, reach: f32) -> bool {
        let under = self.table_under(page, x, y, reach);
        under.is_some_and(|(_, t)| self.s.sel.focus.path.0.starts_with(&t.table.0))
    }

    /// Two presses on the line after a column fit it to what is in it.
    /// False when there is no such line there.
    pub fn fit_column(&mut self, page: usize, x: f32, y: f32, reach: f32) -> bool {
        if self.hand.is_some() || self.over(page, x, y, reach) != Hold::Column {
            return false;
        }
        self.forget();
        let at = json!({ "page": page, "x": x, "y": y, "reach": table_reach(reach) });
        self.run("table.fitColumn", at).is_ok()
    }

    /// A press with a tool, or on a table's line or edge. False when it is
    /// for the text.
    pub(super) fn grasp(&mut self, page: usize, x: f32, y: f32, reach: f32, more: bool) -> bool {
        match self.hand {
            Some(Hand::Crop) | None => {}
            Some(_) => {
                self.s.close_typing();
                self.s.set_page_hint(page);
                let picked = self
                    .lassoed()
                    .filter(|(on, r)| *on == page && x >= r.0 && x <= r.2 && y >= r.1 && y <= r.3);
                if picked.is_some() && self.hand == Some(Hand::Lasso) {
                    let (from, to) = ((x, y), (x, y));
                    self.grasp = Some(Grasp::Ink { page, from, to });
                    return true;
                }
                self.grasp = Some(Grasp::Stroke {
                    page,
                    points: vec![(x, y)],
                });
                self.rub(page, x, y);
                return true;
            }
        }
        let Some((hold, table)) = self.table_under(page, x, y, reach) else {
            return false;
        };
        self.s.close_typing();
        self.s.set_page_hint(page);
        let pulled = Pulled {
            hold,
            page,
            from: (x, y),
            to: (x, y),
            reach: table_reach(reach),
            more,
            table,
        };
        match hold {
            Hold::Add(..) => {
                let at = json!({ "page": page, "x": x, "y": y, "reach": pulled.reach });
                self.run("table.insertAt", at).ok();
            }
            Hold::Cells => {
                self.run("table.selectAt", pulled.told()).ok();
            }
            _ => {}
        }
        self.grasp = Some(Grasp::Table(Box::new(pulled)));
        true
    }

    /// Around the strokes the lasso picked: the page, then the left, top,
    /// right and bottom.
    fn lassoed(&mut self) -> Option<(usize, (f32, f32, f32, f32))> {
        let layout = self.layout();
        let (page, r) = draw::lasso_bounds(&self.s, &layout)?;
        Some((page, (r.x, r.y, r.x + r.w, r.y + r.h)))
    }

    /// The erasers work as they go.
    fn rub(&mut self, page: usize, x: f32, y: f32) {
        let id = match self.hand {
            Some(Hand::Eraser) => "draw.erase",
            Some(Hand::TableEraser) => "table.eraser",
            _ => return,
        };
        // Where there is nothing to take out, nothing happens.
        self.run(id, json!({ "page": page, "x": x, "y": y })).ok();
    }

    /// The drag of a tool or of a table's line goes on. False when neither
    /// is held.
    pub(super) fn follow(&mut self, page: usize, x: f32, y: f32, shift: bool) -> bool {
        match self.grasp.take() {
            None => return false,
            Some(Grasp::Stroke {
                page: first,
                mut points,
            }) => {
                if page == first {
                    let table = self.hand == Some(Hand::TablePen);
                    if table {
                        points.truncate(1);
                    }
                    let last = points[points.len() - 1];
                    if table || !near(last, (x, y), 0.4) {
                        points.push((x, y));
                    }
                    if points.len() > MOST {
                        // Every second point: the line stays as it was.
                        points = points.into_iter().step_by(2).collect();
                    }
                    self.rub(page, x, y);
                }
                self.grasp = Some(Grasp::Stroke {
                    page: first,
                    points,
                });
            }
            Some(Grasp::Ink {
                page: first,
                from,
                to,
            }) => {
                let to = if page == first { (x, y) } else { to };
                self.grasp = Some(Grasp::Ink {
                    page: first,
                    from,
                    to,
                });
            }
            Some(Grasp::Table(mut t)) => {
                if page == t.page {
                    t.to = (x, y);
                    t.more = t.more || shift;
                    if t.hold == Hold::Cells {
                        self.run("table.selectAt", t.told()).ok();
                    }
                }
                self.grasp = Some(Grasp::Table(t));
            }
        }
        true
    }

    /// The tool is lifted, or the table's line let go: the file changes.
    /// None when neither was held.
    pub(super) fn release(&mut self) -> Option<Result<bool>> {
        let grasp = self.grasp.take()?;
        let rev = self.revision();
        let done = match grasp {
            Grasp::Stroke { page, points } => self.lift(page, &points),
            Grasp::Ink { from, to, .. } if near(from, to, 0.5) => Ok(()),
            Grasp::Ink { from, to, .. } => {
                let by = json!({ "dx": to.0 - from.0, "dy": to.1 - from.1 });
                self.run("draw.lassoMove", by).map(|_| ())
            }
            Grasp::Table(t) => match t.hold {
                Hold::Column | Hold::Row | Hold::Corner(_) if !near(t.from, t.to, 0.5) => {
                    self.run("table.resizeDrag", t.told()).map(|_| ())
                }
                Hold::Table if !near(t.from, t.to, 2.0) && table_mouse::movable(&t.table) => {
                    self.run("table.moveDrag", t.told()).map(|_| ())
                }
                Hold::Table => self.run("table.selectAt", t.told()).map(|_| ()),
                _ => Ok(()),
            },
        };
        Some(
            done.map(|()| self.revision() != rev)
                .map_err(tools::plainly),
        )
    }

    fn lift(&mut self, page: usize, points: &[Spot]) -> Result<()> {
        let listed: Vec<[f32; 2]> = points.iter().map(|(x, y)| [*x, *y]).collect();
        match self.hand {
            Some(Hand::Pen) => {
                self.run("draw.stroke", json!({ "page": page, "points": listed }))?;
            }
            Some(Hand::Lasso) => {
                if listed.len() > 2 {
                    self.run("draw.lasso", json!({ "page": page, "points": listed }))?;
                } else {
                    self.run("draw.lasso", json!({ "clear": true }))?;
                }
            }
            Some(Hand::TablePen) => {
                let (Some(a), Some(b)) = (points.first(), points.last()) else {
                    return Ok(());
                };
                if !near(*a, *b, 4.0) {
                    self.run(
                        "table.draw",
                        json!({ "page": page, "x0": a.0, "y0": a.1, "x1": b.0, "y1": b.1 }),
                    )?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// What to draw over the pages while a tool or a table's line is held,
    /// and around the strokes the lasso picked.
    pub fn trace(&mut self) -> Option<Trace> {
        match self.grasp.clone() {
            Some(Grasp::Stroke { page, points }) => Some(self.stroke(page, points)?),
            Some(Grasp::Table(t)) => {
                let (dx, dy) = (t.to.0 - t.from.0, t.to.1 - t.from.1);
                let g = &t.table;
                let (left, right, top, bottom) = (g.left(), g.right(), g.top(), g.bottom());
                let lines = match (t.hold, g.edge) {
                    (Hold::Column, Edge::Column(line)) => {
                        let plan = g.plan(dx, dy, t.more);
                        let row = g.only.first().map(|(r, _)| *r);
                        let x = g.planned_x(&plan, row, line);
                        vec![vec![(x, top), (x, bottom)]]
                    }
                    (Hold::Row, Edge::Row(_)) => {
                        vec![vec![(left, t.to.1), (right, t.to.1)]]
                    }
                    (Hold::Corner(true), _) => vec![boxed(left + dx, top, right, bottom + dy)],
                    (Hold::Corner(false), _) => vec![boxed(left, top, right + dx, bottom + dy)],
                    (Hold::Table, _) if dx != 0.0 || dy != 0.0 => {
                        let layout = self.layout();
                        let (x, y) = table_mouse::moved_to(&layout, t.page, g, dx, dy);
                        vec![boxed(x, y, x + right - left, y + bottom - top)]
                    }
                    _ => return None,
                };
                Some(Trace {
                    page: t.page,
                    lines,
                    width: 1.0,
                    ..Trace::default()
                })
            }
            Some(Grasp::Ink { from, to, .. }) => self.around_ink(to.0 - from.0, to.1 - from.1),
            None => self.around_ink(0.0, 0.0),
        }
    }

    fn around_ink(&mut self, dx: f32, dy: f32) -> Option<Trace> {
        let (page, r) = self.lassoed()?;
        Some(Trace {
            page,
            lines: vec![boxed(r.0 + dx, r.1 + dy, r.2 + dx, r.3 + dy)],
            width: 1.0,
            ..Trace::default()
        })
    }

    fn stroke(&self, page: usize, points: Vec<Spot>) -> Option<Trace> {
        let plain = |lines| Trace {
            page,
            lines,
            width: 1.0,
            ..Trace::default()
        };
        match self.hand? {
            Hand::Pen => {
                let tool = self.s.view.draw.mode.pen()?;
                let looks = self.s.view.draw.settings(tool);
                Some(Trace {
                    page,
                    lines: vec![points],
                    color: Some([looks.color.0, looks.color.1, looks.color.2]),
                    width: looks.width,
                    clear: tool.name() == "highlighter",
                })
            }
            Hand::Lasso => Some(plain(vec![points])),
            Hand::TablePen => {
                let (a, b) = (*points.first()?, *points.last()?);
                // As the engine reads it: nearly straight is a line.
                let straight = (b.0 - a.0).abs() < 12.0 || (b.1 - a.1).abs() < 12.0;
                Some(plain(vec![if straight {
                    vec![a, b]
                } else {
                    boxed(a.0, a.1, b.0, b.1)
                }]))
            }
            _ => None,
        }
    }

    /// The whole of the picked picture, where its cut off edges would be.
    pub(super) fn uncropped(&self, seen: &Rect) -> Option<Rect> {
        let [l, t, r, b] = objects_picture(self)?;
        let (w, h) = (seen.w / (1.0 - l - r), seen.h / (1.0 - t - b));
        Some(Rect {
            page: seen.page,
            x: seen.x - l * w,
            y: seen.y - t * h,
            w,
            h,
        })
    }

    /// Cuts the picked picture so that only `keep` of it, in its own
    /// unturned frame, is seen.
    pub(super) fn crop_to(&mut self, seen: &Rect, keep: &Rect) -> Result<()> {
        let Some(all) = self.uncropped(seen) else {
            return Ok(());
        };
        let part = |a: f32, whole: f32| (a / whole).clamp(0.0, 0.95);
        let told = json!({
            "left": part(keep.x - all.x, all.w),
            "top": part(keep.y - all.y, all.h),
            "right": part(all.x + all.w - keep.x - keep.w, all.w),
            "bottom": part(all.y + all.h - keep.y - keep.h, all.h),
            "width": keep.w,
            "height": keep.h,
        });
        self.run("picture.crop", told).map_err(tools::plainly)?;
        Ok(())
    }
}

/// How much is cut off the picked picture, on the left, top, right and
/// bottom. None when no picture is picked.
pub(super) fn objects_picture(w: &Word) -> Option<[f32; 4]> {
    match wordcraft_engine::cmd::objects::object_selection(&w.s)? {
        (_, InlineObject::Image { crop, .. }) => {
            let [l, t, r, b] = *crop;
            (l + r < 0.99 && t + b < 0.99).then_some([l, t, r, b])
        }
        _ => None,
    }
}

fn boxed(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<Spot> {
    vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)]
}

impl Pulled {
    /// The drag in the engine's words.
    fn told(&self) -> Value {
        let mut told = json!({
            "page": self.page,
            "x": self.from.0,
            "y": self.from.1,
            "toX": self.to.0,
            "toY": self.to.1,
            "reach": self.reach,
        });
        if self.more {
            let key = if self.hold == Hold::Cells {
                "extend"
            } else {
                "shift"
            };
            told[key] = json!(true);
        }
        told
    }
}
