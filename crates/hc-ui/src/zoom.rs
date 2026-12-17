//! Zoom steps for the viewer. 1.0 means the page fills the window's width
//! (up to a comfortable reading width); other steps scale from there.

/// The steps that Zoom In and Zoom Out move between.
pub const STEPS: [f32; 9] = [0.5, 0.67, 0.8, 0.9, 1.0, 1.25, 1.5, 2.0, 3.0];

/// The next step above `zoom`, or the largest.
pub fn zoom_in(zoom: f32) -> f32 {
    STEPS
        .iter()
        .copied()
        .find(|&s| s > zoom + 0.001)
        .unwrap_or(STEPS[STEPS.len() - 1])
}

/// The next step below `zoom`, or the smallest.
pub fn zoom_out(zoom: f32) -> f32 {
    STEPS
        .iter()
        .rev()
        .copied()
        .find(|&s| s < zoom - 0.001)
        .unwrap_or(STEPS[0])
}

/// A zoom kept between the smallest and largest steps (after a pinch).
pub fn clamp(zoom: f32) -> f32 {
    if zoom.is_finite() {
        zoom.clamp(STEPS[0], STEPS[STEPS.len() - 1])
    } else {
        1.0
    }
}

/// Width in pixels to draw a page at, for a view `view_width` wide, a page
/// `page_width` points wide and the zoom. Fit width at 1.0 is capped at
/// `max_fit` so text lines stay readable on wide screens.
pub fn page_pixels(view_width: f32, max_fit: f32, zoom: f32) -> u32 {
    let fit = view_width.min(max_fit).max(100.0);
    (fit * zoom).round().clamp(64.0, 8000.0) as u32
}

/// The zoom as a percentage label, for example "125 %".
pub fn label(zoom: f32) -> String {
    format!("{:.0}\u{a0}%", zoom * 100.0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn pinches_stay_within_the_steps() {
        assert_eq!(super::clamp(1.3), 1.3);
        assert_eq!(super::clamp(9.0), 3.0);
        assert_eq!(super::clamp(0.1), 0.5);
        assert_eq!(super::clamp(f32::NAN), 1.0);
    }

    use super::*;

    #[test]
    fn steps_walk_both_ways_and_stop_at_the_ends() {
        assert_eq!(zoom_in(1.0), 1.25);
        assert_eq!(zoom_out(1.0), 0.9);
        assert_eq!(zoom_in(3.0), 3.0);
        assert_eq!(zoom_out(0.5), 0.5);
        assert_eq!(zoom_in(1.1), 1.25);
        assert_eq!(zoom_out(1.1), 1.0);
    }

    #[test]
    fn page_pixels_fits_and_caps() {
        assert_eq!(page_pixels(800.0, 1000.0, 1.0), 800);
        assert_eq!(page_pixels(2400.0, 1000.0, 1.0), 1000);
        assert_eq!(page_pixels(2400.0, 1000.0, 2.0), 2000);
        assert_eq!(page_pixels(10.0, 1000.0, 0.5), 64);
    }

    #[test]
    fn label_uses_a_no_break_space() {
        assert_eq!(label(1.25), "125\u{a0}%");
    }
}
