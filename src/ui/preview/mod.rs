//! A transparent, click-through layer over a source monitor that shows what is sampled:
//! the areas for the glows of the outputs, the four edges of the picture for the glow on the
//! bars (and where that glow lies), the black bars in use and their sizes in pixels.

mod layout;
mod paint;
mod primitives;
mod spec;

pub use spec::PreviewSpec;

use super::overlay::{CaptureExclusion, OverlayState, overlay_builder};
use crate::colors::SourceId;
use eframe::egui;
use parking_lot::Mutex;
use std::sync::Arc;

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

    pub fn source(&self) -> SourceId {
        self.spec.source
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
            paint::paint(ui, &spec);
        });
    }

    pub fn request_repaint(&self, ctx: &egui::Context) {
        ctx.request_repaint_of(self.spec.viewport_id());
    }
}
