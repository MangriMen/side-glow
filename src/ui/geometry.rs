//! Placing things given in pixels or in percent of a monitor into a window or a scheme of it.

use crate::config::Cutout;
use crate::display::PxRect;
use eframe::egui::{Rect, vec2};

/// A rectangle given in pixels of a monitor of `size`, in the points of `window` (all of the
/// monitor, whatever the scale of the window is now).
pub fn rect_in_window(window: Rect, size: (u32, u32), rect: PxRect) -> Rect {
    let sx = window.width() / size.0.max(1) as f32;
    let sy = window.height() / size.1.max(1) as f32;
    Rect::from_min_max(
        window.min + vec2(rect.left as f32 * sx, rect.top as f32 * sy),
        window.min + vec2(rect.right as f32 * sx, rect.bottom as f32 * sy),
    )
}

/// The cutout (percent of the monitor) in the points of `window`, which is all of the monitor.
pub fn cutout_in_window(window: Rect, cutout: Cutout) -> Rect {
    let at =
        |x: f32, y: f32| window.min + vec2(x / 100.0 * window.width(), y / 100.0 * window.height());
    Rect::from_min_max(at(cutout.x0, cutout.y0), at(cutout.x1, cutout.y1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Pos2, pos2};

    #[test]
    fn pixels_land_proportionally_in_a_window_of_any_scale() {
        // A 1000x500 px monitor in a window of 800x400 points (scale 1.25).
        let window = Rect::from_min_size(pos2(10.0, 20.0), vec2(800.0, 400.0));
        let rect = rect_in_window(window, (1000, 500), PxRect::new(250, 100, 500, 200));
        assert_eq!(rect.min, pos2(210.0, 100.0));
        assert_eq!(rect.max, pos2(610.0, 260.0));
    }

    #[test]
    fn the_cutout_lands_in_percent_of_the_window() {
        let window = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 100.0));
        let cutout = Cutout {
            x0: 10.0,
            y0: 50.0,
            x1: 60.0,
            y1: 100.0,
        };
        let rect = cutout_in_window(window, cutout);
        let near = |a: Pos2, b: Pos2| (a - b).length() < 1e-3;
        assert!(near(rect.min, pos2(20.0, 50.0)));
        assert!(near(rect.max, pos2(120.0, 100.0)));
    }
}
