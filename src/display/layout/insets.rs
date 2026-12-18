//! The black bars of a frame in pixels: from the manual percentages, from the capture's
//! report, and back.

use crate::config::bars::ManualBars;
use crate::config::{BARS_MANUAL_RANGE, BlackBarsConfig, BlackBarsMode, Edge};

/// Black bars on each side of a frame, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Insets {
    pub top: u32,
    pub bottom: u32,
    pub left: u32,
    pub right: u32,
}

impl Insets {
    /// The same bar on both sides of each axis, as the automatic detection finds them.
    pub fn symmetric(vertical: u32, horizontal: u32) -> Self {
        Self {
            top: vertical,
            bottom: vertical,
            left: horizontal,
            right: horizontal,
        }
    }

    /// The bar at `edge`.
    pub const fn side(self, edge: Edge) -> u32 {
        match edge {
            Edge::Left => self.left,
            Edge::Right => self.right,
            Edge::Top => self.top,
            Edge::Bottom => self.bottom,
        }
    }

    /// Manual bars, given in percent of the frame size.
    pub fn from_manual(width: u32, height: u32, manual: &ManualBars) -> Self {
        let px = |pct: f32, size: u32| (f64::from(pct) / 100.0 * f64::from(size)).round() as u32;
        Self {
            top: px(manual.top, height),
            bottom: px(manual.bottom, height),
            left: px(manual.left, width),
            right: px(manual.right, width),
        }
    }

    /// These bars in percent of a `width`×`height` frame, rounded to 0.1 and limited to the
    /// manual range.
    pub fn to_manual(self, width: u32, height: u32) -> ManualBars {
        let pct = |px: u32, size: u32| {
            let value = (f64::from(px) / f64::from(size.max(1)) * 1000.0).round() / 10.0;
            (value as f32).clamp(*BARS_MANUAL_RANGE.start(), *BARS_MANUAL_RANGE.end())
        };
        ManualBars {
            top: pct(self.top, height),
            bottom: pct(self.bottom, height),
            left: pct(self.left, width),
            right: pct(self.right, width),
        }
    }
}

/// The largest bar on one side of an axis of `size` pixels: two of them leave a fifth.
pub fn max_inset(size: u32) -> u32 {
    size * 2 / 5
}

/// The bars known without a capture: only manual ones, as the detected bars live in the
/// capture session.
pub fn static_insets(bars: &BlackBarsConfig, width: u32, height: u32) -> Insets {
    match bars.mode {
        BlackBarsMode::Manual => Insets::from_manual(width, height, &bars.manual),
        BlackBarsMode::Off | BlackBarsMode::Auto => Insets::default(),
    }
}

/// The bars the capture is using for a monitor of `size` pixels (`reported`: the bars and
/// the frame size), scaled to the monitor's rectangle if the frame is of another size. Only
/// detected bars are taken from the capture: the others follow the settings at once, and a
/// still screen sends no frame to report a change. Before the first frame, the static bars.
pub fn source_insets(
    bars: &BlackBarsConfig,
    (width, height): (u32, u32),
    reported: Option<(Insets, (u32, u32))>,
) -> Insets {
    let reported = reported.filter(|_| bars.mode == BlackBarsMode::Auto);
    let Some((insets, (frame_w, frame_h))) = reported else {
        return static_insets(bars, width, height);
    };
    if (frame_w, frame_h) == (width, height) || frame_w == 0 || frame_h == 0 {
        return insets;
    }
    let scale =
        |px: u32, from: u32, to: u32| (u64::from(px) * u64::from(to) / u64::from(from)) as u32;
    Insets {
        top: scale(insets.top, frame_h, height),
        bottom: scale(insets.bottom, frame_h, height),
        left: scale(insets.left, frame_w, width),
        right: scale(insets.right, frame_w, width),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_edge_returns_its_own_bar() {
        let insets = Insets {
            top: 1,
            bottom: 2,
            left: 3,
            right: 4,
        };
        assert_eq!(insets.side(Edge::Top), 1);
        assert_eq!(insets.side(Edge::Bottom), 2);
        assert_eq!(insets.side(Edge::Left), 3);
        assert_eq!(insets.side(Edge::Right), 4);
    }

    #[test]
    fn manual_bars_are_rounded_from_percent() {
        let manual = ManualBars {
            top: 12.0,
            bottom: 12.0,
            left: 0.0,
            right: 25.0,
        };
        assert_eq!(
            Insets::from_manual(1920, 1080, &manual),
            Insets {
                top: 130,
                bottom: 130,
                left: 0,
                right: 480
            }
        );
    }

    #[test]
    fn found_bars_become_manual_percent() {
        let found = Insets::symmetric(140, 0);
        let manual = found.to_manual(2560, 1080);
        assert_eq!((manual.top, manual.bottom), (13.0, 13.0));
        assert_eq!((manual.left, manual.right), (0.0, 0.0));
        // Whatever the bars are, the result stays in the range the sliders accept.
        let huge = Insets::symmetric(5000, 5000).to_manual(100, 100);
        assert_eq!((huge.top, huge.left), (40.0, 40.0));
    }
}
