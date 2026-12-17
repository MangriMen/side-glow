//! The scaled-down picture of the desktop at the top of the settings.

use crate::colors::ZoneKey;
use crate::colors::bus::ColorBus;
use crate::colors::color::adjust;
use crate::config::{Config, Edge, MonitorId};
use crate::display::layout::{ResolvedOutput, source_monitors};
use crate::display::{MonitorInfo, PxRect};
use crate::i18n::{Key, tr};
use crate::ui::glow::to_color32;
use eframe::egui::{self, Align2, FontId, Rect, Sense, StrokeKind};

/// Scaled-down picture of the virtual desktop. Captured monitors are highlighted, and
/// every glow is drawn as a strip of its live colors.
pub fn monitor_map(
    ui: &mut egui::Ui,
    config: &mut Config,
    monitors: &[MonitorInfo],
    outputs: &[ResolvedOutput],
    bus: &ColorBus,
) {
    let Some(bounds) = monitors.iter().map(|m| m.rect).reduce(|a, b| PxRect {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }) else {
        ui.label(tr(Key::MapNoMonitors));
        return;
    };

    let size = egui::vec2(ui.available_width(), 150.0);
    let (response, painter) = ui.allocate_painter(size, Sense::click());
    let area = response.rect.shrink(8.0);
    let scale = (area.width() / bounds.width() as f32).min(area.height() / bounds.height() as f32);
    let offset =
        area.center() - egui::vec2(bounds.width() as f32, bounds.height() as f32) * scale / 2.0;
    let to_screen = |r: &PxRect| {
        Rect::from_min_max(
            offset + egui::vec2((r.left - bounds.left) as f32, (r.top - bounds.top) as f32) * scale,
            offset
                + egui::vec2(
                    (r.right - bounds.left) as f32,
                    (r.bottom - bounds.top) as f32,
                ) * scale,
        )
        .shrink(1.5)
    };

    let visuals = ui.visuals().clone();
    let sources: Vec<MonitorId> = source_monitors(config, monitors)
        .into_iter()
        .map(|m| m.id.clone())
        .collect();
    let is_source = |m: &MonitorInfo| sources.iter().any(|id| id.matches(&m.id));

    for monitor in monitors {
        let rect = to_screen(&monitor.rect);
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
        let target = to_screen(&output.target.rect);
        let edge = output.config.source_edge.opposite();
        let brightness = output.config.brightness.unwrap_or(config.look.brightness);
        let count = colors.len() as f32;
        for (i, &c) in colors.iter().enumerate() {
            let (t0, t1) = (i as f32 / count, (i + 1) as f32 / count);
            let (from, to) = output.segments.target;
            let (a, b) = (from + (to - from) * t0, from + (to - from) * t1);
            let strip = edge_strip(target, edge, a, b, 5.0);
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
            .and_then(|pos| monitors.iter().find(|m| to_screen(&m.rect).contains(pos)));
        if let Some(monitor) = clicked {
            config.toggle_source(&sources, &monitor.id);
        }
    }
}

/// Strip of `thickness` points along `edge` of `rect`, from fraction `a` to `b`.
fn edge_strip(rect: Rect, edge: Edge, a: f32, b: f32, thickness: f32) -> Rect {
    let along_x = |t: f32| egui::lerp(rect.left()..=rect.right(), t);
    let along_y = |t: f32| egui::lerp(rect.top()..=rect.bottom(), t);
    match edge {
        Edge::Left => Rect::from_x_y_ranges(
            rect.left()..=rect.left() + thickness,
            along_y(a)..=along_y(b),
        ),
        Edge::Right => Rect::from_x_y_ranges(
            rect.right() - thickness..=rect.right(),
            along_y(a)..=along_y(b),
        ),
        Edge::Top => {
            Rect::from_x_y_ranges(along_x(a)..=along_x(b), rect.top()..=rect.top() + thickness)
        }
        Edge::Bottom => Rect::from_x_y_ranges(
            along_x(a)..=along_x(b),
            rect.bottom() - thickness..=rect.bottom(),
        ),
    }
}
