//! The cutout of the glow on the bars, drawn and edited by dragging on the scheme.

use crate::config::Cutout;
use crate::ui::geometry::cutout_in_window;
use eframe::egui::{self, Color32, Painter, Pos2, Rect, Sense, Stroke};

/// Width of the strip along the edges of the cutout where a drag resizes it, in points.
const GRAB: f32 = 6.0;
/// A drag shorter than this, in percent of the monitor on either axis, draws no new cutout
/// (a long press must not replace it with a speck).
const MIN_DRAG_PCT: f32 = 1.0;
const CUTOUT_FILL: Color32 = Color32::from_rgba_premultiplied(70, 56, 16, 70);
const CUTOUT_LINE: Color32 = Color32::from_rgb(255, 200, 60);

/// What a drag on the scheme does to the cutout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DragKind {
    /// Draws a new cutout from the corner where the drag began.
    New,
    Move,
    /// Moves the marked sides.
    Resize {
        left: bool,
        top: bool,
        right: bool,
        bottom: bool,
    },
}

/// A drag in progress, kept between frames.
#[derive(Clone, Copy, Debug)]
struct Drag {
    kind: DragKind,
    origin: Cutout,
    start: Pos2,
}

/// What a drag that begins at `pos` does, given the cutout as a rectangle of the scheme.
fn drag_kind(pos: Pos2, cut: Rect) -> DragKind {
    if !cut.expand(GRAB).contains(pos) {
        return DragKind::New;
    }
    let near = |a: f32, b: f32| (a - b).abs() <= GRAB;
    let center = cut.center();
    let left = near(pos.x, cut.left()) && pos.x < center.x;
    let right = near(pos.x, cut.right()) && pos.x >= center.x;
    let top = near(pos.y, cut.top()) && pos.y < center.y;
    let bottom = near(pos.y, cut.bottom()) && pos.y >= center.y;
    if left || right || top || bottom {
        DragKind::Resize {
            left,
            top,
            right,
            bottom,
        }
    } else {
        DragKind::Move
    }
}

fn cursor_for(kind: DragKind) -> egui::CursorIcon {
    use egui::CursorIcon::{
        Crosshair, Grab, ResizeHorizontal, ResizeNeSw, ResizeNwSe, ResizeVertical,
    };
    match kind {
        DragKind::New => Crosshair,
        DragKind::Move => Grab,
        DragKind::Resize {
            left,
            top,
            right,
            bottom,
        } => match ((left, right), (top, bottom)) {
            ((true, _), (true, _)) | ((_, true), (_, true)) => ResizeNwSe,
            ((true, _), (_, true)) | ((_, true), (true, _)) => ResizeNeSw,
            ((false, false), _) => ResizeVertical,
            _ => ResizeHorizontal,
        },
    }
}

/// A point of the scheme as percent of the monitor, kept inside it.
fn to_percent(pos: Pos2, frame: Rect) -> (f32, f32) {
    (
        ((pos.x - frame.left()) / frame.width() * 100.0).clamp(0.0, 100.0),
        ((pos.y - frame.top()) / frame.height() * 100.0).clamp(0.0, 100.0),
    )
}

/// The cutout drawn by dragging from `start` to `end` in any direction; `None` for a drag
/// too short to mean it.
fn drag_to_cutout(start: Pos2, end: Pos2, frame: Rect) -> Option<Cutout> {
    let (ax, ay) = to_percent(start, frame);
    let (bx, by) = to_percent(end, frame);
    let cutout = Cutout {
        x0: ax.min(bx),
        y0: ay.min(by),
        x1: ax.max(bx),
        y1: ay.max(by),
    };
    (cutout.x1 - cutout.x0 >= MIN_DRAG_PCT && cutout.y1 - cutout.y0 >= MIN_DRAG_PCT)
        .then(|| cutout.normalized())
}

/// The cutout after a drag of `delta` points from the one it began with.
fn drag_cutout(kind: DragKind, delta: egui::Vec2, origin: Cutout, frame: Rect) -> Cutout {
    let dx = delta.x / frame.width() * 100.0;
    let dy = delta.y / frame.height() * 100.0;
    let mut c = origin;
    match kind {
        DragKind::New => {}
        DragKind::Move => {
            let (w, h) = (c.x1 - c.x0, c.y1 - c.y0);
            c.x0 = (c.x0 + dx).clamp(0.0, 100.0 - w);
            c.y0 = (c.y0 + dy).clamp(0.0, 100.0 - h);
            c.x1 = c.x0 + w;
            c.y1 = c.y0 + h;
        }
        DragKind::Resize {
            left,
            top,
            right,
            bottom,
        } => {
            if left {
                c.x0 += dx;
            }
            if right {
                c.x1 += dx;
            }
            if top {
                c.y0 += dy;
            }
            if bottom {
                c.y1 += dy;
            }
        }
    }
    c.normalized()
}

/// Draws the cutout on the scheme and lets a drag draw, move or resize it.
pub(super) fn cutout_editor(
    ui: &egui::Ui,
    painter: &Painter,
    frame: Rect,
    id: egui::Id,
    cutout: &mut Cutout,
) {
    let response = ui.interact(frame, id, Sense::drag());
    let rect = cutout_in_window(frame, cutout.normalized());
    let state_id = id.with("drag");

    if response.drag_started()
        && let Some(start) = ui.input(|i| i.pointer.press_origin())
    {
        let drag = Drag {
            kind: drag_kind(start, rect),
            origin: cutout.normalized(),
            start,
        };
        ui.data_mut(|d| d.insert_temp(state_id, drag));
    }
    let drag: Option<Drag> = ui.data(|d| d.get_temp(state_id));
    if response.dragged()
        && let Some(drag) = drag
        && let Some(now) = response.interact_pointer_pos()
    {
        *cutout = match drag.kind {
            DragKind::New => drag_to_cutout(drag.start, now, frame).unwrap_or(drag.origin),
            kind => drag_cutout(kind, now - drag.start, drag.origin, frame),
        };
    }
    if response.drag_stopped() {
        ui.data_mut(|d| d.remove::<Drag>(state_id));
    }

    if let Some(pos) = response.hover_pos() {
        let kind = drag
            .filter(|_| response.dragged())
            .map_or_else(|| drag_kind(pos, rect), |d| d.kind);
        ui.ctx().set_cursor_icon(cursor_for(kind));
    }

    let rect = cutout_in_window(frame, cutout.normalized());
    painter.rect_filled(rect, 0.0, CUTOUT_FILL);
    painter.rect_stroke(
        rect,
        0.0,
        Stroke::new(1.5, CUTOUT_LINE),
        egui::StrokeKind::Inside,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    // Not at the origin, so that a frame mistaken for the whole widget shows.
    fn frame() -> Rect {
        Rect::from_min_size(pos2(50.0, 30.0), vec2(200.0, 100.0))
    }

    fn cut(x0: f32, y0: f32, x1: f32, y1: f32) -> Cutout {
        Cutout { x0, y0, x1, y1 }
    }

    fn near(a: Cutout, b: Cutout) -> bool {
        (a.x0 - b.x0).abs() < 1e-3
            && (a.y0 - b.y0).abs() < 1e-3
            && (a.x1 - b.x1).abs() < 1e-3
            && (a.y1 - b.y1).abs() < 1e-3
    }

    #[test]
    fn a_new_cutout_is_drawn_in_any_direction() {
        let (a, b) = (pos2(100.0, 50.0), pos2(200.0, 110.0));
        let expected = cut(25.0, 20.0, 75.0, 80.0);
        assert!(near(drag_to_cutout(a, b, frame()).unwrap(), expected));
        assert!(near(drag_to_cutout(b, a, frame()).unwrap(), expected));
        assert!(near(
            drag_to_cutout(pos2(100.0, 110.0), pos2(200.0, 50.0), frame()).unwrap(),
            expected
        ));
    }

    #[test]
    fn a_new_cutout_stays_inside_the_scheme() {
        let c = drag_to_cutout(pos2(0.0, 0.0), pos2(1000.0, 1000.0), frame()).unwrap();
        assert!(near(c, cut(0.0, 0.0, 100.0, 100.0)));
    }

    #[test]
    fn a_short_drag_draws_nothing() {
        let a = pos2(100.0, 50.0);
        assert_eq!(drag_to_cutout(a, a, frame()), None);
        // Long on one axis only.
        assert_eq!(drag_to_cutout(a, pos2(150.0, 50.5), frame()), None);
    }

    #[test]
    fn the_grab_zone_decides_what_a_drag_does() {
        let rect = cutout_in_window(frame(), cut(25.0, 20.0, 75.0, 80.0));
        assert_eq!(drag_kind(rect.center(), rect), DragKind::Move);
        assert_eq!(drag_kind(pos2(0.0, 0.0), rect), DragKind::New);
        assert_eq!(
            drag_kind(pos2(rect.left() + 2.0, rect.center().y), rect),
            DragKind::Resize {
                left: true,
                top: false,
                right: false,
                bottom: false
            }
        );
        assert_eq!(
            drag_kind(pos2(rect.right() + 3.0, rect.bottom() - 1.0), rect),
            DragKind::Resize {
                left: false,
                top: false,
                right: true,
                bottom: true
            }
        );
    }

    #[test]
    fn a_move_keeps_the_size_and_stops_at_the_monitor() {
        let origin = cut(25.0, 20.0, 75.0, 80.0);
        // 20 pt of 200 = 10 %, 10 pt of 100 = 10 %.
        let moved = drag_cutout(DragKind::Move, vec2(20.0, 10.0), origin, frame());
        assert!(near(moved, cut(35.0, 30.0, 85.0, 90.0)));
        let far = drag_cutout(DragKind::Move, vec2(900.0, -900.0), origin, frame());
        assert!(near(far, cut(50.0, 0.0, 100.0, 60.0)));
    }

    #[test]
    fn a_resize_moves_only_the_grabbed_sides_from_where_it_began() {
        let origin = cut(25.0, 20.0, 75.0, 80.0);
        let kind = DragKind::Resize {
            left: false,
            top: true,
            right: true,
            bottom: false,
        };
        let c = drag_cutout(kind, vec2(20.0, 10.0), origin, frame());
        assert!(near(c, cut(25.0, 30.0, 85.0, 80.0)));
        // Past the opposite side the sides swap and the size stays valid.
        let c = drag_cutout(kind, vec2(-1000.0, 1000.0), origin, frame());
        assert!(near(c, cut(0.0, 80.0, 25.0, 100.0)));
    }
}
