//! What moves by itself in a presentation: films, moving pictures and the
//! play button under a clip while editing, and everything in the slide
//! show. One timer asks for the next picture when it is due, and rests when
//! nothing moves.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use hc_office::deck::{Beat, Clip, Shot};
use hc_ui::Language;
use slint::{ComponentHandle, Image, Model, ModelRc, Timer, TimerMode, VecModel};

use super::{image, language, say, with_state};
use crate::ui::{AppWindow, DeckBridge, DeckFilm, ShowBridge};

/// The longest side of a picture while something moves in the show, to
/// begin with.
const COARSE: f32 = 1280.0;

thread_local! {
    static CLOCK: Timer = Timer::default();
    /// The films over the slide, and the shapes they belong to.
    static FILMS: (Rc<VecModel<DeckFilm>>, RefCell<Vec<u32>>) = Default::default();
}

/// Runs the clocks on to this moment, shows what changed, and comes back
/// when the next change is due.
pub fn beat(ui: &AppWindow) {
    let bridge = ui.global::<DeckBridge>();
    let began = Instant::now();
    let next = if bridge.get_showing() {
        show(ui)
    } else {
        edit(ui)
    };
    let took = began.elapsed().as_secs_f32();
    let Some(next) = next else {
        CLOCK.with(Timer::stop);
        return;
    };
    let w = ui.as_weak();
    // However long a picture takes, the app still answers in between.
    let wait = Duration::from_secs_f32((next - took).max(took * 0.25).max(0.004));
    CLOCK.with(|t| {
        t.start(TimerMode::SingleShot, wait, move || {
            if let Some(ui) = w.upgrade() {
                beat(&ui);
            }
        });
    });
}

/// Takes everything that moves out of view.
pub fn clear(ui: &AppWindow) {
    CLOCK.with(Timer::stop);
    FILMS.with(|(rows, ids)| {
        rows.set_vec(Vec::new());
        ids.borrow_mut().clear();
    });
    ui.global::<DeckBridge>().set_clip(false);
}

fn parts(rect: [f32; 4], size: (f32, f32), turn: f32, picture: Image) -> DeckFilm {
    let [x, y, w, h] = rect;
    DeckFilm {
        x: x / size.0,
        y: y / size.1,
        w: w / size.0,
        h: h / size.1,
        turn,
        picture,
    }
}

/// Lays the films' pictures over the slide.
fn films(shots: Vec<Shot>, size: (f32, f32)) {
    FILMS.with(|(rows, known)| {
        let now: Vec<u32> = shots.iter().map(|s| s.id).collect();
        let mut known = known.borrow_mut();
        let before = |id: u32, known: &[u32]| {
            let at = known.iter().position(|k| *k == id)?;
            Some(rows.row_data(at)?.picture)
        };
        let made: Vec<DeckFilm> = shots
            .iter()
            .map(|s| {
                let picture = match &s.fresh {
                    Some(p) => image(p),
                    None => before(s.id, &known).unwrap_or_default(),
                };
                parts(s.rect, size, s.turn, picture)
            })
            .collect();
        if *known == now {
            for (i, row) in made.into_iter().enumerate() {
                if rows.row_data(i).as_ref() != Some(&row) {
                    rows.set_row_data(i, row);
                }
            }
        } else {
            rows.set_vec(made);
            *known = now;
        }
    });
}

/// Minutes and seconds.
fn clock(seconds: f32) -> String {
    let s = seconds.max(0.0) as u32;
    format!("{}:{:02}", s / 60, s % 60)
}

/// The clip that gets the play button: the picked one, else one that was
/// started.
fn chosen(clips: Vec<Clip>, picked: &[u32]) -> Option<Clip> {
    let at = match picked {
        [one] => clips.iter().position(|c| c.id == *one),
        _ => None,
    }
    .or_else(|| clips.iter().position(|c| c.started))?;
    clips.into_iter().nth(at)
}

fn edit(ui: &AppWindow) -> Option<f32> {
    let ratio = ui.window().scale_factor();
    let arabic = language() == Language::Arabic;
    let bridge = ui.global::<DeckBridge>();
    let began = Instant::now();
    let (playing, slide, turn, shots, size, clip) = with_state(|s| {
        let st = s.deck.as_mut()?;
        let playing = st.deck.tick();
        let slide = st.draw(ratio, arabic);
        let (_, turn) = st.deck.moving();
        let clip = chosen(st.deck.clips(st.deck.current()), &st.deck.picked());
        let shots = st.deck.shots();
        Some((playing, slide, turn, shots, st.deck.size(), clip))
    })?;
    // A slide that is slow to draw moves in larger steps, so that at most a
    // quarter of the time goes into it.
    let turn = turn.map(|t| t.max(began.elapsed().as_secs_f32() * 4.0));
    if let Some(slide) = slide {
        bridge.set_slide(slide);
    }
    // A film that was just sent somewhere shows it a moment later.
    let held = clip.as_ref().is_some_and(|c| c.started);
    films(shots, size);
    bridge.set_clip(clip.is_some());
    if let Some(c) = clip {
        bridge.set_clip_at(parts(c.rect, size, c.turn, Image::default()));
        bridge.set_clip_playing(c.playing);
        bridge.set_clip_time(c.position);
        bridge.set_clip_length(c.length);
        let label = format!("{} / {}", clock(c.position), clock(c.length));
        bridge.set_clip_label(label.into());
        if let Some(e) = c.error {
            say(
                ui,
                format!("This cannot be played here: {e}"),
                format!("لا يمكن تشغيله هنا: {}", arabic_reason(&e)),
            );
        }
    }
    let film = if playing {
        Some(0.033)
    } else {
        held.then_some(0.2)
    };
    [film, turn].into_iter().flatten().reduce(f32::min)
}

fn show(ui: &AppWindow) -> Option<f32> {
    let Beat {
        draw,
        moving,
        next,
        over,
    } = with_state(|s| Some(s.deck.as_mut()?.deck.show_tick()))?;
    if over {
        super::end_show(ui);
        return None;
    }
    if draw {
        draw_show(ui, moving);
    }
    let shots = with_state(|s| {
        let st = s.deck.as_mut()?;
        st.show_at = st.deck.show_at()?;
        Some((st.deck.shots(), st.deck.size()))
    });
    if let Some((shots, size)) = shots {
        films(shots, size);
    }
    super::present::follow(ui);
    next
}

/// Draws the show as it is, as large as the screen allows; while something
/// moves on it as finely as the computer keeps up with.
pub fn draw_show(ui: &AppWindow, moving: bool) {
    let (wide, high) = super::present::size(ui);
    let drawn = with_state(|s| {
        let st = s.deck.as_mut()?;
        let (w, h) = st.deck.size();
        let full = (wide / w).min(high / h).max(0.1);
        if !moving {
            return st.deck.show_picture(full).as_ref().map(image);
        }
        let scale = full.min(COARSE / w.max(h)) * st.coarse;
        let began = Instant::now();
        let drawn = st.deck.show_picture(scale).as_ref().map(image);
        let took = began.elapsed().as_secs_f32();
        if took > 0.045 {
            st.coarse = (st.coarse * 0.85).max(0.35);
        } else if took < 0.015 {
            st.coarse = (st.coarse * 1.1).min(1.0);
        }
        drawn
    });
    super::present::picture(ui, drawn.unwrap_or_default());
}

/// Connects the play button.
pub fn wire(ui: &AppWindow) {
    let bridge = ui.global::<DeckBridge>();
    FILMS.with(|(rows, _)| {
        bridge.set_films(ModelRc::from(rows.clone()));
        ui.global::<ShowBridge>()
            .set_films(ModelRc::from(rows.clone()));
    });
    let w = ui.as_weak();
    bridge.on_clip_toggle(move || act(&w.unwrap(), "toggle", None));
    let w = ui.as_weak();
    bridge.on_clip_seek(move |to| act(&w.unwrap(), "seek", Some(to)));
}

fn act(ui: &AppWindow, what: &str, at: Option<f32>) {
    with_state(|s| {
        let d = &mut s.deck.as_mut()?.deck;
        let clip = chosen(d.clips(d.current()), &d.picked())?;
        d.play(what, clip.id, at);
        Some(())
    });
    beat(ui);
}

/// Why a sound or film cannot be played, in Arabic. The engine says it in
/// English only; the names of formats stay as they are.
fn arabic_reason(english: &str) -> String {
    if let Some(what) = english.strip_suffix(" isn't supported") {
        return match what {
            "this audio format" => "صيغة الصوت هذه غير مدعومة".into(),
            "this kind of media file" => "هذا النوع من الملفات غير مدعوم".into(),
            _ => match what.strip_suffix(" video") {
                Some(name) => format!("فيديو بصيغة {name} غير مدعوم"),
                None => format!("صيغة {what} غير مدعومة"),
            },
        };
    }
    if let Some(what) = english.strip_prefix("the file has no ") {
        return if what.starts_with("video") {
            "لا توجد صورة في الملف".into()
        } else {
            "لا يوجد في الملف صوت يمكن تشغيله".into()
        };
    }
    if english.starts_with("too many films") {
        return "تعمل مقاطع فيديو كثيرة في وقت واحد".into();
    }
    "تعذّرت قراءة الملف".into()
}

#[cfg(test)]
mod tests {
    #[test]
    fn reasons_are_told_in_arabic() {
        for (english, arabic) in [
            (
                "Windows Media Video (WMV) isn't supported",
                "صيغة Windows Media Video (WMV) غير مدعومة",
            ),
            ("VP9 video isn't supported", "فيديو بصيغة VP9 غير مدعوم"),
            ("the file has no video track", "لا توجد صورة في الملف"),
            ("the media can't be read: x", "تعذّرت قراءة الملف"),
        ] {
            assert_eq!(super::arabic_reason(english), arabic);
        }
    }

    use super::*;

    #[test]
    fn the_play_button_belongs_to_the_picked_clip() {
        let clip = |id, started| Clip {
            id,
            name: String::new(),
            rect: [0.0; 4],
            turn: 0.0,
            film: true,
            playing: false,
            started,
            position: 0.0,
            length: 1.0,
            error: None,
        };
        let all = || vec![clip(1, false), clip(2, true)];
        let id = |c: Option<Clip>| c.map(|c| c.id);
        assert_eq!(id(chosen(all(), &[1])), Some(1));
        assert_eq!(id(chosen(all(), &[])), Some(2));
        assert_eq!(id(chosen(all(), &[9])), Some(2));
        assert_eq!(id(chosen(vec![clip(1, false)], &[])), None);
        assert_eq!(clock(75.9), "1:15");
    }
}
