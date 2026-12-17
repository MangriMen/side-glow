//! A scheme of a source monitor with its black bars, drawn under the bar settings.

use crate::config::{BlackBarsConfig, BlackBarsMode, Cutout};
use crate::display::layout::{FrameRect, Insets, content_rect};
use crate::i18n::{Key, tr, tr_args};
use crate::ui::geometry::cutout_in_window;
use eframe::egui::{self, Align2, Color32, FontId, Painter, Pos2, Rect, Sense, Shape, Stroke};

/// Tallest scheme, in points.
const MAX_HEIGHT: f32 = 140.0;
const BAR_FILL: Color32 = Color32::from_rgb(14, 14, 14);
const BAR_TEXT: Color32 = Color32::from_rgb(200, 200, 200);

/// A source monitor and the bars it has now.
pub struct SourceScheme {
    pub name: String,
    pub size: (u32, u32),
    pub insets: Insets,
    /// Auto mode only: whether the capture has reported bars (even none) yet.
    pub reported: bool,
}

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
fn cutout_editor(ui: &egui::Ui, painter: &Painter, frame: Rect, id: egui::Id, cutout: &mut Cutout) {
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

/// `cutout` is `Some` while the glow on the bars keeps an area free: it is drawn on each
/// scheme and can be edited there. The schemes are of the source monitors, whether their
/// bars have a glow or not.
pub fn bars_preview(
    ui: &mut egui::Ui,
    bars: &BlackBarsConfig,
    sources: &[SourceScheme],
    mut cutout: Option<&mut Cutout>,
) {
    for (index, source) in sources.iter().enumerate() {
        if source.size.0 == 0 || source.size.1 == 0 {
            continue;
        }
        scheme(ui, bars, source, index, cutout.as_deref_mut());
    }
}

#[expect(clippy::too_many_lines, reason = "split in stage 10c of the refactor")]
fn scheme(
    ui: &mut egui::Ui,
    bars: &BlackBarsConfig,
    source: &SourceScheme,
    index: usize,
    cutout: Option<&mut Cutout>,
) {
    let (width, height) = source.size;
    let content = content_rect(width, height, source.insets);
    let FrameRect {
        left: x0,
        top: y0,
        right: x1,
        bottom: y1,
    } = content;
    let aspect = width as f32 / height as f32;
    let (mut w, mut h) = (MAX_HEIGHT * aspect, MAX_HEIGHT);
    if w > ui.available_width() {
        (w, h) = (ui.available_width(), ui.available_width() / aspect);
    }

    ui.label(format!("{} ({width}×{height})", source.name));
    let (response, painter) =
        ui.allocate_painter(egui::vec2(ui.available_width(), h), Sense::hover());
    let frame = Rect::from_center_size(response.rect.center(), egui::vec2(w, h));
    let scale = w / width as f32;
    let at = |x: u32, y: u32| {
        Pos2::new(
            frame.left() + x as f32 * scale,
            frame.top() + y as f32 * scale,
        )
    };
    let picture = Rect::from_min_max(at(x0, y0), at(x1, y1));

    let visuals = ui.visuals();
    painter.rect_filled(frame, 2.0, BAR_FILL);
    painter.rect_filled(picture, 0.0, visuals.selection.bg_fill);
    let has_bars = content != FrameRect::whole(width, height);
    if has_bars {
        painter.rect_stroke(
            picture,
            0.0,
            visuals.selection.stroke,
            egui::StrokeKind::Inside,
        );
    }
    painter.rect_stroke(
        frame,
        2.0,
        visuals.widgets.noninteractive.bg_stroke,
        egui::StrokeKind::Outside,
    );

    if bars.mode == BlackBarsMode::Auto {
        let line = Stroke::new(1.0, Color32::from_white_alpha(90));
        let (dx, dy) = (w * bars.min_size_pct / 100.0, h * bars.min_size_pct / 100.0);
        let lines = [
            [
                Pos2::new(frame.left(), frame.top() + dy),
                Pos2::new(frame.right(), frame.top() + dy),
            ],
            [
                Pos2::new(frame.left(), frame.bottom() - dy),
                Pos2::new(frame.right(), frame.bottom() - dy),
            ],
            [
                Pos2::new(frame.left() + dx, frame.top()),
                Pos2::new(frame.left() + dx, frame.bottom()),
            ],
            [
                Pos2::new(frame.right() - dx, frame.top()),
                Pos2::new(frame.right() - dx, frame.bottom()),
            ],
        ];
        for points in lines {
            painter.extend(Shape::dashed_line(&points, line, 3.0, 3.0));
        }
    }

    let font = FontId::proportional(11.0);
    let pct = |px: u32, size: u32| px as f32 * 100.0 / size as f32;
    let (top, bottom, left, right) = (y0, height - y1, x0, width - x1);
    let sides = [
        (
            top,
            height,
            Rect::from_min_max(frame.min, Pos2::new(frame.right(), picture.top())),
        ),
        (
            bottom,
            height,
            Rect::from_min_max(Pos2::new(frame.left(), picture.bottom()), frame.max),
        ),
        (
            left,
            width,
            Rect::from_min_max(frame.min, Pos2::new(picture.left(), frame.bottom())),
        ),
        (
            right,
            width,
            Rect::from_min_max(Pos2::new(picture.right(), frame.top()), frame.max),
        ),
    ];
    for (px, size, area) in sides {
        if px > 0 {
            let unit = tr(Key::UnitPx);
            let long = format!("{px}{unit} · {:.1}%", pct(px, size));
            bar_label(&painter, area, &[&long, &format!("{px}{unit}")], &font);
        }
    }

    let ratio = (x1 - x0) as f32 / (y1 - y0) as f32;
    let center = format!("{}×{} · {ratio:.2}:1", x1 - x0, y1 - y0);
    painter.text(
        picture.center(),
        Align2::CENTER_CENTER,
        center,
        font,
        ui.visuals().strong_text_color(),
    );

    if let Some(cutout) = cutout {
        let id = ui.scope_id().with(("cutout", index));
        cutout_editor(ui, &painter, frame, id, cutout);
    }

    ui.weak(status(bars, source, has_bars));
    ui.add_space(4.0);
}

/// Writes the first of `texts` that fits `area`, centered.
fn bar_label(painter: &Painter, area: Rect, texts: &[&str], font: &FontId) {
    for text in texts {
        let galley = painter.layout_no_wrap((*text).to_owned(), font.clone(), BAR_TEXT);
        if galley.size().x <= area.width() - 4.0 && galley.size().y <= area.height() {
            painter.galley(area.center() - galley.size() / 2.0, galley, BAR_TEXT);
            return;
        }
    }
}

fn status(bars: &BlackBarsConfig, source: &SourceScheme, has_bars: bool) -> String {
    let i = source.insets;
    let sides = tr_args(
        Key::BarsStatusSides,
        &[
            ("top", &i.top),
            ("bottom", &i.bottom),
            ("left", &i.left),
            ("right", &i.right),
        ],
    );
    match bars.mode {
        BlackBarsMode::Off => String::new(),
        BlackBarsMode::Manual => tr_args(Key::BarsStatusSet, &[("sides", &sides)]),
        BlackBarsMode::Auto if !source.reported => tr(Key::BarsStatusWaiting).to_owned(),
        BlackBarsMode::Auto if !has_bars => tr(Key::BarsStatusNone).to_owned(),
        BlackBarsMode::Auto => tr_args(Key::BarsStatusFound, &[("sides", &sides)]),
    }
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
