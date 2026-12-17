//! Geometry inside one frame: the picture without its bars, the capture zone along an edge
//! of it, and the rectangles of the bars.

use super::{Insets, max_inset};
use crate::config::Edge;
use crate::display::PxRect;

/// A rectangle `(x0, y0, x1, y1)` inside a frame, end-exclusive.
pub type FrameRect = (u32, u32, u32, u32);

/// The picture inside a `width`×`height` frame. Every bar is limited to `max_inset`, so the
/// result is never empty, whatever the insets or the frame size are.
pub fn content_rect(width: u32, height: u32, insets: Insets) -> FrameRect {
    let (max_x, max_y) = (max_inset(width), max_inset(height));
    (
        insets.left.min(max_x),
        insets.top.min(max_y),
        width - insets.right.min(max_x),
        height - insets.bottom.min(max_y),
    )
}

/// Capture zone along one edge of `content`, `depth` pixels deep (at least 1, at most the
/// size of `content`).
pub fn capture_zone_in(content: FrameRect, edge: Edge, depth: u32) -> FrameRect {
    let (x0, y0, x1, y1) = content;
    let depth_x = depth.clamp(1, (x1 - x0).max(1));
    let depth_y = depth.clamp(1, (y1 - y0).max(1));
    match edge {
        Edge::Left => (x0, y0, x0 + depth_x, y1),
        Edge::Right => (x1 - depth_x, y0, x1, y1),
        Edge::Top => (x0, y0, x1, y0 + depth_y),
        Edge::Bottom => (x0, y1 - depth_y, x1, y1),
    }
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
    let (x0, y0, x1, y1) = content_rect(width, height, insets);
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

    /// The zone of a whole frame, i.e. without bars.
    fn capture_zone(width: u32, height: u32, edge: Edge, depth: u32) -> FrameRect {
        capture_zone_in((0, 0, width, height), edge, depth)
    }

    #[test]
    fn capture_zone_is_clamped_to_the_frame() {
        assert_eq!(capture_zone(1920, 1080, Edge::Left, 120), (0, 0, 120, 1080));
        assert_eq!(
            capture_zone(1920, 1080, Edge::Right, 120),
            (1800, 0, 1920, 1080)
        );
        assert_eq!(
            capture_zone(1920, 1080, Edge::Top, 5000),
            (0, 0, 1920, 1080)
        );
        assert_eq!(
            capture_zone(1920, 1080, Edge::Bottom, 100),
            (0, 980, 1920, 1080)
        );
    }

    #[test]
    fn content_rect_is_the_frame_without_bars() {
        assert_eq!(
            content_rect(1920, 1080, Insets::default()),
            (0, 0, 1920, 1080)
        );
        let bars = Insets {
            top: 130,
            bottom: 130,
            left: 10,
            right: 20,
        };
        assert_eq!(content_rect(1920, 1080, bars), (10, 130, 1900, 950));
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
        assert_eq!(content_rect(1000, 500, huge), (400, 200, 600, 300));
        for size in 1..=8 {
            let (x0, y0, x1, y1) = content_rect(size, size, huge);
            assert!(x1 > x0 && y1 > y0, "size {size}");
            assert!(x1 <= size && y1 <= size);
        }
    }

    #[test]
    fn capture_zone_in_stays_inside_the_content() {
        let content = (240, 130, 1680, 950);
        assert_eq!(
            capture_zone_in(content, Edge::Left, 120),
            (240, 130, 360, 950)
        );
        assert_eq!(
            capture_zone_in(content, Edge::Right, 120),
            (1560, 130, 1680, 950)
        );
        assert_eq!(
            capture_zone_in(content, Edge::Top, 100),
            (240, 130, 1680, 230)
        );
        assert_eq!(
            capture_zone_in(content, Edge::Bottom, 100),
            (240, 850, 1680, 950)
        );
        // Deeper than the picture: the whole picture on that axis.
        assert_eq!(capture_zone_in(content, Edge::Left, 5000), content);
        assert_eq!(capture_zone_in(content, Edge::Bottom, 5000), content);
        // A picture one pixel wide still gives a one-pixel zone.
        assert_eq!(
            capture_zone_in((5, 0, 6, 10), Edge::Right, 120),
            (5, 0, 6, 10)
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
