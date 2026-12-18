//! The glow itself: one borderless window covering the target monitor per output.

use super::glow::fade::{Fade, FadeStep};
use super::glow::look::{GlowColors, GlowLook};
use super::glow::repaint::Repaint;
use super::glow_mesh::{MeshBuilder, MeshShape};
use super::hover::{HoverReader, Target};
use super::overlay::{CaptureExclusion, OverlayState, overlay_builder};
use crate::colors::ZoneKey;
use crate::colors::bus::ColorBus;
use crate::config::{Config, Edge, GlowMode, OutputKey};
use crate::display::PxRect;
use crate::display::layout::{ResolvedOutput, SegmentLayout};
use eframe::egui::{self, Color32, Shape, ViewportId};
use parking_lot::Mutex;
use std::sync::Arc;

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
    pub spread: f32,
    /// With `fade_on_hover`, the glow fades while the cursor is on this window's monitor.
    pub look: GlowLook,
    pub hide_from_capture: bool,
}

impl GlowSpec {
    pub fn new(output: &ResolvedOutput, app: &Config) -> Self {
        let (look, config) = (&app.look, &output.config);
        Self {
            key: output.key,
            title: format!("SideGlow glow {:016x}", output.key.0),
            rect: output.target.rect,
            scale: output.target.scale,
            anchor: config.source_edge.opposite(),
            segments: output.segments,
            mode: config.effective_mode(look),
            spread: config.glow_spread.unwrap_or(look.glow_spread),
            look: GlowLook {
                opacity: config.opacity.unwrap_or(look.opacity),
                brightness: config.brightness.unwrap_or(look.brightness),
                fade_on_hover: config.effective_fade(look),
                ..GlowLook::of(look, app.capture.target_fps)
            },
            hide_from_capture: app.hide_from_capture,
        }
    }

    /// Whether clicks go through the window: always for a transparent one, and for a black
    /// one that fades away under the cursor (it is not there to be clicked then).
    pub fn passthrough(&self) -> bool {
        self.mode == GlowMode::Overlay || self.look.fade_on_hover
    }

    fn viewport_id(&self) -> ViewportId {
        ViewportId::from_hash_of(("sideglow-glow", self.key.0))
    }
}

/// The black backing before the first colors arrive, faded like the glow.
fn black_fill(fade: f32) -> Color32 {
    Color32::from_black_alpha((fade.clamp(0.0, 1.0) * 255.0).round() as u8)
}

#[derive(Default)]
struct GlowState {
    overlay: OverlayState,
    colors: GlowColors,
    fade: Fade,
    mesh: MeshBuilder,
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

    pub fn key(&self) -> OutputKey {
        self.spec.key
    }

    /// Where the cursor fades this glow: the whole window, when it fades at all.
    pub fn hover_target(&self) -> Option<Target> {
        let spec = &self.spec;
        spec.look.fade_on_hover.then_some((spec.key.0, spec.rect))
    }

    /// Replaces the spec; returns whether anything changed.
    pub fn set_spec(&mut self, spec: GlowSpec) -> bool {
        if *self.spec == spec {
            return false;
        }
        if self.spec.look.fade_on_hover != spec.look.fade_on_hover {
            // Switching the option is not animated.
            self.state.lock().fade = Fade::default();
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
        ctx.show_viewport_immediate(spec.viewport_id(), builder, move |ui, _| {
            render(ui, &spec, &mut state.lock(), &bus, &hover);
        });
    }

    pub fn request_repaint(&self, ctx: &egui::Context) {
        ctx.request_repaint_of(self.spec.viewport_id());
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
        CaptureExclusion::Setting(spec.hide_from_capture),
        spec.mode == GlowMode::Dedicated,
        spec.passthrough(),
    );

    let now = ctx.input(|i| i.time);
    let hovered = spec.look.fade_on_hover && hover.is_hovered(spec.key.0);
    let FadeStep { fade, fading } = state.fade.step(now, hovered, spec.look.fade_ms);
    let animating = bus
        .latest(ZoneKey::Output(spec.key))
        .is_some_and(|colors| state.colors.step(&colors, &spec.look, now));

    let rect = ui.max_rect();
    let colors = state.colors.colors();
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
        let look = spec.look.mesh(spec.mode, fade);
        ui.painter()
            .add(Shape::mesh(state.mesh.build(&shape, colors, &look)));
    }

    Repaint::after_frame(fading, animating, spec.look.animation_frame).request(&ctx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{BlackBarsMode, LookConfig, OutputKey, SegmentMapping};
    use crate::display::layout::{SegmentLayout, resolve};
    use crate::display::test_support::{Change, center_and_right, center_to_right};

    fn spec_with(change: impl FnOnce(&mut Config), fps: u32) -> GlowSpec {
        let mut config = center_to_right();
        config.capture.target_fps = fps;
        change(&mut config);
        let output = resolve(&config, &center_and_right()).remove(0);
        GlowSpec::new(&output, &config)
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
            // Applied in the window's own pass, which the changed spec wakes.
            ("hide_from_capture", |c| {
                c.hide_from_capture = !c.hide_from_capture;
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
            spread: 0.1,
            look: GlowLook {
                fade_on_hover: false,
                ..GlowLook::of(&LookConfig::default(), 30)
            },
            hide_from_capture: true,
        }
    }

    #[test]
    fn the_empty_backing_fades_with_the_glow() {
        assert_eq!(black_fill(1.0), Color32::BLACK);
        assert_eq!(black_fill(0.5).a(), 128);
        assert_eq!(black_fill(0.0).a(), 0);
    }

    #[test]
    fn only_a_black_backing_that_stays_takes_clicks() {
        let mut s = spec(Edge::Left, GlowMode::Overlay);
        assert!(s.passthrough());
        s.mode = GlowMode::Dedicated;
        assert!(!s.passthrough());
        s.look.fade_on_hover = true;
        assert!(s.passthrough());
        s.mode = GlowMode::Overlay;
        assert!(s.passthrough());
    }

    #[test]
    fn switching_fade_on_hover_restarts_the_fade_level() {
        let mut window = GlowWindow::new(spec(Edge::Left, GlowMode::Overlay));
        let midway = {
            let mut fade = Fade::default();
            fade.step(0.0, false, 150.0);
            fade.step(0.0, true, 150.0);
            fade.step(0.05, true, 150.0);
            fade
        };
        window.state.lock().fade = midway;
        let mut other = spec(Edge::Left, GlowMode::Overlay);
        other.look.fade_ms = 300.0;
        assert!(window.set_spec(other.clone()));
        assert_eq!(window.state.lock().fade, midway);
        other.look.fade_on_hover = true;
        assert!(window.set_spec(other));
        assert_eq!(window.state.lock().fade, Fade::default());
    }

    #[test]
    fn changing_the_black_option_changes_the_spec() {
        let mut window = GlowWindow::new(spec(Edge::Left, GlowMode::Overlay));
        let mut other = spec(Edge::Left, GlowMode::Overlay);
        assert!(!window.set_spec(other.clone()));
        other.look.black_transparent = false;
        assert!(window.set_spec(other));
    }
}
