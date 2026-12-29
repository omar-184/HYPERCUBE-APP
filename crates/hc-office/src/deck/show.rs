//! The slide show: which slide is on, what moves on it, and its picture at
//! this moment, with the transitions between slides, the animations, the
//! links, and the sounds and films they start.
//!
//! The app calls [`Deck::show_tick`] when it was told to, and draws
//! [`Deck::show_picture`] when that says so.

use std::time::Instant;

use deckcraft_anim::{
    AnimState, Click, HitShape, Layer, Sequence, ShowAction, ShowState, Source, StepStamp,
    Timeline, TriggerPlay, layer_mesh, morph_frame, transition_frame, uses_slide_parts,
};
use deckcraft_engine::model::{
    AnimClass, MediaClip, Presentation, ShapeId, ShapeKind, text::Action, text::Hyperlink,
};
use deckcraft_engine::render::{
    Image, ParaState, PathMorph, Placed, RenderOpts, ShapeState, SlideParts, TextMorph,
    composite_transition, place_slide, render_blend, render_slide,
};

use super::present::{Presenting, Screen};
use super::zooms::Dive;
use super::{Deck, Spot};
use crate::word::Picture;

/// Where a key takes the show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Go {
    /// The next step of the slide, or the next slide.
    Next,
    /// Back a step, or to the slide before.
    Back,
    /// To the first slide.
    First,
    /// To the last slide.
    Last,
    /// To this slide, also one the show would leave out.
    Slide(usize),
}

/// What came of a key or a click in the show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Went {
    /// The show goes on: call [`Deck::show_tick`].
    On,
    /// It is over.
    Over,
    /// A link was clicked that leads out of the presentation.
    Open(String),
}

/// What the app does next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Beat {
    /// The picture is another one now.
    pub draw: bool,
    /// Something moves: pictures follow each other as fast as they are
    /// drawn, and may be coarser.
    pub moving: bool,
    /// Seconds until the next call; none when nothing happens by itself.
    pub next: Option<f32>,
    /// The show came to its end by itself.
    pub over: bool,
}

/// One slide giving way to another.
struct Change {
    from: Option<usize>,
    kind: String,
    option: String,
    start: f64,
    long: f64,
    /// Going back runs the change of the slide that is left, backwards.
    back: bool,
    /// It goes into a zoom or out of one instead.
    dive: Option<Dive>,
    /// The two slides, drawn once.
    drawn: Option<Drawn>,
}

/// A slide show that is on.
pub(super) struct Show {
    pub(super) state: ShowState,
    start: Instant,
    /// The time of the show where no clock runs: it is made into a film,
    /// picture by picture, and goes on when told to.
    pub(super) film: Option<f64>,
    /// Seconds that were jumped over.
    skipped: f64,
    pub(super) timeline: Timeline,
    placed: Placed,
    change: Option<Change>,
    /// The zoom the next change goes into or out of, and the one the show
    /// is in.
    dive: Option<Dive>,
    dived: Option<Dive>,
    /// When the slide came, when its step began, and when the last ended.
    slide_since: f64,
    step_since: f64,
    step_over: f64,
    /// How far into its step the sounds and films were told of.
    told: f64,
    before: Option<usize>,
    /// What the last picture showed.
    drawn: Option<Look>,
    /// The time at which the slide was reached, for the time spent on it.
    reached: f64,
    pub(super) presenting: Presenting,
}

/// All that a still picture of the show depends on.
#[derive(PartialEq, Clone)]
struct Look {
    slide: usize,
    step: usize,
    done: Vec<TriggerPlay>,
    hidden: Vec<ShapeId>,
    turned: Vec<usize>,
}

/// How a shape stands at a moment of the show.
struct Stand {
    step: usize,
    t: f64,
    plays: Vec<TriggerPlay>,
    stamps: Vec<StepStamp>,
}

impl Stand {
    fn of(&self, line: &Timeline, id: ShapeId, para: Option<usize>) -> AnimState {
        line.state_ordered(id, para, self.step, self.t, &self.plays, &self.stamps)
    }

    fn shape(&self, line: &Timeline, id: ShapeId) -> ShapeState {
        ShapeState {
            paras: line
                .paragraph_targets(id)
                .into_iter()
                .map(|p| (p, ParaState::from(self.of(line, id, Some(p)))))
                .collect(),
            ..ShapeState::from(self.of(line, id, None))
        }
    }
}

fn other(source: Source) -> Source {
    match source {
        Source::Old => Source::New,
        Source::New => Source::Old,
        Source::OldBack => Source::NewBack,
        Source::NewBack => Source::OldBack,
        Source::OldContent => Source::NewContent,
        Source::NewContent => Source::OldContent,
        plain => plain,
    }
}

/// The parts of the picture `t` (0 to 1) into a change.
fn layers(c: &Change, t: f64, aspect: f64) -> Vec<Layer> {
    if !c.back {
        return transition_frame(&c.kind, &c.option, t, aspect);
    }
    let mut all = transition_frame(&c.kind, &c.option, 1.0 - t, aspect);
    for l in &mut all {
        l.source = other(l.source);
    }
    all
}

/// The slides of a change, drawn once for all its pictures.
enum Drawn {
    /// The two slides, in the places of their backgrounds, which leaves
    /// free the place that says how large a picture gets.
    Whole(SlideParts),
    /// The two slides, and their backgrounds and contents apart.
    Parted(Option<Image>, Image, SlideParts),
}

impl Drawn {
    /// One picture of the change. The engine mixes on one core, which is
    /// too slow for a smooth change, so each core gets a strip.
    fn mixed(&self, layers: &[Layer]) -> Image {
        let (old, new, parts) = match self {
            Self::Whole(p) => (p.old_back.as_ref(), &p.new_back, p),
            Self::Parted(old, new, p) => (old.as_ref(), new, p),
        };
        let mut layers = layers.to_vec();
        if let Self::Whole(_) = self {
            for l in &mut layers {
                l.source = match l.source {
                    Source::Old => Source::OldBack,
                    Source::New => Source::NewBack,
                    s => s,
                };
            }
        }
        let (w, h) = (new.width, new.height);
        let strips = u32::from(threads()).min(h);
        if strips < 2 || layers.iter().any(|l| l.source == Source::New) {
            return composite_transition(old, new, Some(parts), &layers);
        }
        // How finely a layer is cut up depends on its shape, which is another
        // one within a strip: cut them up first.
        let layers: Vec<Layer> = layers
            .iter()
            .flat_map(|l| {
                let (points, triangles) = layer_mesh(l);
                triangles.into_iter().map(move |t| {
                    let corners = [t[0], t[1], t[2], t[2]].map(|i| points[i as usize]);
                    Layer {
                        quad: corners.map(|c| c.pos),
                        uv: corners.map(|c| c.uv),
                        fade: corners.map(|c| c.a),
                        alpha: 1.0,
                        ..*l
                    }
                })
            })
            .collect();
        let tall = h.div_ceil(strips);
        let mut pixels = Vec::with_capacity(new.pixels.len());
        std::thread::scope(|s| {
            let layers = &layers;
            let work: Vec<_> = (0..h)
                .step_by(tall as usize)
                .map(|top| {
                    s.spawn(move || {
                        let height = tall.min(h - top);
                        let blank = Image {
                            width: w,
                            height,
                            ..Image::default()
                        };
                        let (whole, high) = (f64::from(h), f64::from(height));
                        let mut layers = layers.clone();
                        for corner in layers.iter_mut().flat_map(|l| &mut l.quad) {
                            corner[1] = (corner[1] * whole - f64::from(top)) / high;
                        }
                        composite_transition(old, &blank, Some(parts), &layers).pixels
                    })
                })
                .collect();
            for strip in work {
                pixels.extend(strip.join().unwrap_or_default());
            }
        });
        pixels.resize(new.pixels.len(), 0);
        Image {
            width: w,
            height: h,
            pixels,
        }
    }
}

/// Threads to draw with, leaving one for the rest of the app.
pub(super) fn threads() -> u16 {
    std::thread::available_parallelism().map_or(1, |n| n.get().clamp(2, 9) as u16 - 1)
}

fn opts(doc: &Presentation, scale: f64) -> RenderOpts<'static> {
    let size = |v: f64| (v * scale).round().max(1.0) as u32;
    RenderOpts {
        scale,
        size: Some((size(doc.slide_size.width), size(doc.slide_size.height))),
        threads: threads(),
        ..RenderOpts::default()
    }
}

fn picture(i: Image) -> Option<Picture> {
    (i.width > 0 && i.height > 0).then_some(Picture {
        width: i.width,
        height: i.height,
        rgba: i.pixels,
    })
}

/// The clips a slide starts with out of sight.
fn unseen(doc: &Presentation, slide: usize) -> Vec<ShapeId> {
    super::media::on_slide(doc, slide)
        .into_iter()
        .filter(|(s, _)| matches!(&s.kind, ShapeKind::Media(m) if m.hidden_during_show(false)))
        .map(|(s, _)| s.id)
        .collect()
}

/// Two slides part of the way from one to the other, shape by shape.
fn morph(doc: &Presentation, from: usize, to: usize, t: f64, scale: f64) -> Option<Image> {
    let (a, b) = (doc.slides.get(from)?, doc.slides.get(to)?);
    let hidden = [unseen(doc, from), unseen(doc, to)].concat();
    let m = morph_frame(doc, a, b, t, &|id| hidden.contains(&id));
    let state = |id: ShapeId| ShapeState {
        opacity: m.opacity_of(id),
        ..ShapeState::default()
    };
    let text: Vec<TextMorph> = m
        .text
        .iter()
        .map(|x| TextMorph {
            old: x.old,
            new: x.new,
            from: x.from,
            to: x.to,
            chars: x.chars,
            t: m.mix,
        })
        .collect();
    let paths: Vec<PathMorph> = m
        .paths
        .iter()
        .map(|x| PathMorph {
            id: x.id,
            from: x.from.clone(),
            from_box: x.from_box,
            to_box: x.to_box,
            t: m.mix,
        })
        .collect();
    let o = RenderOpts {
        state: Some(&state),
        ..opts(doc, scale)
    };
    Some(render_blend(
        doc,
        (from, to),
        m.mix,
        &m.shapes,
        &text,
        &paths,
        &o,
    ))
}

impl Show {
    fn now(&self) -> f64 {
        self.film
            .unwrap_or_else(|| self.start.elapsed().as_secs_f64() + self.skipped)
    }

    /// Seconds since the slide that is on was reached.
    pub(super) fn here(&self) -> f64 {
        self.now() - self.reached
    }

    fn stand(&self, now: f64) -> Stand {
        Stand {
            step: self.state.step,
            t: if self.state.playing {
                (now - self.step_since).max(0.0)
            } else {
                0.0
            },
            plays: self.state.trigger_plays(),
            stamps: self.state.trigger_stamps(),
        }
    }

    /// Does what a move asked for. Returns the slide that was reached, if
    /// one was, and whether the show is over.
    fn apply(&mut self, doc: &Presentation, what: ShowAction, now: f64) -> (Option<usize>, bool) {
        match what {
            ShowAction::PlayStep(_) => {
                self.step_since = now;
                self.told = -1.0;
            }
            ShowAction::FinishStep(_) | ShowAction::StepBack(_) => self.step_over = now,
            ShowAction::Slide(i) => {
                if let Some(left) = self.before {
                    self.presenting.spend(left, now - self.reached);
                }
                self.reached = now;
                let from = self.before.replace(i).filter(|f| *f != i);
                self.reach(doc, i, from, now);
                return (Some(i), false);
            }
            ShowAction::End | ShowAction::Exit => return (None, true),
            ShowAction::None => {}
        }
        (None, false)
    }

    fn reach(&mut self, doc: &Presentation, i: usize, from: Option<usize>, now: f64) {
        self.timeline = ShowState::timeline(doc, i);
        self.placed = place_slide(doc, i);
        let back = self.state.backward && from.is_some();
        let set = doc
            .slides
            .get(if back { from.unwrap_or(i) } else { i })
            .and_then(|s| s.transition.as_ref())
            .filter(|t| t.kind != "none" && t.duration_ms > 0 && !doc.show.without_animation);
        let dive = self
            .dive
            .take()
            .filter(|_| from.is_some() && !doc.show.without_animation);
        self.change = set.filter(|_| dive.is_none()).map(|t| Change {
            from,
            kind: t.kind.clone(),
            option: t.option.clone(),
            start: now,
            long: f64::from(t.duration_ms) / 1000.0,
            // A shape that went from here to there goes back the same way.
            back: back && t.kind != "morph",
            dive: None,
            drawn: None,
        });
        if let Some(dive) = dive {
            self.change = Some(Change {
                from,
                kind: "none".into(),
                option: String::new(),
                start: now,
                long: dive.seconds,
                back: false,
                dive: Some(dive),
                drawn: None,
            });
        }
        self.slide_since = now;
        // What moves by itself waits for the slide to have come.
        self.step_since = now + self.change.as_ref().map_or(0.0, |c| c.long);
        self.step_over = self.step_since;
        self.told = -1.0;
        self.drawn = None;
    }

    /// The next step or slide, or back out of the zoom the show is in.
    fn onward(&mut self, doc: &Presentation) -> ShowAction {
        let zoomed = self.state.zoom;
        let what = self.state.next(doc);
        if let (Some((home, _)), None, ShowAction::Slide(to)) = (zoomed, self.state.zoom, what)
            && home == to
        {
            self.dive = (self.dived.take())
                .filter(|d| d.slide == to)
                .map(|d| Dive { out: true, ..d });
        }
        what
    }

    /// The change is cut short: the slide stands there at once.
    fn hurry(&mut self, now: f64) -> bool {
        if self.change.take().is_none() {
            return false;
        }
        self.step_since = self.step_since.min(now);
        self.step_over = self.step_over.min(now);
        self.slide_since = now;
        self.drawn = None;
        true
    }

    /// What the show's step tells the sounds and films to do by now.
    fn cues(&mut self, doc: &Presentation, step: usize, t: f64) -> Vec<(ShapeId, String)> {
        let slide = doc.slides.get(self.state.slide);
        let due = self.timeline.media_cues(step, self.told, t);
        self.told = t;
        due.iter()
            .filter_map(|e| Some((e.shape, slide?.animations.get(e.anim)?.effect.clone())))
            .collect()
    }

    /// The shapes under a place, whether each is to be seen, and a link in
    /// the text there.
    fn under(
        &self,
        doc: &Presentation,
        at: Spot,
        hidden: &[ShapeId],
    ) -> (Vec<HitShape>, Vec<bool>, Option<Hyperlink>) {
        let (x, y) = (f64::from(at.0), f64::from(at.1));
        let stand = self.stand(self.now());
        let states: Vec<AnimState> = self
            .placed
            .shapes
            .iter()
            .map(|s| stand.of(&self.timeline, s.id, None))
            .collect();
        // Where the place would be on a shape that was not moved.
        let place = |i: usize| {
            let (s, a) = (self.placed.shapes.get(i)?, states.get(i)?);
            if a.scale_x.abs() < 1e-6 || a.scale_y.abs() < 1e-6 {
                return None;
            }
            let c = s.rect.center();
            let (dx, dy) = (x - c.x - a.offset_x, y - c.y - a.offset_y);
            let (sin, cos) = (-a.rotate.to_radians()).sin_cos();
            Some((
                c.x + (dx * cos - dy * sin) / a.scale_x,
                c.y + (dx * sin + dy * cos) / a.scale_y,
            ))
        };
        let within = |r: &deckcraft_engine::geom::Rect, (x, y): (f64, f64)| {
            r.x0 <= x && x <= r.x1 && r.y0 <= y && y <= r.y1
        };
        let hits: Vec<HitShape> = self
            .placed
            .shapes
            .iter()
            .enumerate()
            .map(|(i, s)| HitShape {
                id: s.id,
                parent: s.parent,
                is_group: s.is_group,
                link: s.link.as_ref().map(|l| l.action.clone()),
                under_pointer: place(i).is_some_and(|p| within(&s.rect, p)),
            })
            .collect();
        let seen: Vec<bool> = self
            .placed
            .shapes
            .iter()
            .zip(&states)
            .map(|(s, a)| a.visible && a.opacity > 0.0 && !hidden.contains(&s.id))
            .collect();
        let shown = |id| seen_in(&hits, &seen, id);
        let top = self.state.top(doc, &self.timeline, &hits, &shown);
        let link = self
            .placed
            .links
            .iter()
            .rev()
            .filter(|l| l.text && top.is_some_and(|t| hits[t].id == l.shape))
            .find(|l| top.and_then(place).is_some_and(|p| within(&l.rect, p)))
            .map(|l| l.link.clone());
        (hits, seen, link)
    }
}

fn seen_in(hits: &[HitShape], seen: &[bool], id: ShapeId) -> bool {
    hits.iter()
        .zip(seen)
        .find(|(h, _)| h.id == id)
        .is_none_or(|(_, s)| *s)
}

impl Deck {
    /// Begins the slide show at a slide. False when there is none to show.
    pub fn show_start(&mut self, at: usize) -> bool {
        self.silence();
        self.draw_zooms();
        let doc = &self.state().doc;
        if at >= doc.slides.len() {
            return false;
        }
        let mut show = Show {
            state: ShowState::start_at(doc, at),
            start: Instant::now(),
            film: None,
            skipped: 0.0,
            timeline: Timeline::default(),
            placed: Placed::default(),
            change: None,
            dive: None,
            dived: None,
            slide_since: 0.0,
            step_since: 0.0,
            step_over: 0.0,
            told: -1.0,
            before: Some(at),
            drawn: None,
            reached: 0.0,
            presenting: Presenting::default(),
        };
        show.reach(doc, at, None, 0.0);
        self.show = Some(show);
        self.show_sounds(at);
        true
    }

    /// The slides the show goes through, in its order: those of its range
    /// or of the custom show that is set, without the hidden ones.
    pub fn show_order(&self) -> Vec<usize> {
        deckcraft_anim::show_order(&self.state().doc)
    }

    /// The slide of the show that is on.
    pub fn show_at(&self) -> Option<usize> {
        self.show.as_ref().map(|s| s.state.slide)
    }

    /// Ends the show and all it plays. [`Deck::show_left`] has what was
    /// drawn in it and the time it took.
    pub fn show_end(&mut self) {
        if self.show.is_some() {
            self.left = self.leavings();
        }
        self.show = None;
        self.recording = false;
        self.silence();
    }

    /// The sound a slide comes with, and what starts by itself on it.
    fn show_sounds(&mut self, slide: usize) {
        let set = self
            .state()
            .doc
            .slides
            .get(slide)
            .and_then(|s| s.transition.as_ref())
            .map(|t| (t.sound, t.sound_loop, t.stop_sound));
        self.show_reaches(slide);
        let Some((sound, again, stop)) = set else {
            return;
        };
        if let Some(media) = sound {
            self.play_change(Some(MediaClip {
                media,
                volume: 1.0,
                loop_play: again,
                play_across_slides: true,
                ..MediaClip::default()
            }));
        } else if stop {
            self.play_change(None);
        }
    }

    fn show_did(&mut self, what: ShowAction) -> Went {
        let doc = &self.s.active().expect("a deck has its document").doc;
        let Some(show) = self.show.as_mut() else {
            return Went::Over;
        };
        let now = show.now();
        // A step cut short still starts the sounds and films it holds.
        let cues = match what {
            ShowAction::FinishStep(n) => show.cues(doc, n, f64::MAX),
            _ => Vec::new(),
        };
        let (reached, over) = show.apply(doc, what, now);
        self.show_cues(cues);
        if let Some(i) = reached {
            self.show_sounds(i);
        }
        if over {
            self.show_end();
            return Went::Over;
        }
        Went::On
    }

    fn show_cues(&mut self, cues: Vec<(ShapeId, String)>) {
        for (id, what) in cues {
            match what.as_str() {
                "pause" => self.play("toggle", id.0, None),
                "stop" => self.play("stop", id.0, None),
                // One that started by itself goes on.
                _ if self.plays(id) => {}
                _ => self.play("play", id.0, Some(0.0)),
            }
        }
    }

    /// Jumps ahead in time, as if so many seconds had gone by. For a
    /// picture of the show at a moment, without waiting for it.
    pub fn show_skip(&mut self, seconds: f32) {
        if let Some(show) = &mut self.show {
            let seconds = f64::from(seconds.max(0.0));
            match &mut show.film {
                Some(at) => *at += seconds,
                None => show.skipped += seconds,
            }
        }
    }

    /// Takes the show somewhere. A slide that is still coming in stands
    /// there at once instead.
    pub fn show_go(&mut self, to: Go) -> Went {
        let doc = &self.s.active().expect("a deck has its document").doc;
        let Some(show) = self.show.as_mut() else {
            return Went::Over;
        };
        // Out of a black or white screen the slide comes back first.
        let blank = std::mem::take(&mut show.presenting.screen) != Screen::Slide;
        if blank && matches!(to, Go::Next | Go::Back) {
            return Went::On;
        }
        if to == Go::Next && show.hurry(show.now()) {
            return Went::On;
        }
        show.change = None;
        let what = match to {
            Go::Next => show.onward(doc),
            Go::Back => show.state.prev(doc),
            Go::First => match show.state.first_index(doc) {
                Some(i) => show.state.goto(doc, i),
                None => ShowAction::None,
            },
            Go::Last => match show.state.last_index(doc) {
                Some(i) => show.state.goto(doc, i),
                None => ShowAction::None,
            },
            Go::Slide(i) => show.state.goto(doc, i),
        };
        show.drawn = None;
        self.show_did(what)
    }

    /// A click on the slide of the show: on a link, on a shape that starts
    /// an animation, on a sound or film, or to go on.
    pub fn show_click(&mut self, at: Spot) -> Went {
        let slide = self.show_at().unwrap_or(0);
        let hidden = self.hidden_clips(slide);
        let doc = &self.s.active().expect("a deck has its document").doc;
        let Some(show) = self.show.as_mut() else {
            return Went::Over;
        };
        if std::mem::take(&mut show.presenting.screen) != Screen::Slide {
            return Went::On;
        }
        let now = show.now();
        if show.hurry(now) {
            return Went::On;
        }
        let (hits, seen, link) = show.under(doc, at, &hidden);
        let shown = |id| seen_in(&hits, &seen, id);
        let before = show.before.filter(|b| *b != slide);
        let mut cues = Vec::new();
        let done = if let Some(link) = link {
            Click::from(show.state.follow_link(doc, &link, before))
        } else {
            let line = &show.timeline;
            let target = show.state.target(doc, line, &hits, &shown);
            // PowerPoint gives each film a link that says to play it.
            let plays = target
                .as_ref()
                .is_none_or(|t| t.link == Some(Action::PlayMedia));
            let top = show.state.top(doc, line, &hits, &shown).map(|t| hits[t].id);
            if let Some(id) = top.filter(|id| plays && super::media::is_clip(doc, slide, *id)) {
                self.play("toggle", id.0, None);
                return Went::On;
            }
            let before_it = show.state.trigger_stamps();
            let done = show.state.click(doc, line, &hits, &shown, now, before);
            if matches!(done, Click::Show(ShowAction::Slide(_))) {
                let rect = show.placed.shapes.iter().find(|s| Some(s.id) == top);
                show.dive = rect.and_then(|s| Dive::into(doc, slide, s.id, &s.rect));
                show.dived = show.dive;
                // The engine follows the link of a shape without this.
                let last = rect.and_then(|s| s.link.as_ref()?.zoom_return);
                let last = last.and_then(|id| doc.slide_index(id));
                show.state.zoom = last.map(|last| (slide, last));
            }
            // The sounds and films that a click on a shape starts.
            let begun = show.state.trigger_stamps();
            for new in begun.iter().filter(|b| !before_it.contains(b)) {
                let slide = doc.slides.get(slide);
                cues.extend(
                    line.effects()
                        .into_iter()
                        .filter(|e| {
                            e.class == AnimClass::Media
                                && e.sequence == Sequence::Trigger(new.trigger)
                                && e.step == new.step
                        })
                        .filter_map(|e| {
                            Some((e.shape, slide?.animations.get(e.anim)?.effect.clone()))
                        }),
                );
            }
            done
        };
        show.drawn = None;
        self.show_cues(cues);
        match done {
            Click::Show(what) => self.show_did(what),
            Click::Open(url) => Went::Open(url),
            Click::Exit => self.show_did(ShowAction::Exit),
            Click::None | Click::Animated => Went::On,
        }
    }

    /// Lets the show run on to this moment.
    pub fn show_tick(&mut self) -> Beat {
        let over = Beat {
            draw: false,
            moving: false,
            next: None,
            over: true,
        };
        let sounding = self.tick();
        let (turned, turn) = self.moving();
        let doc = &self.s.active().expect("a deck has its document").doc;
        let Some(show) = self.show.as_mut() else {
            return over;
        };
        let now = show.now();
        if show
            .change
            .as_ref()
            .is_some_and(|c| now >= c.start + c.long)
        {
            show.change = None;
            show.drawn = None;
        }
        show.state.tick(&show.timeline, now);
        let mut cues = Vec::new();
        let mut what = ShowAction::None;
        let mut wait = None;
        if show.state.playing && show.change.is_none() {
            let (step, t) = (show.state.step, now - show.step_since);
            cues = show.cues(doc, step, t);
            if t >= show.timeline.step_duration(step) {
                what = show.state.step_done(doc);
            }
        } else if show.change.is_none()
            && !show.presenting.rehearsing
            && show.film.is_none()
            && let Some(after) = show.state.advance_after(doc)
        {
            let idle = now - show.step_over.max(show.slide_since);
            // A slide's own sound is heard to its end first.
            let sound = show.state.step >= show.timeline.steps()
                && self.playing.keeps_slide(doc, show.state.slide);
            if show.state.auto_advance_due(doc, idle) && !sound {
                what = show.onward(doc);
            } else {
                wait = Some((after - idle).max(0.1) as f32);
            }
        }
        self.show_cues(cues);
        if what != ShowAction::None && self.show_did(what) == Went::Over {
            return over;
        }
        let slide = self.show_at().unwrap_or(0);
        let hidden = self.hidden_clips(slide);
        let Some(show) = self.show.as_mut() else {
            return over;
        };
        let moving = show.change.is_some() || show.state.playing || show.state.trigger_playing();
        let look = Look {
            slide,
            step: show.state.step,
            done: show.state.trigger_plays(),
            hidden,
            turned,
        };
        let draw = moving || show.drawn.as_ref() != Some(&look);
        show.drawn = Some(look);
        let next = if moving {
            Some(0.016)
        } else {
            let film = sounding.then_some(0.033);
            [film, turn, wait].into_iter().flatten().reduce(f32::min)
        };
        Beat {
            draw,
            moving,
            next,
            over: false,
        }
    }

    /// Whether one slide is giving way to another now.
    pub(super) fn show_changes(&self) -> bool {
        self.show.as_ref().is_some_and(|s| s.change.is_some())
    }

    /// In a film nobody clicks: goes on when it is time to. A slide stays
    /// for as long as it is set to, or `seconds`, and at least until its
    /// animations and sounds are over; its clicks are spread over that
    /// time. True when the last slide has been.
    pub(super) fn film_goes_on(&mut self, seconds: f64) -> bool {
        let doc = &self.s.active().expect("a deck has its document").doc;
        let Some(show) = self.show.as_mut() else {
            return true;
        };
        if show.change.is_some() || show.state.playing || show.state.trigger_playing() {
            return false;
        }
        let stay = show.state.advance_after(doc).unwrap_or(seconds);
        let (steps, step) = (show.timeline.steps(), show.state.step);
        let here = show.now() - show.reached;
        if step < steps {
            // Rounding must not cost the last picture of a slide.
            if here + 1e-6 < stay * (step + 1) as f64 / (steps + 1) as f64 {
                return false;
            }
        } else if here + 1e-6 < stay || self.playing.keeps_film(doc, show.state.slide) {
            return false;
        } else if (show.state)
            .visible_step(doc, show.state.slide, true, 1)
            .is_none()
        {
            return true;
        }
        show.drawn = None;
        let what = show.onward(doc);
        self.show_did(what) == Went::Over
    }

    /// How much of the time of its slide a film has done, 0 to 1.
    pub(super) fn film_part(&self, seconds: f64) -> f32 {
        let doc = &self.state().doc;
        self.show.as_ref().map_or(0.0, |s| {
            let stay = s.state.advance_after(doc).unwrap_or(seconds);
            (s.here() / stay.max(0.001)).clamp(0.0, 1.0) as f32
        })
    }

    /// The show at this moment, at `scale` pixels to the point.
    pub fn show_picture(&mut self, scale: f32) -> Option<Picture> {
        let slide = self.show_at()?;
        let hidden = self.hidden_clips(slide);
        let gifs = self.turned(slide);
        let doc = &self.s.active()?.doc;
        let show = self.show.as_mut()?;
        let now = show.now();
        let scale = f64::from(scale);
        if let Some(c) = &mut show.change {
            let t = ((now - c.start) / c.long).clamp(0.0, 1.0);
            if c.kind == "morph"
                && let Some(from) = c.from
            {
                return morph(doc, from, slide, t, scale).and_then(picture);
            }
            // Slides come as they stand before their first step, and go as
            // they were left.
            let still = |i: usize, step: usize| {
                let line = ShowState::timeline(doc, i);
                let hidden = unseen(doc, i);
                let stand = Stand {
                    step,
                    t: 0.0,
                    plays: Vec::new(),
                    stamps: Vec::new(),
                };
                let state = move |id: ShapeId| {
                    let mut s = stand.shape(&line, id);
                    s.visible &= !hidden.contains(&id);
                    s
                };
                render_slide(
                    doc,
                    i,
                    &RenderOpts {
                        state: Some(&state),
                        ..opts(doc, scale)
                    },
                )
            };
            let (from, back) = (c.from, c.back);
            let parted = uses_slide_parts(&c.kind, &c.option);
            let began = Instant::now();
            let new = c.drawn.is_none();
            let drawn = c.drawn.take().unwrap_or_else(|| {
                let old = from.map(|f| still(f, if back { 0 } else { usize::MAX }));
                let new = still(slide, show.state.step);
                if parted {
                    let parts = SlideParts::render(doc, from, slide, &opts(doc, scale));
                    return Drawn::Parted(old, new, parts);
                }
                Drawn::Whole(SlideParts {
                    old_back: old,
                    new_back: new,
                    ..SlideParts::default()
                })
            });
            // The clock stands still while the two slides are drawn, or half
            // of the change would be over before it is seen.
            if new {
                show.skipped -= began.elapsed().as_secs_f64();
            }
            let aspect = doc.slide_size.width / doc.slide_size.height.max(1.0);
            let made = match (&c.dive, &drawn) {
                (Some(dive), Drawn::Whole(p)) if p.old_back.is_some() => {
                    dive.mixed(p.old_back.as_ref()?, &p.new_back, t)
                }
                _ => drawn.mixed(&layers(c, t, aspect)),
            };
            c.drawn = Some(drawn);
            return picture(made);
        }
        let stand = show.stand(now);
        let line = &show.timeline;
        let still = doc.show.without_animation;
        let state = |id: ShapeId| {
            let mut s = if still {
                ShapeState::default()
            } else {
                stand.shape(line, id)
            };
            s.visible &= !hidden.contains(&id);
            s
        };
        picture(render_slide(
            doc,
            slide,
            &RenderOpts {
                state: Some(&state),
                gif_times: &gifs,
                ..opts(doc, scale)
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deckcraft_engine::model::anim::TRANSITIONS;

    fn picture_of(seed: u32) -> Image {
        let (width, height) = (61, 37);
        let pixels = (0..width * height)
            .flat_map(|i| {
                let v = (i / 7 * seed % 251) as u8;
                [v, v / 2, 255 - v, 255]
            })
            .collect();
        Image {
            width,
            height,
            pixels,
        }
    }

    /// Mixed in strips a change looks as when mixed whole.
    #[test]
    fn strips_leave_no_trace() {
        let (old, new) = (picture_of(13), picture_of(29));
        let parts = SlideParts {
            old_back: Some(picture_of(41)),
            old_content: Some(picture_of(53)),
            new_back: picture_of(67),
            new_content: picture_of(79),
        };
        for (kind, ..) in TRANSITIONS {
            for at in [0.2, 0.5, 0.8] {
                let layers = transition_frame(kind, "", at, 61.0 / 37.0);
                let parted = uses_slide_parts(kind, "");
                let drawn = if parted {
                    Drawn::Parted(Some(old.clone()), new.clone(), parts.clone())
                } else {
                    Drawn::Whole(SlideParts {
                        old_back: Some(old.clone()),
                        new_back: new.clone(),
                        ..SlideParts::default()
                    })
                };
                let whole =
                    composite_transition(Some(&old), &new, parted.then_some(&parts), &layers);
                let strips = drawn.mixed(&layers);
                assert_eq!(strips.pixels.len(), whole.pixels.len());
                // An edge that falls on the middle of a pixel may round to
                // the other side of it.
                let off = whole
                    .pixels
                    .chunks(4)
                    .zip(strips.pixels.chunks(4))
                    .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 2))
                    .count();
                assert!(off <= 4, "{kind} at {at}: {off} pixels");
            }
        }
    }
}
