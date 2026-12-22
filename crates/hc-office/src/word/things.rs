//! Pictures, shapes, text boxes, charts and the parts of a drawing, taken
//! hold of on the page: picked with a press, then moved, sized and turned
//! by dragging. A drag shows only a frame; the file changes once, when it
//! is let go, so one undo takes it back.

use serde_json::json;
use wordcraft_engine::cmd::{canvas, connectors, objects};
use wordcraft_engine::doc::para::{InlineObject, OBJ, Wrap};
use wordcraft_engine::doc::{PartKind, Pos, StoryRef};
use wordcraft_engine::layout::Placed;
use wordcraft_engine::layout::hit::ObjectHit;

use super::hands::Hand;
use super::{Rect, Word};
use crate::Result;

/// A point of a page, in points.
pub(super) type Spot = (f32, f32);

/// How far above a thing its turning point stands, in points.
const TURN: f32 = 20.0;
/// Things turn in steps of this many degrees with Shift.
const STEP: f32 = 15.0;
/// The smallest a chart becomes, in points.
const SMALLEST_CHART: f32 = 36.0;

/// What a press at a place would take hold of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Hold {
    /// The text there, if any.
    #[default]
    Text,
    /// A thing, to pick or move it.
    Move,
    /// A point of the frame, from the top left corner around with the
    /// clock: 0 the corner, 1 the middle of the top, up to 7.
    Size(u8),
    /// The turning point.
    Turn,
    /// An end of a line: the first, or with `true` the last.
    End(bool),
    /// The line between two columns of a table, or its side.
    Column,
    /// The line under a row of a table.
    Row,
    /// The far corner of a table: all of it grows. `true` in a
    /// right-to-left table, whose far corner is on the left.
    Corner(bool),
    /// The first corner of a table: all of it moves.
    Table,
    /// Beside a table: its rows, columns or cells are selected.
    Cells,
    /// Between two rows or columns, where a press adds one; the button's
    /// middle, in points.
    Add(i32, i32),
    /// A tool is in the hand: it is used.
    Use,
}

/// The frame of the picked thing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frame {
    /// The page it is on.
    pub page: usize,
    /// Its corners, from the top left around; for a line its two ends.
    pub corners: Vec<Spot>,
    /// Where it can be sized, or a line's ends.
    pub dots: Vec<Spot>,
    /// Where it can be turned.
    pub turn: Option<Spot>,
    /// Its text is being written: the caret is in it.
    pub writing: bool,
    /// Lines of the page it falls in with while it is moved, each from one
    /// point to another.
    pub guides: Vec<(Spot, Spot)>,
    /// Where in the text it lands when let go, for one that stands in it.
    pub lands: Option<Rect>,
}

/// A drag of the picked thing.
#[derive(Debug, Clone)]
pub(super) struct Drag {
    thing: ObjectHit,
    how: Hold,
    from: Spot,
    /// It moved far enough to be a drag and not a press.
    moved: bool,
    /// Where it is now.
    page: usize,
    rect: Rect,
    deg: f32,
    ends: Option<(Spot, Spot)>,
    lands: Option<Pos>,
    guides: Vec<(Spot, Spot)>,
}

fn turned((x, y): Spot, deg: f32) -> Spot {
    let (s, c) = deg.to_radians().sin_cos();
    (x * c - y * s, x * s + y * c)
}

fn middle(r: &Rect) -> Spot {
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}

/// The place of point `i` of a frame, from its middle: -1, 0 or 1 each way.
fn side(i: u8) -> Spot {
    [
        (-1.0, -1.0),
        (0.0, -1.0),
        (1.0, -1.0),
        (1.0, 0.0),
        (1.0, 1.0),
        (0.0, 1.0),
        (-1.0, 1.0),
        (-1.0, 0.0),
    ][usize::from(i % 8)]
}

/// Point `i` of the frame `r` turned by `deg`.
fn point(r: &Rect, deg: f32, i: u8) -> Spot {
    let (sx, sy) = side(i);
    let (cx, cy) = middle(r);
    let (x, y) = turned((sx * r.w / 2.0, sy * r.h / 2.0), deg);
    (cx + x, cy + y)
}

fn turning_point(r: &Rect, deg: f32) -> Spot {
    let (cx, cy) = middle(r);
    let (x, y) = turned((0.0, -r.h / 2.0 - TURN), deg);
    (cx + x, cy + y)
}

/// The frame after point `i` is dragged to `to`: the opposite side stays.
fn sized(r: &Rect, deg: f32, i: u8, to: Spot, min: f32, keep: bool) -> Rect {
    let (sx, sy) = side(i);
    let fixed = point(r, deg, (i + 4) % 8);
    let (x, y) = turned((to.0 - fixed.0, to.1 - fixed.1), -deg);
    let mut w = if sx == 0.0 { r.w } else { (sx * x).max(min) };
    let mut h = if sy == 0.0 { r.h } else { (sy * y).max(min) };
    if keep && r.w > 0.0 && r.h > 0.0 {
        let grow = if sx == 0.0 {
            h / r.h
        } else if sy == 0.0 {
            w / r.w
        } else {
            (w / r.w).max(h / r.h)
        };
        let grow = grow.max(min / r.w.min(r.h));
        (w, h) = (r.w * grow, r.h * grow);
    }
    let (dx, dy) = turned((sx * w / 2.0, sy * h / 2.0), deg);
    Rect {
        page: r.page,
        x: fixed.0 + dx - w / 2.0,
        y: fixed.1 + dy - h / 2.0,
        w,
        h,
    }
}

pub(super) fn near(a: Spot, b: Spot, reach: f32) -> bool {
    (a.0 - b.0).hypot(a.1 - b.1) <= reach
}

fn frame_of(o: &ObjectHit) -> Rect {
    Rect {
        page: o.page,
        x: o.rect.x,
        y: o.rect.y,
        w: o.rect.w,
        h: o.rect.h,
    }
}

fn after(pos: &Pos) -> Pos {
    Pos {
        off: pos.off + OBJ.len_utf8(),
        ..pos.clone()
    }
}

/// A chart or diagram: it takes a new size, not a new place or a turn.
fn chart(o: &InlineObject) -> bool {
    matches!(o, InlineObject::Graphic { graphic, .. }
        if graphic.chart.is_some() || graphic.smart_art.is_some())
}

impl Word {
    /// Whether things of `story` can be picked: those of the text and of
    /// the headers and footers.
    fn has_things(&self, story: StoryRef) -> bool {
        match story {
            StoryRef::Body => true,
            StoryRef::Part(id) => self
                .s
                .doc
                .parts
                .get(&id)
                .is_some_and(|p| matches!(p.kind, PartKind::Header | PartKind::Footer)),
        }
    }

    pub(super) fn is_box(&self, story: StoryRef) -> bool {
        matches!(story, StoryRef::Part(id)
            if self.s.doc.parts.get(&id).is_some_and(|p| p.kind == PartKind::TextBox))
    }

    /// The thing a hit is.
    fn what(&self, hit: &ObjectHit) -> Option<&InlineObject> {
        let pos = hit.pos();
        let o = self.s.doc.para_at(&pos)?.object_at(pos.off)?;
        match (hit.member, o) {
            (None, _) => Some(o),
            (Some(i), InlineObject::Group { children, .. }) => children.get(i).map(|c| &c.obj),
            _ => None,
        }
    }

    /// The parts of the drawing at `whole`, as things of their own.
    fn parts(&self, whole: &ObjectHit) -> Vec<ObjectHit> {
        let Some(o) = self.what(whole).filter(|o| o.is_canvas()) else {
            return Vec::new();
        };
        let InlineObject::Group { children, .. } = o else {
            return Vec::new();
        };
        if whole.member.is_some() || !whole.spin.is_identity() {
            return Vec::new();
        }
        let r = whole.rect;
        o.member_rects(r.x, r.y, r.w, r.h)
            .into_iter()
            .filter_map(|(i, [x, y, w, h])| {
                let part = children.get(i).filter(|c| canvas::pickable(c))?;
                let mut hit = whole.clone();
                (hit.rect.x, hit.rect.y, hit.rect.w, hit.rect.h) = (x, y, w, h);
                hit.spin = part
                    .obj
                    .frame()
                    .map(|(_, _, f)| f.spin())
                    .unwrap_or_default();
                hit.text_box = match &part.obj {
                    InlineObject::Shape {
                        story: Some(id), ..
                    } => Some(*id).filter(|id| self.is_box(StoryRef::Part(*id))),
                    _ => None,
                };
                hit.wrap = Wrap::InFrontOfText;
                hit.member = Some(i);
                Some(hit)
            })
            .collect()
    }

    /// The picked thing, or the text box being written in (then `true`).
    fn picked(&mut self) -> Option<(ObjectHit, bool)> {
        let layout = self.layout();
        let hint = self.s.page_hint;
        if let Some((pos, _)) = objects::object_selection(&self.s) {
            if !self.has_things(pos.story) {
                return None;
            }
            let whole = layout.object(&pos, hint)?;
            let part = canvas::selected_member(&self.s).map(|(_, i, _)| i);
            let hit = part
                .and_then(|i| self.parts(&whole).into_iter().find(|p| p.member == Some(i)))
                .unwrap_or(whole);
            return Some((hit, false));
        }
        match self.s.sel.focus.story {
            StoryRef::Part(id) if self.is_box(StoryRef::Part(id)) => {
                layout.text_box(id, hint).map(|o| (o, true))
            }
            _ => None,
        }
    }

    /// The ends of a line that floats over the text: it is dragged by them.
    fn line_ends(&self, hit: &ObjectHit) -> Option<(Spot, Spot)> {
        if hit.member.is_some() || hit.story != StoryRef::Body {
            return None;
        }
        match self.what(hit)? {
            InlineObject::Shape { kind, float, .. }
                if kind.is_open() && float.wrap != Wrap::Inline =>
            {
                Some(connectors::page_ends(
                    hit.rect,
                    float.flip_h,
                    float.flip_v,
                    hit.spin.deg,
                ))
            }
            _ => None,
        }
    }

    /// Whether a thing can be moved: not one inside a table.
    fn moves(&self, hit: &ObjectHit) -> bool {
        (hit.member.is_some() || hit.path.depth() == 0)
            && !matches!(self.what(hit), Some(InlineObject::Graphic { .. }) | None)
    }

    /// Whether one thing is picked, not only its text.
    pub fn has_thing(&self) -> bool {
        objects::object_selection(&self.s).is_some()
    }

    /// The frame of the picked thing, where a drag has it now.
    pub fn frame(&mut self) -> Option<Frame> {
        if self.in_equation() {
            return self.equation_frame();
        }
        let (hit, writing) = self.picked()?;
        let drag = self.drag.clone().filter(|d| d.moved);
        let (rect, deg) = match &drag {
            Some(d) => (d.rect, d.deg),
            None => (frame_of(&hit), hit.spin.deg),
        };
        let ends = match &drag {
            Some(d) => d.ends,
            None => self.line_ends(&hit),
        };
        let mut frame = Frame {
            page: rect.page,
            writing,
            ..Frame::default()
        };
        if let Some((a, b)) = ends {
            frame.corners = vec![a, b];
            frame.dots = vec![a, b];
        } else {
            frame.corners = [0, 2, 4, 6].map(|i| point(&rect, deg, i)).to_vec();
            let o = self.what(&hit)?;
            let sizes = !matches!(o, InlineObject::Graphic { .. }) || chart(o);
            if sizes && !writing {
                frame.dots = (0..8).map(|i| point(&rect, deg, i)).collect();
            }
            if !writing && !matches!(o, InlineObject::Graphic { .. }) {
                frame.turn = Some(turning_point(&rect, deg));
            }
            if self.hand == Some(Hand::Crop) {
                frame.turn = None;
            }
        }
        if let Some(d) = drag {
            frame.guides = d.guides;
            frame.lands = d.lands.and_then(|to| {
                let c = self.layout().caret_on(&to, d.page)?;
                Some(Rect {
                    page: c.page,
                    x: c.x,
                    y: c.top,
                    w: c.width,
                    h: c.height,
                })
            });
        }
        Some(frame)
    }

    /// The thing a press there would take, its frame reaching out `reach`.
    fn thing_at(&mut self, page: usize, x: f32, y: f32, reach: f32) -> Option<ObjectHit> {
        let layout = self.layout();
        let mut story = self.s.sel.focus.story;
        if let StoryRef::Part(id) = story
            && self.is_box(story)
        {
            story = layout.text_box_story(id, page).unwrap_or(StoryRef::Body);
        }
        if !self.has_things(story) {
            story = StoryRef::Body;
        }
        let hit = layout.object_at_in(page, x, y, reach, story);
        // One behind the text gives way to the text, but once picked it
        // is held by its frame.
        if hit.as_ref().is_none_or(ObjectHit::behind)
            && let Some((mine, false)) = self.picked()
            && mine.behind()
            && mine.page == page
            && mine.text_box.is_none()
            && mine.rect.expand(reach).contains(mine.unspin(x, y))
        {
            return Some(mine);
        }
        let hit = hit?;
        let part = self
            .parts(&hit)
            .into_iter()
            .rev()
            .find(|p| p.rect.expand(reach).contains(p.unspin(x, y)));
        match part {
            // Inside a box of a drawing is its text.
            Some(p)
                if p.text_box.is_some()
                    && p.rect.w.min(p.rect.h) > reach * 3.0
                    && p.rect.expand(-reach).contains(p.unspin(x, y)) =>
            {
                None
            }
            Some(p) => Some(p),
            None => Some(hit),
        }
    }

    /// What a press there would take hold of. `reach` is how near, in
    /// points, counts as on a point or an edge.
    pub fn over(&mut self, page: usize, x: f32, y: f32, reach: f32) -> Hold {
        if self.reading() {
            return Hold::Text;
        }
        if !matches!(self.hand, None | Some(Hand::Crop)) {
            return Hold::Use;
        }
        if let Some((hit, false)) = self.picked()
            && hit.page == page
        {
            let at = (x, y);
            if let Some((a, b)) = self.line_ends(&hit) {
                if near(a, at, reach) {
                    return Hold::End(false);
                }
                if near(b, at, reach) {
                    return Hold::End(true);
                }
            } else if let Some(frame) = self.frame() {
                if frame.turn.is_some_and(|t| near(t, at, reach)) {
                    return Hold::Turn;
                }
                // Corners first: on a small thing they matter most.
                for i in [0, 2, 4, 6, 1, 3, 5, 7] {
                    if frame.dots.get(i).is_some_and(|d| near(*d, at, reach)) {
                        return Hold::Size(i as u8);
                    }
                }
            }
        }
        if self.thing_at(page, x, y, reach / 2.0).is_some() {
            Hold::Move
        } else {
            self.over_table(page, x, y, reach)
        }
    }

    /// A press there: takes hold of the point or thing under it. False when
    /// there is only text. With `more` a thing joins those picked already,
    /// for grouping them.
    pub fn take(&mut self, page: usize, x: f32, y: f32, reach: f32, more: bool) -> bool {
        if self.reading() {
            return false;
        }
        self.drag = None;
        self.grasp = None;
        let mut how = self.over(page, x, y, reach);
        if self.hand == Some(Hand::Crop) && !matches!(how, Hold::Size(_) | Hold::Move) {
            self.put_down();
        }
        match how {
            Hold::Text => return false,
            Hold::Column
            | Hold::Row
            | Hold::Corner(_)
            | Hold::Table
            | Hold::Cells
            | Hold::Add(..)
            | Hold::Use => return self.grasp(page, x, y, reach, more),
            Hold::Move => {
                let Some(hit) = self.thing_at(page, x, y, reach / 2.0) else {
                    return false;
                };
                let pos = hit.pos();
                self.s.close_typing();
                if more && self.has_thing() && hit.member.is_none() {
                    self.run("select.addObject", json!({ "pos": pos })).ok();
                    return true;
                }
                let several = objects::picked_objects(&self.s);
                if several.len() < 2 || !several.contains(&pos) || hit.member.is_some() {
                    self.set(pos.clone(), after(&pos));
                    if let Some(i) = hit.member {
                        self.run("select.member", json!({ "index": i })).ok();
                    }
                }
                self.s.set_page_hint(page);
                if !self.moves(&hit) {
                    how = Hold::Text;
                }
            }
            _ => {}
        }
        let Some((thing, _)) = self.picked() else {
            return true;
        };
        self.drag = Some(Drag {
            how,
            from: (x, y),
            moved: false,
            page: thing.page,
            rect: frame_of(&thing),
            deg: thing.spin.deg,
            ends: self.line_ends(&thing),
            lands: None,
            guides: Vec::new(),
            thing,
        });
        true
    }

    /// Whether a thing is held since the last press.
    pub fn holds(&self) -> bool {
        self.drag.is_some() || self.grasp.is_some()
    }

    /// Lets go without a change.
    pub fn forget(&mut self) {
        self.drag = None;
        self.grasp = None;
    }

    /// The held thing follows the pointer. `shift` keeps its shape or turns
    /// it in steps, or for a picture's corner lets go of its shape.
    pub fn pull(&mut self, page: usize, x: f32, y: f32, reach: f32, shift: bool) {
        if self.follow(page, x, y, shift) {
            return;
        }
        let Some(mut d) = self.drag.take() else {
            return;
        };
        if !d.moved && page == d.thing.page && near(d.from, (x, y), reach / 2.0) {
            self.drag = Some(d);
            return;
        }
        let start = frame_of(&d.thing);
        let same_page = page == d.thing.page;
        match d.how {
            Hold::Size(i) if same_page => {
                let o = self.what(&d.thing);
                let min = match o {
                    Some(o) if chart(o) => SMALLEST_CHART,
                    Some(o) => objects::min_size(o),
                    None => 4.0,
                };
                let picture = matches!(o, Some(InlineObject::Image { .. }));
                let corner = i % 2 == 0;
                let crop = self.hand == Some(Hand::Crop);
                let keep = corner && (picture != shift) && !crop;
                d.rect = sized(&start, d.deg, i, (x, y), min, keep);
                if crop && let Some(all) = self.uncropped(&start) {
                    // Only what the picture has can be seen.
                    let (x, y) = (d.rect.x.max(all.x), d.rect.y.max(all.y));
                    d.rect.w = (d.rect.x + d.rect.w).min(all.x + all.w) - x;
                    d.rect.h = (d.rect.y + d.rect.h).min(all.y + all.h) - y;
                    (d.rect.x, d.rect.y) = (x, y);
                }
                d.moved = true;
            }
            Hold::Turn if same_page => {
                let (cx, cy) = middle(&start);
                let deg = (y - cy).atan2(x - cx).to_degrees() + 90.0;
                let deg = if shift {
                    (deg / STEP).round() * STEP
                } else if (deg / 90.0 - (deg / 90.0).round()).abs() < 0.03 {
                    // Straight is easy to find.
                    (deg / 90.0).round() * 90.0
                } else {
                    deg
                };
                d.deg = deg.rem_euclid(360.0);
                d.moved = true;
            }
            Hold::End(last) if same_page => {
                if let Some((a, b)) = &mut d.ends {
                    if last {
                        *b = (x, y);
                    } else {
                        *a = (x, y);
                    }
                    d.moved = true;
                }
            }
            Hold::Move if d.thing.floating() => {
                d.page = page;
                d.rect = Rect {
                    page,
                    x: start.x + x - d.from.0,
                    y: start.y + y - d.from.1,
                    ..start
                };
                if shift {
                    // Straight across or straight down.
                    if (x - d.from.0).abs() > (y - d.from.1).abs() {
                        d.rect.y = start.y;
                    } else {
                        d.rect.x = start.x;
                    }
                    d.guides.clear();
                } else {
                    d.guides = self.fall_in(&d.thing, &mut d.rect, reach / 2.0);
                }
                let (dx, dy) = (d.rect.x - start.x, d.rect.y - start.y);
                d.ends = self
                    .line_ends(&d.thing)
                    .map(|(a, b)| ((a.0 + dx, a.1 + dy), (b.0 + dx, b.1 + dy)));
                d.moved = true;
            }
            Hold::Move => {
                d.lands = self.layout().hit(page, x, y, d.thing.story);
                d.page = page;
                d.moved = true;
            }
            _ => {}
        }
        self.drag = Some(d);
    }

    /// Brings `rect` in line with the page's edges, middle and margins and
    /// the other floating things, when within `reach`. The lines it fell in
    /// with come back.
    fn fall_in(&mut self, thing: &ObjectHit, rect: &mut Rect, reach: f32) -> Vec<(Spot, Spot)> {
        let layout = self.layout();
        let Some(page) = layout.pages.get(rect.page) else {
            return Vec::new();
        };
        let (w, h, body) = ((page.w - page.markup).max(0.0), page.h, page.body);
        let mut xs = vec![0.0, w / 2.0, w, body.x, body.x + body.w];
        let mut ys = vec![0.0, h / 2.0, h, body.y, body.y + body.h];
        let mine = thing.pos();
        for it in page.items.iter().chain(&page.header).chain(&page.footer) {
            let Placed::Object {
                rect: r,
                spin,
                story,
                path,
                off,
                wrap,
                ..
            } = it
            else {
                continue;
            };
            if *wrap == Wrap::Inline
                || (*story == mine.story && *path == mine.path && *off == mine.off)
            {
                continue;
            }
            let b = spin.bounds(*r);
            xs.extend([b.x, b.x + b.w / 2.0, b.x + b.w]);
            ys.extend([b.y, b.y + b.h / 2.0, b.y + b.h]);
        }
        // The frame as seen, turned as it is.
        let mut turned_rect = thing.rect;
        (turned_rect.x, turned_rect.y) = (rect.x, rect.y);
        let b = thing.spin.bounds(turned_rect);
        let best = |own: [f32; 3], lines: &[f32]| {
            own.iter()
                .flat_map(|o| lines.iter().map(move |l| (l - o, *l)))
                .filter(|(gap, l)| l.is_finite() && gap.abs() <= reach)
                .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
        };
        let mut guides = Vec::new();
        if let Some((gap, line)) = best([b.x, b.x + b.w / 2.0, b.x + b.w], &xs) {
            rect.x += gap;
            guides.push(((line, 0.0), (line, h)));
        }
        if let Some((gap, line)) = best([b.y, b.y + b.h / 2.0, b.y + b.h], &ys) {
            rect.y += gap;
            guides.push(((0.0, line), (w, line)));
        }
        guides
    }

    /// The held thing is let go: what the drag did is done to the file.
    /// With `copy` a moved thing stays and its copy lands. False when
    /// nothing changed.
    pub fn let_go(&mut self, copy: bool) -> Result<bool> {
        if let Some(done) = self.release() {
            return done;
        }
        let Some(d) = self.drag.take().filter(|d| d.moved) else {
            return Ok(false);
        };
        let r = d.rect;
        match d.how {
            Hold::Turn => {
                if (d.deg - d.thing.spin.deg).abs() < 0.05 {
                    return Ok(false);
                }
                self.run("arrange.rotation", json!({ "degrees": d.deg }))?;
            }
            Hold::End(last) => {
                let Some((a, b)) = d.ends else {
                    return Ok(false);
                };
                let (x, y) = if last { b } else { a };
                let key = if last { "end" } else { "start" };
                self.run(
                    "shape.connect",
                    json!({ key: { "x": x, "y": y, "page": d.page } }),
                )?;
            }
            Hold::Size(_) if self.hand == Some(Hand::Crop) => {
                self.crop_to(&frame_of(&d.thing), &r)?;
            }
            Hold::Size(_) => {
                let to = if self.what(&d.thing).is_some_and(chart) {
                    self.run(
                        "picture.size",
                        json!({ "width": r.w, "height": r.h, "lockAspect": false }),
                    )
                } else if d.thing.floating() && self.moves(&d.thing) {
                    self.run(
                        "arrange.bounds",
                        json!({ "width": r.w, "height": r.h, "page": d.page, "x": r.x, "y": r.y }),
                    )
                } else {
                    self.run("arrange.bounds", json!({ "width": r.w, "height": r.h }))
                };
                to?;
            }
            Hold::Move => {
                let id = if copy {
                    "arrange.copyTo"
                } else {
                    "arrange.bounds"
                };
                if d.thing.floating() {
                    self.run(id, json!({ "page": d.page, "x": r.x, "y": r.y }))?;
                } else {
                    let Some(to) = d.lands else {
                        return Ok(false);
                    };
                    let from = d.thing.pos();
                    if !copy && (to == from || to == after(&from)) {
                        return Ok(false);
                    }
                    self.run(id, json!({ "to": to }))?;
                }
            }
            _ => return Ok(false),
        }
        self.s.set_page_hint(d.page);
        Ok(true)
    }

    /// Whether a finger there should drag the picked thing rather than
    /// scroll the pages: it is on one of its points, or on the thing.
    pub fn ready(&mut self, page: usize, x: f32, y: f32, reach: f32) -> bool {
        match self.over(page, x, y, reach) {
            Hold::Text => false,
            Hold::Move => {
                let under = self.thing_at(page, x, y, reach / 2.0);
                let picked = self.picked();
                under.zip(picked).is_some_and(|(a, (b, writing))| {
                    !writing && a.pos() == b.pos() && a.member == b.member
                })
            }
            Hold::Column | Hold::Row | Hold::Corner(_) | Hold::Table => {
                self.in_table_under(page, x, y, reach)
            }
            Hold::Cells | Hold::Add(..) => false,
            _ => true,
        }
    }

    /// Puts the caret after the picked thing.
    pub fn leave_thing(&mut self) {
        if self.has_thing() {
            let (_, end) = self.s.sel.ordered();
            self.set(end.clone(), end);
        }
    }

    /// Moves the picked thing by a little. False when none is picked or it
    /// stands in the text, where the arrows move the caret.
    pub fn nudge(&mut self, dx: f32, dy: f32) -> bool {
        self.has_thing()
            && self
                .run("arrange.nudge", json!({ "dx": dx, "dy": dy }))
                .is_ok()
    }

    /// With a text box picked, puts the caret at the end of its text. False
    /// when none is.
    pub fn enter_box(&mut self) -> bool {
        let Some((hit, false)) = self.picked() else {
            return false;
        };
        let Some(id) = hit.text_box else {
            return false;
        };
        // A box that goes on from another shows the first one's text.
        let id = self
            .s
            .doc
            .text_box_chain(id)
            .and_then(|c| c.first().copied())
            .unwrap_or(id);
        let end = self.s.doc.end_of(StoryRef::Part(id));
        self.set(end.clone(), end);
        true
    }
}
