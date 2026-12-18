//! Drawing of the zone preview, layer by layer.

use super::layout::{Mark, PictureLayout, depth, legend_rows, summary};
use super::primitives::{dashed_rect, hatch, legend, plate, segment_dividers};
use super::spec::{PreviewSpec, Sampling, ZoneSpec};
use crate::display::PxRect;
use crate::i18n::{Key, tr};
use crate::ui::geometry::{cutout_in_window, rect_in_window};
use eframe::egui::{self, Color32, Rect, Stroke, StrokeKind, vec2};

/// The areas sampled for the glow of an output.
const ZONE_COLOR: Color32 = Color32::from_rgb(255, 70, 70);
/// The outline of the picture, without the bars.
const CONTENT_COLOR: Color32 = Color32::from_rgb(0, 220, 255);
/// The edges of the picture sampled for the glow on the bars, and the bars with that glow.
const SAMPLING_COLOR: Color32 = Color32::from_rgb(255, 190, 40);
/// The area of the bars kept free of the glow.
const CUTOUT_COLOR: Color32 = Color32::from_rgb(235, 235, 235);

fn mark_color(mark: Mark) -> Color32 {
    match mark {
        Mark::Zone => ZONE_COLOR,
        Mark::Sampling | Mark::Hatched => SAMPLING_COLOR,
        Mark::HiddenMarks => Color32::GRAY,
        Mark::Cutout => CUTOUT_COLOR,
        Mark::Picture => CONTENT_COLOR,
    }
}

pub(super) fn paint(ui: &egui::Ui, spec: &PreviewSpec) {
    let painter = ui.painter();
    let monitor = ui.max_rect();
    let size = spec.rect.size_u32();
    // Pixels of the monitor as points in this window, whatever its scale is now.
    let to_pt = |rect: PxRect| rect_in_window(monitor, size, rect);
    let layout = PictureLayout::of(spec);

    if layout.has_bars {
        picture(painter, &to_pt, &layout);
    }
    if let Some(sampling) = &spec.sampling {
        bars_glow(painter, &to_pt, monitor, spec, sampling);
    }
    zones(painter, &to_pt, &spec.zones);

    let picture_pt = to_pt(layout.picture);
    plate(
        painter,
        picture_pt.center(),
        &summary(spec.mode, layout.used, layout.has_bars),
        14.0,
    );
    let rows: Vec<_> = legend_rows(spec, layout.has_bars)
        .into_iter()
        .map(|mark| (mark_color(mark), mark.label()))
        .collect();
    legend(painter, picture_pt.left_top() + vec2(12.0, 12.0), &rows);
}

/// The picture and what was cut off around it, each bar with its thickness in pixels.
fn picture(painter: &egui::Painter, to_pt: &impl Fn(PxRect) -> Rect, layout: &PictureLayout) {
    dashed_rect(
        painter,
        to_pt(layout.picture),
        Stroke::new(1.5, CONTENT_COLOR),
        8.0,
        5.0,
    );
    for &(rect, thickness) in &layout.labeled_bars {
        plate(painter, to_pt(rect).center(), &px_label(thickness), 14.0);
    }
}

/// The bars with the glow, the edges sampled for it and the area kept free of it.
fn bars_glow(
    painter: &egui::Painter,
    to_pt: &impl Fn(PxRect) -> Rect,
    monitor: Rect,
    spec: &PreviewSpec,
    sampling: &Sampling,
) {
    // Under the red areas, which are on the same edge when an output looks at it.
    for bar in &sampling.bars {
        let rect = to_pt(*bar);
        hatch(painter, rect, SAMPLING_COLOR.gamma_multiply(0.45));
        painter.rect_stroke(
            rect,
            0.0,
            Stroke::new(1.0, SAMPLING_COLOR.gamma_multiply(0.7)),
            StrokeKind::Inside,
        );
    }
    for zone in &sampling.zones {
        let rect = to_pt(zone.rect);
        let divider = Stroke::new(1.0, SAMPLING_COLOR.gamma_multiply(0.55));
        segment_dividers(painter, rect, zone, divider);
        dashed_rect(painter, rect, Stroke::new(1.5, SAMPLING_COLOR), 6.0, 4.0);
        // Where an output samples the same edge, its own label is enough.
        if !spec.zones.iter().any(|z| z.edge == zone.edge) {
            plate(painter, rect.center(), &px_label(depth(zone)), 13.0);
        }
    }
    if let Some(cutout) = sampling.cutout {
        let rect = cutout_in_window(monitor, cutout);
        dashed_rect(painter, rect, Stroke::new(2.0, CUTOUT_COLOR), 7.0, 4.0);
        plate(
            painter,
            rect.left_top() + vec2(36.0, 12.0),
            tr(Key::PreviewKeptFree),
            12.0,
        );
    }
}

/// The areas sampled for the outputs.
fn zones(painter: &egui::Painter, to_pt: &impl Fn(PxRect) -> Rect, zones: &[ZoneSpec]) {
    for zone in zones {
        let rect = to_pt(zone.rect);
        painter.rect_filled(rect, 0.0, ZONE_COLOR.gamma_multiply(0.14));
        let divider = Stroke::new(1.0, ZONE_COLOR.gamma_multiply(0.6));
        segment_dividers(painter, rect, zone, divider);
        painter.rect_stroke(rect, 0.0, Stroke::new(2.0, ZONE_COLOR), StrokeKind::Inside);
        // The depth of the area, the part that is sampled across the edge.
        plate(painter, rect.center(), &px_label(depth(zone)), 13.0);
    }
}

/// A size in pixels, with the unit.
fn px_label(px: impl std::fmt::Display) -> String {
    format!("{px}{}", tr(Key::UnitPx))
}
