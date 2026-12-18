//! Valid ranges of the settings, and clamping a loaded config into them.

use super::{BarsGlowConfig, CaptureConfig, Config, LookConfig, OutputConfig};
use std::ops::RangeInclusive;

pub const FPS_RANGE: RangeInclusive<u32> = 1..=144;
pub const STRIDE_RANGE: RangeInclusive<u32> = 1..=64;
pub const SEGMENTS_RANGE: RangeInclusive<u32> = 1..=64;
pub const ZONE_DEPTH_RANGE: RangeInclusive<u32> = 8..=1000;
pub const GLOW_SPREAD_RANGE: RangeInclusive<f32> = 0.01..=0.5;
pub const BRIGHTNESS_RANGE: RangeInclusive<f32> = 0.0..=2.0;
pub const SATURATION_RANGE: RangeInclusive<f32> = 0.0..=2.0;
pub const OPACITY_RANGE: RangeInclusive<f32> = 0.0..=1.0;
pub const SMOOTHING_RANGE: RangeInclusive<f32> = 0.0..=2000.0;
pub const FADE_MS_RANGE: RangeInclusive<f32> = 0.0..=1000.0;

pub(super) fn clamp_range(value: u32, range: &RangeInclusive<u32>) -> u32 {
    value.clamp(*range.start(), *range.end())
}

pub(super) fn clamp_to(value: f32, range: &RangeInclusive<f32>, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(*range.start(), *range.end())
    } else {
        fallback
    }
}

impl Config {
    /// Clamps every value into its valid range, so hand-edited files can't break the app.
    pub fn sanitize(&mut self) {
        self.capture.sanitize();
        self.look.sanitize();
        self.bars_glow.sanitize();
        for output in &mut self.outputs {
            output.sanitize();
        }
    }
}

impl CaptureConfig {
    fn sanitize(&mut self) {
        self.target_fps = clamp_range(self.target_fps, &FPS_RANGE);
        self.sample_stride = clamp_range(self.sample_stride, &STRIDE_RANGE);
        self.segments = clamp_range(self.segments, &SEGMENTS_RANGE);
        self.zone_depth_px = clamp_range(self.zone_depth_px, &ZONE_DEPTH_RANGE);
        self.black_bars.sanitize();
    }
}

impl LookConfig {
    fn sanitize(&mut self) {
        let d = Self::default();
        self.fade_ms = clamp_to(self.fade_ms, &FADE_MS_RANGE, d.fade_ms);
        self.brightness = clamp_to(self.brightness, &BRIGHTNESS_RANGE, d.brightness);
        self.saturation = clamp_to(self.saturation, &SATURATION_RANGE, d.saturation);
        self.smoothing_ms = clamp_to(self.smoothing_ms, &SMOOTHING_RANGE, d.smoothing_ms);
        self.glow_spread = clamp_to(self.glow_spread, &GLOW_SPREAD_RANGE, d.glow_spread);
        self.opacity = clamp_to(self.opacity, &OPACITY_RANGE, d.opacity);
    }
}

impl BarsGlowConfig {
    fn sanitize(&mut self) {
        self.opacity = clamp_to(self.opacity, &OPACITY_RANGE, Self::default().opacity);
        self.cutout = self.cutout.normalized();
    }
}

impl OutputConfig {
    fn sanitize(&mut self) {
        self.segments = self.segments.map(|n| clamp_range(n, &SEGMENTS_RANGE));
        self.zone_depth_px = self
            .zone_depth_px
            .map(|d| clamp_range(d, &ZONE_DEPTH_RANGE));
        let look = LookConfig::default();
        self.opacity = self
            .opacity
            .map(|o| clamp_to(o, &OPACITY_RANGE, look.opacity));
        self.glow_spread = self
            .glow_spread
            .map(|s| clamp_to(s, &GLOW_SPREAD_RANGE, look.glow_spread));
        self.brightness = self
            .brightness
            .map(|b| clamp_to(b, &BRIGHTNESS_RANGE, look.brightness));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::parse;

    #[test]
    fn sanitize_clamps_hand_edited_values() {
        let mut config = Config::default();
        config.capture.target_fps = 0;
        config.look.brightness = f32::NAN;
        config.outputs.push(OutputConfig {
            segments: Some(0),
            zone_depth_px: Some(1_000_000),
            ..Default::default()
        });
        config.sanitize();
        assert_eq!(config.capture.target_fps, 1);
        assert_eq!(config.look.brightness, 1.0);
        assert_eq!(config.outputs[0].segments, Some(1));
        assert_eq!(
            config.outputs[0].zone_depth_px,
            Some(*ZONE_DEPTH_RANGE.end())
        );
    }

    #[test]
    fn the_glow_on_bars_keeps_its_defaults_for_missing_fields() {
        // A file from PR 5 has `enabled` only: the glow must not turn invisible.
        let config = parse("version = 3\n[bars_glow]\nenabled = true\n").unwrap();
        assert!(config.bars_glow.enabled);
        assert_eq!(config.bars_glow.opacity, 1.0);
        assert!(config.bars_glow.fade_on_hover);

        for (text, expected) in [("-1.0", 0.0), ("7.0", 1.0), ("nan", 1.0)] {
            let config = parse(&format!("version = 3\n[bars_glow]\nopacity = {text}\n")).unwrap();
            assert_eq!(config.bars_glow.opacity, expected, "{text}");
        }
    }

    #[test]
    fn fade_time_is_clamped() {
        for (text, expected) in [
            ("fade_ms = -5.0", 0.0),
            ("fade_ms = 99999.0", 1000.0),
            ("fade_ms = nan", 150.0),
        ] {
            let config = parse(&format!("version = 3\n[look]\n{text}\n")).unwrap();
            assert_eq!(config.look.fade_ms, expected, "{text}");
        }
    }
}
