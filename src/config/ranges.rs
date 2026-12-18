//! Valid ranges of the settings, and clamping a loaded config into them.

use super::{BarsGlowConfig, CaptureConfig, Config, LookConfig, OutputConfig};

pub const FPS_RANGE: std::ops::RangeInclusive<u32> = 1..=144;
pub const STRIDE_RANGE: std::ops::RangeInclusive<u32> = 1..=64;
pub const SEGMENTS_RANGE: std::ops::RangeInclusive<u32> = 1..=64;
pub const ZONE_DEPTH_RANGE: std::ops::RangeInclusive<u32> = 8..=1000;
pub const GLOW_SPREAD_RANGE: std::ops::RangeInclusive<f32> = 0.01..=0.5;
pub const BRIGHTNESS_RANGE: std::ops::RangeInclusive<f32> = 0.0..=2.0;
pub const SATURATION_RANGE: std::ops::RangeInclusive<f32> = 0.0..=2.0;
pub const OPACITY_RANGE: std::ops::RangeInclusive<f32> = 0.0..=1.0;
pub const SMOOTHING_RANGE: std::ops::RangeInclusive<f32> = 0.0..=2000.0;
pub const FADE_MS_RANGE: std::ops::RangeInclusive<f32> = 0.0..=1000.0;

pub(super) fn clamp_range(value: u32, range: &std::ops::RangeInclusive<u32>) -> u32 {
    value.clamp(*range.start(), *range.end())
}

pub(super) fn clamp_to(value: f32, range: &std::ops::RangeInclusive<f32>, fallback: f32) -> f32 {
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
        self.fade_ms = clamp_to(self.fade_ms, &FADE_MS_RANGE, 150.0);
        self.brightness = clamp_to(self.brightness, &BRIGHTNESS_RANGE, 1.0);
        self.saturation = clamp_to(self.saturation, &SATURATION_RANGE, 1.0);
        self.smoothing_ms = clamp_to(self.smoothing_ms, &SMOOTHING_RANGE, 150.0);
        self.glow_spread = clamp_to(self.glow_spread, &GLOW_SPREAD_RANGE, 0.08);
        self.opacity = clamp_to(self.opacity, &OPACITY_RANGE, 1.0);
    }
}

impl BarsGlowConfig {
    fn sanitize(&mut self) {
        self.opacity = clamp_to(self.opacity, &OPACITY_RANGE, 1.0);
        self.cutout = self.cutout.normalized();
    }
}

impl OutputConfig {
    fn sanitize(&mut self) {
        self.segments = self.segments.map(|n| clamp_range(n, &SEGMENTS_RANGE));
        self.zone_depth_px = self
            .zone_depth_px
            .map(|d| clamp_range(d, &ZONE_DEPTH_RANGE));
        self.opacity = self.opacity.map(|o| clamp_to(o, &OPACITY_RANGE, 1.0));
        self.glow_spread = self
            .glow_spread
            .map(|d| clamp_to(d, &GLOW_SPREAD_RANGE, 0.08));
        self.brightness = self.brightness.map(|b| clamp_to(b, &BRIGHTNESS_RANGE, 1.0));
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
