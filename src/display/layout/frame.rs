//! Geometry inside one frame: the picture without its bars, the capture zone along an edge
//! of it, and the rectangles of the bars.

use super::{Insets, max_inset};
use crate::config::Edge;
use crate::display::PxRect;

/// A rectangle inside a frame, in pixels from its top left; `right` and `bottom` are
/// exclusive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameRect {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

impl FrameRect {
    /// The whole frame of `width`×`height` pixels.
    pub const fn whole(width: u32, height: u32) -> Self {
        Self {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        }
    }

    /// The rectangle over an x and a y range, each `(start, end)`; inverse of `ranges`.
    pub const fn from_ranges(((left, right), (top, bottom)): ((u32, u32), (u32, u32))) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn width(self) -> u32 {
        self.right - self.left
    }

    pub const fn height(self) -> u32 {
        self.bottom - self.top
    }

    /// The x and the y range, each `(start, end)`, as `Edge::along` and `Edge::across` take
    /// them.
    pub const fn ranges(self) -> ((u32, u32), (u32, u32)) {
        ((self.left, self.right), (self.top, self.bottom))
    }

    /// The bars around this rectangle in a `width`×`height` frame; inverse of `content_rect`,
    /// so the insets as `content_rect` clamps them.
    pub const fn insets_in(self, width: u32, height: u32) -> Insets {
        Insets {
            top: self.top,
            bottom: height - self.bottom,
            left: self.left,
            right: width - self.right,
        }
    }

    /// The same rectangle in signed pixels, still from the top left of the frame.
    pub fn to_px(self) -> PxRect {
        PxRect {
            left: self.left as i32,
            top: self.top as i32,
            right: self.right as i32,
            bottom: self.bottom as i32,
        }
    }
}

/// The picture inside a `width`×`height` frame. Every bar is limited to `max_inset`, so the
/// result is never empty, whatever the insets or the frame size are.
pub fn content_rect(width: u32, height: u32, insets: Insets) -> FrameRect {
    let (max_x, max_y) = (max_inset(width), max_inset(height));
    FrameRect {
        left: insets.left.min(max_x),
        top: insets.top.min(max_y),
        right: width - insets.right.min(max_x),
        bottom: height - insets.bottom.min(max_y),
    }
}

/// Capture zone along one edge of `content`, `depth` pixels deep (at least 1, at most the
/// size of `content`).
pub fn capture_zone_in(content: FrameRect, edge: Edge, depth: u32) -> FrameRect {
    let ranges = content.ranges();
    let (start, end) = edge.across(ranges);
    let depth = depth.clamp(1, (end - start).max(1));
    let across = if edge.is_far() {
        (end - depth, end)
    } else {
        (start, start + depth)
    };
    FrameRect::from_ranges(edge.to_xy(edge.along(ranges), across))
}

/// A black bar of a monitor, where the glow on the bars is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarRect {
    /// The edge of the picture the bar lies at.
    pub edge: Edge,
    /// The bar in pixels of the monitor (its top left is the origin).
    pub rect: PxRect,
    /// Where the segments of that edge are along the bar, as fractions of its length.
    pub along: (f32, f32),
}

/// The bars of a monitor of `size` pixels with a picture bounded by `insets`, in the order of
/// `Edge::ALL`; the sides without a bar are left out. The left and right bars are as high
/// as the picture, so the top and bottom bars take the corners (and span the whole width).
pub fn bar_rects((width, height): (u32, u32), insets: Insets) -> Vec<BarRect> {
    let c = content_rect(width, height, insets);
    let (x0, y0, x1, y1) = (c.left, c.top, c.right, c.bottom);
    let w = width.max(1) as f32;
    let rect = |left: u32, top: u32, right: u32, bottom: u32| PxRect {
        left: left as i32,
        top: top as i32,
        right: right as i32,
        bottom: bottom as i32,
    };
    let across = (x0 as f32 / w, x1 as f32 / w);
    let mut bars = Vec::new();
    for edge in Edge::ALL {
        let (rect, along) = match edge {
            Edge::Left if x0 > 0 => (rect(0, y0, x0, y1), (0.0, 1.0)),
            Edge::Right if x1 < width => (rect(x1, y0, width, y1), (0.0, 1.0)),
            Edge::Top if y0 > 0 => (rect(0, 0, width, y0), across),
            Edge::Bottom if y1 < height => (rect(0, y1, width, height), across),
            _ => continue,
        };
        bars.push(BarRect { edge, rect, along });
    }
    bars
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::BlackBarsConfig;
    use crate::config::BlackBarsMode;
    use crate::display::layout::source_insets;
    use crate::display::test_support::frame;

    /// The zone of a whole frame, i.e. without bars.
    fn capture_zone(width: u32, height: u32, edge: Edge, depth: u32) -> FrameRect {
        capture_zone_in(FrameRect::whole(width, height), edge, depth)
    }

    #[test]
    fn capture_zone_is_clamped_to_the_frame() {
        assert_eq!(
            capture_zone(1920, 1080, Edge::Left, 120),
            frame(0, 0, 120, 1080)
        );
        assert_eq!(
            capture_zone(1920, 1080, Edge::Right, 120),
            frame(1800, 0, 1920, 1080)
        );
        assert_eq!(
            capture_zone(1920, 1080, Edge::Top, 5000),
            frame(0, 0, 1920, 1080)
        );
        assert_eq!(
            capture_zone(1920, 1080, Edge::Bottom, 100),
            frame(0, 980, 1920, 1080)
        );
    }

    #[test]
    fn content_rect_is_the_frame_without_bars() {
        assert_eq!(
            content_rect(1920, 1080, Insets::default()),
            FrameRect::whole(1920, 1080)
        );
        let bars = Insets {
            top: 130,
            bottom: 130,
            left: 10,
            right: 20,
        };
        assert_eq!(content_rect(1920, 1080, bars), frame(10, 130, 1900, 950));
        assert_eq!(content_rect(1920, 1080, bars).insets_in(1920, 1080), bars);
    }

    #[test]
    fn content_rect_is_never_empty() {
        let huge = Insets {
            top: u32::MAX,
            bottom: u32::MAX,
            left: u32::MAX,
            right: u32::MAX,
        };
        // Each bar is cut to two fifths, which leaves a fifth in the middle.
        assert_eq!(content_rect(1000, 500, huge), frame(400, 200, 600, 300));
        // And the insets come back as clamped.
        assert_eq!(
            content_rect(1000, 500, huge).insets_in(1000, 500),
            Insets::symmetric(200, 400)
        );
        for size in 1..=8 {
            let c = content_rect(size, size, huge);
            assert!(c.right > c.left && c.bottom > c.top, "size {size}");
            assert!(c.right <= size && c.bottom <= size);
        }
    }

    #[test]
    fn capture_zone_in_stays_inside_the_content() {
        let content = frame(240, 130, 1680, 950);
        assert_eq!(
            capture_zone_in(content, Edge::Left, 120),
            frame(240, 130, 360, 950)
        );
        assert_eq!(
            capture_zone_in(content, Edge::Right, 120),
            frame(1560, 130, 1680, 950)
        );
        assert_eq!(
            capture_zone_in(content, Edge::Top, 100),
            frame(240, 130, 1680, 230)
        );
        assert_eq!(
            capture_zone_in(content, Edge::Bottom, 100),
            frame(240, 850, 1680, 950)
        );
        // Deeper than the picture: the whole picture on that axis.
        assert_eq!(capture_zone_in(content, Edge::Left, 5000), content);
        assert_eq!(capture_zone_in(content, Edge::Bottom, 5000), content);
        // A picture one pixel wide still gives a one-pixel zone.
        assert_eq!(
            capture_zone_in(frame(5, 0, 6, 10), Edge::Right, 120),
            frame(5, 0, 6, 10)
        );
    }

    fn area(rect: PxRect) -> i64 {
        i64::from(rect.width()) * i64::from(rect.height())
    }

    fn edges(bars: &[BarRect]) -> Vec<Edge> {
        bars.iter().map(|b| b.edge).collect()
    }

    #[test]
    fn no_bars_no_rectangles() {
        assert!(bar_rects((1920, 1080), Insets::default()).is_empty());
        assert!(bar_rects((0, 0), Insets::default()).is_empty());
    }

    #[test]
    fn a_letterbox_has_a_top_and_a_bottom_bar_over_the_whole_width() {
        let bars = bar_rects((1920, 1080), Insets::symmetric(140, 0));
        assert_eq!(edges(&bars), [Edge::Top, Edge::Bottom]);
        assert_eq!(bars[0].rect, PxRect::new(0, 0, 1920, 140));
        assert_eq!(bars[1].rect, PxRect::new(0, 940, 1920, 140));
        // The segments span the whole picture width, which is the whole bar.
        assert_eq!(bars[0].along, (0.0, 1.0));
    }

    #[test]
    fn a_pillarbox_has_bars_as_high_as_the_picture() {
        let bars = bar_rects((2560, 1440), Insets::symmetric(0, 256));
        assert_eq!(edges(&bars), [Edge::Left, Edge::Right]);
        assert_eq!(bars[0].rect, PxRect::new(0, 0, 256, 1440));
        assert_eq!(bars[1].rect, PxRect::new(2304, 0, 256, 1440));
        assert_eq!(bars[1].along, (0.0, 1.0));
    }

    #[test]
    fn bars_on_both_axes_cover_the_monitor_without_overlap() {
        let insets = Insets {
            top: 100,
            bottom: 50,
            left: 200,
            right: 300,
        };
        let bars = bar_rects((1920, 1080), insets);
        assert_eq!(edges(&bars), Edge::ALL);
        // The corners belong to the top and bottom bars.
        assert_eq!(bars[0].rect, PxRect::new(0, 100, 200, 930));
        assert_eq!(bars[2].rect, PxRect::new(0, 0, 1920, 100));
        assert_eq!(bars[3].rect, PxRect::new(0, 1030, 1920, 50));
        let (x0, x1) = bars[2].along;
        assert!((x0 - 200.0 / 1920.0).abs() < 1e-6 && (x1 - 1620.0 / 1920.0).abs() < 1e-6);

        let picture = i64::from(1920 - 200 - 300) * i64::from(1080 - 100 - 50);
        let total: i64 = bars.iter().map(|b| area(b.rect)).sum();
        assert_eq!(total + picture, 1920 * 1080);
    }

    #[test]
    fn an_enormous_bar_is_limited_like_the_picture_is() {
        // The bars of a frame of another size are scaled by `source_insets` first; what is
        // too large is clamped to 40% of the axis, as `content_rect` does.
        let bars = bar_rects((1000, 500), Insets::symmetric(400, 900));
        assert_eq!(bars[0].rect, PxRect::new(0, 200, 400, 100));
        assert_eq!(bars[2].rect, PxRect::new(0, 0, 1000, 200));
    }

    #[test]
    fn bars_of_a_frame_of_another_size_scale_to_the_monitor() {
        let auto = BlackBarsConfig {
            mode: BlackBarsMode::Auto,
            ..Default::default()
        };
        let reported = Some((Insets::symmetric(70, 0), (960, 540)));
        let insets = source_insets(&auto, (1920, 1080), reported);
        let bars = bar_rects((1920, 1080), insets);
        assert_eq!(bars[0].rect, PxRect::new(0, 0, 1920, 140));
    }
}
