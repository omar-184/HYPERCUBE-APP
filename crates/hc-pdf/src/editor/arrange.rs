//! Lining things up and spacing them evenly.

/// Where things are lined up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    /// Their left edges.
    Left,
    /// Their middles, one below the other.
    Center,
    /// Their right edges.
    Right,
    /// Their top edges.
    Top,
    /// Their middles, side by side.
    Middle,
    /// Their bottom edges.
    Bottom,
}

/// How far each box (left, top, right, bottom) goes to the right and down so
/// that all are in line within the box around them; a single one is lined up
/// with the page.
pub fn line_up(boxes: &[[f32; 4]], line: Line, page: (f32, f32)) -> Vec<(f32, f32)> {
    let all = if boxes.len() == 1 {
        [0.0, 0.0, page.0, page.1]
    } else {
        around(boxes)
    };
    let middle = |b: &[f32; 4], i: usize| (b[i] + b[i + 2]) / 2.0;
    (boxes.iter())
        .map(|b| match line {
            Line::Left => (all[0] - b[0], 0.0),
            Line::Center => (middle(&all, 0) - middle(b, 0), 0.0),
            Line::Right => (all[2] - b[2], 0.0),
            Line::Top => (0.0, all[1] - b[1]),
            Line::Middle => (0.0, middle(&all, 1) - middle(b, 1)),
            Line::Bottom => (0.0, all[3] - b[3]),
        })
        .collect()
}

/// How far each box goes so that the room between them is the same: side by
/// side, or `down` the page. The outer two stay.
pub fn space_out(boxes: &[[f32; 4]], down: bool) -> Vec<(f32, f32)> {
    let mut out = vec![(0.0, 0.0); boxes.len()];
    let i = usize::from(down);
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|a, b| {
        (boxes[*a][i] + boxes[*a][i + 2]).total_cmp(&(boxes[*b][i] + boxes[*b][i + 2]))
    });
    let (Some(first), Some(last)) = (order.first(), order.last()) else {
        return out;
    };
    let sizes: f32 = boxes.iter().map(|b| b[i + 2] - b[i]).sum();
    let gaps = boxes.len().saturating_sub(1).max(1) as f32;
    let gap = (boxes[*last][i + 2] - boxes[*first][i] - sizes) / gaps;
    let mut at = boxes[*first][i];
    for n in order {
        let by = at - boxes[n][i];
        out[n] = if down { (0.0, by) } else { (by, 0.0) };
        at += boxes[n][i + 2] - boxes[n][i] + gap;
    }
    out
}

/// Moves to the right and down (see [`Change::Place`](super::Change::Place)).
pub fn moved(right: f32, down: f32) -> [f64; 6] {
    [1.0, 0.0, 0.0, 1.0, f64::from(right), f64::from(down)]
}

/// Turns clockwise around a point.
pub fn turned(around: (f32, f32), degrees: f64) -> [f64; 6] {
    // Quarters are exact.
    let (sin, cos) = match degrees.rem_euclid(360.0) {
        0.0 => (0.0, 1.0),
        90.0 => (1.0, 0.0),
        180.0 => (0.0, -1.0),
        270.0 => (-1.0, 0.0),
        d => d.to_radians().sin_cos(),
    };
    held([cos, sin, -sin, cos], around)
}

/// Makes so many times as wide and high; a point stays. With a number below
/// zero it is flipped.
pub fn sized(around: (f32, f32), wide: f64, high: f64) -> [f64; 6] {
    held([wide, 0.0, 0.0, high], around)
}

/// A change of shape that leaves a point where it is.
fn held([a, b, c, d]: [f64; 4], (x, y): (f32, f32)) -> [f64; 6] {
    let (x, y) = (f64::from(x), f64::from(y));
    [a, b, c, d, x - a * x - c * y, y - b * x - d * y]
}

/// The middle of a box.
pub fn middle(b: [f32; 4]) -> (f32, f32) {
    ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0)
}

/// The box around boxes.
pub fn around(boxes: &[[f32; 4]]) -> [f32; 4] {
    (boxes.iter().copied())
        .reduce(|a, b| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOXES: [[f32; 4]; 3] = [
        [10.0, 10.0, 30.0, 20.0],
        [50.0, 40.0, 60.0, 80.0],
        [90.0, 15.0, 130.0, 25.0],
    ];

    fn moved(by: &[(f32, f32)]) -> Vec<[f32; 4]> {
        (BOXES.iter().zip(by))
            .map(|(b, (x, y))| [b[0] + x, b[1] + y, b[2] + x, b[3] + y])
            .collect()
    }

    #[test]
    fn things_line_up_within_their_own_box() {
        let page = (200.0, 300.0);
        let left = moved(&line_up(&BOXES, Line::Left, page));
        assert!(left.iter().all(|b| b[0] == 10.0));
        let bottom = moved(&line_up(&BOXES, Line::Bottom, page));
        assert!(bottom.iter().all(|b| b[3] == 80.0));
        let middle = moved(&line_up(&BOXES, Line::Center, page));
        assert!(middle.iter().all(|b| (b[0] + b[2]) / 2.0 == 70.0));
        // One alone goes to the page's own edges.
        assert_eq!(line_up(&BOXES[..1], Line::Right, page), [(170.0, 0.0)]);
    }

    #[test]
    fn turning_and_flipping_leave_the_middle() {
        let at =
            |m: [f64; 6], x: f64, y: f64| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
        let middle = middle([10.0, 20.0, 30.0, 40.0]);
        // Clockwise: the top goes to the right.
        assert_eq!(at(turned(middle, 90.0), 20.0, 20.0), (30.0, 30.0));
        let (x, y) = at(turned(middle, 37.0), 20.0, 30.0);
        assert!((x - 20.0).abs() < 1e-9 && (y - 30.0).abs() < 1e-9);
        assert_eq!(at(sized(middle, -1.0, 1.0), 10.0, 25.0), (30.0, 25.0));
        assert_eq!(at(super::moved(3.0, -4.0), 1.0, 1.0), (4.0, -3.0));
    }

    #[test]
    fn the_room_between_things_becomes_the_same() {
        let across = moved(&space_out(&BOXES, false));
        assert_eq!((across[0], across[2]), (BOXES[0], BOXES[2]));
        assert_eq!(across[1][0] - across[0][2], across[2][0] - across[1][2]);
        assert_eq!(space_out(&[], true), []);
    }
}
