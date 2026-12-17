//! The glow itself: one borderless window covering the target monitor per output.

use super::glow_mesh::{MeshLook, MeshShape, glow_mesh};
use super::hover::HoverReader;
use super::overlay::{OverlayKind, OverlayState, overlay_builder};
use crate::config::{Edge, GlowMode, LookConfig, OutputKey};
use crate::display::PxRect;
use crate::display::layout::{ResolvedOutput, SegmentLayout};
use crate::glow::bus::ColorBus;
use crate::glow::color::adjust;
use crate::glow::smoothing::Smoother;
use crate::glow::{Rgb, ZoneKey, glow_viewport_id};
use eframe::egui::{self, Color32, Shape};
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::Duration;

/// Highest frame rate while smoothing towards new colors. A soft glow gains nothing from
/// the monitor's full refresh rate, and each repaint presents a full-screen window.
const MAX_ANIMATION_FPS: u32 = 60;

/// Smoothing interpolates between colors that arrive `capture_fps` times a second, so twice
/// that rate is already smooth, and a lower capture rate saves redraws.
pub fn animation_frame(capture_fps: u32) -> Duration {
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
pub const FADE_MAX_STEP_SECS: f64 = 0.05;

/// Moves the fade level (1 = glow fully shown, 0 = gone) towards `target` in a time of
/// `fade_ms` for the whole way, whatever the frame rate.
pub fn fade_step(current: f32, target: f32, dt: f32, fade_ms: f32) -> f32 {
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

/// Whether the fade still moves toward `target`.
#[expect(
    clippy::float_cmp,
    reason = "fade_step clamps onto the target, so it lands on it exactly"
)]
pub fn still_fading(level: f32, target: f32) -> bool {
    level != target
}

/// The black backing before the first colors arrive, faded like the glow.
fn black_fill(fade: f32) -> Color32 {
    Color32::from_black_alpha((fade.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// Smoothstep of the fade level, so the fade eases in and out.
pub fn eased(level: f32) -> f32 {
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
    /// issues #8466 / #4945, still open as of egui 0.38.1 (2026-12-18), unmerged fix in PR
    /// #8650. Switch back to `show_viewport_deferred` once that lands in a released
    /// egui/eframe; until then `ColorBus::publish` wakes root unconditionally so this keeps
    /// getting called.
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
    ui: &egui::Ui,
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
    let fading = still_fading(level, fade_target);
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
        let shape = MeshShape {
            rect,
            anchor: spec.anchor,
            along: spec.segments.target,
            spread: Some(spec.spread),
            hole: None,
        };
        let look = MeshLook {
            backing: spec.mode,
            opacity: spec.opacity,
            black_transparent: spec.black_transparent,
            fade,
        };
        ui.painter()
            .add(Shape::mesh(glow_mesh(&shape, colors, &look)));
    }

    if fading {
        // Every frame of the monitor, however the capture is paced.
        ctx.request_repaint();
    } else if animating {
        ctx.request_repaint_after(spec.animation_frame);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{BlackBarsMode, Config, OutputKey, SegmentMapping};
    use crate::display::layout::{SegmentLayout, resolve};
    use crate::display::test_support::{Change, center_and_right, center_to_right};

    fn spec_with(change: impl FnOnce(&mut Config), fps: u32) -> GlowSpec {
        let mut config = center_to_right();
        change(&mut config);
        let output = resolve(&config, &center_and_right()).remove(0);
        GlowSpec::new(&output, &config.look, fps)
    }

    #[test]
    fn equal_config_gives_an_equal_spec() {
        assert_eq!(spec_with(|_| {}, 30), spec_with(|_| {}, 30));
    }

    #[test]
    fn every_setting_of_the_glow_changes_the_spec() {
        let changes: Vec<Change> = vec![
            ("look.backing", |c| c.look.backing = GlowMode::Dedicated),
            ("look.opacity", |c| c.look.opacity = 0.5),
            ("look.black_transparent", |c| {
                c.look.black_transparent = false;
            }),
            ("look.glow_spread", |c| c.look.glow_spread = 0.2),
            ("look.brightness", |c| c.look.brightness = 1.5),
            ("look.saturation", |c| c.look.saturation = 1.5),
            ("look.smoothing_ms", |c| c.look.smoothing_ms = 300.0),
            ("look.fade_on_hover", |c| c.look.fade_on_hover = true),
            ("look.fade_ms", |c| c.look.fade_ms = 300.0),
            ("output.mode", |c| {
                c.outputs[0].mode = Some(GlowMode::Dedicated);
            }),
            ("output.fade_on_hover", |c| {
                c.outputs[0].fade_on_hover = Some(true);
            }),
            ("output.opacity", |c| c.outputs[0].opacity = Some(0.5)),
            ("output.glow_spread", |c| {
                c.outputs[0].glow_spread = Some(0.2);
            }),
            ("output.brightness", |c| c.outputs[0].brightness = Some(1.5)),
            ("output.mapping", |c| {
                c.outputs[0].mapping = SegmentMapping::Aligned;
            }),
        ];
        let base = spec_with(|_| {}, 10);
        for (name, change) in changes {
            assert_ne!(spec_with(change, 10), base, "{name} must change the spec");
        }
        // The animation frame follows twice the capture rate.
        assert_ne!(
            spec_with(|_| {}, 20),
            base,
            "capture fps must change the spec"
        );
    }

    #[test]
    fn settings_the_glow_does_not_use_keep_the_spec() {
        let changes: Vec<Change> = vec![
            ("capture.segments", |c| c.capture.segments = 16),
            ("capture.zone_depth_px", |c| c.capture.zone_depth_px = 200),
            ("capture.sample_stride", |c| c.capture.sample_stride = 8),
            ("capture.black_bars.mode", |c| {
                c.capture.black_bars.mode = BlackBarsMode::Manual;
            }),
            ("bars_glow.opacity", |c| c.bars_glow.opacity = 0.5),
            ("bars_glow.enabled", |c| {
                c.bars_glow.enabled = !c.bars_glow.enabled;
            }),
            ("bars_glow.cutout_enabled", |c| {
                c.bars_glow.cutout_enabled = !c.bars_glow.cutout_enabled;
            }),
            ("hide_from_capture", |c| {
                c.hide_from_capture = !c.hide_from_capture;
            }),
            ("hide_preview_from_capture", |c| {
                c.hide_preview_from_capture = !c.hide_preview_from_capture;
            }),
            ("show_zone_preview", |c| {
                c.show_zone_preview = !c.show_zone_preview;
            }),
        ];
        let base = spec_with(|_| {}, 30);
        for (name, change) in changes {
            assert_eq!(
                spec_with(change, 30),
                base,
                "{name} must not change the spec"
            );
        }
        // Both rates are capped at 60 animation frames a second.
        assert_eq!(spec_with(|_| {}, 60), base);
    }

    #[test]
    fn an_override_equal_to_the_global_value_keeps_the_spec() {
        let base = spec_with(|_| {}, 30);
        let same = spec_with(
            |c| {
                let look = c.look.clone();
                let output = &mut c.outputs[0];
                output.mode = Some(look.backing);
                output.fade_on_hover = Some(look.fade_on_hover);
                output.opacity = Some(look.opacity);
                output.glow_spread = Some(look.glow_spread);
                output.brightness = Some(look.brightness);
            },
            30,
        );
        assert_eq!(same, base);
    }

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
    fn changing_the_black_option_changes_the_spec() {
        let mut window = GlowWindow::new(spec(Edge::Left, GlowMode::Overlay));
        let mut other = spec(Edge::Left, GlowMode::Overlay);
        assert!(!window.set_spec(other.clone()));
        other.black_transparent = false;
        assert!(window.set_spec(other));
    }

    #[test]
    fn animation_follows_the_capture_rate_up_to_60() {
        assert_eq!(animation_frame(10), Duration::from_millis(50));
        assert_eq!(animation_frame(30), Duration::from_secs(1) / 60);
        assert_eq!(animation_frame(144), Duration::from_secs(1) / 60);
        assert_eq!(animation_frame(0), Duration::from_secs(1));
    }
}
