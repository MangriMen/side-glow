//! Screen capture: plans what to sample, runs the capture sessions and reads the zones back
//! from the GPU.

mod average;
pub mod bars;
mod handler;
mod plan;
pub mod sampler;
mod session;
mod wgc;

pub use plan::{add_bars_zones, plan_sources};
pub use session::{CaptureService, SessionStatus};
pub use wgc::WgcBackend;
