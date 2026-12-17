//! A transparent, click-through layer over a source monitor that shows what is sampled:
//! the areas for the glows of the outputs, the four edges of the picture for the glow on the
//! bars (and where that glow lies), the black bars in use and their sizes in pixels.

use super::geometry::{cutout_in_window, rect_in_window};
use super::overlay::{CaptureExclusion, OverlayState, overlay_builder};
use crate::colors::SourceId;
use crate::config::{BlackBarsMode, CaptureConfig, Config, Cutout, Edge};
use crate::display::PxRect;
use crate::display::layout::{
    Insets, PreviewGroup, bar_rects, capture_zone_in, content_rect, zone_rect,
};
use crate::i18n::{self, Key, Lang, tr, tr_args};
use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Shape, Stroke, StrokeKind, ViewportId, pos2, vec2,
};
use parking_lot::Mutex;
use std::sync::Arc;

/// Areas sampled for the glow of an output.
const ZONE_COLOR: Color32 = Color32::from_rgb(255, 70, 70);
const CONTENT_COLOR: Color32 = Color32::from_rgb(0, 220, 255);
/// The edges of the picture sampled for the glow on the bars, and where that glow lies.
const SAMPLING_COLOR: Color32 = Color32::from_rgb(255, 190, 40);
const CUTOUT_COLOR: Color32 = Color32::from_rgb(235, 235, 235);
/// Bars thinner than this (in pixels) get no label: it wouldn't fit.
const MIN_LABELED_BAR: i32 = 14;
/// Distance between the lines that hatch the glow on a bar, in points.
const HATCH_SPACING: f32 = 12.0;

/// One sampled area, in pixels of the source monitor (its top left is the origin).
#[derive(Clone, Debug, PartialEq)]
pub struct ZoneSpec {
    pub rect: PxRect,
    pub segments: u32,
    /// The edge of the picture it lies along; the segments follow the y axis on the left and
    /// right ones, x on the others.
    pub edge: Edge,
}

/// What belongs to the glow on the bars of a source monitor.
#[derive(Clone, Debug, PartialEq)]
pub struct Sampling {
    /// The four edges of the picture, as `add_bars_zones` samples them.
    pub zones: Vec<ZoneSpec>,
    /// Whether the marks in the bars (the bars themselves and the cutout) are drawn. They are
    /// only while the layer is kept out of the capture: Auto would see them in the bars, and
    /// lose the bars.
    pub in_bars: bool,
    /// The bars with the glow, in pixels of the monitor; empty unless `in_bars`.
    pub bars: Vec<PxRect>,
    /// The area kept free of the glow; `None` when that is off or `!in_bars`.
    pub cutout: Option<Cutout>,
}

/// `cutout`: the normalized cutout when it is on. `in_bars`: see `Sampling::in_bars`.
pub fn bars_sampling(
    size: (u32, u32),
    insets: Insets,
    capture: &CaptureConfig,
    cutout: Option<Cutout>,
    in_bars: bool,
) -> Sampling {
    let content = content_rect(size.0, size.1, insets);
    let zones = Edge::ALL
        .into_iter()
        .map(|edge| {
            let (x0, y0, x1, y1) = capture_zone_in(content, edge, capture.zone_depth_px);
            ZoneSpec {
                rect: PxRect {
                    left: x0 as i32,
                    top: y0 as i32,
                    right: x1 as i32,
                    bottom: y1 as i32,
                },
                segments: capture.segments,
                edge,
            }
        })
        .collect();
    Sampling {
        zones,
        in_bars,
        bars: if in_bars {
            bar_rects(size, insets).iter().map(|b| b.rect).collect()
        } else {
            Vec::new()
        },
        cutout: cutout.filter(|_| in_bars),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreviewSpec {
    pub source: SourceId,
    pub title: String,
    /// The whole source monitor, in desktop pixels.
    pub rect: PxRect,
    pub scale: f32,
    /// The black bars the capture uses, see `source_insets`.
    pub insets: Insets,
    pub mode: BlackBarsMode,
    /// The areas sampled for the outputs.
    pub zones: Vec<ZoneSpec>,
    /// Only for a monitor with the glow on its bars.
    pub sampling: Option<Sampling>,
    /// The texts are drawn in this language; a change redraws the layer.
    pub language: Lang,
    pub hide_from_capture: bool,
}

impl PreviewSpec {
    /// `insets`: what `source_insets` says for the monitor.
    pub fn new(group: &PreviewGroup, insets: Insets, config: &Config) -> Self {
        let src = group.source.rect;
        let size = src.size_u32();
        let sampling = group.bars_glow.then(|| {
            bars_sampling(
                size,
                insets,
                &config.capture,
                config.bars_glow.active_cutout(),
                config.hide_preview_from_capture,
            )
        });
        let source = SourceId::of(group.source);
        Self {
            source,
            title: format!("SideGlow zone {:016x}", source.raw()),
            rect: src,
            scale: group.source.scale,
            insets,
            mode: config.capture.black_bars.mode,
            zones: group
                .outputs
                .iter()
                .map(|output| {
                    let zone = zone_rect(output, insets);
                    ZoneSpec {
                        rect: PxRect {
                            left: zone.left - src.left,
                            top: zone.top - src.top,
                            right: zone.right - src.left,
                            bottom: zone.bottom - src.top,
                        },
                        segments: output.segment_count,
                        edge: output.config.source_edge,
                    }
                })
                .collect(),
            sampling,
            language: i18n::current(),
            hide_from_capture: config.hide_preview_from_capture,
        }
    }

    fn viewport_id(&self) -> ViewportId {
        ViewportId::from_hash_of(("sideglow-zone", self.source.raw()))
    }
}

pub struct ZonePreview {
    spec: Arc<PreviewSpec>,
    state: Arc<Mutex<OverlayState>>,
}

impl ZonePreview {
    pub fn new(spec: PreviewSpec) -> Self {
        let preview = Self {
            spec: Arc::new(spec),
            state: Arc::default(),
        };
        preview.state.lock().raise_to_top();
        preview
    }

    /// A changed layer is put back above the other overlays: a window made after this one
    /// (the glow on the bars) would be over it, and the marks in the bars would be hidden.
    pub fn set_spec(&mut self, spec: PreviewSpec) -> bool {
        if *self.spec == spec {
            return false;
        }
        self.spec = Arc::new(spec);
        self.state.lock().raise_to_top();
        true
    }

    /// WORKAROUND: immediate, not deferred — see the comment on `GlowWindow::show`.
    pub fn show(&self, ctx: &egui::Context) {
        let spec = self.spec.clone();
        let state = self.state.clone();
        let builder = overlay_builder(&spec.title, spec.rect, spec.scale, true);
        ctx.show_viewport_immediate(spec.viewport_id(), builder, move |ui, _| {
            state.lock().update(
                ui.ctx(),
                &spec.title,
                spec.rect,
                CaptureExclusion::Setting(spec.hide_from_capture),
                false,
                true,
            );
            paint(ui, &spec);
        });
    }

    pub fn request_repaint(&self, ctx: &egui::Context) {
        ctx.request_repaint_of(self.spec.viewport_id());
    }
}

#[expect(clippy::too_many_lines, reason = "split in stage 10a of the refactor")]
fn paint(ui: &egui::Ui, spec: &PreviewSpec) {
    let painter = ui.painter();
    let monitor = ui.max_rect();
    let size = spec.rect.size_u32();
    // Pixels of the monitor as points in this window, whatever its scale is now.
    let to_pt = |rect: PxRect| rect_in_window(monitor, size, rect);
    let (width, height) = (size.0 as i32, size.1 as i32);
    let (cx0, cy0, cx1, cy1) = content_rect(size.0, size.1, spec.insets);
    let (cx0, cy0, cx1, cy1) = (cx0 as i32, cy0 as i32, cx1 as i32, cy1 as i32);
    let picture = PxRect {
        left: cx0,
        top: cy0,
        right: cx1,
        bottom: cy1,
    };

    // The picture and what was cut off around it.
    let has_bars = (cx0, cy0, cx1, cy1) != (0, 0, width, height);
    if has_bars {
        let c = to_pt(picture);
        let outline = [
            c.left_top(),
            c.right_top(),
            c.right_bottom(),
            c.left_bottom(),
            c.left_top(),
        ];
        painter.extend(Shape::dashed_line(
            &outline,
            Stroke::new(1.5, CONTENT_COLOR),
            8.0,
            5.0,
        ));
        // Each bar with its thickness in pixels.
        let bars = [
            (
                PxRect {
                    left: 0,
                    top: 0,
                    right: width,
                    bottom: cy0,
                },
                cy0,
            ),
            (
                PxRect {
                    left: 0,
                    top: cy1,
                    right: width,
                    bottom: height,
                },
                height - cy1,
            ),
            (
                PxRect {
                    left: 0,
                    top: cy0,
                    right: cx0,
                    bottom: cy1,
                },
                cx0,
            ),
            (
                PxRect {
                    left: cx1,
                    top: cy0,
                    right: width,
                    bottom: cy1,
                },
                width - cx1,
            ),
        ];
        for (rect, thickness) in bars {
            if thickness >= MIN_LABELED_BAR {
                plate(
                    painter,
                    to_pt(rect).center(),
                    &format!("{thickness}{}", tr(Key::UnitPx)),
                    14.0,
                );
            }
        }
    }

    if let Some(sampling) = &spec.sampling {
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
            painter.extend(Shape::dashed_line(
                &[
                    rect.left_top(),
                    rect.right_top(),
                    rect.right_bottom(),
                    rect.left_bottom(),
                    rect.left_top(),
                ],
                Stroke::new(1.5, SAMPLING_COLOR),
                6.0,
                4.0,
            ));
            // Where an output samples the same edge, its own label is enough.
            if !spec.zones.iter().any(|z| z.edge == zone.edge) {
                plate(
                    painter,
                    rect.center(),
                    &format!("{}{}", depth(zone), tr(Key::UnitPx)),
                    13.0,
                );
            }
        }
        if let Some(cutout) = sampling.cutout {
            let rect = cutout_in_window(monitor, cutout);
            painter.extend(Shape::dashed_line(
                &[
                    rect.left_top(),
                    rect.right_top(),
                    rect.right_bottom(),
                    rect.left_bottom(),
                    rect.left_top(),
                ],
                Stroke::new(2.0, CUTOUT_COLOR),
                7.0,
                4.0,
            ));
            plate(
                painter,
                rect.left_top() + vec2(36.0, 12.0),
                tr(Key::PreviewKeptFree),
                12.0,
            );
        }
    }

    for zone in &spec.zones {
        let rect = to_pt(zone.rect);
        painter.rect_filled(rect, 0.0, ZONE_COLOR.gamma_multiply(0.14));
        let divider = Stroke::new(1.0, ZONE_COLOR.gamma_multiply(0.6));
        segment_dividers(painter, rect, zone, divider);
        painter.rect_stroke(rect, 0.0, Stroke::new(2.0, ZONE_COLOR), StrokeKind::Inside);
        // The depth of the area, the part that is sampled across the edge.
        plate(
            painter,
            rect.center(),
            &format!("{}{}", depth(zone), tr(Key::UnitPx)),
            13.0,
        );
    }

    let picture_pt = to_pt(picture);
    // The bars as the capture clamps them.
    let used = Insets {
        top: cy0 as u32,
        bottom: (height - cy1) as u32,
        left: cx0 as u32,
        right: (width - cx1) as u32,
    };
    plate(
        painter,
        picture_pt.center(),
        &summary(spec.mode, used, has_bars),
        14.0,
    );
    legend(
        painter,
        picture_pt.left_top() + vec2(12.0, 12.0),
        &legend_rows(spec, has_bars),
    );
}

/// The thickness of an area across its edge.
fn depth(zone: &ZoneSpec) -> i32 {
    if zone.edge.is_vertical() {
        zone.rect.width()
    } else {
        zone.rect.height()
    }
}

/// The lines between the segments of an area.
fn segment_dividers(painter: &egui::Painter, rect: Rect, zone: &ZoneSpec, stroke: Stroke) {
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
fn hatch(painter: &egui::Painter, rect: Rect, color: Color32) {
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

/// What the colors mean, for the ones in use.
fn legend_rows(spec: &PreviewSpec, has_bars: bool) -> Vec<(Color32, &'static str)> {
    let mut rows = Vec::new();
    if !spec.zones.is_empty() {
        rows.push((ZONE_COLOR, tr(Key::LegendZone)));
    }
    if let Some(sampling) = &spec.sampling {
        rows.push((SAMPLING_COLOR, tr(Key::LegendSampling)));
        if !sampling.in_bars {
            rows.push((Color32::GRAY, tr(Key::LegendHiddenMarks)));
        } else if !sampling.bars.is_empty() {
            rows.push((SAMPLING_COLOR, tr(Key::LegendHatched)));
        }
        if sampling.cutout.is_some() {
            rows.push((CUTOUT_COLOR, tr(Key::LegendCutout)));
        }
    }
    if has_bars {
        rows.push((CONTENT_COLOR, tr(Key::LegendPicture)));
    }
    rows
}

/// What the capture does about black bars, for the middle of the picture.
fn summary(mode: BlackBarsMode, insets: Insets, has_bars: bool) -> String {
    let name = match mode {
        BlackBarsMode::Off => return tr(Key::SummaryOff).to_owned(),
        BlackBarsMode::Auto => tr(Key::Auto).to_lowercase(),
        BlackBarsMode::Manual => tr(Key::Manual).to_lowercase(),
    };
    if !has_bars {
        return tr_args(Key::SummaryNone, &[("mode", &name)]);
    }
    tr_args(
        Key::SummaryBars,
        &[
            ("mode", &name),
            ("top", &insets.top),
            ("bottom", &insets.bottom),
            ("left", &insets.left),
            ("right", &insets.right),
        ],
    )
}

/// Text on a dark rounded plate, so it reads on any picture.
fn plate(painter: &egui::Painter, center: Pos2, text: &str, size: f32) {
    let galley =
        painter.layout_no_wrap(text.to_owned(), FontId::proportional(size), Color32::WHITE);
    let rect = Rect::from_center_size(center, galley.size() + vec2(14.0, 8.0));
    painter.rect_filled(rect, 5.0, Color32::from_black_alpha(190));
    painter.galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
}

/// A plate with a colored mark before each line, its top left corner at `origin`.
fn legend(painter: &egui::Painter, origin: Pos2, rows: &[(Color32, &str)]) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{CaptureConfig, GlowMode};
    use crate::display::MonitorInfo;
    use crate::display::layout::resolve;
    use crate::display::test_support::{Change, center_and_right, center_to_right};

    fn capture(depth: u32, segments: u32) -> CaptureConfig {
        CaptureConfig {
            zone_depth_px: depth,
            segments,
            ..Default::default()
        }
    }

    fn zone(sampling: &Sampling, edge: Edge) -> &ZoneSpec {
        sampling.zones.iter().find(|z| z.edge == edge).unwrap()
    }

    #[test]
    fn the_edges_are_sampled_inside_the_picture() {
        let insets = Insets {
            top: 100,
            bottom: 100,
            left: 0,
            right: 0,
        };
        let s = bars_sampling((1920, 1080), insets, &capture(40, 6), None, true);
        assert_eq!(s.zones.len(), 4);
        // The picture is y 100..980.
        assert_eq!(
            zone(&s, Edge::Top).rect,
            PxRect {
                left: 0,
                top: 100,
                right: 1920,
                bottom: 140
            }
        );
        assert_eq!(
            zone(&s, Edge::Bottom).rect,
            PxRect {
                left: 0,
                top: 940,
                right: 1920,
                bottom: 980
            }
        );
        assert_eq!(
            zone(&s, Edge::Left).rect,
            PxRect {
                left: 0,
                top: 100,
                right: 40,
                bottom: 980
            }
        );
        assert_eq!(
            zone(&s, Edge::Right).rect,
            PxRect {
                left: 1880,
                top: 100,
                right: 1920,
                bottom: 980
            }
        );
        assert!(s.zones.iter().all(|z| z.segments == 6));
    }

    #[test]
    fn a_deep_area_stays_inside_a_small_picture() {
        // The picture is y 400..680, 280 px high.
        let insets = Insets {
            top: 400,
            bottom: 400,
            left: 0,
            right: 0,
        };
        let s = bars_sampling((1920, 1080), insets, &capture(1000, 4), None, true);
        let top = zone(&s, Edge::Top).rect;
        assert_eq!((top.top, top.bottom), (400, 680));
    }

    #[test]
    fn the_bars_are_marked_only_while_the_layer_is_hidden_from_the_capture() {
        let insets = Insets {
            top: 100,
            bottom: 100,
            left: 0,
            right: 0,
        };
        let cutout = Some(Cutout::default());
        let shown = bars_sampling((1920, 1080), insets, &capture(40, 4), cutout, true);
        assert_eq!(shown.bars.len(), 2);
        assert_eq!(
            shown.bars[0],
            PxRect {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 100
            }
        );
        assert_eq!(shown.cutout, cutout);

        let hidden = bars_sampling((1920, 1080), insets, &capture(40, 4), cutout, false);
        assert!(hidden.bars.is_empty());
        assert_eq!(hidden.cutout, None);
        // The sampled edges are inside the picture, so they stay.
        assert_eq!(hidden.zones, shown.zones);
    }

    #[test]
    fn no_bars_no_marks_but_the_edges_of_the_whole_screen() {
        let s = bars_sampling((1920, 1080), Insets::default(), &capture(40, 4), None, true);
        assert!(s.bars.is_empty());
        assert_eq!(zone(&s, Edge::Top).rect.top, 0);
        assert_eq!(zone(&s, Edge::Right).rect.right, 1920);
    }

    #[test]
    fn the_legend_names_only_what_is_drawn() {
        let mut spec = PreviewSpec {
            source: SourceId::test(1),
            title: String::new(),
            rect: PxRect::new(0, 0, 1920, 1080),
            scale: 1.0,
            insets: Insets::default(),
            mode: BlackBarsMode::Off,
            zones: Vec::new(),
            sampling: None,
            language: Lang::En,
            hide_from_capture: true,
        };
        assert!(legend_rows(&spec, false).is_empty());
        spec.sampling = Some(bars_sampling(
            (1920, 1080),
            Insets::symmetric(100, 0),
            &capture(40, 4),
            Some(Cutout::default()),
            true,
        ));
        let rows = legend_rows(&spec, true);
        assert_eq!(rows.len(), 4);
        // Without the hiding, the marks are not drawn and the legend says why.
        spec.sampling = Some(bars_sampling(
            (1920, 1080),
            Insets::symmetric(100, 0),
            &capture(40, 4),
            Some(Cutout::default()),
            false,
        ));
        let rows = legend_rows(&spec, true);
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().any(|(_, t)| *t == tr(Key::LegendHiddenMarks)));
    }

    // The marks in the bars (and so the cutout) are only there while the preview is hidden
    // from the capture, so that is on in the base config.
    fn base_config() -> Config {
        let mut config = center_to_right();
        config.hide_preview_from_capture = true;
        config
    }

    fn preview_of(
        config: &Config,
        monitors: &[MonitorInfo],
        insets: Insets,
        bars_glow: bool,
    ) -> PreviewSpec {
        let outputs = resolve(config, monitors);
        let group = PreviewGroup {
            source: &monitors[0],
            outputs: outputs.iter().collect(),
            bars_glow,
        };
        PreviewSpec::new(&group, insets, config)
    }

    fn preview(change: impl FnOnce(&mut Config), insets: Insets, bars_glow: bool) -> PreviewSpec {
        let mut config = base_config();
        change(&mut config);
        preview_of(&config, &center_and_right(), insets, bars_glow)
    }

    #[test]
    fn equal_config_and_insets_give_an_equal_preview() {
        let insets = Insets::symmetric(100, 0);
        for bars_glow in [false, true] {
            assert_eq!(
                preview(|_| {}, insets, bars_glow),
                preview(|_| {}, insets, bars_glow),
                "bars_glow {bars_glow}"
            );
        }
    }

    #[test]
    fn what_the_preview_shows_changes_it() {
        let changes: Vec<Change> = vec![
            ("capture.black_bars.mode", |c| {
                c.capture.black_bars.mode = BlackBarsMode::Manual;
            }),
            ("capture.segments", |c| c.capture.segments = 16),
            ("capture.zone_depth_px", |c| c.capture.zone_depth_px = 200),
            ("hide_preview_from_capture", |c| {
                c.hide_preview_from_capture = false;
            }),
            ("bars_glow.cutout_enabled", |c| {
                c.bars_glow.cutout_enabled = true;
            }),
        ];
        let base = preview(|_| {}, Insets::default(), true);
        for (name, change) in changes {
            assert_ne!(
                preview(change, Insets::default(), true),
                base,
                "{name} must change the preview"
            );
        }
        assert_ne!(
            preview(|_| {}, Insets::symmetric(100, 0), true),
            base,
            "insets must change the preview"
        );
    }

    #[test]
    fn the_cutout_changes_the_preview_only_while_it_is_on() {
        let moved = Cutout {
            x0: 20.0,
            y0: 70.0,
            x1: 80.0,
            y1: 90.0,
        };
        let on = |cutout: Cutout| {
            preview(
                move |c| {
                    c.bars_glow.cutout_enabled = true;
                    c.bars_glow.cutout = cutout;
                },
                Insets::default(),
                true,
            )
        };
        assert_ne!(on(Cutout::default()), on(moved));

        let off = |cutout: Cutout| {
            preview(
                move |c| c.bars_glow.cutout = cutout,
                Insets::default(),
                true,
            )
        };
        assert_eq!(off(Cutout::default()), off(moved));
    }

    #[test]
    fn what_the_preview_does_not_show_keeps_it() {
        let changes: Vec<Change> = vec![
            ("look.brightness", |c| c.look.brightness = 1.5),
            ("look.opacity", |c| c.look.opacity = 0.5),
            ("look.backing", |c| c.look.backing = GlowMode::Dedicated),
            ("look.fade_ms", |c| c.look.fade_ms = 300.0),
            ("bars_glow.opacity", |c| c.bars_glow.opacity = 0.5),
            ("capture.target_fps", |c| c.capture.target_fps = 60),
            ("hide_from_capture", |c| {
                c.hide_from_capture = !c.hide_from_capture;
            }),
        ];
        let insets = Insets::symmetric(100, 0);
        for bars_glow in [false, true] {
            let base = preview(|_| {}, insets, bars_glow);
            for &(name, change) in &changes {
                assert_eq!(
                    preview(change, insets, bars_glow),
                    base,
                    "{name} must not change the preview (bars_glow {bars_glow})"
                );
            }
        }
    }

    #[test]
    fn a_group_without_the_bars_glow_ignores_its_settings() {
        let base = preview(|_| {}, Insets::default(), false);
        let cutout = preview(
            |c| c.bars_glow.cutout_enabled = true,
            Insets::default(),
            false,
        );
        assert_eq!(cutout, base);
        // Without the marks in the bars, only the capture exclusion of the window follows it.
        let shown = preview(
            |c| c.hide_preview_from_capture = false,
            Insets::default(),
            false,
        );
        assert_eq!(
            PreviewSpec {
                hide_from_capture: true,
                ..shown
            },
            base
        );
    }

    #[test]
    fn hiding_the_preview_from_the_capture_changes_every_preview() {
        for bars_glow in [false, true] {
            let shown = preview(
                |c| c.hide_preview_from_capture = false,
                Insets::default(),
                bars_glow,
            );
            assert!(!shown.hide_from_capture, "bars_glow {bars_glow}");
            assert!(preview(|_| {}, Insets::default(), bars_glow).hide_from_capture);
        }
    }
}
