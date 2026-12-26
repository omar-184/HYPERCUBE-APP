//! A slide show saved as a film: an MP4 file with H.264 pictures and AAC
//! sound, which phones, browsers and television sets play.
//!
//! The film is made by running the show itself on a copy of the
//! presentation, one picture after another, on a clock that goes on only
//! when a picture is done. So transitions, animations, sounds and films are
//! what the show has, however slow the computer is.

use std::collections::HashMap;
use std::io::{Seek, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use craft_audio::aac;
use craft_media::isobmff::{
    AvcConfig, Brand, Mp4Writer, SampleEntry, TrackConfig, WriteSample, WriterOptions,
};
use craft_video::h264;

use super::media::{Shot, SoundOut};
use super::*;
use crate::tools::{Ask, Kind};

/// Saves the show as a film; the app asks where to.
pub const VIDEO: &str = "file.video";

/// Pictures in a second.
const RATE: u32 = 30;
/// Samples of sound in a second, for each of two ears.
const SOUND: u32 = 48_000;
/// Samples that go with one picture.
const SAMPLES: usize = (SOUND / RATE) as usize;
/// The heights a film can have, as PowerPoint offers them.
pub const HEIGHTS: [u32; 4] = [1080, 720, 480, 2160];

/// What a film of the show is to be like.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Film {
    /// Its height in pixels; the width follows from the slides.
    pub height: u32,
    /// Seconds for each slide that has no time of its own.
    pub seconds: f32,
}

impl Default for Film {
    fn default() -> Self {
        Self {
            height: 1080,
            seconds: 5.0,
        }
    }
}

pub(super) fn tool() -> Tool {
    Tool {
        id: VIDEO,
        label: "Create a Video",
        tab: "Slide Show".into(),
        group: "Recording".into(),
        asks: vec![
            Ask {
                key: "height".into(),
                label: "Height in Pixels".into(),
                kind: Kind::Choice(HEIGHTS.map(|h| h.to_string()).to_vec()),
                hint: String::new(),
                needed: false,
            },
            Ask {
                key: "seconds".into(),
                label: "Seconds for Each Slide".into(),
                kind: Kind::Number,
                hint: "0.1 to 3600".into(),
                needed: false,
            },
        ],
    }
}

fn failed(e: impl std::fmt::Display) -> OfficeError {
    OfficeError(e.to_string())
}

type Fill = Box<dyn FnMut(&mut [f32], usize, u32) + Send>;

/// A loudspeaker that is asked for its sound, piece by piece.
#[derive(Clone, Default)]
struct Tap(Arc<Mutex<Option<Fill>>>);

impl SoundOut for Tap {
    fn start(&mut self, fill: Fill) -> std::result::Result<(), String> {
        *self.0.lock().map_err(|e| e.to_string())? = Some(fill);
        Ok(())
    }

    fn stop(&mut self) {
        if let Ok(mut held) = self.0.lock() {
            *held = None;
        }
    }
}

impl Tap {
    /// The sound of one picture: left, right, left, right.
    fn hear(&self, into: &mut [f32]) {
        into.fill(0.0);
        if let Ok(mut held) = self.0.lock()
            && let Some(fill) = held.as_mut()
        {
            fill(into, 2, SOUND);
        }
    }
}

/// The three planes of a picture as films hold it: every dot's brightness,
/// and the colour of every four.
struct Planes {
    wide: usize,
    y: Vec<u8>,
    u: Vec<u8>,
    v: Vec<u8>,
}

impl Planes {
    fn new(wide: usize, high: usize) -> Self {
        Self {
            wide,
            y: vec![16; wide * high],
            u: vec![128; wide * high / 4],
            v: vec![128; wide * high / 4],
        }
    }

    /// Takes over a picture (BT.709, limited range). One that is a dot
    /// larger or smaller loses or repeats its edge.
    fn take(&mut self, p: &Picture) {
        let (pw, ph) = (p.width as usize, p.height as usize);
        let dot = |x: usize, y: usize| {
            let at = (y.min(ph - 1) * pw + x.min(pw - 1)) * 4;
            let c = &p.rgba[at..at + 3];
            [i32::from(c[0]), i32::from(c[1]), i32::from(c[2])]
        };
        // Parts of 65536.
        for (row, line) in self.y.chunks_exact_mut(self.wide).enumerate() {
            for (x, out) in line.iter_mut().enumerate() {
                let [r, g, b] = dot(x, row);
                *out = (((11966 * r + 40254 * g + 4064 * b + 32768) >> 16) + 16) as u8;
            }
        }
        let half = self.wide / 2;
        let colours = (self.u.chunks_exact_mut(half)).zip(self.v.chunks_exact_mut(half));
        for (row, (us, vs)) in colours.enumerate() {
            for (x, (u, v)) in us.iter_mut().zip(vs).enumerate() {
                let [mut r, mut g, mut b] = [0; 3];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let c = dot(x * 2 + dx, row * 2 + dy);
                    (r, g, b) = (r + c[0], g + c[1], b + c[2]);
                }
                *u = (((-6596 * r - 22189 * g + 28784 * b + 131_072) >> 18) + 128) as u8;
                *v = (((28784 * r - 26145 * g - 2639 * b + 131_072) >> 18) + 128) as u8;
            }
        }
    }

    fn frame(&self) -> h264::YuvFrame<'_> {
        h264::YuvFrame {
            y: &self.y,
            u: &self.u,
            v: &self.v,
            y_stride: self.wide,
            uv_stride: self.wide / 2,
        }
    }
}

/// Lays the picture of a film on that of its slide, `scale` pixels to the
/// point, turned as the film is.
fn lay(on: &mut Picture, shot: &Shot, film: &Picture, scale: f32) {
    let [left, top, w, h] = shot.rect.map(|v| v * scale);
    if w < 1.0 || h < 1.0 || film.width == 0 || film.height == 0 {
        return;
    }
    let (cx, cy) = (left + w / 2.0, top + h / 2.0);
    let (sin, cos) = (-shot.turn).to_radians().sin_cos();
    // The box around the turned film.
    let reach_x = (w * cos.abs() + h * sin.abs()) / 2.0;
    let reach_y = (w * sin.abs() + h * cos.abs()) / 2.0;
    let range = |c: f32, r: f32, most: u32| {
        (c - r).floor().max(0.0) as usize..((c + r).ceil().max(0.0) as usize).min(most as usize)
    };
    let (fw, fh) = (film.width as usize, film.height as usize);
    let across = on.width as usize;
    for y in range(cy, reach_y, on.height) {
        for x in range(cx, reach_x, on.width) {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let px = (dx * cos - dy * sin) / w + 0.5;
            let py = (dx * sin + dy * cos) / h + 0.5;
            if !(0.0..1.0).contains(&px) || !(0.0..1.0).contains(&py) {
                continue;
            }
            // Between the four nearest dots.
            let (fx, fy) = (
                (px * fw as f32 - 0.5).max(0.0),
                (py * fh as f32 - 0.5).max(0.0),
            );
            let (x0, y0) = (fx as usize, fy as usize);
            let (x1, y1) = ((x0 + 1).min(fw - 1), (y0 + 1).min(fh - 1));
            let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
            let at = (y * across + x) * 4;
            for c in 0..3 {
                let dot = |x: usize, y: usize| f32::from(film.rgba[(y * fw + x) * 4 + c]);
                let upper = dot(x0, y0) * (1.0 - tx) + dot(x1, y0) * tx;
                let lower = dot(x0, y1) * (1.0 - tx) + dot(x1, y1) * tx;
                on.rgba[at + c] = (upper * (1.0 - ty) + lower * ty + 0.5) as u8;
            }
        }
    }
}

/// The file being written.
struct Reel<W: Write + Seek> {
    file: Mp4Writer<W>,
    pictures: h264::Encoder,
    sound: Option<(usize, aac::Encoder)>,
}

impl<W: Write + Seek> Reel<W> {
    fn new(out: W, wide: usize, high: usize, sound: bool) -> Result<Self> {
        let mut how = h264::EncoderConfig::new(wide as u32, high as u32, RATE, 1);
        how.rate = h264::RateControl::Crf(16.0);
        // Pictures leave in the order they came, and a player can jump to
        // any five seconds.
        how.bframes = 0;
        how.keyint = 5 * RATE;
        how.format = h264::PacketFormat::LengthPrefixed;
        how.aud = false;
        how.writer = "Hypercube".into();
        let pictures = h264::Encoder::new(how).map_err(failed)?;
        let mut options = WriterOptions::new(Brand::Mp4);
        options.movie_timescale = SOUND;
        let mut file = Mp4Writer::new(out, options).map_err(failed)?;
        let entry = SampleEntry::avc(
            AvcConfig::parse(&pictures.avcc()).map_err(failed)?,
            wide as u16,
            high as u16,
        );
        file.add_track(TrackConfig::new(entry, RATE))
            .map_err(failed)?;
        let sound = if sound {
            let voice = aac::Encoder::new(aac::EncoderConfig::cbr(SOUND, 2, 160_000));
            let voice = voice.map_err(failed)?;
            let entry = SampleEntry::aac(voice.audio_specific_config(), 2, SOUND);
            let mut track = TrackConfig::new(entry, SOUND);
            track.media_start = Some(i64::from(voice.priming_samples()));
            track.roll_distance = Some(-1);
            Some((file.add_track(track).map_err(failed)?, voice))
        } else {
            None
        };
        Ok(Self {
            file,
            pictures,
            sound,
        })
    }

    fn put(&mut self, packets: &[h264::Packet]) -> Result<()> {
        for p in packets {
            let sample = WriteSample {
                data: &p.data,
                duration: 1,
                composition_offset: 0,
                is_sync: p.keyframe,
            };
            self.file.write_sample(0, sample).map_err(failed)?;
        }
        Ok(())
    }

    fn put_sound(&mut self, packets: &[Vec<u8>]) -> Result<()> {
        let Some((track, _)) = &self.sound else {
            return Ok(());
        };
        for data in packets {
            let sample = WriteSample {
                data,
                duration: 1024,
                composition_offset: 0,
                is_sync: true,
            };
            self.file.write_sample(*track, sample).map_err(failed)?;
        }
        Ok(())
    }

    fn add(&mut self, picture: &Planes, at: u64, heard: &[f32]) -> Result<()> {
        let made = self.pictures.encode(&picture.frame(), at as i64);
        self.put(&made.map_err(failed)?)?;
        if let Some((_, voice)) = &mut self.sound {
            let ear = |n: usize| -> Vec<f32> { heard.iter().skip(n).step_by(2).copied().collect() };
            let packets = voice.encode(&[&ear(0), &ear(1)]);
            self.put_sound(&packets)?;
        }
        Ok(())
    }

    fn end(mut self) -> Result<W> {
        let last = self.pictures.flush();
        self.put(&last)?;
        if let Some((_, voice)) = &mut self.sound {
            let last = voice.flush();
            self.put_sound(&last)?;
        }
        self.file.finish().map_err(failed)
    }
}

/// What happens to a film while it is made.
pub type Progress<'a> = &'a mut dyn FnMut(f32) -> bool;

impl Deck {
    /// Whether anything in the show can be heard.
    fn sounds(&self) -> bool {
        let doc = &self.state().doc;
        (0..doc.slides.len()).any(|i| {
            let change = doc.slides[i].transition.as_ref();
            change.is_some_and(|t| t.sound.is_some())
                || media::on_slide(doc, i)
                    .iter()
                    .any(|(s, _)| matches!(s.kind, ShapeKind::Media(_)))
        })
    }

    /// Makes the show into an MP4 film. `told` hears how much of it is done
    /// (0 to 1) and stops it by saying false; the result is then `None`.
    pub fn film<W: Write + Seek>(&self, how: Film, out: W, told: Progress) -> Result<Option<W>> {
        // The show runs on a copy: the clock and the sound are the film's.
        let mut d = Self::open("film.pptx", &self.to_pptx()?)?;
        d.run_film(how, out, told)
    }

    fn run_film<W: Write + Seek>(
        &mut self,
        how: Film,
        out: W,
        told: Progress,
    ) -> Result<Option<W>> {
        let order = self.show_order();
        let Some(first) = order.first() else {
            return Err(OfficeError("There is no slide to show".into()));
        };
        let (w, h) = self.size();
        let high = (how.height.clamp(64, 2160) / 2 * 2) as usize;
        let scale = high as f32 / h;
        // Slides made for a banner or a roll would be too wide to play.
        let wide = ((w * scale / 2.0).round() as usize * 2).clamp(64, 8192);
        let tap = Tap::default();
        let mut reel = Reel::new(out, wide, high, self.sounds())?;
        self.set_sound(Some(Box::new(tap.clone())));
        self.playing.film = Some(0.0);
        if !self.show_start(*first) {
            return Err(OfficeError("There is no slide to show".into()));
        }
        let seconds = f64::from(how.seconds.clamp(0.1, 3600.0));
        let mut planes = Planes::new(wide, high);
        let mut slide = None;
        let mut films: HashMap<u32, Picture> = HashMap::new();
        let mut heard = vec![0.0; SAMPLES * 2];
        let (mut passed, mut at) = (0, *first);
        for n in 0u64.. {
            let now = n as f64 / f64::from(RATE);
            self.playing.film = Some(now);
            if let Some(show) = &mut self.show {
                show.film = Some(now);
            }
            let beat = self.show_tick();
            if beat.over || self.film_goes_on(seconds) {
                break;
            }
            let here = self.show_at().unwrap_or(at);
            if here != at {
                (at, passed) = (here, passed + 1);
                films.clear();
            }
            let done = (passed as f32 + self.film_part(seconds)) / order.len() as f32;
            if n % u64::from(RATE / 3) == 0 && !told(done.min(1.0)) {
                self.show_end();
                return Ok(None);
            }
            // What was only just started is read before it is due.
            let since = Instant::now();
            while self.playing.is_reading() && since.elapsed() < Duration::from_secs(60) {
                std::thread::sleep(Duration::from_millis(2));
            }
            let shots = self.shots();
            let mut fresh = beat.draw || beat.moving || slide.is_none() || self.show_changes();
            if fresh {
                slide = self.show_picture(scale);
            }
            for shot in &shots {
                if let Some(p) = &shot.fresh {
                    films.insert(shot.id, p.clone());
                    fresh = true;
                }
            }
            if let Some(slide) = slide.as_ref().filter(|_| fresh) {
                if shots.is_empty() || self.show_changes() {
                    planes.take(slide);
                } else {
                    let mut whole = slide.clone();
                    for shot in &shots {
                        if let Some(film) = films.get(&shot.id) {
                            lay(&mut whole, shot, film, scale);
                        }
                    }
                    planes.take(&whole);
                }
            }
            tap.hear(&mut heard);
            reel.add(&planes, n, &heard)?;
        }
        self.show_end();
        told(1.0);
        reel.end().map(Some)
    }

    /// Makes the show into a film in a file, which is there only when it is
    /// whole. False when it was stopped.
    pub fn film_to(&self, how: Film, path: &Path, told: Progress) -> Result<bool> {
        let mut part = path.as_os_str().to_owned();
        part.push(".part");
        let part = Path::new(&part);
        let made = (|| {
            let file = std::fs::File::create(part).map_err(failed)?;
            let done = self.film(how, std::io::BufWriter::new(file), told)?;
            let Some(mut file) = done else {
                return Ok(false);
            };
            file.flush().map_err(failed)?;
            drop(file);
            std::fs::rename(part, path).map_err(failed)?;
            Ok(true)
        })();
        if !matches!(made, Ok(true)) {
            let _ = std::fs::remove_file(part);
        }
        made
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_film_is_laid_turned_to_the_right() {
        // Red on the left, blue on the right.
        let film = Picture {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 0, 255, 255],
        };
        let laid = |turn: f32| {
            let mut on = Picture {
                width: 100,
                height: 100,
                rgba: vec![255; 40_000],
            };
            let shot = Shot {
                id: 1,
                rect: [10.0, 20.0, 30.0, 10.0],
                turn,
                fresh: None,
            };
            lay(&mut on, &shot, &film, 2.0);
            move |x: usize, y: usize| {
                let at = (y * 100 + x) * 4;
                [on.rgba[at], on.rgba[at + 1], on.rgba[at + 2]]
            }
        };
        let (red, blue, white) = ([255, 0, 0], [0, 0, 255], [255; 3]);
        let plain = laid(0.0);
        assert_eq!((plain(22, 50), plain(78, 50)), (red, blue));
        assert_eq!((plain(50, 38), plain(50, 62)), (white, white));
        // A quarter turn to the right brings the left end to the top.
        let turned = laid(90.0);
        assert_eq!((turned(50, 22), turned(50, 78)), (red, blue));
        assert_eq!(turned(22, 50), white);
    }
}
