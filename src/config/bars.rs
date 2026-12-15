//! Settings for black bars (letterbox/pillarbox) around the picture of a captured monitor.

use super::{clamp_range, clamp_to, pretty_f32};
use serde::{Deserialize, Serialize};

/// Brightness (0..=255, the largest of R, G and B) up to which a pixel counts as black.
pub const BARS_THRESHOLD_RANGE: std::ops::RangeInclusive<u32> = 0..=64;
/// Bars thinner than this, in percent of the frame size, are ignored.
pub const BARS_MIN_SIZE_RANGE: std::ops::RangeInclusive<f32> = 0.2..=10.0;
/// Largest manual bar on one side, in percent of the frame size. Two opposite sides then
/// leave at least a fifth of the frame.
pub const BARS_MANUAL_RANGE: std::ops::RangeInclusive<f32> = 0.0..=40.0;

const DEFAULT_THRESHOLD: u32 = 24;
const DEFAULT_MIN_SIZE: f32 = 1.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlackBarsMode {
    /// The whole frame is the picture.
    #[default]
    Off,
    /// The bars are found in the captured frames.
    Auto,
    /// The bars are the percentages below.
    Manual,
}

impl BlackBarsMode {
    pub const ALL: [Self; 3] = [Self::Off, Self::Auto, Self::Manual];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Auto => "Auto",
            Self::Manual => "Manual",
        }
    }
}

/// Bars on each side, in percent of the frame size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ManualBars {
    #[serde(serialize_with = "pretty_f32::serialize")]
    pub top: f32,
    #[serde(serialize_with = "pretty_f32::serialize")]
    pub bottom: f32,
    #[serde(serialize_with = "pretty_f32::serialize")]
    pub left: f32,
    #[serde(serialize_with = "pretty_f32::serialize")]
    pub right: f32,
}

impl ManualBars {
    fn sanitize(&mut self) {
        for side in [
            &mut self.top,
            &mut self.bottom,
            &mut self.left,
            &mut self.right,
        ] {
            *side = clamp_to(*side, &BARS_MANUAL_RANGE, 0.0);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BlackBarsConfig {
    pub mode: BlackBarsMode,
    /// Auto: pixels up to this brightness are black.
    pub threshold: u32,
    /// Auto: bars thinner than this, in percent of the frame size, are not bars.
    #[serde(serialize_with = "pretty_f32::serialize")]
    pub min_size_pct: f32,
    pub manual: ManualBars,
}

impl Default for BlackBarsConfig {
    fn default() -> Self {
        Self {
            mode: BlackBarsMode::Off,
            threshold: DEFAULT_THRESHOLD,
            min_size_pct: DEFAULT_MIN_SIZE,
            manual: ManualBars::default(),
        }
    }
}

impl BlackBarsConfig {
    pub(super) fn sanitize(&mut self) {
        self.threshold = clamp_range(self.threshold, &BARS_THRESHOLD_RANGE);
        self.min_size_pct = clamp_to(self.min_size_pct, &BARS_MIN_SIZE_RANGE, DEFAULT_MIN_SIZE);
        self.manual.sanitize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn a_config_without_the_section_has_the_bars_off() {
        let config: Config = toml::from_str("[capture]\ntarget_fps = 20\n").unwrap();
        assert_eq!(config.capture.black_bars, BlackBarsConfig::default());
        assert_eq!(config.capture.black_bars.mode, BlackBarsMode::Off);
    }

    #[test]
    fn a_partial_section_keeps_the_other_defaults() {
        let config: Config = toml::from_str(
            "[capture.black_bars]\nmode = \"Manual\"\n[capture.black_bars.manual]\ntop = 12.5\n",
        )
        .unwrap();
        let bars = config.capture.black_bars;
        assert_eq!(bars.mode, BlackBarsMode::Manual);
        assert_eq!(bars.manual.top, 12.5);
        assert_eq!(bars.manual.bottom, 0.0);
        assert_eq!(bars.threshold, DEFAULT_THRESHOLD);
    }

    #[test]
    fn the_section_round_trips_without_float_noise() {
        let mut config = Config::default();
        config.capture.black_bars = BlackBarsConfig {
            mode: BlackBarsMode::Auto,
            threshold: 30,
            min_size_pct: 0.3,
            manual: ManualBars {
                top: 0.45,
                ..Default::default()
            },
        };
        let text = toml::to_string(&config).unwrap();
        assert!(text.contains("min_size_pct = 0.3\n"), "{text}");
        assert!(text.contains("top = 0.45\n"), "{text}");
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.capture.black_bars, config.capture.black_bars);
    }

    #[test]
    fn sanitize_clamps_and_replaces_non_finite_values() {
        let mut config = Config::default();
        config.capture.black_bars = BlackBarsConfig {
            mode: BlackBarsMode::Manual,
            threshold: 1000,
            min_size_pct: f32::NAN,
            manual: ManualBars {
                top: 90.0,
                bottom: -5.0,
                left: f32::INFINITY,
                right: 12.0,
            },
        };
        config.sanitize();
        let bars = config.capture.black_bars;
        assert_eq!(bars.threshold, *BARS_THRESHOLD_RANGE.end());
        assert_eq!(bars.min_size_pct, DEFAULT_MIN_SIZE);
        assert_eq!(
            (
                bars.manual.top,
                bars.manual.bottom,
                bars.manual.left,
                bars.manual.right
            ),
            (40.0, 0.0, 0.0, 12.0)
        );
    }
}
