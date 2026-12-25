//! Error bars.

use super::{Ctx, ErrorMarks, MAX_MARKERS, TEXT};

const WIDTH: f32 = 0.75;
const CAP: f32 = 3.0;

/// Draws the error bars of one series. `place` gives where a point's bar begins and ends on
/// the chart, from its number and its two ends on the value axis.
pub(super) fn draw_errors(ctx: &mut Ctx, errors: &ErrorMarks, horizontal: bool, place: impl Fn(usize, f64, f64) -> Option<([f32; 2], [f32; 2])>) {
    for (i, mark) in errors.marks.iter().enumerate().take(MAX_MARKERS) {
        let Some((a, b)) = mark.and_then(|(lo, hi)| place(i, lo, hi)) else { continue };
        ctx.line(vec![a, b], TEXT, WIDTH);
        for end in [a, b].into_iter().filter(|_| errors.cap) {
            if horizontal {
                ctx.vline(end[0], end[1] - CAP, end[1] + CAP, TEXT, WIDTH);
            } else {
                ctx.hline(end[0] - CAP, end[0] + CAP, end[1], TEXT, WIDTH);
            }
        }
    }
}

/// The ends of a series' error bars, for the axis to have room for them.
pub(super) fn ends(errors: Option<&ErrorMarks>) -> impl Iterator<Item = (usize, f64, f64)> {
    errors.into_iter().flat_map(|e| e.marks.iter().enumerate()).filter_map(|(i, m)| m.map(|(lo, hi)| (i, lo, hi)))
}
