//! A scheme of a source monitor with its black bars, drawn under the bar settings.

use crate::config::{BlackBarsConfig, BlackBarsMode};
use crate::display::layout::{Insets, content_rect};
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

pub fn bars_preview(ui: &mut egui::Ui, bars: &BlackBarsConfig, sources: &[SourceScheme]) {
    for source in sources {
        if source.size.0 == 0 || source.size.1 == 0 {
            continue;
        }
        scheme(ui, bars, source);
    }
}

fn scheme(ui: &mut egui::Ui, bars: &BlackBarsConfig, source: &SourceScheme) {
    let (width, height) = source.size;
    let (x0, y0, x1, y1) = content_rect(width, height, source.insets);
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
    let has_bars = (x0, y0, x1, y1) != (0, 0, width, height);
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
            let long = format!("{px} px · {:.1}%", pct(px, size));
            bar_label(&painter, area, &[&long, &format!("{px} px")], &font);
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
    let sides = format!(
        "top {} · bottom {} · left {} · right {} px",
        i.top, i.bottom, i.left, i.right
    );
    match bars.mode {
        BlackBarsMode::Off => String::new(),
        BlackBarsMode::Manual => format!("Set: {sides}"),
        BlackBarsMode::Auto if !source.reported => {
            "Waiting for a frame. It is checked only while the screen changes.".to_owned()
        }
        BlackBarsMode::Auto if !has_bars => {
            "No bars found. It is checked only while the screen changes.".to_owned()
        }
        BlackBarsMode::Auto => format!("Found: {sides}"),
    }
}
