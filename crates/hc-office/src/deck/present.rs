//! What a person who presents works with while the slide show is on: the
//! slide that comes next, the slides to jump to, a dark or white screen,
//! ink drawn over the slides, and the time spent on each of them.
//!
//! The ink belongs to the show. It goes with it, unless
//! [`Deck::keep_ink`] puts it on the slides.

use deckcraft_engine::HistoryEntry;

use super::hands::off_line;
use super::*;

/// What the audience sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Screen {
    /// The slide.
    #[default]
    Slide,
    /// Nothing, in black.
    Black,
    /// Nothing, in white.
    White,
}

/// One line drawn over a slide in the show, in points of the slide.
#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    /// Where it goes; one place is a dot.
    pub points: Vec<Spot>,
    /// Red, green and blue.
    pub color: [u8; 3],
    /// How thick it is.
    pub width: f32,
    /// Lets the slide be seen through it.
    pub marker: bool,
}

/// Where the show is, for the person who presents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    /// The slide that is on.
    pub slide: usize,
    /// The slide after it; none at the end.
    pub next: Option<usize>,
    /// How many of its animation steps are done.
    pub step: usize,
    /// How many animation steps it has.
    pub steps: usize,
}

/// What a show that is over leaves for the person to keep or not.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Left {
    /// The ink on each slide that has some.
    pub ink: Vec<(usize, Vec<Stroke>)>,
    /// Seconds spent on each slide, in the order they were reached.
    pub spent: Vec<(usize, f32)>,
}

/// Tools of the slide show that are used in the app only.
pub const PRESENTER: &str = "show.presenterView";
/// See [`PRESENTER`].
pub const REHEARSE: &str = "show.rehearse";

/// Whether a tool starts a slide show in the app.
pub fn is_tool(id: &str) -> bool {
    id == PRESENTER || id == REHEARSE || id == RECORD
}

pub(super) fn tools() -> impl Iterator<Item = Tool> {
    [
        (PRESENTER, "Presenter View", "Start Slide Show"),
        (REHEARSE, "Rehearse Timings", "Set Up"),
    ]
    .into_iter()
    .map(|(id, label, group)| Tool {
        id,
        label,
        tab: "Slide Show".into(),
        group: group.into(),
        asks: Vec::new(),
    })
}

/// What a show knows beyond the slides.
#[derive(Default)]
pub(super) struct Presenting {
    pub screen: Screen,
    /// The ink on each slide that has some.
    ink: Vec<(usize, Vec<Stroke>)>,
    /// Counts the ink's changes.
    drawn: u64,
    /// Seconds spent on each slide that was left.
    spent: Vec<(usize, f64)>,
    /// Slides wait for the person, whatever time they are set to.
    pub rehearsing: bool,
}

impl Presenting {
    /// So many more seconds were spent on a slide.
    pub fn spend(&mut self, slide: usize, seconds: f64) {
        let seconds = seconds.max(0.0);
        match self.spent.iter_mut().find(|(s, _)| *s == slide) {
            Some((_, all)) => *all += seconds,
            None => self.spent.push((slide, seconds)),
        }
    }

    fn on(&mut self, slide: usize) -> &mut Vec<Stroke> {
        let at = match self.ink.iter().position(|(s, _)| *s == slide) {
            Some(at) => at,
            None => {
                self.ink.push((slide, Vec::new()));
                self.ink.len() - 1
            }
        };
        &mut self.ink[at].1
    }
}

impl Deck {
    /// Where the show is.
    pub fn standing(&self) -> Option<Standing> {
        let show = self.show.as_ref()?;
        let doc = &self.state().doc;
        let (slide, steps) = (show.state.slide, show.timeline.steps());
        Some(Standing {
            slide,
            next: show.state.peek_next(doc),
            step: show.state.step.min(steps),
            steps,
        })
    }

    /// What the audience sees.
    pub fn show_screen(&self) -> Screen {
        self.show
            .as_ref()
            .map_or(Screen::Slide, |s| s.presenting.screen)
    }

    /// Hides the slide behind a black or white screen. Asked for again, or
    /// at the next step, the slide is back.
    pub fn show_blank(&mut self, screen: Screen) {
        if let Some(show) = &mut self.show {
            let now = &mut show.presenting.screen;
            *now = if *now == screen {
                Screen::Slide
            } else {
                screen
            };
        }
    }

    /// Begins ink on the slide that is on.
    pub fn show_ink_down(&mut self, stroke: Stroke) {
        if let Some(show) = &mut self.show {
            let slide = show.state.slide;
            show.presenting.on(slide).push(stroke);
            show.presenting.drawn += 1;
        }
    }

    /// Draws the ink that was begun last on to a place.
    pub fn show_ink_to(&mut self, at: Spot) {
        if let Some(show) = &mut self.show {
            let slide = show.state.slide;
            if let Some(last) = show.presenting.on(slide).last_mut() {
                last.points.push(at);
                show.presenting.drawn += 1;
            }
        }
    }

    /// Takes away the ink within `near` points of a place.
    pub fn show_ink_rub(&mut self, at: Spot, near: f32) {
        let Some(show) = &mut self.show else {
            return;
        };
        let point = |(x, y): Spot| Point::new(f64::from(x), f64::from(y));
        let slide = show.state.slide;
        let ink = show.presenting.on(slide);
        let before = ink.len();
        ink.retain(|s| {
            let reach = f64::from(near + s.width / 2.0);
            let far = |a: Spot, b: Spot| off_line(point(at), point(a), point(b)) > reach;
            s.points.first().is_none_or(|p| far(*p, *p))
                && s.points.windows(2).all(|w| far(w[0], w[1]))
        });
        if ink.len() != before {
            show.presenting.drawn += 1;
        }
    }

    /// Takes all ink off the slide that is on.
    pub fn show_ink_clear(&mut self) {
        if let Some(show) = &mut self.show {
            let slide = show.state.slide;
            show.presenting.on(slide).clear();
            show.presenting.drawn += 1;
        }
    }

    /// The ink on the slide that is on, and a number that is another one
    /// after every change to any ink.
    pub fn show_ink(&self) -> (u64, &[Stroke]) {
        self.show.as_ref().map_or((0, &[]), |s| {
            let ink = s.presenting.ink.iter();
            let here = ink.filter(|(i, _)| *i == s.state.slide);
            (
                s.presenting.drawn,
                here.map(|(_, all)| all.as_slice()).next().unwrap_or(&[]),
            )
        })
    }

    /// What the last show left when it ended. Asked again there is nothing.
    pub fn show_left(&mut self) -> Left {
        std::mem::take(&mut self.left)
    }

    pub(super) fn leavings(&self) -> Left {
        Left {
            ink: self.show_all_ink(),
            spent: self.show_spent(),
        }
    }

    /// All ink of the show, by slide.
    fn show_all_ink(&self) -> Vec<(usize, Vec<Stroke>)> {
        let all = self.show.iter().flat_map(|s| &s.presenting.ink);
        all.filter(|(_, ink)| !ink.is_empty()).cloned().collect()
    }

    /// Puts ink of a show on its slides, as one step to undo.
    pub fn keep_ink(&mut self, ink: &[(usize, Vec<Stroke>)]) -> Result<()> {
        let at = self.current();
        let done = self.in_one("Ink", |d| {
            for (slide, strokes) in ink {
                d.go_to(*slide);
                for s in strokes {
                    d.lay_ink(s)?;
                }
            }
            Ok(())
        });
        self.go_to(at);
        done
    }

    fn lay_ink(&mut self, s: &Stroke) -> Result<()> {
        let [r, g, b] = s.color;
        let mut points: Vec<String> = s.points.iter().map(|(x, y)| format!("{x},{y}")).collect();
        // A dot is a line too short to be seen as one.
        if let (1, Some((x, y))) = (points.len(), s.points.first()) {
            points.push(format!("{},{y}", x + 0.1));
        }
        let told = |k: &str, v: String| (k.to_string(), v);
        self.use_tool(
            "draw.pen",
            &[
                told("points", points.join(" ")),
                told("color", format!("{r:02X}{g:02X}{b:02X}")),
                told("width", s.width.to_string()),
                told("tool", if s.marker { "highlighter" } else { "pen" }.into()),
            ],
        )
        .map(|_| ())
    }

    /// Whether the slides of the show wait for the person, so that the time
    /// spent on each can be kept as its own.
    pub fn show_rehearse(&mut self) {
        if let Some(show) = &mut self.show {
            show.presenting.rehearsing = true;
        }
    }

    /// Seconds spent on each slide so far, in the order they were reached.
    pub fn show_spent(&self) -> Vec<(usize, f32)> {
        let Some(show) = &self.show else {
            return Vec::new();
        };
        let mut spent = Presenting {
            spent: show.presenting.spent.clone(),
            ..Presenting::default()
        };
        spent.spend(show.state.slide, show.here());
        let all = spent.spent.into_iter();
        all.map(|(slide, s)| (slide, s as f32)).collect()
    }

    /// The show goes on to the next slide by itself after these seconds,
    /// as one step to undo.
    pub fn keep_timings(&mut self, spent: &[(usize, f32)]) -> Result<()> {
        self.in_one("Rehearse Timings", |d| {
            for (slide, seconds) in spent {
                let ms = (seconds.clamp(0.1, 86_400.0) * 1000.0).round() as u32;
                d.run("transition.timing", json!({ "index": slide, "after": ms }))?;
            }
            d.run("show.setup", json!({ "useTimings": true }))?;
            Ok(())
        })
    }

    /// Seconds after which the show leaves a slide by itself.
    pub fn timing(&self, i: usize) -> Option<f32> {
        let slide = self.state().doc.slides.get(i)?;
        let ms = slide.transition.as_ref()?.advance_after_ms?;
        Some(ms as f32 / 1000.0)
    }

    /// How many animation steps a slide has.
    pub fn steps(&self, i: usize) -> usize {
        deckcraft_anim::ShowState::steps(&self.state().doc, i)
    }

    /// Runs several changes as one step to undo. If one cannot be made
    /// none is.
    pub(super) fn in_one(
        &mut self,
        label: &str,
        run: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        let st = self.state();
        let before = HistoryEntry {
            label: label.into(),
            doc: st.doc.clone(),
            selection: st.selection.clone(),
            vertex_kind: None,
        };
        let (undo, redo) = (st.history.undo.clone(), st.history.redo.clone());
        let revision = st.revision;
        let done = run(self);
        let changed = self.revision() != revision;
        let Some(st) = self.s.active_mut() else {
            return done;
        };
        st.history.undo = undo;
        st.history.redo = redo;
        if done.is_ok() && changed {
            st.history.undo.push(before);
            st.history.redo.clear();
        } else if changed {
            st.doc = before.doc;
            st.selection = before.selection;
        }
        done
    }
}
