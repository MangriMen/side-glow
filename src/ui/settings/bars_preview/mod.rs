//! A scheme of a source monitor with its black bars, drawn under the bar settings.

mod cutout;
mod layout;

use crate::config::{BlackBarsConfig, BlackBarsMode, Cutout, Edge};
use crate::display::layout::{FrameRect, Insets, content_rect};
use crate::i18n::{Key, tr, tr_args};
use cutout::cutout_editor;
use eframe::egui::{self, Align2, Color32, FontId, Painter, Rect, Sense, Shape, Stroke};
use layout::{bar_area, min_size_line, picture_rect, scheme_size};

const BAR_FILL: Color32 = Color32::from_rgb(14, 14, 14);
const BAR_TEXT: Color32 = Color32::from_rgb(200, 200, 200);
/// The order the bars are drawn in.
const EDGES: [Edge; 4] = [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right];

/// A source monitor and the bars it has now.
pub struct SourceScheme {
    pub name: String,
    pub size: (u32, u32),
    pub insets: Insets,
    /// Auto mode only: whether the capture has reported bars (even none) yet.
    pub reported: bool,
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

fn scheme(
    ui: &mut egui::Ui,
    bars: &BlackBarsConfig,
    source: &SourceScheme,
    index: usize,
    cutout: Option<&mut Cutout>,
) {
    let (width, height) = source.size;
    let content = content_rect(width, height, source.insets);
    let size = scheme_size(source.size, ui.available_width());

    ui.label(format!("{} ({width}×{height})", source.name));
    let (response, painter) =
        ui.allocate_painter(egui::vec2(ui.available_width(), size.y), Sense::hover());
    let frame = Rect::from_center_size(response.rect.center(), size);
    let picture = picture_rect(frame, source.size, content);

    let has_bars = content != FrameRect::whole(width, height);
    paint_monitor(ui.visuals(), &painter, frame, picture, has_bars);
    if bars.mode == BlackBarsMode::Auto {
        paint_min_size_lines(&painter, frame, bars.min_size_pct);
    }
    let font = FontId::proportional(11.0);
    paint_bar_labels(
        &painter,
        frame,
        picture,
        source.size,
        content.insets_in(width, height),
        &font,
    );
    paint_picture_label(ui, &painter, picture, content, font);

    if let Some(cutout) = cutout {
        let id = ui.scope_id().with(("cutout", index));
        cutout_editor(ui, &painter, frame, id, cutout);
    }

    ui.weak(status(bars, source, has_bars));
    ui.add_space(4.0);
}

/// The monitor as the color of the bars, the picture on it and their outlines.
fn paint_monitor(
    visuals: &egui::Visuals,
    painter: &Painter,
    frame: Rect,
    picture: Rect,
    has_bars: bool,
) {
    painter.rect_filled(frame, 2.0, BAR_FILL);
    painter.rect_filled(picture, 0.0, visuals.selection.bg_fill);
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
}

/// Marks on each side how thin a bar the automatic detection ignores.
fn paint_min_size_lines(painter: &Painter, frame: Rect, min_size_pct: f32) {
    let stroke = Stroke::new(1.0, Color32::from_white_alpha(90));
    for edge in EDGES {
        let points = min_size_line(frame, edge, min_size_pct);
        painter.extend(Shape::dashed_line(&points, stroke, 3.0, 3.0));
    }
}

/// Writes the size of each bar that exists in its area.
fn paint_bar_labels(
    painter: &Painter,
    frame: Rect,
    picture: Rect,
    size: (u32, u32),
    insets: Insets,
    font: &FontId,
) {
    let unit = tr(Key::UnitPx);
    for edge in EDGES {
        let px = insets.side(edge);
        if px == 0 {
            continue;
        }
        let pct = px as f32 * 100.0 / edge.across(size) as f32;
        let long = format!("{px}{unit} · {pct:.1}%");
        let area = bar_area(frame, picture, edge);
        bar_label(painter, area, &[&long, &format!("{px}{unit}")], font);
    }
}

/// Writes the size and the aspect ratio of the picture at its center.
fn paint_picture_label(
    ui: &egui::Ui,
    painter: &Painter,
    picture: Rect,
    content: FrameRect,
    font: FontId,
) {
    let (w, h) = (content.width(), content.height());
    let ratio = w as f32 / h as f32;
    painter.text(
        picture.center(),
        Align2::CENTER_CENTER,
        format!("{w}×{h} · {ratio:.2}:1"),
        font,
        ui.visuals().strong_text_color(),
    );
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
