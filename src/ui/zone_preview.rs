//! A transparent, click-through layer over a source monitor that shows what is captured:
//! the capture zones, the black bars in use and their sizes in pixels.

use super::overlay::{OverlayKind, OverlayState, overlay_builder};
use crate::config::BlackBarsMode;
use crate::display::PxRect;
use crate::display::layout::{Insets, ResolvedOutput, content_rect, zone_rect};
use eframe::egui::{
    self, Color32, FontId, Pos2, Rect, Shape, Stroke, StrokeKind, ViewportId, vec2,
};
use parking_lot::Mutex;
use std::sync::Arc;

const ZONE_COLOR: Color32 = Color32::from_rgb(255, 70, 70);
const CONTENT_COLOR: Color32 = Color32::from_rgb(0, 220, 255);
/// Bars thinner than this (in pixels) get no label: it wouldn't fit.
const MIN_LABELED_BAR: i32 = 14;

/// One capture zone, in virtual desktop pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct ZoneSpec {
    pub rect: PxRect,
    pub segments: u32,
    /// The segments follow the y axis (left and right edges) rather than x.
    pub along_y: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreviewSpec {
    /// Handle of the source monitor.
    pub source: isize,
    pub title: String,
    /// The whole source monitor.
    pub rect: PxRect,
    pub scale: f32,
    /// The black bars the capture uses, see `preview_insets`.
    pub insets: Insets,
    pub mode: BlackBarsMode,
    pub zones: Vec<ZoneSpec>,
}

impl PreviewSpec {
    /// `outputs` all have the same source monitor and so the same black bars; `insets` is
    /// what `preview_insets` says for it.
    pub fn new(outputs: &[&ResolvedOutput], insets: Insets) -> Option<Self> {
        let first = outputs.first()?;
        Some(Self {
            source: first.source.handle,
            title: format!("SideGlow zone {:016x}", first.source.handle),
            rect: first.source.rect,
            scale: first.source.scale,
            insets,
            mode: first.bars.mode,
            zones: outputs
                .iter()
                .map(|output| ZoneSpec {
                    rect: zone_rect(output, insets),
                    segments: output.segment_count,
                    along_y: output.config.source_edge.is_vertical(),
                })
                .collect(),
        })
    }

    fn viewport_id(&self) -> ViewportId {
        ViewportId::from_hash_of(("sideglow-zone", self.source))
    }
}

pub struct ZonePreview {
    spec: Arc<PreviewSpec>,
    state: Arc<Mutex<OverlayState>>,
}

impl ZonePreview {
    pub fn new(spec: PreviewSpec) -> Self {
        Self {
            spec: Arc::new(spec),
            state: Arc::default(),
        }
    }

    pub fn set_spec(&mut self, spec: PreviewSpec) -> bool {
        if *self.spec == spec {
            return false;
        }
        self.spec = Arc::new(spec);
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
                OverlayKind::ZonePreview,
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

fn paint(ui: &egui::Ui, spec: &PreviewSpec) {
    let painter = ui.painter();
    let monitor = ui.max_rect();
    let k = 1.0 / ui.ctx().pixels_per_point();
    // A rectangle in monitor-local pixels, as points in this window.
    let to_pt = |(x0, y0, x1, y1): (i32, i32, i32, i32)| {
        Rect::from_min_max(
            monitor.min + vec2(x0 as f32 * k, y0 as f32 * k),
            monitor.min + vec2(x1 as f32 * k, y1 as f32 * k),
        )
    };
    let (width, height) = (spec.rect.width(), spec.rect.height());
    let (cx0, cy0, cx1, cy1) = content_rect(width.max(0) as u32, height.max(0) as u32, spec.insets);
    let (cx0, cy0, cx1, cy1) = (cx0 as i32, cy0 as i32, cx1 as i32, cy1 as i32);

    // The picture and what was cut off around it.
    let has_bars = (cx0, cy0, cx1, cy1) != (0, 0, width, height);
    if has_bars {
        let c = to_pt((cx0, cy0, cx1, cy1));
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
            (to_pt((0, 0, width, cy0)), cy0),
            (to_pt((0, cy1, width, height)), height - cy1),
            (to_pt((0, cy0, cx0, cy1)), cx0),
            (to_pt((cx1, cy0, width, cy1)), width - cx1),
        ];
        for (rect, thickness) in bars {
            if thickness >= MIN_LABELED_BAR {
                plate(painter, rect.center(), &format!("{thickness} px"), 14.0);
            }
        }
    }

    for zone in &spec.zones {
        let rect = to_pt((
            zone.rect.left - spec.rect.left,
            zone.rect.top - spec.rect.top,
            zone.rect.right - spec.rect.left,
            zone.rect.bottom - spec.rect.top,
        ));
        painter.rect_filled(rect, 0.0, ZONE_COLOR.gamma_multiply(0.14));
        let divider = Stroke::new(1.0, ZONE_COLOR.gamma_multiply(0.6));
        for i in 1..zone.segments {
            let t = i as f32 / zone.segments as f32;
            if zone.along_y {
                painter.hline(
                    rect.x_range(),
                    egui::lerp(rect.top()..=rect.bottom(), t),
                    divider,
                );
            } else {
                painter.vline(
                    egui::lerp(rect.left()..=rect.right(), t),
                    rect.y_range(),
                    divider,
                );
            }
        }
        painter.rect_stroke(rect, 0.0, Stroke::new(2.0, ZONE_COLOR), StrokeKind::Inside);

        // The depth of the zone, the part that is sampled across the edge.
        let depth = if zone.along_y {
            zone.rect.width()
        } else {
            zone.rect.height()
        };
        plate(painter, rect.center(), &format!("{depth} px"), 13.0);
    }

    let centre = to_pt((cx0, cy0, cx1, cy1)).center();
    // The bars as the capture clamps them.
    let used = Insets {
        top: cy0 as u32,
        bottom: (height - cy1) as u32,
        left: cx0 as u32,
        right: (width - cx1) as u32,
    };
    plate(painter, centre, &summary(spec.mode, used, has_bars), 14.0);
}

/// What the capture does about black bars, for the middle of the picture.
fn summary(mode: BlackBarsMode, insets: Insets, has_bars: bool) -> String {
    let name = match mode {
        BlackBarsMode::Off => return "Black bars: off".to_owned(),
        BlackBarsMode::Auto => "auto",
        BlackBarsMode::Manual => "manual",
    };
    if !has_bars {
        return format!("Black bars: {name}\nnone found");
    }
    format!(
        "Black bars: {name}\nT {}  B {}  L {}  R {} px",
        insets.top, insets.bottom, insets.left, insets.right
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
