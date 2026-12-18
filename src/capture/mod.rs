//! Screen capture: plans what to sample, runs the capture sessions and reads the zones back
//! from the GPU.

mod average;
pub mod bars;
mod handler;
mod plan;
pub mod sampler;
mod session;
mod wgc;

pub use plan::{SourcePlan, add_bars_zones, bars_zones, plan_sources, zone_geometry};
pub use session::{CaptureService, SessionStatus};
pub use wgc::WgcBackend;
