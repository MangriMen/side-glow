//! The glow itself: one borderless window covering the target monitor per output.

use super::hover::HoverReader;
use super::overlay::{OverlayKind, OverlayState, overlay_builder};
use crate::config::{Edge, GlowMode, LookConfig, OutputKey};
use crate::display::PxRect;
use crate::display::layout::{ResolvedOutput, SegmentLayout};
use crate::glow::bus::ColorBus;
use crate::glow::color::{BLACK_HI, BLACK_LO, adjust, light_alpha, to_color32};
use crate::glow::smoothing::Smoother;
use crate::glow::{Rgb, ZoneKey, glow_viewport_id};
use eframe::egui::{self, Color32, Mesh, Pos2, Rect, Shape};
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::Duration;

/// Vertex columns across the glow depth; enough for a smooth falloff curve. Columns are
/// spaced by `falloff_point`, not evenly, so this covers the whole monitor depth without
/// visible banding near the edge, where the curve bends fastest.
const FALLOFF_COLUMNS: usize = 24;
/// Highest frame rate while smoothing towards new colors. A soft glow gains nothing from
/// the monitor's full refresh rate, and each repaint presents a full-screen window.
const MAX_ANIMATION_FPS: u32 = 60;

/// Smoothing interpolates between colors that arrive `capture_fps` times a second, so twice
/// that rate is already smooth, and a lower capture rate saves redraws.
fn animation_frame(capture_fps: u32) -> Duration {
    Duration::from_secs(1) / (capture_fps.saturating_mul(2)).clamp(1, MAX_ANIMATION_FPS)
}

/// Everything needed to draw one glow window; rebuilt whenever the config changes.
#[derive(Clone, Debug, PartialEq)]
pub struct GlowSpec {
    pub key: OutputKey,
    pub title: String,
    pub rect: PxRect,
    pub scale: f32,
    /// Side of the target monitor that faces the source; the glow starts there.
    pub anchor: Edge,
    pub segments: SegmentLayout,
    pub mode: GlowMode,
    pub opacity: f32,
    /// Overlay only: dark parts of the glow fade out instead of dimming the neighbour.
    pub black_transparent: bool,
    pub spread: f32,
    pub brightness: f32,
    pub saturation: f32,
    pub smoothing_ms: f32,
    pub animation_frame: Duration,
    /// The glow fades out while the cursor is on this window's monitor.
    pub fade_on_hover: bool,
    pub fade_ms: f32,
}

impl GlowSpec {
    pub fn new(output: &ResolvedOutput, look: &LookConfig, capture_fps: u32) -> Self {
        let config = &output.config;
        Self {
            key: output.key,
            title: format!("SideGlow glow {:016x}", output.key.0),
            rect: output.target.rect,
            scale: output.target.scale,
            anchor: config.source_edge.opposite(),
            segments: output.segments,
            mode: config.effective_mode(look),
            opacity: config.opacity.unwrap_or(look.opacity),
            black_transparent: look.black_transparent,
            spread: config.glow_spread.unwrap_or(look.glow_spread),
            brightness: config.brightness.unwrap_or(look.brightness),
            saturation: look.saturation,
            smoothing_ms: look.smoothing_ms,
            animation_frame: animation_frame(capture_fps),
            fade_on_hover: config.effective_fade(look),
            fade_ms: look.fade_ms,
        }
    }

    /// Whether clicks go through the window: always for a transparent one, and for a black
    /// one that fades away under the cursor (it is not there to be clicked then).
    pub fn passthrough(&self) -> bool {
        self.mode == GlowMode::Overlay || self.fade_on_hover
    }
}

/// Largest time step of the fade at once: after a pause the first frame would otherwise
/// finish the whole fade.
const FADE_MAX_STEP_SECS: f64 = 0.05;

/// Moves the fade level (1 = glow fully shown, 0 = gone) towards `target` in a time of
/// `fade_ms` for the whole way, whatever the frame rate.
fn fade_step(current: f32, target: f32, dt: f32, fade_ms: f32) -> f32 {
    if fade_ms <= 0.0 {
        return target;
    }
    let step = dt / (fade_ms / 1000.0);
    if current < target {
        (current + step).min(target)
    } else {
        (current - step).max(target)
    }
}

/// The black backing before the first colors arrive, faded like the glow.
fn black_fill(fade: f32) -> Color32 {
    Color32::from_black_alpha((fade.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// Smoothstep of the fade level, so the fade eases in and out.
fn eased(level: f32) -> f32 {
    let t = level.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Default)]
struct GlowState {
    overlay: OverlayState,
    smoother: Smoother,
    /// Fade level; `None` until the first pass, which starts at its target without a fade.
    fade: Option<f32>,
    /// Time of the last fade step; only kept while a fade is running.
    fade_time: Option<f64>,
}

pub struct GlowWindow {
    spec: Arc<GlowSpec>,
    state: Arc<Mutex<GlowState>>,
}

impl GlowWindow {
    pub fn new(spec: GlowSpec) -> Self {
        Self {
            spec: Arc::new(spec),
            state: Arc::default(),
        }
    }

    /// Replaces the spec; returns whether anything changed.
    pub fn set_spec(&mut self, spec: GlowSpec) -> bool {
        if *self.spec == spec {
            return false;
        }
        if self.spec.fade_on_hover != spec.fade_on_hover {
            // Switching the option is not animated.
            self.state.lock().fade = None;
        }
        self.spec = Arc::new(spec);
        true
    }

    /// Registers the window for this root pass and redraws it right away.
    ///
    /// WORKAROUND: this is an immediate viewport, not a deferred one, because deferred
    /// viewports on Windows randomly stop repainting when more than one is open — egui
    /// issues #8466 / #4945, still open as of egui 0.36.2, unmerged fix in PR #8650. Switch
    /// back to `show_viewport_deferred` once that lands in a released egui/eframe; until
    /// then `ColorBus::publish` wakes root unconditionally so this keeps getting called.
    pub fn show(&self, ctx: &egui::Context, bus: &Arc<ColorBus>, hover: &HoverReader) {
        let spec = self.spec.clone();
        let state = self.state.clone();
        let bus = bus.clone();
        let hover = hover.clone();
        let builder = overlay_builder(&spec.title, spec.rect, spec.scale, spec.passthrough());
        ctx.show_viewport_immediate(glow_viewport_id(spec.key), builder, move |ui, _| {
            render(ui, &spec, &mut state.lock(), &bus, &hover);
        });
    }
}

fn render(
    ui: &mut egui::Ui,
    spec: &GlowSpec,
    state: &mut GlowState,
    bus: &ColorBus,
    hover: &HoverReader,
) {
    let ctx = ui.ctx().clone();
    // A black backing takes the clicks, so it must not take the focus with them.
    state.overlay.update(
        &ctx,
        &spec.title,
        spec.rect,
        OverlayKind::Glow,
        spec.mode == GlowMode::Dedicated,
        spec.passthrough(),
    );

    let now = ctx.input(|i| i.time);
    let hovered = spec.fade_on_hover && hover.is_hovered(spec.key.0);
    let fade_target = if hovered { 0.0 } else { 1.0 };
    let dt = state
        .fade_time
        .map_or(0.0, |last| (now - last).clamp(0.0, FADE_MAX_STEP_SECS)) as f32;
    let level = fade_step(
        state.fade.unwrap_or(fade_target),
        fade_target,
        dt,
        spec.fade_ms,
    );
    state.fade = Some(level);
    let fading = level != fade_target;
    state.fade_time = fading.then_some(now);
    let fade = eased(level);

    let animating = match bus.latest(ZoneKey::Output(spec.key)) {
        Some(colors) => {
            let target: Vec<Rgb> = colors
                .iter()
                .map(|&c| adjust(c, spec.brightness, spec.saturation))
                .collect();
            state
                .smoother
                .step(&target, ctx.input(|i| i.time), spec.smoothing_ms)
        }
        None => false,
    };

    let rect = ui.max_rect();
    let colors = state.smoother.colors();
    if colors.is_empty() {
        // The mesh covers a black backing completely, so this is only for before the
        // first colors.
        if spec.mode == GlowMode::Dedicated && fade > 0.0 {
            ui.painter().rect_filled(rect, 0.0, black_fill(fade));
        }
    } else if fade > 0.0 {
        ui.painter()
            .add(Shape::mesh(glow_mesh(spec, rect, colors, fade)));
    }

    if fading {
        // Every frame of the monitor, however the capture is paced.
        ctx.request_repaint();
    } else if animating {
        ctx.request_repaint_after(spec.animation_frame);
    }
}

/// Point along the glow's depth axis and its intensity there, following the illumination
/// a flat surface gets from a line source standing `spread` away from it (fraction of the
/// monitor's size): a Lorentzian `1 / (1 + (x/spread)^2)`, with no cutoff — it just keeps
/// decaying. `t` in `0..=1` is remapped through `x = spread * tan(θ)`, so `weight = cos²θ`
/// exactly, and the substitution itself concentrates points near the edge, where the curve
/// bends fastest, without a separate density table.
fn falloff_point(t: f32, spread: f32) -> (f32, f32) {
    let theta_max = (1.0 / spread).atan();
    let theta = t * theta_max;
    let x = spread * theta.tan();
    let weight = theta.cos().powi(2);
    (x, weight)
}

/// Extra rows inserted between adjacent zone centers, interpolated in linear light before
/// the mesh is built. The GPU only interpolates the mesh's already gamma-encoded vertex
/// colors, so a single span bridging two very different zone colors shows a visible band
/// (Mach banding, worse the sharper the true contrast between neighbours); subdividing
/// keeps each GPU-interpolated step small enough to hide it.
const ALONG_SUBDIVISIONS: usize = 4;

/// Inserts `ALONG_SUBDIVISIONS - 1` linearly-interpolated points between each pair of
/// adjacent anchors.
fn densify_rows(anchors: &[(f32, Rgb)]) -> Vec<(f32, Rgb)> {
    let mut rows = Vec::with_capacity((anchors.len() - 1) * ALONG_SUBDIVISIONS + 1);
    for pair in anchors.windows(2) {
        let (a0, c0) = pair[0];
        let (a1, c1) = pair[1];
        for step in 0..ALONG_SUBDIVISIONS {
            let t = step as f32 / ALONG_SUBDIVISIONS as f32;
            let along = egui::lerp(a0..=a1, t);
            let color = [0, 1, 2].map(|ch| egui::lerp(c0[ch]..=c1[ch], t));
            rows.push((along, color));
        }
    }
    rows.push(*anchors.last().expect("at least one row"));
    rows
}

/// A grid of vertices: rows along the edge at (and between) the segment centers, columns
/// across the glow depth following the falloff curve.
///
/// `fade` (0..=1) scales the whole glow, a black backing included: premultiplied, so that
/// it mixes with what is below it as the glow itself does.
fn glow_mesh(spec: &GlowSpec, rect: Rect, colors: &[Rgb], fade: f32) -> Mesh {
    let count = colors.len();
    let mut anchors: Vec<(f32, Rgb)> = Vec::with_capacity(count + 2);
    anchors.push((0.0, colors[0]));
    anchors.extend(
        colors
            .iter()
            .enumerate()
            .map(|(i, &c)| (spec.segments.target_center(i, count), c)),
    );
    anchors.push((1.0, colors[count - 1]));
    let rows = densify_rows(&anchors);

    let along_y = spec.anchor.is_vertical();
    let reach = if along_y { rect.width() } else { rect.height() };
    let point = |along: f32, dist: f32| -> Pos2 {
        let a = if along_y {
            egui::lerp(rect.top()..=rect.bottom(), along)
        } else {
            egui::lerp(rect.left()..=rect.right(), along)
        };
        match spec.anchor {
            Edge::Left => egui::pos2(rect.left() + dist, a),
            Edge::Right => egui::pos2(rect.right() - dist, a),
            Edge::Top => egui::pos2(a, rect.top() + dist),
            Edge::Bottom => egui::pos2(a, rect.bottom() - dist),
        }
    };

    let mut mesh = Mesh::default();
    for &(along, color) in &rows {
        let light = if spec.black_transparent {
            light_alpha(color, BLACK_LO, BLACK_HI)
        } else {
            1.0
        };
        for col in 0..FALLOFF_COLUMNS {
            let t = col as f32 / (FALLOFF_COLUMNS - 1) as f32;
            let (x_frac, weight) = falloff_point(t, spec.spread);
            let vertex_color = match spec.mode {
                GlowMode::Overlay => to_color32(color, weight * spec.opacity * light * fade),
                GlowMode::Dedicated => to_color32(color.map(|c| c * weight), fade),
            };
            mesh.colored_vertex(point(along, x_frac * reach), vertex_color);
        }
    }
    for row in 0..rows.len() as u32 - 1 {
        for col in 0..FALLOFF_COLUMNS as u32 - 1 {
            let i = row * FALLOFF_COLUMNS as u32 + col;
            let below = i + FALLOFF_COLUMNS as u32;
            mesh.add_triangle(i, i + 1, below);
            mesh.add_triangle(i + 1, below + 1, below);
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::OutputKey;
    use crate::display::layout::SegmentLayout;

    fn spec(anchor: Edge, mode: GlowMode) -> GlowSpec {
        GlowSpec {
            key: OutputKey(1),
            title: String::new(),
            rect: PxRect::new(0, 0, 100, 100),
            scale: 1.0,
            anchor,
            segments: SegmentLayout::FULL,
            mode,
            opacity: 1.0,
            black_transparent: true,
            spread: 0.1,
            brightness: 1.0,
            saturation: 1.0,
            smoothing_ms: 0.0,
            animation_frame: Duration::from_millis(16),
            fade_on_hover: false,
            fade_ms: 150.0,
        }
    }

    #[test]
    fn falloff_spans_the_depth_and_decays() {
        let spread = 0.1;
        assert_eq!(falloff_point(0.0, spread), (0.0, 1.0));
        let (end, _) = falloff_point(1.0, spread);
        assert!((end - 1.0).abs() < 1e-5, "{end}");

        let mut last = falloff_point(0.0, spread);
        for step in 1..=20 {
            let point = falloff_point(step as f32 / 20.0, spread);
            assert!(point.0 > last.0 && point.1 < last.1, "{point:?} {last:?}");
            last = point;
        }
        // At the distance `spread` the light is down to half, as for a line source.
        let (x, weight) = falloff_point(0.5, spread);
        assert!(x < 1.0 && weight > 0.0);
    }

    #[test]
    fn densify_keeps_anchors_and_interpolates() {
        let anchors = [(0.0, [0.0; 3]), (1.0, [1.0, 0.5, 0.0])];
        let rows = densify_rows(&anchors);
        assert_eq!(rows.len(), ALONG_SUBDIVISIONS + 1);
        assert_eq!(rows[0], anchors[0]);
        assert_eq!(rows[ALONG_SUBDIVISIONS], anchors[1]);
        let (along, color) = rows[ALONG_SUBDIVISIONS / 2];
        assert!((along - 0.5).abs() < 1e-6);
        assert!((color[0] - 0.5).abs() < 1e-6 && (color[1] - 0.25).abs() < 1e-6);
    }

    #[test]
    fn mesh_has_a_vertex_grid_and_two_triangles_per_cell() {
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(100.0, 100.0));
        let colors = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        for anchor in Edge::ALL {
            for mode in [GlowMode::Overlay, GlowMode::Dedicated] {
                let mesh = glow_mesh(&spec(anchor, mode), rect, &colors, 1.0);
                // Three zone anchors plus the two edge anchors.
                let rows = (colors.len() + 2 - 1) * ALONG_SUBDIVISIONS + 1;
                assert_eq!(mesh.vertices.len(), rows * FALLOFF_COLUMNS);
                assert_eq!(mesh.indices.len(), (rows - 1) * (FALLOFF_COLUMNS - 1) * 6);
                assert!(
                    mesh.indices
                        .iter()
                        .all(|&i| (i as usize) < mesh.vertices.len())
                );
            }
        }
    }

    /// Alpha of the vertex at the anchored edge (column 0, weight 1) of the first row.
    fn edge_alpha(spec: &GlowSpec, color: Rgb) -> u8 {
        edge_alpha_faded(spec, color, 1.0)
    }

    fn edge_alpha_faded(spec: &GlowSpec, color: Rgb, fade: f32) -> u8 {
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(100.0, 100.0));
        glow_mesh(spec, rect, &[color], fade).vertices[0].color.a()
    }

    #[test]
    fn the_fade_scales_both_backings_and_reaches_nothing() {
        for mode in [GlowMode::Overlay, GlowMode::Dedicated] {
            let s = spec(Edge::Left, mode);
            assert_eq!(edge_alpha_faded(&s, [1.0; 3], 1.0), 255);
            assert_eq!(edge_alpha_faded(&s, [1.0; 3], 0.5), 128);
            assert_eq!(edge_alpha_faded(&s, [1.0; 3], 0.0), 0);
        }
    }

    #[test]
    fn a_black_backing_mixes_with_what_is_below_once() {
        // Premultiplied: half faded, the vertex holds half of the color and half the alpha,
        // so what is below shows through by exactly the other half.
        let s = spec(Edge::Left, GlowMode::Dedicated);
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(100.0, 100.0));
        let v = glow_mesh(&s, rect, &[[1.0; 3]], 0.5).vertices[0].color;
        assert_eq!(v.a(), 128);
        assert!(v.r() <= v.a());
    }

    #[test]
    fn fade_runs_for_fade_ms_whatever_the_frame_rate() {
        let run = |fps: f32| {
            let frames = (0.15 * fps).round() as u32;
            let mut level = 1.0;
            for _ in 0..frames {
                level = fade_step(level, 0.0, 1.0 / fps, 150.0);
            }
            level
        };
        assert!(run(30.0).abs() < 1e-4);
        assert!(run(144.0).abs() < 1e-4);
        assert!((fade_step(1.0, 0.0, 0.075, 150.0) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn fade_step_stays_in_range_and_zero_time_is_instant() {
        assert_eq!(fade_step(0.9, 1.0, 5.0, 150.0), 1.0);
        assert_eq!(fade_step(0.1, 0.0, 5.0, 150.0), 0.0);
        assert_eq!(fade_step(1.0, 0.0, 0.0, 150.0), 1.0);
        assert_eq!(fade_step(1.0, 0.0, 0.001, 0.0), 0.0);
        assert_eq!(fade_step(0.0, 1.0, 0.001, 0.0), 1.0);
    }

    #[test]
    fn the_empty_backing_fades_with_the_glow() {
        assert_eq!(black_fill(1.0), Color32::BLACK);
        assert_eq!(black_fill(0.5).a(), 128);
        assert_eq!(black_fill(0.0).a(), 0);
    }

    #[test]
    fn easing_keeps_the_ends() {
        assert_eq!(eased(0.0), 0.0);
        assert_eq!(eased(1.0), 1.0);
        assert!((eased(0.5) - 0.5).abs() < 1e-6);
        assert_eq!(eased(2.0), 1.0);
    }

    #[test]
    fn only_a_black_backing_that_stays_takes_clicks() {
        let mut s = spec(Edge::Left, GlowMode::Overlay);
        assert!(s.passthrough());
        s.mode = GlowMode::Dedicated;
        assert!(!s.passthrough());
        s.fade_on_hover = true;
        assert!(s.passthrough());
        s.mode = GlowMode::Overlay;
        assert!(s.passthrough());
    }

    #[test]
    fn switching_fade_on_hover_restarts_the_fade_level() {
        let mut window = GlowWindow::new(spec(Edge::Left, GlowMode::Overlay));
        window.state.lock().fade = Some(0.3);
        let mut other = spec(Edge::Left, GlowMode::Overlay);
        other.fade_ms = 300.0;
        assert!(window.set_spec(other.clone()));
        assert_eq!(window.state.lock().fade, Some(0.3));
        other.fade_on_hover = true;
        assert!(window.set_spec(other));
        assert_eq!(window.state.lock().fade, None);
    }

    #[test]
    fn overlay_black_is_transparent_and_light_is_opaque() {
        let on = spec(Edge::Left, GlowMode::Overlay);
        assert_eq!(edge_alpha(&on, [0.0; 3]), 0);
        assert_eq!(edge_alpha(&on, [1.0; 3]), 255);
    }

    #[test]
    fn overlay_without_the_option_keeps_black_opaque() {
        let mut off = spec(Edge::Left, GlowMode::Overlay);
        off.black_transparent = false;
        assert_eq!(edge_alpha(&off, [0.0; 3]), 255);
        off.opacity = 0.5;
        assert_eq!(edge_alpha(&off, [0.0; 3]), 128);
    }

    #[test]
    fn dedicated_is_always_opaque() {
        let dedicated = spec(Edge::Left, GlowMode::Dedicated);
        assert_eq!(edge_alpha(&dedicated, [0.0; 3]), 255);
        assert_eq!(edge_alpha(&dedicated, [1.0; 3]), 255);
    }

    #[test]
    fn changing_the_black_option_changes_the_spec() {
        let mut window = GlowWindow::new(spec(Edge::Left, GlowMode::Overlay));
        let mut other = spec(Edge::Left, GlowMode::Overlay);
        assert!(!window.set_spec(other.clone()));
        other.black_transparent = false;
        assert!(window.set_spec(other));
    }

    #[test]
    fn mesh_starts_at_the_anchored_edge() {
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(100.0, 50.0));
        let colors = [[1.0; 3]];
        let left = glow_mesh(&spec(Edge::Left, GlowMode::Overlay), rect, &colors, 1.0);
        assert!(
            left.vertices
                .iter()
                .all(|v| v.pos.x >= 0.0 && v.pos.x <= 100.0)
        );
        assert_eq!(left.vertices[0].pos.x, 0.0);
        let bottom = glow_mesh(&spec(Edge::Bottom, GlowMode::Overlay), rect, &colors, 1.0);
        assert_eq!(bottom.vertices[0].pos.y, 50.0);
    }

    #[test]
    fn animation_follows_the_capture_rate_up_to_60() {
        assert_eq!(animation_frame(10), Duration::from_millis(50));
        assert_eq!(animation_frame(30), Duration::from_secs(1) / 60);
        assert_eq!(animation_frame(144), Duration::from_secs(1) / 60);
        assert_eq!(animation_frame(0), Duration::from_secs(1));
    }
}
