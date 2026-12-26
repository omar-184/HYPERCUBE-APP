//! Recording a show: the voice of the person who presents and the time of
//! each slide are put on the slides, so that the show runs by itself with
//! both. A voice is a sound on its slide that starts with it and is not
//! seen in the show, as PowerPoint keeps it.

use deckcraft_engine::model::{Shape, ShapeKind, walk};

use super::*;
use crate::tools::{Ask, Kind};

/// Records the show, which only the app can do.
pub const RECORD: &str = "show.record";
const FROM_FILE: &str = "show.narrationFromFile";
const CLEAR: &str = "show.clearNarration";

/// What the name of every recorded voice begins with; the files of other
/// programs keep it too.
const NAME: &str = "Narration ";
/// Samples of a voice in a second, at most: enough for speech, and half
/// of what most microphones give.
const RATE: u32 = 24_000;

/// Whether the tool is one of these that work without the app.
pub(super) fn is_tool(id: &str) -> bool {
    id == FROM_FILE || id == CLEAR
}

pub(super) fn tools() -> impl Iterator<Item = Tool> {
    let tool = |id, label, asks| Tool {
        id,
        label,
        tab: "Slide Show".into(),
        group: "Recording".into(),
        asks,
    };
    let ask = |key: &str, label: &str, kind, needed| Ask {
        key: key.into(),
        label: label.into(),
        kind,
        hint: String::new(),
        needed,
    };
    [
        tool(RECORD, "Record Slide Show", Vec::new()),
        tool(
            FROM_FILE,
            "Narration from a File",
            vec![
                ask("path", "File", Kind::File, true),
                ask("slide", "Slide", Kind::Place, false),
            ],
        ),
        tool(
            CLEAR,
            "Clear Narration",
            vec![ask("slide", "Slide", Kind::Place, false)],
        ),
    ]
    .into_iter()
}

/// What was heard while a slide was on.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Voice {
    /// Samples in a second.
    pub rate: u32,
    /// One ear is enough for a voice.
    pub samples: Vec<i16>,
}

impl Voice {
    /// Whether there is nothing in it: a microphone that is switched off
    /// or not allowed often gives silence instead of an error.
    pub fn is_silent(&self) -> bool {
        self.samples.iter().all(|s| s.unsigned_abs() < 8)
    }

    /// The same with no more samples than a voice needs.
    pub fn lean(&self) -> Self {
        // As many samples as make one; the mean of them.
        let few = self.rate.div_ceil(RATE).max(1);
        let rate = self.rate / few;
        let samples: Vec<i16> = (self.samples.chunks(few as usize))
            .map(|c| (c.iter().map(|s| i32::from(*s)).sum::<i32>() / c.len() as i32) as i16)
            .collect();
        Self { rate, samples }
    }

    /// As a WAV file, which every PowerPoint plays.
    pub fn to_wav(&self) -> Vec<u8> {
        let Self { rate, samples } = self.lean();
        let size = samples.len() as u32 * 2;
        let mut out = Vec::with_capacity(44 + size as usize);
        out.extend(b"RIFF");
        out.extend((36 + size).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        // Plain samples, one ear.
        out.extend(1u16.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(rate.to_le_bytes());
        out.extend((rate * 2).to_le_bytes());
        out.extend(2u16.to_le_bytes());
        out.extend(16u16.to_le_bytes());
        out.extend(b"data");
        out.extend(size.to_le_bytes());
        out.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
        out
    }
}

/// Whether a shape is the voice recorded for its slide.
pub(super) fn is_voice(shape: &Shape) -> bool {
    matches!(&shape.kind, ShapeKind::Media(m) if !m.video && m.autoplay)
        && shape.descr.starts_with(NAME)
}

fn voices(doc: &Presentation, slide: usize) -> Vec<u32> {
    let mut found = Vec::new();
    if let Some(slide) = doc.slides.get(slide) {
        walk(&slide.shapes, &mut |shape, _| {
            if is_voice(shape) {
                found.push(shape.id.0);
            }
        });
    }
    found
}

impl Deck {
    /// Whether the next show is one to record: what was recorded before is
    /// not heard in it, and slides wait for the person.
    pub fn will_record(&mut self, yes: bool) {
        self.recording = yes;
    }

    /// The slides that have a recorded voice.
    pub fn narrated(&self) -> Vec<usize> {
        let doc = &self.state().doc;
        (0..doc.slides.len())
            .filter(|i| !voices(doc, *i).is_empty())
            .collect()
    }

    /// Puts what was recorded on its slides, in place of what was recorded
    /// for them before, as one step to undo: the seconds spent on each, and
    /// the voice where there is one.
    pub fn keep_recording(
        &mut self,
        spent: &[(usize, f32)],
        heard: &[(usize, Voice)],
    ) -> Result<()> {
        let at = self.current();
        let done = self.in_one("Record Slide Show", |d| {
            for (slide, _) in spent {
                d.drop_voices(*slide)?;
            }
            for (slide, voice) in heard {
                if !voice.is_silent() {
                    d.lay_voice(*slide, "wav", &voice.to_wav())?;
                }
            }
            d.keep_timings(spent)
        });
        self.go_to(at);
        done
    }

    fn drop_voices(&mut self, slide: usize) -> Result<bool> {
        let all = voices(&self.state().doc, slide);
        if all.is_empty() {
            return Ok(false);
        }
        self.go_to(slide);
        self.run("edit.delete", json!({ "ids": all }))?;
        Ok(true)
    }

    /// Returns how long the sound is, in milliseconds; 0 if that is not
    /// known.
    fn lay_voice(&mut self, slide: usize, kind: &str, sound: &[u8]) -> Result<u64> {
        self.go_to(slide);
        let (w, h) = self.size();
        let made = self.run(
            "insert.audio",
            json!({
                "name": format!("{NAME}{}.{kind}", slide + 1),
                "data": base64(sound),
                // Out of the way of the text, in the lower corner.
                "rect": [w - 60.0, h - 60.0, 48.0, 48.0],
            }),
        )?;
        let set = json!({ "ids": [made["id"]], "autoplay": true, "hide": true });
        self.run("media.options", set)?;
        Ok(made["durationMs"].as_u64().unwrap_or(0))
    }

    pub(super) fn use_narration(&mut self, id: &str, given: &[(String, String)]) -> Result<String> {
        let told = |key: &str| {
            let found = given.iter().find(|(k, v)| k == key && !v.trim().is_empty());
            found.map(|(_, v)| v.trim())
        };
        let count = self.count();
        let slide = match told("slide") {
            None => None,
            Some(n) => match n.parse::<usize>() {
                Ok(n) if (1..=count).contains(&n) => Some(n - 1),
                _ => return Err(OfficeError(format!("{n}: no such slide"))),
            },
        };
        let at = self.current();
        let done = if id == CLEAR {
            let which = slide.map_or(0..count, |s| s..s + 1);
            let mut some = false;
            let done = self.in_one("Clear Narration", |d| {
                for slide in which {
                    some |= d.drop_voices(slide)?;
                }
                Ok(())
            });
            if done.is_ok() && !some {
                Err(OfficeError("There is no recorded voice".into()))
            } else {
                done
            }
        } else {
            let path = told("path").unwrap_or_default();
            let sound = std::fs::read(path).map_err(|e| OfficeError(format!("{path}: {e}")))?;
            let kind = std::path::Path::new(path).extension().unwrap_or_default();
            let kind = kind.to_string_lossy().to_lowercase();
            let slide = slide.unwrap_or(at);
            self.in_one("Narration", |d| {
                d.drop_voices(slide)?;
                let ms = d.lay_voice(slide, &kind, &sound)?;
                if ms > 0 {
                    d.keep_timings(&[(slide, ms as f32 / 1000.0)])?;
                }
                Ok(())
            })
        };
        self.go_to(at);
        done.map(|()| String::new())
    }
}
