//! How the pages are shown: the reading view, the paper's colour, the lines
//! that only the screen has, pages run together, and ink drawn again stroke
//! by stroke. None of it changes the file.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use serde_json::json;
use wordcraft_engine::cmd::draw;
use wordcraft_engine::cmd::view::{PaperColor, ReadPageColor};
use wordcraft_engine::doc::props::Rgb;
use wordcraft_engine::doc::{DEFAULT_GRID, Pos, StoryRef};
use wordcraft_engine::layout::display::DisplayOptions;
use wordcraft_engine::layout::{Page, Placed, ViewMode};
use wordcraft_engine::render::{DARK_PAPER, RenderOptions, SEPIA_PAPER};

use super::{Rect, Trace, Word};

/// Leaves the reading view and the others for the pages as printed.
const PRINT: &str = "view.printLayout";
/// Turns the reading view on.
pub(super) const READ: &str = "view.readMode";
/// Shows two parts of the document at once.
pub(super) const SPLIT: &str = "view.split";
const REPLAY: &str = "draw.replay";

/// The least and the most the reading view makes the text.
const READ_ZOOM: (f32, f32) = (0.75, 1.5);
/// The width of a reading page nobody picked a width for, in points at
/// the plain text size: a line of it is easy to follow.
const READ_WIDTH: f32 = 500.0;

/// How fast ink is drawn again, in points a second, how long a stroke
/// takes at least and at most, and the rest between two.
const PEN_SPEED: f32 = 400.0;
const STROKE: (f32, f32) = (0.15, 2.5);
const REST: f32 = 0.12;

/// A screen line narrower apart than this many pixels hides the text.
const CROWDED: f32 = 6.0;

/// Lines that only the screen shows, as thin areas of a page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScreenLines {
    /// The drawing grid over the text area.
    pub grid: Vec<Rect>,
    /// The edges of table cells that print no border.
    pub cells: Vec<Rect>,
}

/// A place in the text, to find again after the pages were laid out anew.
#[derive(Debug, Clone)]
pub struct Mark(Pos);

impl Word {
    /// How a page is drawn for the screen, as the view says.
    pub(super) fn drawing(&self) -> RenderOptions {
        let (view, prefs) = (&self.s.view, &self.s.prefs);
        let paper = prefs.paper_color.color();
        let color = view.read_mode.then_some(view.read_page_color);
        RenderOptions {
            baseline_snap: true,
            paper,
            dark: color == Some(ReadPageColor::Inverse),
            dark_paper: DARK_PAPER,
            read_paper: color.map(|c| match c {
                ReadPageColor::None => paper,
                ReadPageColor::Sepia => SEPIA_PAPER,
                ReadPageColor::Inverse => Rgb::WHITE,
            }),
            display: DisplayOptions {
                marks: view.marks,
                markup: view.show_markup,
                hide_ink: view.hide_ink || view.draw.replay,
                placeholders: true,
                revisions: prefs.markup.clone(),
                ..DisplayOptions::default()
            },
            ..RenderOptions::default()
        }
    }

    /// Changes whenever a page would be drawn differently: with the text,
    /// and with how it is shown.
    pub fn look(&self) -> u64 {
        let mut h = DefaultHasher::new();
        let v = &self.s.view;
        self.revision().hash(&mut h);
        (v.mode as u8, v.read_mode, v.marks, v.show_markup).hash(&mut h);
        (v.hide_ink, v.draw.replay, v.field_codes).hash(&mut h);
        (v.read_page_color, self.s.prefs.paper_color).hash(&mut h);
        v.read_line_spacing.map(f32::to_bits).hash(&mut h);
        for size in [v.read_width, v.read_height, v.web_width] {
            size.to_bits().hash(&mut h);
        }
        format!("{:?}", self.s.prefs.markup).hash(&mut h);
        h.finish()
    }

    /// Whether the reading view is on: larger text on pages as wide as the
    /// screen, to read and not to write.
    pub fn reading(&self) -> bool {
        self.s.view.read_mode
    }

    /// Whether the document is shown in two parts, one above the other. The
    /// reading view has all of the screen.
    pub fn split(&self) -> bool {
        self.split && !self.reading()
    }

    /// Shows the document in two parts, or in one.
    pub fn set_split(&mut self, on: bool) {
        if on && self.reading() {
            self.stop_reading();
        }
        self.split = on;
    }

    /// How large the reading view shows the text; 1 is as the file says.
    pub fn read_zoom(&self) -> f32 {
        self.s.view.read_zoom
    }

    /// Makes the reading view's text larger or smaller.
    pub fn set_read_zoom(&mut self, zoom: f32) {
        if zoom.is_finite() {
            self.s.view.read_zoom = zoom.clamp(READ_ZOOM.0, READ_ZOOM.1);
        }
    }

    /// Goes back to the pages as printed, to write on them.
    pub fn stop_reading(&mut self) {
        let _ = self.run(PRINT, json!({}));
    }

    /// Whether the text runs as wide as the screen, so that `fit_to` lays
    /// it out: the reading view and the web layout.
    pub fn flows(&self) -> bool {
        self.reading() || self.s.view.mode == ViewMode::Web
    }

    /// Lays flowing text out for a view of this size, in points at the
    /// scale it is shown. True when the lines moved.
    pub fn fit_to(&mut self, width: f32, height: f32) -> bool {
        let v = &mut self.s.view;
        let (width, height) = (width.max(1.0), height.max(1.0));
        let near = |a: f32, b: f32| (a - b).abs() <= 0.5;
        if v.read_mode {
            let wanted = v.read_column_width.unwrap_or(READ_WIDTH / v.read_zoom);
            let width = wanted.min(width);
            if near(v.read_width, width) && near(v.read_height, height) {
                return false;
            }
            (v.read_width, v.read_height) = (width, height);
        } else if v.mode == ViewMode::Web {
            if near(v.web_width, width) {
                return false;
            }
            v.web_width = width;
        } else {
            return false;
        }
        true
    }

    /// The text at a point of a page, to find again with `find_mark`.
    pub fn mark(&mut self, page: usize, x: f32, y: f32) -> Option<Mark> {
        self.layout().hit(page, x, y, StoryRef::Body).map(Mark)
    }

    /// Where that text is now.
    pub fn find_mark(&mut self, mark: &Mark) -> Option<Rect> {
        let c = self.layout().caret_on(&mark.0, 0)?;
        Some(Rect {
            page: c.page,
            x: c.x,
            y: c.top,
            w: c.width,
            h: c.height,
        })
    }

    /// The colour laid under the pages on screen, by its name: `document`,
    /// `green`, `cream` or `gray`.
    pub fn paper(&self) -> &'static str {
        match self.s.prefs.paper_color {
            PaperColor::Document => "document",
            PaperColor::Green => "green",
            PaperColor::Cream => "cream",
            PaperColor::Gray => "gray",
        }
    }

    /// Lays that colour under the pages; a name it does not know is white.
    pub fn set_paper(&mut self, name: &str) {
        self.s.prefs.paper_color = match name {
            "green" => PaperColor::Green,
            "cream" => PaperColor::Cream,
            "gray" => PaperColor::Gray,
            _ => PaperColor::Document,
        };
    }

    /// The top and bottom of every page's text area, when the margins
    /// between pages are hidden. None when the pages show whole, as they
    /// do while a header is being written.
    pub fn bodies(&mut self) -> Option<Vec<(f32, f32)>> {
        let v = &self.s.view;
        let story = self.s.sel.focus.story;
        let in_margin = story != StoryRef::Body && !self.is_box(story);
        if !v.hide_white_space || v.read_mode || v.mode != ViewMode::Print || in_margin {
            return None;
        }
        let layout = self.layout();
        let body = |p: &Page| (p.body.y, p.body.bottom());
        Some(layout.pages.iter().map(body).collect())
    }

    /// The lines that only the screen shows on a page drawn at `scale`
    /// pixels to the point.
    pub fn screen_lines(&mut self, page: usize, scale: f32) -> ScreenLines {
        let v = &self.s.view;
        let printed = v.mode == ViewMode::Print && !v.read_mode;
        let (grid, cells) = (v.gridlines && printed, v.table_gridlines);
        let mut lines = ScreenLines::default();
        if !grid && !cells {
            return lines;
        }
        let layout = self.layout();
        let Some(p) = layout.pages.get(page) else {
            return lines;
        };
        if grid {
            lines.grid = self.grid(page, p, scale);
        }
        if cells {
            lines.cells = cell_edges(page, p);
        }
        lines
    }

    /// The drawing grid of a page: the section's own lines and characters
    /// where it has them, else the document's spacing both ways.
    fn grid(&self, page: usize, p: &Page, scale: f32) -> Vec<Rect> {
        let doc = &self.s.doc;
        let sections = doc.sections();
        let own = sections
            .get(p.section)
            .and_then(|(_, s)| s.grid_line_pitch().map(|pitch| (*s, pitch)));
        let (across, down) = match own {
            Some((s, pitch)) => {
                let normal = doc.styles.resolve_char(Some("Normal"), &Default::default());
                (s.grid_char_pitch(normal.size), pitch)
            }
            None => (Some(doc.settings.grid_h), doc.settings.grid_v),
        };
        let (b, thin) = (p.body, 1.0 / scale.max(0.01));
        let steps = |step: f32, room: f32| {
            let mut step = if step.is_finite() && step > 0.0 {
                step
            } else {
                DEFAULT_GRID
            };
            while step * scale < CROWDED {
                step *= 2.0;
            }
            (0..=(room / step) as usize).map(move |i| i as f32 * step)
        };
        let line = |x, y, w, h| Rect { page, x, y, w, h };
        let mut all: Vec<Rect> = steps(down, b.h)
            .map(|y| line(b.x, b.y + y, b.w, thin))
            .collect();
        if let Some(across) = across {
            all.extend(steps(across, b.w).map(|x| line(b.x + x, b.y, thin, b.h)));
        }
        all
    }

    /// Whether the ink is being drawn again.
    pub fn replaying(&self) -> bool {
        self.s.view.draw.replay
    }

    /// Ends that, and shows the ink as it is.
    pub fn stop_replay(&mut self) {
        let _ = self.run(REPLAY, json!({ "value": false }));
    }

    /// The ink as far as it is drawn `seconds` after the start, in the
    /// order it was drawn first; None once all of it is there.
    pub fn replay(&mut self, seconds: f32) -> Option<Vec<Trace>> {
        let mut left = seconds;
        let mut drawn = Vec::new();
        for (page, ink) in draw::strokes_in_drawing_order(&mut self.s) {
            let paths = ink.paths();
            let all: f32 = paths.iter().map(|p| length(p)).sum();
            let time = (all / PEN_SPEED).clamp(STROKE.0, STROKE.1);
            let mut ahead = all * (left / time).min(1.0);
            let lines = paths
                .iter()
                .map_while(|p| (ahead >= 0.0).then(|| walked(p, &mut ahead)))
                .collect();
            let Rgb(r, g, b) = ink.color.unwrap_or_default();
            drawn.push(Trace {
                page,
                lines,
                color: Some([r, g, b]),
                width: ink.width,
                clear: ink.freeform.alpha < 1.0,
            });
            left -= time + REST;
            if left < 0.0 {
                return Some(drawn);
            }
        }
        None
    }
}

fn between(a: &[f32; 2], b: &[f32; 2]) -> f32 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

fn length(path: &[[f32; 2]]) -> f32 {
    path.windows(2).map(|w| between(&w[0], &w[1])).sum()
}

/// The start of a path, `ahead` long; what is left of that is for the next.
fn walked(path: &[[f32; 2]], ahead: &mut f32) -> Vec<(f32, f32)> {
    let mut line: Vec<(f32, f32)> = path.first().map(|p| (p[0], p[1])).into_iter().collect();
    for w in path.windows(2) {
        let step = between(&w[0], &w[1]);
        if step > *ahead {
            let part = (*ahead / step).max(0.0);
            line.push((
                w[0][0] + (w[1][0] - w[0][0]) * part,
                w[0][1] + (w[1][1] - w[0][1]) * part,
            ));
            *ahead = -1.0;
            return line;
        }
        *ahead -= step;
        line.push((w[1][0], w[1][1]));
    }
    line
}

/// The edges of a page's table cells, less the parts where a border is
/// printed.
fn cell_edges(page: usize, p: &Page) -> Vec<Rect> {
    /// Nearer than this is on the same line.
    const NEAR: f32 = 0.25;
    let items = || p.items.iter().chain(&p.header).chain(&p.footer);
    let key = |at: f32| (at * 4.0).round() as i64;
    // The borders by the line they run along: level or upright, and where.
    let mut borders: HashMap<(bool, i64), Vec<(f32, f32)>> = HashMap::new();
    for item in items() {
        let Placed::Rule {
            x0,
            y0,
            x1,
            y1,
            border,
        } = item
        else {
            continue;
        };
        if !border.is_visible() {
            continue;
        }
        let level = (y0 - y1).abs() <= NEAR;
        let (at, from, to) = if level {
            (*y0, *x0, *x1)
        } else {
            (*x0, *y0, *y1)
        };
        for k in key(at) - 1..=key(at) + 1 {
            let all = borders.entry((level, k)).or_default();
            all.push((from.min(to), from.max(to)));
        }
    }
    for all in borders.values_mut() {
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    let mut edges = Vec::new();
    let mut edge = |level: bool, at: f32, from: f32, to: f32| {
        let mut bare = |a: f32, b: f32| {
            if b - a > NEAR {
                edges.push(match level {
                    true => Rect {
                        page,
                        x: a,
                        y: at,
                        w: b - a,
                        h: 0.0,
                    },
                    false => Rect {
                        page,
                        x: at,
                        y: a,
                        w: 0.0,
                        h: b - a,
                    },
                });
            }
        };
        let mut next = from;
        for (a, b) in borders.get(&(level, key(at))).into_iter().flatten() {
            if *a >= to {
                break;
            }
            bare(next, *a);
            next = next.max(*b);
        }
        bare(next, to);
    };
    for item in items() {
        let Placed::Cell {
            rect: r,
            covered: false,
            ..
        } = item
        else {
            continue;
        };
        for y in [r.y, r.bottom()] {
            edge(true, y, r.x, r.right());
        }
        for x in [r.x, r.right()] {
            edge(false, x, r.y, r.bottom());
        }
    }
    edges
}
