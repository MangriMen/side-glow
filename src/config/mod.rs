//! Persistent user configuration. Everything here is plain data: the rest of the app
//! derives capture plans and window specs from it.

pub mod bars;
pub mod store;

mod migrate;
mod model;
mod pretty_f32;
mod ranges;

pub use bars::{
    BARS_MANUAL_RANGE, BARS_MIN_SIZE_RANGE, BARS_THRESHOLD_RANGE, BlackBarsConfig, BlackBarsMode,
    CUTOUT_RANGE, Cutout,
};
pub use migrate::CONFIG_VERSION;
pub use model::{
    BarsGlowConfig, CaptureConfig, Config, Edge, GlowMode, LookConfig, MonitorId, OutputConfig,
    OutputKey, SegmentMapping,
};
pub use ranges::{
    BRIGHTNESS_RANGE, FADE_MS_RANGE, FPS_RANGE, GLOW_SPREAD_RANGE, OPACITY_RANGE, SATURATION_RANGE,
    SEGMENTS_RANGE, SMOOTHING_RANGE, STRIDE_RANGE, ZONE_DEPTH_RANGE,
};

/// A config read from `text` as loading reads it.
#[cfg(test)]
fn parse(text: &str) -> Result<Config, toml::de::Error> {
    let mut config: Config = toml::from_str(text)?;
    config.upgrade();
    Ok(config)
}
