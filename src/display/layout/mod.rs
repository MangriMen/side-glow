//! Pure geometry: which monitors touch, which outputs the auto layout creates, and how
//! capture segments on a source edge map onto the target monitor.

mod frame;
mod insets;
mod links;
mod preview;
mod resolve;
mod segments;
mod zone;

pub use frame::{BarRect, FrameRect, bar_rects, capture_zone_in, content_rect};
pub use insets::{Insets, max_inset, source_insets};
pub use links::{auto_outputs, is_duplicate, new_manual_output};
pub use preview::{PreviewGroup, preview_groups};
pub use resolve::{ResolvedOutput, bars_sources, resolve, source_monitors};
pub use segments::{SegmentLayout, project_onto_content};
pub use zone::zone_rect;
