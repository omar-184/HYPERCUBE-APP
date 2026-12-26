//! Sound, film and moving pictures on the slides: what is playing, how far
//! it is, and the picture a film shows right now.
//!
//! Playing never changes the presentation. The clock is the sound device's
//! own where there is one ([`Deck::set_sound`]), else the time that passes.
//! The app calls [`Deck::tick`] while something plays.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use deckcraft_engine::cmd::arrange::child_to_parent;
use deckcraft_engine::geom::Xfrm;
use deckcraft_engine::media::{ClipParams, Frame, PlayState, Player, VideoFeed, VoiceSpec, probe};
use deckcraft_engine::model::{
    MediaClip, Presentation, Shape, ShapeId, ShapeKind, style::PictureFill,
};
use deckcraft_engine::render::gif_frame;
use deckcraft_engine::{MediaStatus, UiRequest};

use super::{Deck, record};
use crate::word::Picture;

/// Where sound goes: the app gives one that knows the computer's speakers.
pub use deckcraft_engine::media::AudioOut as SoundOut;

/// Films drawn at once; more play their sound only.
const MOST_FILMS: usize = 8;

/// How long a film of the show waits for one picture of a film in it.
const PATIENCE: Duration = Duration::from_secs(10);

/// A sound or a film on a slide.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// The shape that holds it.
    pub id: u32,
    /// The file's name inside the presentation.
    pub name: String,
    /// Where it is on the slide, in points: left, top, width, height.
    pub rect: [f32; 4],
    /// How far it is turned, in degrees to the right.
    pub turn: f32,
    /// Whether it has a picture.
    pub film: bool,
    /// Whether it plays now (or is about to, still being read).
    pub playing: bool,
    /// Whether it was started and has not been stopped.
    pub started: bool,
    /// How far it is and how long it is, in seconds. The length is 0 until
    /// it is known.
    pub position: f32,
    /// See `position`.
    pub length: f32,
    /// Why nothing is heard or seen, where the file cannot be read.
    pub error: Option<String>,
}

/// The picture a film shows, and where it goes on the slide.
#[derive(Clone)]
pub struct Shot {
    /// The shape that holds the film.
    pub id: u32,
    /// Where it goes, in points: left, top, width, height.
    pub rect: [f32; 4],
    /// How far it is turned, in degrees to the right.
    pub turn: f32,
    /// The picture, when it is another one than the last time it was
    /// asked for.
    pub fresh: Option<Picture>,
}

/// Something that was started.
struct Voice {
    clip: MediaClip,
    /// Started by the slide show.
    show: bool,
    feed: Option<VideoFeed>,
    /// Why it has no picture.
    unseen: Option<String>,
    frame: Option<Arc<Frame>>,
    /// Whether `frame` was not handed out yet.
    fresh: bool,
}

/// When a moving picture was first shown, and where it is held.
struct Turning {
    since: f64,
    held: Option<f64>,
}

/// What plays in a presentation. Shapes are known by their number on their
/// slide, so everything here belongs to one slide at a time, except a
/// sound that goes on across slides.
pub(super) struct Playing {
    player: Player,
    voices: HashMap<ShapeId, Voice>,
    turning: HashMap<ShapeId, Turning>,
    /// The slide it belongs to.
    slide: usize,
    /// Whether that is the slide of the show, not of the editor.
    show: bool,
    start: Instant,
    /// The time where no clock runs: see [`super::video`].
    pub(super) film: Option<f64>,
    lengths: HashMap<usize, (Arc<Vec<u8>>, f64)>,
}

impl Default for Playing {
    fn default() -> Self {
        Self {
            player: Player::new(None),
            voices: HashMap::new(),
            turning: HashMap::new(),
            slide: 0,
            show: false,
            start: Instant::now(),
            film: None,
            lengths: HashMap::new(),
        }
    }
}

fn key(id: ShapeId) -> u64 {
    u64::from(id.0)
}

fn rect(x: &Xfrm) -> [f32; 4] {
    [x.x as f32, x.y as f32, x.w as f32, x.h as f32]
}

/// The shapes of a slide, those in groups too, each with its place on the
/// slide.
fn placed<'a>(
    shapes: &'a [Shape],
    group: Option<(Xfrm, Xfrm)>,
    deep: usize,
    out: &mut Vec<(&'a Shape, Xfrm)>,
) {
    // A damaged file could nest without end.
    if deep > 32 {
        return;
    }
    for shape in shapes {
        let Some(own) = shape.xfrm else { continue };
        let x = match group {
            Some((outer, inner)) => child_to_parent(&outer, &inner, &own),
            None => own,
        };
        if let ShapeKind::Group { children, child } = &shape.kind {
            placed(children, Some((x, *child)), deep + 1, out);
        } else {
            out.push((shape, x));
        }
    }
}

pub(super) fn on_slide(doc: &Presentation, slide: usize) -> Vec<(&Shape, Xfrm)> {
    let mut out = Vec::new();
    if let Some(s) = doc.slides.get(slide) {
        placed(&s.shapes, None, 0, &mut out);
    }
    out
}

fn clip_on(doc: &Presentation, slide: usize, id: ShapeId) -> Option<MediaClip> {
    on_slide(doc, slide)
        .into_iter()
        .find_map(|(s, _)| match &s.kind {
            ShapeKind::Media(m) if s.id == id => Some(m.clone()),
            _ => None,
        })
}

/// Whether a shape is a sound or a film.
pub(super) fn is_clip(doc: &Presentation, slide: usize, id: ShapeId) -> bool {
    clip_on(doc, slide, id).is_some()
}

/// The number of the sound that a slide of the show comes with, which no
/// shape has.
const CHANGE: ShapeId = ShapeId(u32::MAX);

/// Whether a clip that plays goes on when the show reaches `slide`: it was
/// set to, and the slide holds no other clip under its number.
fn goes_on(clip: &MediaClip, doc: &Presentation, id: ShapeId, slide: usize) -> bool {
    clip.play_across_slides && clip_on(doc, slide, id).is_none_or(|other| other.media == clip.media)
}

impl Playing {
    fn now(&self) -> f64 {
        self.film
            .unwrap_or_else(|| self.start.elapsed().as_secs_f64())
    }

    fn state(&self, id: ShapeId) -> Option<PlayState> {
        self.player.status(key(id)).map(|s| s.state)
    }

    fn is_playing(&self, id: ShapeId) -> bool {
        matches!(
            self.state(id),
            Some(PlayState::Playing | PlayState::Loading)
        )
    }

    /// How long a file plays, in seconds; remembered, as it means reading
    /// the file.
    fn length(&mut self, bytes: &Arc<Vec<u8>>) -> f64 {
        let at = Arc::as_ptr(bytes) as usize;
        if let Some((_, known)) = self.lengths.get(&at) {
            return *known;
        }
        if self.lengths.len() >= 16 {
            self.lengths.clear();
        }
        let long = probe(bytes).map_or(0.0, |i| i.duration());
        self.lengths.insert(at, (bytes.clone(), long));
        long
    }

    fn feed(&self, id: ShapeId, bytes: &Arc<Vec<u8>>) -> std::result::Result<VideoFeed, String> {
        let busy = self
            .voices
            .iter()
            .filter(|(other, v)| **other != id && v.feed.is_some())
            .count();
        if busy >= MOST_FILMS {
            return Err("too many films play at once".into());
        }
        VideoFeed::new(bytes.clone()).map_err(|e| e.to_string())
    }

    fn play(
        &mut self,
        doc: &Presentation,
        id: ShapeId,
        clip: &MediaClip,
        from: Option<f64>,
        show: bool,
    ) {
        let Some(item) = doc.media(clip.media) else {
            return;
        };
        let bytes = item.data.clone();
        let duration = match clip.duration_ms {
            0 => self.length(&bytes),
            ms => f64::from(ms) / 1000.0,
        };
        let spec = VoiceSpec {
            clip: ClipParams::from_ms(
                clip.trim_start_ms,
                clip.trim_end_ms,
                clip.fade_in_ms,
                clip.fade_out_ms,
                clip.volume,
            ),
            looping: clip.loop_play,
            duration,
            audio: clip.volume > 0.0,
        };
        let before = self
            .voices
            .remove(&id)
            .filter(|v| v.clip.media == clip.media);
        let (mut feed, frame) = before.map_or((None, None), |v| (v.feed, v.frame));
        let mut unseen = None;
        if clip.video && feed.is_none() {
            match self.feed(id, &bytes) {
                Ok(f) => feed = Some(f),
                Err(e) => unseen = Some(e),
            }
        }
        self.player
            .play(key(id), Arc::as_ptr(&bytes) as u64, &bytes, spec, from);
        self.voices.insert(
            id,
            Voice {
                clip: clip.clone(),
                show,
                feed,
                unseen,
                fresh: frame.is_some(),
                frame,
            },
        );
    }

    /// Whether a sound of a slide plays that has an end, which the show
    /// waits for before it goes on by itself.
    pub(super) fn keeps_slide(&self, doc: &Presentation, slide: usize) -> bool {
        self.voices.iter().any(|(id, v)| {
            !v.clip.video
                && !v.clip.loop_play
                && !v.clip.play_across_slides
                && is_clip(doc, slide, *id)
                && self.player.status(key(*id)).is_some_and(|s| {
                    s.state == PlayState::Playing && s.error.is_none() && s.duration > 0.0
                })
        })
    }

    /// Whether a film of the show has to stay on a slide: a sound or film
    /// on it plays that has an end.
    pub(super) fn keeps_film(&self, doc: &Presentation, slide: usize) -> bool {
        self.voices.iter().any(|(id, v)| {
            !v.clip.loop_play
                && !v.clip.play_across_slides
                && is_clip(doc, slide, *id)
                && self.player.status(key(*id)).is_some_and(|s| {
                    s.state == PlayState::Playing && s.error.is_none() && s.duration > 0.0
                })
        })
    }

    /// Whether a sound that was started is still being read.
    pub(super) fn is_reading(&self) -> bool {
        (self.voices.keys()).any(|id| self.state(*id) == Some(PlayState::Loading))
    }

    fn stop(&mut self, id: ShapeId) {
        self.player.stop(key(id));
        self.voices.remove(&id);
    }

    fn stop_all(&mut self) {
        self.player.stop_all();
        self.voices.clear();
    }

    fn seek(&mut self, doc: &Presentation, id: ShapeId, clip: &MediaClip, to: f64, show: bool) {
        if !self.voices.contains_key(&id) {
            self.play(doc, id, clip, Some(to), show);
            self.player.pause(key(id));
        }
        self.player.seek(key(id), to);
    }

    /// How far into its play each moving picture on a slide is, which of
    /// its pictures that is, and the seconds until its next.
    fn turning(
        &self,
        doc: &Presentation,
        slide: usize,
        held: &dyn Fn(ShapeId) -> bool,
    ) -> Vec<(ShapeId, f64, usize, Option<f64>)> {
        let now = self.now();
        gifs(doc, slide)
            .into_iter()
            .filter_map(|(id, data, fill)| {
                let own = self.turning.get(&id).filter(|_| slide == self.slide);
                let t = own.map_or(0.0, |c| c.held.unwrap_or(now - c.since));
                let (frame, next) = gif_frame(data, &fill.adjust, t)?;
                Some((id, t, frame, (!held(id)).then_some(next)))
            })
            .collect()
    }
}

/// The moving pictures on a slide.
fn gifs(doc: &Presentation, slide: usize) -> Vec<(ShapeId, &Arc<Vec<u8>>, &PictureFill)> {
    on_slide(doc, slide)
        .into_iter()
        .filter_map(|(s, _)| match &s.kind {
            ShapeKind::Picture { fill } => {
                let item = doc.media(fill.media)?;
                item.data
                    .starts_with(b"GIF8")
                    .then_some((s.id, &item.data, fill))
            }
            _ => None,
        })
        .collect()
}

/// The part of a film's picture that is shown, as it is cropped.
fn cropped(f: &Frame, crop: [f64; 4]) -> Picture {
    let [l, t, r, b] = crop.map(|v| {
        if v.is_finite() {
            v.clamp(0.0, 0.99)
        } else {
            0.0
        }
    });
    let (w, h) = (f.width as usize, f.height as usize);
    let (x0, y0) = ((w as f64 * l) as usize, (h as f64 * t) as usize);
    let x1 = ((w as f64 * (1.0 - r)) as usize).clamp(x0 + 1, w.max(x0 + 1));
    let y1 = ((h as f64 * (1.0 - b)) as usize).clamp(y0 + 1, h.max(y0 + 1));
    let rgba = if (x0, y0, x1, y1) == (0, 0, w, h) {
        f.rgba.clone()
    } else {
        f.rgba
            .chunks_exact(w.max(1) * 4)
            .take(y1)
            .skip(y0)
            .flat_map(|row| &row[x0 * 4..x1 * 4])
            .copied()
            .collect()
    };
    Picture {
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
        rgba,
    }
}

/// Where a picture goes in its box: whole, with nothing pulled out of
/// shape, unless it is cropped to fill the box.
fn fitted(x: &Xfrm, size: (u32, u32), fill: bool) -> [f32; 4] {
    let [left, top, w, h] = rect(x);
    if fill || size.0 == 0 || size.1 == 0 {
        return [left, top, w, h];
    }
    let k = (w / size.0 as f32).min(h / size.1 as f32);
    let (fw, fh) = (size.0 as f32 * k, size.1 as f32 * k);
    [left + (w - fw) / 2.0, top + (h - fh) / 2.0, fw, fh]
}

impl Deck {
    /// Sends the sound somewhere, in place of nowhere.
    pub fn set_sound(&mut self, out: Option<Box<dyn SoundOut>>) {
        self.playing.stop_all();
        self.playing.player = Player::new(out);
    }

    /// The sounds and films on a slide, from back to front.
    pub fn clips(&self, slide: usize) -> Vec<Clip> {
        let doc = &self.state().doc;
        let here = slide == self.playing.slide;
        on_slide(doc, slide)
            .into_iter()
            .filter_map(|(shape, x)| {
                let ShapeKind::Media(m) = &shape.kind else {
                    return None;
                };
                let now = self
                    .playing
                    .player
                    .status(key(shape.id))
                    .filter(|_| here && self.playing.voices.contains_key(&shape.id));
                let known = f64::from(m.duration_ms) / 1000.0;
                Some(Clip {
                    id: shape.id.0,
                    name: doc.media(m.media).map_or(String::new(), |i| i.name.clone()),
                    rect: rect(&x),
                    turn: x.rot as f32,
                    film: m.video,
                    playing: now.is_some() && self.playing.is_playing(shape.id),
                    started: now.is_some(),
                    position: now
                        .as_ref()
                        .map_or(f64::from(m.trim_start_ms) / 1000.0, |s| s.position)
                        as f32,
                    length: now
                        .as_ref()
                        .map_or(known, |s| if s.duration > 0.0 { s.duration } else { known })
                        as f32,
                    error: now.and_then(|s| {
                        let v = self.playing.voices.get(&shape.id)?;
                        s.error.or_else(|| v.unseen.clone())
                    }),
                })
            })
            .collect()
    }

    /// The bytes of a sound or film on a slide, as they are in the file.
    pub fn clip_file(&self, slide: usize, id: u32) -> Option<Vec<u8>> {
        let doc = &self.state().doc;
        let clip = clip_on(doc, slide, ShapeId(id))?;
        Some(doc.media(clip.media)?.data.to_vec())
    }

    /// Plays a sound or film, holds it, plays on, stops it, or goes to a
    /// place in it: `play`, `pause`, `toggle`, `stop` or `seek`, with the
    /// place in seconds for `play` and `seek`.
    pub fn play(&mut self, what: &str, id: u32, at: Option<f32>) {
        let show = self.playing.show;
        let slide = self.playing.slide;
        let id = ShapeId(id);
        let at = at.map(f64::from);
        let doc = &self.s.active().expect("a deck has its document").doc;
        let Some(clip) = clip_on(doc, slide, id) else {
            return;
        };
        let p = &mut self.playing;
        match what {
            "play" => p.play(doc, id, &clip, at, show),
            "pause" => p.player.pause(key(id)),
            "toggle" if p.is_playing(id) => p.player.pause(key(id)),
            "toggle" => p.play(doc, id, &clip, None, show),
            "stop" => p.stop(id),
            "seek" => p.seek(doc, id, &clip, at.unwrap_or(0.0), show),
            _ => {}
        }
    }

    /// Whether a clip plays.
    pub(super) fn plays(&self, id: ShapeId) -> bool {
        self.playing.is_playing(id)
    }

    /// Plays the sound that a slide of the show comes with, in place of
    /// the last one, or only stops that.
    pub(super) fn play_change(&mut self, clip: Option<MediaClip>) {
        let doc = &self.s.active().expect("a deck has its document").doc;
        self.playing.stop(CHANGE);
        if let Some(clip) = clip {
            self.playing.play(doc, CHANGE, &clip, None, true);
        }
    }

    /// Stops all that plays, and ends the slide show's say in it.
    pub fn silence(&mut self) {
        self.playing.stop_all();
        self.playing.show = false;
        self.playing_here();
    }

    /// The slide in view while editing: what plays on another one stops.
    pub(super) fn playing_here(&mut self) {
        let slide = self.current();
        if !self.playing.show && self.playing.slide != slide {
            self.playing.stop_all();
            self.playing.turning.clear();
            self.playing.slide = slide;
        }
    }

    /// The slide show reaches a slide: what played on the one before stops,
    /// unless it goes on across slides, and what starts by itself starts.
    pub(super) fn show_reaches(&mut self, slide: usize) {
        let doc = &self.s.active().expect("a deck has its document").doc;
        let recording = self.recording;
        let p = &mut self.playing;
        let gone: Vec<ShapeId> = p
            .voices
            .iter()
            .filter(|(id, v)| !v.show || !goes_on(&v.clip, doc, **id, slide))
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            p.stop(id);
        }
        p.slide = slide;
        p.show = true;
        p.turning.clear();
        for (shape, _) in on_slide(doc, slide) {
            if let ShapeKind::Media(m) = &shape.kind
                && m.autoplay
                // The voice that was recorded before would be recorded too.
                && !(recording && record::is_voice(shape))
                && !p.voices.contains_key(&shape.id)
            {
                p.play(doc, shape.id, m, None, true);
            }
        }
    }

    /// The clips that the show leaves off the slide for now: those set to
    /// be hidden while they do not play.
    pub(super) fn hidden_clips(&self, slide: usize) -> Vec<ShapeId> {
        on_slide(&self.state().doc, slide)
            .into_iter()
            .filter(|(s, _)| {
                matches!(&s.kind, ShapeKind::Media(m)
                    if m.hidden_during_show(self.playing.is_playing(s.id)))
            })
            .map(|(s, _)| s.id)
            .collect()
    }

    /// Lets the clocks run on. Returns whether anything plays.
    pub fn tick(&mut self) -> bool {
        let doc = &self.s.active().expect("a deck has its document").doc;
        let p = &mut self.playing;
        let now = p.now();
        p.player.tick(now);
        let slide = p.slide;
        let gone: Vec<ShapeId> = p
            .voices
            .iter()
            .filter(|(id, v)| {
                // Played to its end and set to go back to its first
                // picture, or taken off the slide.
                (v.clip.rewind && p.state(**id) == Some(PlayState::Ended))
                    || (!(v.show && v.clip.play_across_slides)
                        && clip_on(doc, slide, **id).is_none_or(|c| c.media != v.clip.media))
            })
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            p.stop(id);
        }
        for (id, v) in &mut p.voices {
            let Some(status) = p.player.status(key(*id)) else {
                continue;
            };
            if let Some(f) = v.feed.as_mut().and_then(|f| match p.film {
                // No picture may be missed for want of time.
                Some(_) => f.frame_at_blocking(status.position, PATIENCE),
                None => f.frame_at(status.position),
            }) && v.frame.as_ref().is_none_or(|old| !Arc::ptr_eq(old, &f))
            {
                v.frame = Some(f);
                v.fresh = true;
            }
        }
        // The engine's own tools ask where a film stands (Poster Frame).
        self.s.media_status = p
            .voices
            .keys()
            .filter_map(|id| {
                let s = p.player.status(key(*id))?;
                let ms = |v: f64| (v.max(0.0) * 1000.0).round() as u64;
                Some((
                    *id,
                    MediaStatus {
                        state: s.state.name().into(),
                        position_ms: ms(s.position),
                        duration_ms: ms(s.duration),
                        error: s.error,
                    },
                ))
            })
            .collect();
        p.voices.keys().any(|id| p.is_playing(*id))
    }

    /// The pictures of the films that were started, to lay over the slide.
    /// None while slides change: the film is in the picture of its slide,
    /// which moves.
    pub fn shots(&mut self) -> Vec<Shot> {
        if self.show_changes() {
            return Vec::new();
        }
        let doc = &self.s.active().expect("a deck has its document").doc;
        let size = (doc.slide_size.width, doc.slide_size.height);
        let p = &mut self.playing;
        let mut out = Vec::new();
        for (shape, x) in on_slide(doc, p.slide) {
            let Some(v) = p.voices.get_mut(&shape.id) else {
                continue;
            };
            let Some(f) = v.frame.as_ref().filter(|_| v.clip.video) else {
                continue;
            };
            let whole = v.show && v.clip.full_screen;
            let x = if whole {
                Xfrm {
                    x: 0.0,
                    y: 0.0,
                    w: size.0,
                    h: size.1,
                    rot: 0.0,
                    ..x
                }
            } else {
                x
            };
            let crop = v.clip.crop.iter().any(|c| *c > 0.0);
            out.push(Shot {
                id: shape.id.0,
                rect: fitted(&x, (f.width, f.height), crop && !whole),
                turn: x.rot as f32,
                fresh: std::mem::take(&mut v.fresh).then(|| cropped(f, v.clip.crop)),
            });
        }
        out
    }

    /// Hands every film's picture out again: the view was made anew.
    pub fn shots_again(&mut self) {
        for v in self.playing.voices.values_mut() {
            v.fresh = v.frame.is_some();
        }
    }

    /// Starts the clocks of the moving pictures on the slide in view, and
    /// holds or lets go those that were told to. Returns which picture each
    /// shows, to know when the slide has to be drawn again, and in how many
    /// seconds that is; none when nothing moves.
    pub fn moving(&mut self) -> (Vec<usize>, Option<f32>) {
        let doc = &self.s.active().expect("a deck has its document").doc;
        let paused = &self.s.gif_paused;
        let p = &mut self.playing;
        let now = p.now();
        for (id, ..) in gifs(doc, p.slide) {
            let c = p.turning.entry(id).or_insert(Turning {
                since: now,
                held: None,
            });
            if paused.contains(&id) {
                c.held.get_or_insert(now - c.since);
            } else if let Some(t) = c.held.take() {
                c.since = now - t;
            }
        }
        let all = p.turning(doc, p.slide, &|id| paused.contains(&id));
        let next = all.iter().filter_map(|g| g.3).reduce(f64::min);
        (
            all.iter().map(|g| g.2).collect(),
            next.map(|n| n.clamp(0.02, 10.0) as f32),
        )
    }

    /// How far each moving picture on a slide is, for drawing it.
    pub(super) fn turned(&self, slide: usize) -> Vec<(ShapeId, f64)> {
        self.playing
            .turning(&self.state().doc, slide, &|_| false)
            .into_iter()
            .map(|g| (g.0, g.1))
            .collect()
    }

    /// Does what the engine's playing commands asked for.
    pub(super) fn asked_to_play(&mut self) {
        let asked = std::mem::take(&mut self.s.ui_requests);
        self.playing_here();
        for ask in asked {
            if let UiRequest::Media {
                action, shape, ms, ..
            } = ask
            {
                self.play(&action, shape.0, ms.map(|v| v as f32 / 1000.0));
            }
        }
    }
}
