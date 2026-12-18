//! The scaled-down picture of the desktop at the top of the settings.

use crate::colors::ZoneKey;
use crate::colors::bus::ColorBus;
use crate::colors::color::adjust;
use crate::config::{Config, Edge, MonitorId};
use crate::display::layout::{ResolvedOutput, source_monitors};
use crate::display::{MonitorInfo, PxRect};
use crate::i18n::{Key, tr};
use crate::ui::glow::to_color32;
use eframe::egui::{self, Align2, FontId, Rangef, Rect, Sense, StrokeKind};

/// Scaled-down picture of the virtual desktop. Captured monitors are highlighted, and
/// every glow is drawn as a strip of its live colors.
pub fn monitor_map(
    ui: &mut egui::Ui,
    config: &mut Config,
    monitors: &[MonitorInfo],
    outputs: &[ResolvedOutput],
    bus: &ColorBus,
) {
    if monitors.is_empty() {
        ui.label(tr(Key::MapNoMonitors));
        return;
    }

    let size = egui::vec2(ui.available_width(), 150.0);
    let (response, painter) = ui.allocate_painter(size, Sense::click());
    let area = response.rect.shrink(8.0);
    let Some(view) = MapView::fit(monitors, area) else {
        return;
    };

    let visuals = ui.visuals().clone();
    let sources: Vec<MonitorId> = source_monitors(config, monitors)
        .into_iter()
        .map(|m| m.id.clone())
        .collect();
    let is_source = |m: &MonitorInfo| sources.iter().any(|id| id.matches(&m.id));

    for monitor in monitors {
        let rect = view.to_screen(&monitor.rect);
        let (fill, stroke) = if is_source(monitor) {
            (visuals.selection.bg_fill, visuals.selection.stroke)
        } else {
            (
                visuals.faint_bg_color,
                visuals.widgets.noninteractive.bg_stroke,
            )
        };
        painter.rect(rect, 3.0, fill, stroke, StrokeKind::Inside);
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            format!(
                "{}\n{}×{}",
                monitor.id.display_name(),
                monitor.rect.width(),
                monitor.rect.height()
            ),
            FontId::proportional(10.0),
            visuals.text_color(),
        );
    }

    for output in outputs {
        let Some(colors) = bus.latest(ZoneKey::Output(output.key)) else {
            continue;
        };
        let target = view.to_screen(&output.target.rect);
        let edge = output.config.source_edge.opposite();
        let brightness = output.config.brightness.unwrap_or(config.look.brightness);
        for (strip, &c) in
            color_strips(target, edge, output.segments.target, colors.len()).zip(colors.iter())
        {
            let color = adjust(c, brightness, config.look.saturation);
            painter.rect_filled(strip, 0.0, to_color32(color, 1.0));
        }
    }

    let hint = if config.auto_layout {
        tr(Key::HelpMapAuto)
    } else {
        tr(Key::HelpMapManual)
    };
    let response = response.on_hover_text(hint);
    if config.auto_layout && response.clicked() {
        let clicked = response
            .interact_pointer_pos()
            .and_then(|pos| view.monitor_at(monitors, pos));
        if let Some(monitor) = clicked {
            config.toggle_source(&sources, &monitor.id);
        }
    }
}

/// A gap, in points, between neighbouring monitors so they read as separate.
const MONITOR_GAP: f32 = 1.5;

/// How thick, in points, the strip of an output's colors is.
const STRIP_THICKNESS: f32 = 5.0;

/// Where the virtual desktop lands on the map: its bounding box scaled to fit the map area
/// and centered in it.
#[derive(Clone, Copy, Debug)]
struct MapView {
    bounds: PxRect,
    scale: f32,
    offset: egui::Pos2,
}

impl MapView {
    /// The view of `monitors` inside `area`, or `None` when there are no monitors.
    fn fit(monitors: &[MonitorInfo], area: Rect) -> Option<Self> {
        let bounds = monitors.iter().map(|m| m.rect).reduce(|a, b| PxRect {
            left: a.left.min(b.left),
            top: a.top.min(b.top),
            right: a.right.max(b.right),
            bottom: a.bottom.max(b.bottom),
        })?;
        let scale =
            (area.width() / bounds.width() as f32).min(area.height() / bounds.height() as f32);
        let offset =
            area.center() - egui::vec2(bounds.width() as f32, bounds.height() as f32) * scale / 2.0;
        Some(Self {
            bounds,
            scale,
            offset,
        })
    }

    /// The map rectangle of a desktop rectangle, shrunk by `MONITOR_GAP`.
    fn to_screen(self, r: &PxRect) -> Rect {
        let at = |x: i32, y: i32| {
            self.offset
                + egui::vec2((x - self.bounds.left) as f32, (y - self.bounds.top) as f32)
                    * self.scale
        };
        Rect::from_min_max(at(r.left, r.top), at(r.right, r.bottom)).shrink(MONITOR_GAP)
    }

    /// The monitor drawn under `pos`, if any.
    fn monitor_at<'a>(
        &self,
        monitors: &'a [MonitorInfo],
        pos: egui::Pos2,
    ) -> Option<&'a MonitorInfo> {
        monitors
            .iter()
            .find(|m| self.to_screen(&m.rect).contains(pos))
    }
}

/// The `count` strips of an output's colors along `edge` of `target`, spanning the
/// fractions `from..to` of it.
fn color_strips(
    target: Rect,
    edge: Edge,
    (from, to): (f32, f32),
    count: usize,
) -> impl Iterator<Item = Rect> {
    (0..count).map(move |i| {
        let (t0, t1) = (i as f32 / count as f32, (i + 1) as f32 / count as f32);
        edge_strip(
            target,
            edge,
            from + (to - from) * t0,
            from + (to - from) * t1,
            STRIP_THICKNESS,
        )
    })
}

/// Strip of `thickness` points along `edge` of `rect`, from fraction `a` to `b`.
fn edge_strip(rect: Rect, edge: Edge, a: f32, b: f32, thickness: f32) -> Rect {
    let ranges = (rect.x_range(), rect.y_range());
    let (span, depth) = (edge.along(ranges), edge.across(ranges));
    let at = |t: f32| egui::lerp(span.min..=span.max, t);
    let across = if edge.is_far() {
        Rangef::new(depth.max - thickness, depth.max)
    } else {
        Rangef::new(depth.min, depth.min + thickness)
    };
    let (x, y) = edge.to_xy(Rangef::new(at(a), at(b)), across);
    Rect::from_x_y_ranges(x, y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::test_support::monitor;
    use egui::pos2;

    fn assert_rect_near(actual: Rect, expected: Rect) {
        let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
        assert!(
            near(actual.min.x, expected.min.x)
                && near(actual.min.y, expected.min.y)
                && near(actual.max.x, expected.max.x)
                && near(actual.max.y, expected.max.y),
            "{actual:?} is not {expected:?}"
        );
    }

    fn side_by_side() -> [MonitorInfo; 2] {
        [
            monitor("A", PxRect::new(0, 0, 2000, 1000), true),
            monitor("B", PxRect::new(2000, 0, 2000, 1000), false),
        ]
    }

    fn area() -> Rect {
        Rect::from_min_size(pos2(10.0, 20.0), egui::vec2(400.0, 200.0))
    }

    #[test]
    fn no_monitors_have_no_view() {
        assert!(MapView::fit(&[], area()).is_none());
    }

    #[test]
    fn the_desktop_is_centered_and_keeps_its_aspect() {
        let monitors = side_by_side();
        let view = MapView::fit(&monitors, area()).unwrap();
        assert!((view.scale - 0.1).abs() < 1e-6);
        let expected = Rect::from_min_size(pos2(10.0, 70.0), egui::vec2(400.0, 100.0));
        assert_rect_near(view.to_screen(&view.bounds), expected.shrink(MONITOR_GAP));
    }

    #[test]
    fn a_monitor_left_of_the_primary_maps_to_the_left_part() {
        let monitors = [
            monitor("L", PxRect::new(-1920, 0, 1920, 1080), false),
            monitor("P", PxRect::new(0, 0, 1920, 1080), true),
        ];
        let view = MapView::fit(&monitors, area()).unwrap();
        let left = view.to_screen(&monitors[0].rect);
        let primary = view.to_screen(&monitors[1].rect);
        assert!((left.min.x - (area().min.x + MONITOR_GAP)).abs() < 1e-3);
        assert!(left.max.x < area().center().x + 1e-3);
        assert!(primary.min.x > area().center().x - 2.0 * MONITOR_GAP);
    }

    #[test]
    fn a_click_finds_the_monitor_under_it_and_none_in_the_gap_or_outside() {
        let monitors = side_by_side();
        let view = MapView::fit(&monitors, area()).unwrap();
        for monitor in &monitors {
            let center = view.to_screen(&monitor.rect).center();
            let found = view.monitor_at(&monitors, center).unwrap();
            assert_eq!(found.handle, monitor.handle);
        }
        let seam = view.to_screen(&monitors[0].rect).right_center().x + MONITOR_GAP;
        assert!(view.monitor_at(&monitors, pos2(seam, 120.0)).is_none());
        assert!(view.monitor_at(&monitors, pos2(0.0, 0.0)).is_none());
    }

    #[test]
    fn right_edge_strips_split_the_chosen_span_of_the_edge() {
        let target = Rect::from_min_size(pos2(30.0, 40.0), egui::vec2(100.0, 200.0));
        let strips: Vec<Rect> = color_strips(target, Edge::Right, (0.25, 0.75), 2).collect();
        assert_eq!(strips.len(), 2);
        assert_rect_near(
            strips[0],
            Rect::from_min_max(pos2(125.0, 90.0), pos2(130.0, 140.0)),
        );
        assert_rect_near(
            strips[1],
            Rect::from_min_max(pos2(125.0, 140.0), pos2(130.0, 190.0)),
        );
    }

    #[test]
    fn top_edge_strips_run_along_the_top() {
        let target = Rect::from_min_size(pos2(30.0, 40.0), egui::vec2(100.0, 200.0));
        let strips: Vec<Rect> = color_strips(target, Edge::Top, (0.0, 1.0), 2).collect();
        assert_eq!(strips.len(), 2);
        assert_rect_near(
            strips[0],
            Rect::from_min_max(pos2(30.0, 40.0), pos2(80.0, 45.0)),
        );
        assert_rect_near(
            strips[1],
            Rect::from_min_max(pos2(80.0, 40.0), pos2(130.0, 45.0)),
        );
    }
}
