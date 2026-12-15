//! Color data flowing from the capture threads to the glow windows.

pub mod bus;
pub mod color;
pub mod smoothing;

use crate::config::{Edge, OutputKey};
use eframe::egui::ViewportId;

/// Linear-light RGB in `0.0..=1.0`.
pub type Rgb = [f32; 3];

/// What a captured strip of colors belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ZoneKey {
    /// The glow of an output (on a neighbouring monitor).
    Output(OutputKey),
    /// An edge of the picture of a source monitor (by its handle), for the glow on its bars.
    Bars(isize, Edge),
}

pub fn glow_viewport_id(key: OutputKey) -> ViewportId {
    ViewportId::from_hash_of(("sideglow-glow", key.0))
}
