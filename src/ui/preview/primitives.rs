//! Drawing helpers of the zone preview.

use super::spec::ZoneSpec;
use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Shape, Stroke, StrokeKind, pos2, vec2,
};

/// Distance between the lines that hatch the glow on a bar, in points.
const HATCH_SPACING: f32 = 12.0;

/// The outline of `rect` in dashes of `dash` points with `gap` points between them.
pub(super) fn dashed_rect(
    painter: &egui::Painter,
    rect: Rect,
    stroke: Stroke,
    dash: f32,
    gap: f32,
) {
    let outline = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
        rect.left_top(),
    ];
    painter.extend(Shape::dashed_line(&outline, stroke, dash, gap));
}

/// The lines between the segments of an area.
pub(super) fn segment_dividers(
    painter: &egui::Painter,
    rect: Rect,
    zone: &ZoneSpec,
    stroke: Stroke,
) {
    for i in 1..zone.segments {
        let t = i as f32 / zone.segments as f32;
        if zone.edge.is_vertical() {
            painter.hline(
                rect.x_range(),
                egui::lerp(rect.top()..=rect.bottom(), t),
                stroke,
            );
        } else {
            painter.vline(
                egui::lerp(rect.left()..=rect.right(), t),
                rect.y_range(),
                stroke,
            );
        }
    }
}

/// Diagonal lines over `rect`, so what lies under it still shows.
pub(super) fn hatch(painter: &egui::Painter, rect: Rect, color: Color32) {
    let painter = painter.with_clip_rect(rect);
    let stroke = Stroke::new(1.0, color);
    let mut x = rect.left() - rect.height();
    while x < rect.right() {
        painter.line_segment(
            [pos2(x, rect.bottom()), pos2(x + rect.height(), rect.top())],
            stroke,
        );
        x += HATCH_SPACING;
    }
}

/// Text on a dark rounded plate, so it reads on any picture.
pub(super) fn plate(painter: &egui::Painter, center: Pos2, text: &str, size: f32) {
    let galley =
        painter.layout_no_wrap(text.to_owned(), FontId::proportional(size), Color32::WHITE);
    let rect = Rect::from_center_size(center, galley.size() + vec2(14.0, 8.0));
    painter.rect_filled(rect, 5.0, Color32::from_black_alpha(190));
    painter.galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
}

/// A plate with a colored mark before each line, its top left corner at `origin`.
pub(super) fn legend(painter: &egui::Painter, origin: Pos2, rows: &[(Color32, &str)]) {
    const MARK: f32 = 10.0;
    const GAP: f32 = 8.0;
    const PAD: f32 = 8.0;
    if rows.is_empty() {
        return;
    }
    let galleys: Vec<_> = rows
        .iter()
        .map(|(_, text)| {
            painter.layout_no_wrap(
                (*text).to_owned(),
                FontId::proportional(13.0),
                Color32::WHITE,
            )
        })
        .collect();
    let line = galleys.iter().map(|g| g.size().y).fold(MARK, f32::max) + 4.0;
    let text_width = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max);
    let size = vec2(
        PAD * 2.0 + MARK + GAP + text_width,
        PAD * 2.0 + line * rows.len() as f32 - 4.0,
    );
    let plate = Rect::from_min_size(origin, size);
    painter.rect_filled(plate, 6.0, Color32::from_black_alpha(205));
    for (i, ((color, _), galley)) in rows.iter().zip(galleys).enumerate() {
        let top = plate.top() + PAD + line * i as f32;
        let mark = Rect::from_min_size(pos2(plate.left() + PAD, top), vec2(MARK, MARK));
        painter.rect_stroke(mark, 2.0, Stroke::new(2.0, *color), StrokeKind::Inside);
        let at = pos2(mark.right() + GAP, top + MARK / 2.0);
        painter.galley(
            Align2::LEFT_CENTER.anchor_size(at, galley.size()).min,
            galley,
            Color32::WHITE,
        );
    }
}
