//! The geometry of a scheme: where the monitor, its picture and the bars lie in points.

use crate::config::Edge;
use crate::display::layout::FrameRect;
use eframe::egui::{Pos2, Rangef, Rect, Vec2};

/// Tallest scheme, in points.
const MAX_HEIGHT: f32 = 140.0;

/// The size of a scheme of a `width`×`height` monitor: `MAX_HEIGHT` tall, narrowed to
/// `available` if it does not fit, with the monitor's aspect kept.
pub(super) fn scheme_size((width, height): (u32, u32), available: f32) -> Vec2 {
    let aspect = width as f32 / height as f32;
    let (mut w, mut h) = (MAX_HEIGHT * aspect, MAX_HEIGHT);
    if w > available {
        (w, h) = (available, available / aspect);
    }
    Vec2::new(w, h)
}

/// Where `content`, in pixels of the monitor, lies in the scheme `frame` of a monitor
/// `width` pixels wide.
pub(super) fn picture_rect(frame: Rect, (width, _height): (u32, u32), content: FrameRect) -> Rect {
    let scale = frame.width() / width as f32;
    let at = |x: u32, y: u32| {
        Pos2::new(
            frame.left() + x as f32 * scale,
            frame.top() + y as f32 * scale,
        )
    };
    Rect::from_min_max(
        at(content.left, content.top),
        at(content.right, content.bottom),
    )
}

/// The area of the bar at `edge`: from that side of `frame` to the same side of `picture`,
/// and the whole `frame` along it.
pub(super) fn bar_area(frame: Rect, picture: Rect, edge: Edge) -> Rect {
    let ranges = |rect: Rect| (rect.x_range(), rect.y_range());
    let along = edge.along(ranges(frame));
    let (depth, inner) = (edge.across(ranges(frame)), edge.across(ranges(picture)));
    let across = if edge.is_far() {
        Rangef::new(inner.max, depth.max)
    } else {
        Rangef::new(depth.min, inner.min)
    };
    let (x, y) = edge.to_xy(along, across);
    Rect::from_x_y_ranges(x, y)
}

/// The line `pct` percent of the frame's size in from `edge`, across the whole frame along
/// it: where the automatic detection starts to count a bar.
pub(super) fn min_size_line(frame: Rect, edge: Edge, pct: f32) -> [Pos2; 2] {
    let ranges = (frame.x_range(), frame.y_range());
    let (along, depth) = (edge.along(ranges), edge.across(ranges));
    let inset = depth.span() * pct / 100.0;
    let at = if edge.is_far() {
        depth.max - inset
    } else {
        depth.min + inset
    };
    [along.min, along.max].map(|t| {
        let (x, y) = edge.to_xy(t, at);
        Pos2::new(x, y)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{pos2, vec2};

    // Not at the origin, so that a frame mistaken for the whole widget shows.
    fn frame() -> Rect {
        Rect::from_min_size(pos2(50.0, 30.0), vec2(200.0, 100.0))
    }

    #[test]
    fn a_wide_scheme_is_as_tall_as_allowed() {
        let size = scheme_size((1920, 1080), 1000.0);
        assert_eq!(size.y, MAX_HEIGHT);
        assert!((size.x - MAX_HEIGHT * 16.0 / 9.0).abs() < 1e-3);
    }

    #[test]
    fn a_narrow_scheme_keeps_the_aspect() {
        let size = scheme_size((1920, 1080), 160.0);
        assert_eq!(size.x, 160.0);
        assert!((size.y - 90.0).abs() < 1e-3);
    }

    #[test]
    fn the_picture_of_the_whole_monitor_is_the_frame() {
        let picture = picture_rect(frame(), (1000, 500), FrameRect::whole(1000, 500));
        assert_eq!(picture, frame());
    }

    #[test]
    fn the_picture_of_letterboxed_content_is_scaled_into_the_frame() {
        // 1000x500 shown at 200x100: a scale of 0.2.
        let content = FrameRect {
            left: 100,
            top: 50,
            right: 900,
            bottom: 450,
        };
        let picture = picture_rect(frame(), (1000, 500), content);
        assert_eq!(picture.min, pos2(70.0, 40.0));
        assert_eq!(picture.max, pos2(230.0, 120.0));
    }

    #[test]
    fn a_bar_lies_between_the_frame_and_the_picture_on_its_side() {
        let picture = Rect::from_min_max(pos2(70.0, 40.0), pos2(230.0, 120.0));
        let area = |edge| bar_area(frame(), picture, edge);
        assert_eq!(
            area(Edge::Top),
            Rect::from_min_max(pos2(50.0, 30.0), pos2(250.0, 40.0))
        );
        assert_eq!(
            area(Edge::Bottom),
            Rect::from_min_max(pos2(50.0, 120.0), pos2(250.0, 130.0))
        );
        assert_eq!(
            area(Edge::Left),
            Rect::from_min_max(pos2(50.0, 30.0), pos2(70.0, 130.0))
        );
        assert_eq!(
            area(Edge::Right),
            Rect::from_min_max(pos2(230.0, 30.0), pos2(250.0, 130.0))
        );
    }

    #[test]
    fn the_min_size_line_is_a_share_of_the_frame_in_from_its_edge() {
        let line = |edge| min_size_line(frame(), edge, 10.0);
        assert_eq!(line(Edge::Top), [pos2(50.0, 40.0), pos2(250.0, 40.0)]);
        assert_eq!(line(Edge::Bottom), [pos2(50.0, 120.0), pos2(250.0, 120.0)]);
        assert_eq!(line(Edge::Left), [pos2(70.0, 30.0), pos2(70.0, 130.0)]);
        assert_eq!(line(Edge::Right), [pos2(230.0, 30.0), pos2(230.0, 130.0)]);
    }
}
