//! Zooms: pictures of slides on a slide, which the show moves into when they
//! are clicked. Each keeps to the slide it shows: when that changes, its
//! picture does. [`deckcraft_pptx::zoom`] keeps what a zoom has beside its
//! picture and its link.

use std::collections::HashMap;

use deckcraft_engine::model::{Master, MediaId, Shape, Slide, SlideId, find_shape_mut, walk};
use deckcraft_engine::render::Image;
use deckcraft_pptx::zoom::{self, Zoom};

use super::*;
use crate::tools::{Ask, Kind};

/// Changes the zooms that are picked.
const OPTIONS: &str = "zoom.options";
/// The longest movement into a slide, in seconds, as in PowerPoint.
const LONGEST: f64 = 60.0;
/// How wide the pictures are drawn, in pixels: sharp on half a screen.
const WIDE: f64 = 960.0;

pub(super) fn is_tool(id: &str) -> bool {
    id == OPTIONS
}

pub(super) fn tool() -> Tool {
    let ask = |key: &str, label: &str, kind, hint: &str| Ask {
        key: key.into(),
        label: label.into(),
        kind,
        hint: hint.into(),
        needed: false,
    };
    Tool {
        id: OPTIONS,
        label: "Zoom Options",
        tab: "Insert".into(),
        group: "Links".into(),
        asks: vec![
            ask("return", "Return to Zoom", Kind::Switch, ""),
            ask("seconds", "Seconds", Kind::Number, "0 to 60"),
            ask("background", "Zoom Background", Kind::Switch, ""),
        ],
    }
}

/// What the picture of a zoom was drawn from.
#[derive(Clone)]
struct Drawn {
    target: SlideId,
    slide: Arc<Slide>,
    masters: Vec<Arc<Master>>,
    /// The section it leads into, when it shows all of one.
    section: Option<String>,
}

impl Drawn {
    fn of(doc: &Presentation, it: &One) -> Option<Self> {
        let section = doc.sections.iter().find(|s| {
            s.slides.len() > 1
                && s.slides.first() == Some(&it.target)
                && s.slides.last() == it.last.as_ref()
        });
        Some(Self {
            target: it.target,
            slide: doc.slides.get(doc.slide_index(it.target)?)?.clone(),
            masters: doc.masters.clone(),
            section: section.map(|s| s.name.clone()),
        })
    }

    /// The last slide of its section now, when that is another one.
    fn new_end(&self, doc: &Presentation, it: &One) -> Option<SlideId> {
        let name = self.section.as_ref()?;
        let mut now = doc.sections.iter().filter(|s| s.name == *name);
        let slides = &now.find(|s| s.slides.first() == Some(&it.target))?.slides;
        slides.last().copied().filter(|l| Some(*l) != it.last)
    }

    /// Whether the picture would be the same now.
    fn holds(&self, doc: &Presentation, it: &One) -> bool {
        if self.target == it.target && self.new_end(doc, it).is_some() {
            return false;
        }
        let Some(slide) = doc.slide_index(it.target).and_then(|i| doc.slides.get(i)) else {
            // Nothing to draw it from.
            return true;
        };
        let same = |a: &Arc<Master>, b: &Arc<Master>| Arc::ptr_eq(a, b) || a == b;
        self.target == it.target
            && (Arc::ptr_eq(&self.slide, slide) || self.slide == *slide)
            && self.masters.len() == doc.masters.len()
            && self
                .masters
                .iter()
                .zip(&doc.masters)
                .all(|(a, b)| same(a, b))
    }
}

/// What the pictures of the zooms were drawn from, by their pictures. Undo
/// brings a picture back, so none is forgotten.
#[derive(Clone, Default)]
pub(super) struct Zooms(HashMap<MediaId, Drawn>);

/// A zoom on a slide.
struct One {
    slide: usize,
    shape: ShapeId,
    media: MediaId,
    zoom: Zoom,
    target: SlideId,
    last: Option<SlideId>,
}

fn one(doc: &Presentation, slide: usize, shape: &Shape) -> Option<One> {
    let ShapeKind::Picture { fill } = &shape.kind else {
        return None;
    };
    let zoom = zoom::of(doc, shape)?;
    let (target, last) = zoom::leads_to(shape)?;
    Some(One {
        slide,
        shape: shape.id,
        media: fill.media,
        zoom,
        target,
        last,
    })
}

fn all(doc: &Presentation) -> Vec<One> {
    let mut found = Vec::new();
    if zoom::any(doc) {
        for (i, slide) in doc.slides.iter().enumerate() {
            walk(&slide.shapes, &mut |s, _| found.extend(one(doc, i, s)));
        }
    }
    found
}

fn portrait(doc: &Presentation, of: SlideId, zoom: Zoom) -> Option<Vec<u8>> {
    let at = doc.slide_index(of)?;
    let scale = WIDE / doc.slide_size.width.max(1.0);
    Some(file::render_png_with(doc, at, scale, false, !zoom.background).0)
}

/// Has the show come back from a zoom after its `last` slide, or not.
fn comes_back(doc: &mut Presentation, it: &One) {
    let slide = Arc::make_mut(&mut doc.slides[it.slide]);
    let shape = find_shape_mut(&mut slide.shapes, it.shape);
    if let Some(link) = shape.and_then(|s| s.click.as_mut()) {
        link.zoom_return = it.last;
    }
}

impl Zooms {
    /// Remembers what the pictures that are new here show.
    pub(super) fn note(&mut self, doc: &Presentation) {
        for it in all(doc) {
            if !self.0.contains_key(&it.media)
                && let Some(drawn) = Drawn::of(doc, &it)
            {
                self.0.insert(it.media, drawn);
            }
        }
    }

    /// The presentation with new pictures for the slides that changed;
    /// none when there are none.
    fn drawn_anew(&mut self, doc: &Presentation) -> Option<Presentation> {
        let mut made: Option<Presentation> = None;
        // A zoom may show a slide with a zoom. Three deep is enough, and
        // two that show each other would never be done.
        for _ in 0..3 {
            let now = made.as_ref().unwrap_or(doc);
            let old: Vec<One> = all(now)
                .into_iter()
                .filter(|it| self.0.get(&it.media).is_some_and(|d| !d.holds(now, it)))
                .collect();
            if old.is_empty() {
                break;
            }
            let mut next = now.clone();
            for mut it in old {
                let end = self.0.get(&it.media).and_then(|d| d.new_end(now, &it));
                if end.is_some() {
                    it.last = end;
                    comes_back(&mut next, &it);
                }
                // A picture of the user's stays, but counts as looked at.
                let picture = if it.zoom.cover {
                    None
                } else {
                    portrait(now, it.target, it.zoom)
                };
                let new = zoom::set(&mut next, it.slide, it.shape, it.zoom, picture);
                if let Some((new, drawn)) = new.zip(Drawn::of(now, &it)) {
                    self.0.insert(new, drawn);
                }
            }
            made = Some(next);
        }
        made
    }
}

/// A picture the show moves into, or out of.
#[derive(Clone, Copy)]
pub(super) struct Dive {
    /// The slide with the picture, and where that is: left, top, width and
    /// height as parts of the slide.
    pub(super) slide: usize,
    pub(super) at: [f64; 4],
    pub(super) seconds: f64,
    pub(super) out: bool,
}

impl Dive {
    /// The movement a click on a shape begins, if it is a zoom that moves.
    pub(super) fn into(
        doc: &Presentation,
        slide: usize,
        id: ShapeId,
        rect: &deckcraft_engine::geom::Rect,
    ) -> Option<Self> {
        let mut ms = None;
        walk(&doc.slides.get(slide)?.shapes, &mut |s, _| {
            if s.id == id {
                ms = zoom::of(doc, s).and_then(|z| z.ms);
            }
        });
        let (w, h) = (doc.slide_size.width, doc.slide_size.height);
        let at = [
            rect.x0 / w,
            rect.y0 / h,
            (rect.x1 - rect.x0) / w,
            (rect.y1 - rect.y0) / h,
        ];
        let seen = at.iter().all(|v| v.is_finite()) && at[2] > 1e-3 && at[3] > 1e-3;
        let seconds = f64::from(ms.filter(|ms| *ms > 0 && seen)?) / 1000.0;
        Some(Self {
            slide,
            at,
            seconds,
            out: false,
        })
    }

    /// The picture `t` (0 to 1) into the movement from `old` to `new`: the
    /// slide with the zoom, and over it the slide that is shown in it.
    ///
    /// Neither slide is turned or bent here, so each side is worked out once.
    pub(super) fn mixed(&self, old: &Image, new: &Image, t: f64) -> Image {
        let t = if self.out { 1.0 - t } else { t };
        let t = t * t * (3.0 - 2.0 * t);
        let (outer, inner) = if self.out { (new, old) } else { (old, new) };
        // The slide shown takes the place of its picture early on.
        let full = ((t * 3.0).min(1.0) * 256.0).round() as u32;
        let (w, h) = (new.width as usize, new.height as usize);
        let [x, y, wide, high] = self.at;
        let across = Along::new(x, wide, t, w);
        let down = Along::new(y, high, t, h);
        let mut pixels = vec![0; w * h * 4];
        let rows = h.div_ceil(super::show::threads().into()).max(1);
        std::thread::scope(|s| {
            for (n, strip) in pixels.chunks_mut(rows * w * 4).enumerate() {
                let (across, down) = (&across, &down);
                s.spawn(move || {
                    for (i, row) in strip.chunks_exact_mut(w * 4).enumerate() {
                        let y = n * rows + i;
                        for (x, dot) in row.chunks_exact_mut(4).enumerate() {
                            let over = across.inner[x].zip(down.inner[y]);
                            let color = match over {
                                Some((x, y)) if full == 256 => sample(inner, x, y),
                                Some((ix, iy)) => {
                                    let under = sample(outer, across.outer[x], down.outer[y]);
                                    let over = sample(inner, ix, iy);
                                    let mix =
                                        |i: usize| (under[i] * (256 - full) + over[i] * full) >> 8;
                                    [mix(0), mix(1), mix(2)]
                                }
                                None => sample(outer, across.outer[x], down.outer[y]),
                            };
                            for (to, from) in dot.iter_mut().zip(color) {
                                *to = from as u8;
                            }
                            dot[3] = 255;
                        }
                    }
                });
            }
        });
        Image {
            width: new.width,
            height: new.height,
            pixels,
        }
    }
}

/// A place between two dots of a row: the first, the second, and how much
/// of the second, up to 256.
type Between = (usize, usize, u32);

/// Where each dot of the picture lies on the two slides, along one side.
struct Along {
    outer: Vec<Between>,
    /// None beside the slide that is shown.
    inner: Vec<Option<Between>>,
}

impl Along {
    /// The zoom takes the part `long` of the side, from `start`.
    fn new(start: f64, long: f64, t: f64, dots: usize) -> Self {
        // What is seen of the slide shrinks to the picture, evenly to the
        // eye, around the point that stays where it is.
        let seen = long.powf(t);
        let from = if (1.0 - long).abs() < 1e-6 {
            start * t
        } else {
            start * (1.0 - seen) / (1.0 - long)
        };
        let between = |at: f64| {
            let last = dots - 1;
            let at = (at * dots as f64 - 0.5).clamp(0.0, last as f64);
            let first = at as usize;
            (first, (first + 1).min(last), (at.fract() * 256.0) as u32)
        };
        let places = || (0..dots).map(|i| from + (i as f64 + 0.5) / dots as f64 * seen);
        Self {
            outer: places().map(between).collect(),
            inner: (places().map(|p| (p - start) / long))
                .map(|p| (0.0..=1.0).contains(&p).then(|| between(p)))
                .collect(),
        }
    }
}

fn sample(i: &Image, (x0, x1, x): Between, (y0, y1, y): Between) -> [u32; 3] {
    let dot = |x: usize, y: usize| {
        let at = (y * i.width as usize + x) * 4;
        i.pixels.get(at..at + 3).unwrap_or(&[0; 3])
    };
    let (a, b, c, d) = (dot(x0, y0), dot(x1, y0), dot(x0, y1), dot(x1, y1));
    std::array::from_fn(|n| {
        let [a, b, c, d] = [a, b, c, d].map(|p| u32::from(p[n]));
        ((a * (256 - x) + b * x) * (256 - y) + (c * (256 - x) + d * x) * y) >> 16
    })
}

impl Deck {
    /// The presentation as it is saved and printed: every zoom shows its
    /// slide as that is now.
    pub(super) fn with_zooms(&self) -> Arc<Presentation> {
        let doc = &self.state().doc;
        let new = self.zooms.clone().drawn_anew(doc);
        new.map_or_else(|| doc.clone(), Arc::new)
    }

    /// Draws the zooms again whose slides have changed. No step to undo:
    /// it belongs to the change that was made.
    pub(super) fn draw_zooms(&mut self) {
        let Some(new) = self
            .zooms
            .drawn_anew(&self.s.active().expect("a deck has its document").doc)
        else {
            return;
        };
        let saved = !self.changed();
        self.put(new);
        if saved {
            self.mark_saved();
        }
    }

    fn put(&mut self, doc: Presentation) {
        if let Some(st) = self.s.active_mut() {
            st.doc = Arc::new(doc);
            st.revision += 1;
        }
    }

    /// Makes the pictures the engine has just put in for a zoom into one.
    pub(super) fn zooms_added(&mut self, answer: &Value) {
        let ids = answer["ids"].as_array().into_iter().flatten();
        let ids: Vec<ShapeId> = ids
            .filter_map(|i| Some(ShapeId(i.as_u64()? as u32)))
            .collect();
        let slide = self.current();
        let mut doc = (*self.state().doc).clone();
        for id in ids {
            let mut leads = None;
            walk(&self.state().doc.slides[slide].shapes, &mut |s, _| {
                if s.id == id {
                    leads = zoom::leads_to(s);
                }
            });
            let how = Zoom::default();
            let picture = leads.and_then(|(to, _)| portrait(&self.state().doc, to, how));
            zoom::set(&mut doc, slide, id, how, picture);
        }
        self.put(doc);
    }

    /// The zooms that are picked.
    fn picked_zooms(&self) -> Vec<One> {
        let st = self.state();
        let mut found = Vec::new();
        if let Some(slide) = st.doc.slides.get(st.selection.slide) {
            walk(&slide.shapes, &mut |s, _| {
                if st.selection.shapes.contains(&s.id) {
                    found.extend(one(&st.doc, st.selection.slide, s));
                }
            });
        }
        found
    }

    /// A picture given to a zoom instead of its slide's leaves it a zoom.
    pub(super) fn with_cover(
        &mut self,
        change: impl FnOnce(&mut Self) -> Result<Value>,
    ) -> Result<Value> {
        let before = self.picked_zooms();
        let done = change(self)?;
        if !before.is_empty() {
            let mut doc = (*self.state().doc).clone();
            for it in before {
                let zoom = Zoom {
                    cover: true,
                    ..it.zoom
                };
                zoom::set(&mut doc, it.slide, it.shape, zoom, None);
            }
            self.put(doc);
        }
        Ok(done)
    }

    pub(super) fn zoom_off(&self) -> Option<String> {
        (self.picked_zooms().is_empty()).then(|| "first pick a zoom".into())
    }

    /// What a form for the zoom that is picked starts from.
    pub(super) fn zoom_now(&self, key: &str) -> String {
        let Some(it) = self.picked_zooms().into_iter().next() else {
            return String::new();
        };
        let yes = |b: bool| if b { "yes" } else { "no" }.to_string();
        match key {
            "return" => yes(it.last.is_some()),
            "background" => yes(it.zoom.background),
            "seconds" => (f64::from(it.zoom.ms.unwrap_or(0)) / 1000.0).to_string(),
            _ => String::new(),
        }
    }

    pub(super) fn use_zoom(&mut self, given: &[(String, String)]) -> Result<String> {
        if let Some(why) = self.zoom_off() {
            return Err(OfficeError(why));
        }
        let params = tools::params(&tool(), given)?;
        let (back, background) = (params["return"].as_bool(), params["background"].as_bool());
        let seconds = params["seconds"].as_f64();
        if seconds.is_some_and(|s| !(0.0..=LONGEST).contains(&s)) {
            return Err(OfficeError("Give 0 to 60 seconds.".into()));
        }
        self.in_one("Zoom Options", |d| {
            let picked = d.picked_zooms();
            let mut doc = (*d.state().doc).clone();
            for mut it in picked {
                let how = Zoom {
                    background: background.unwrap_or(it.zoom.background),
                    ms: match seconds {
                        None => it.zoom.ms,
                        // The slide comes the way it always does.
                        Some(0.0) => None,
                        Some(s) => Some((s * 1000.0).round() as u32),
                    },
                    ..it.zoom
                };
                let picture = (how.background != it.zoom.background && !how.cover)
                    .then(|| portrait(&doc, it.target, how))
                    .flatten();
                zoom::set(&mut doc, it.slide, it.shape, how, picture);
                it.last = match back {
                    None => it.last,
                    Some(false) => None,
                    Some(true) => it.last.or(Some(it.target)),
                };
                comes_back(&mut doc, &it);
            }
            d.put(doc);
            d.zooms
                .note(&d.s.active().expect("a deck has its document").doc);
            Ok(())
        })?;
        Ok(String::new())
    }
}
