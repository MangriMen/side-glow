//! Color data flowing from the capture threads to the glow windows.

pub mod bus;
pub mod color;
pub mod smoothing;

use crate::config::{Edge, OutputKey};
use crate::display::MonitorInfo;
use eframe::egui::ViewportId;

/// Linear-light RGB in `0.0..=1.0`.
pub type Rgb = [f32; 3];

/// Identity of a capture session's monitor: its handle and device path, as the sessions are
/// told apart. Windows reuses handle values when the display configuration changes, so a
/// late write of an old session lands on a key nothing reads any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SourceId(u64);

impl SourceId {
    pub fn of(monitor: &MonitorInfo) -> Self {
        use std::hash::{Hash, Hasher};
        // `DefaultHasher::new()` has fixed keys: equal input gives equal ids within a run.
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (monitor.handle, &monitor.id.device_path).hash(&mut hasher);
        Self(hasher.finish())
    }

    #[cfg(test)]
    pub fn test(n: u64) -> Self {
        Self(n)
    }

    pub fn raw(self) -> u64 {
        self.0
    }
}

/// What a captured strip of colors belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ZoneKey {
    /// The glow of an output (on a neighbouring monitor).
    Output(OutputKey),
    /// An edge of the picture of a source monitor, for the glow on its bars.
    Bars(SourceId, Edge),
}

pub fn glow_viewport_id(key: OutputKey) -> ViewportId {
    ViewportId::from_hash_of(("sideglow-glow", key.0))
}

pub fn bars_viewport_id(source: SourceId) -> ViewportId {
    ViewportId::from_hash_of(("sideglow-bars", source.raw()))
}
