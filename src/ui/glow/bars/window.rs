//! The window itself: overlay state, per-edge smoothing and fade, the mesh.

use super::spec::{BarsGlowSpec, hover_key};
use crate::colors::ZoneKey;
use crate::colors::bus::ColorBus;
use crate::config::{Edge, GlowMode};
use crate::display::layout::BarRect;
use crate::ui::geometry::{cutout_in_window, rect_in_window};
use crate::ui::glow::fade::{Fade, FadeStep};
use crate::ui::glow::look::GlowColors;
use crate::ui::glow::repaint::Repaint;
use crate::ui::glow_mesh::{MeshBuilder, MeshShape};
use crate::ui::hover::HoverReader;
use crate::ui::overlay::{CaptureExclusion, OverlayState, overlay_builder};
use eframe::egui::{self, Shape, ViewportId};
use parking_lot::Mutex;
use std::sync::Arc;

/// Each bar fades on its own: the cursor is on one bar at a time.
#[derive(Default)]
struct EdgeState {
    colors: GlowColors,
    fade: Fade,
}

#[derive(Default)]
struct BarsState {
    overlay: OverlayState,
    edges: [EdgeState; 4],
    /// Per edge, apart from `edges`: their reset must not drop the buffers.
    meshes: [MeshBuilder; 4],
}

/// A new window starts hidden and is excluded from the capture before it is shown.
pub struct BarsGlowWindow {
    spec: Arc<BarsGlowSpec>,
    state: Arc<Mutex<BarsState>>,
}

impl BarsGlowWindow {
    pub fn new(spec: BarsGlowSpec) -> Self {
        Self {
            spec: Arc::new(spec),
            state: Arc::default(),
        }
    }

    pub fn spec(&self) -> &BarsGlowSpec {
        &self.spec
    }

    /// Tells the window apart from a new one for the same source.
    #[cfg(test)]
    pub(super) fn identity(&self) -> *const () {
        Arc::as_ptr(&self.state).cast()
    }

    /// Replaces the spec. The window is drawn in the next pass anyway; no wake-up of the
    /// viewport (see `ColorBus::publish`).
    pub fn set_spec(&mut self, spec: BarsGlowSpec) {
        if *self.spec != spec {
            self.spec = Arc::new(spec);
        }
    }

    /// An immediate viewport, as `GlowWindow::show` (same workaround). `bars`: what
    /// `bars_now` gave in this pass.
    pub fn show(
        &self,
        ctx: &egui::Context,
        bus: &Arc<ColorBus>,
        hover: &HoverReader,
        visible: bool,
        bars: &[BarRect],
    ) {
        let spec = self.spec.clone();
        let state = self.state.clone();
        let bus = bus.clone();
        let hover = hover.clone();
        let builder = overlay_builder(&spec.title, spec.rect, spec.scale, true);
        let id = ViewportId::from_hash_of(("sideglow-bars", spec.source.raw()));
        ctx.show_viewport_immediate(id, builder, move |ui, _| {
            render(ui, &spec, &mut state.lock(), &bus, &hover, visible, bars);
        });
    }
}

fn render(
    ui: &egui::Ui,
    spec: &BarsGlowSpec,
    state: &mut BarsState,
    bus: &ColorBus,
    hover: &HoverReader,
    visible: bool,
    bars: &[BarRect],
) {
    let ctx = ui.ctx().clone();
    state.overlay.set_suspended(!visible);
    // Click-through, and not to take the focus of a player when it appears.
    state.overlay.update(
        &ctx,
        &spec.title,
        spec.rect,
        CaptureExclusion::Required,
        true,
        true,
    );

    if !visible {
        // Nothing is kept: what was smoothed is stale by the time the window is back.
        state.edges = Default::default();
        return;
    }

    let now = ctx.input(|i| i.time);
    let window = ui.max_rect();
    let (mut animating, mut fading) = (false, false);

    for edge in Edge::ALL {
        let edge_state = &mut state.edges[edge.index()];
        // No bar, or no colors of its edge yet (`None`: a still screen sends none): nothing
        // to draw, and what was smoothed is stale by the time it comes back.
        let drawn = bars
            .iter()
            .find(|b| b.edge == edge)
            .zip(bus.latest(ZoneKey::Bars(spec.source, edge)))
            .filter(|(_, colors)| !colors.is_empty());
        let Some((bar, colors)) = drawn else {
            *edge_state = EdgeState::default();
            continue;
        };

        animating |= edge_state.colors.step(&colors, &spec.look, now);

        let hovered = spec.look.fade_on_hover && hover.is_hovered(hover_key(spec.source, edge));
        let FadeStep {
            fade,
            fading: edge_fading,
        } = edge_state.fade.step(now, hovered, spec.look.fade_ms);
        fading |= edge_fading;
        if fade <= 0.0 {
            continue;
        }

        let shape = MeshShape {
            rect: rect_in_window(window, spec.rect.size_u32(), bar.rect),
            anchor: edge.opposite(),
            along: bar.along,
            spread: None,
            hole: spec.cutout.map(|c| cutout_in_window(window, c)),
        };
        let look = spec.look.mesh(GlowMode::Overlay, fade);
        let mesh = state.meshes[edge.index()].build(&shape, edge_state.colors.colors(), &look);
        // A cutout over the whole bar leaves no triangles (the vertices stay).
        if !mesh.indices.is_empty() {
            ui.painter().add(Shape::mesh(mesh));
        }
    }

    Repaint::after_frame(fading, animating, spec.look.animation_frame).request(&ctx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::glow::bars::test_support::{manual, monitor_at, spec_for};

    #[test]
    fn a_new_window_starts_with_nothing_drawn() {
        let monitor = monitor_at(0);
        let window = BarsGlowWindow::new(spec_for(&monitor, manual(10.0, 0.0)));
        let state = window.state.lock();
        assert!(state.edges.iter().all(|e| e.fade == Fade::default()));
    }
}
