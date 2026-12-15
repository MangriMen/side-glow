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

/// Range of every coordinate of a [`Cutout`], in percent of the monitor.
pub const CUTOUT_RANGE: std::ops::RangeInclusive<f32> = 0.0..=100.0;
/// Smallest width and height of a [`Cutout`], in percent of the monitor.
pub const CUTOUT_MIN: f32 = 2.0;

/// A rectangle where the glow on the bars is not drawn (the subtitles of a player), in percent
/// of the monitor. These are coordinates of the corners, not thicknesses of the sides.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cutout {
    #[serde(serialize_with = "pretty_f32::serialize")]
    pub x0: f32,
    #[serde(serialize_with = "pretty_f32::serialize")]
    pub y0: f32,
    #[serde(serialize_with = "pretty_f32::serialize")]
    pub x1: f32,
    #[serde(serialize_with = "pretty_f32::serialize")]
    pub y1: f32,
}

// By hand: the area is the lower middle of the screen, where subtitles are, not nothing.
impl Default for Cutout {
    fn default() -> Self {
        Self {
            x0: 15.0,
            y0: 85.0,
            x1: 85.0,
            y1: 98.0,
        }
    }
}

impl Cutout {
    /// A valid rectangle: finite, inside the monitor, in order and at least [`CUTOUT_MIN`] big.
    /// Values from the UI don't pass `sanitize`, so every user of a cutout calls this.
    pub fn normalized(self) -> Self {
        let all = [self.x0, self.y0, self.x1, self.y1];
        if all.iter().any(|v| !v.is_finite()) {
            return Self::default();
        }
        let axis = |a: f32, b: f32| {
            let a = a.clamp(*CUTOUT_RANGE.start(), *CUTOUT_RANGE.end());
            let b = b.clamp(*CUTOUT_RANGE.start(), *CUTOUT_RANGE.end());
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            if hi - lo >= CUTOUT_MIN {
                (lo, hi)
            } else if lo + CUTOUT_MIN <= *CUTOUT_RANGE.end() {
                (lo, lo + CUTOUT_MIN)
            } else {
                (*CUTOUT_RANGE.end() - CUTOUT_MIN, *CUTOUT_RANGE.end())
            }
        };
        let (x0, x1) = axis(self.x0, self.x1);
        let (y0, y1) = axis(self.y0, self.y1);
        Self { x0, y0, x1, y1 }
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

    fn cut(x0: f32, y0: f32, x1: f32, y1: f32) -> Cutout {
        Cutout { x0, y0, x1, y1 }
    }

    #[test]
    fn a_valid_cutout_is_kept() {
        let c = cut(10.0, 20.0, 30.0, 40.0);
        assert_eq!(c.normalized(), c);
        assert_eq!(Cutout::default().normalized(), Cutout::default());
    }

    #[test]
    fn a_cutout_is_put_in_order_clamped_and_kept_big_enough() {
        assert_eq!(
            cut(80.0, 90.0, 20.0, 50.0).normalized(),
            cut(20.0, 50.0, 80.0, 90.0)
        );
        assert_eq!(
            cut(-5.0, 10.0, 130.0, 20.0).normalized(),
            cut(0.0, 10.0, 100.0, 20.0)
        );
        assert_eq!(
            cut(10.0, 10.0, 10.5, 10.0).normalized(),
            cut(10.0, 10.0, 10.0 + CUTOUT_MIN, 10.0 + CUTOUT_MIN)
        );
        // Pushed against the far side it grows backwards.
        assert_eq!(
            cut(100.0, 99.5, 100.0, 100.0).normalized(),
            cut(100.0 - CUTOUT_MIN, 100.0 - CUTOUT_MIN, 100.0, 100.0)
        );
    }

    #[test]
    fn a_broken_cutout_becomes_the_default() {
        assert_eq!(cut(f32::NAN, 1.0, 2.0, 3.0).normalized(), Cutout::default());
        assert_eq!(
            cut(0.0, 0.0, f32::INFINITY, 3.0).normalized(),
            Cutout::default()
        );
    }

    #[test]
    fn a_partial_cutout_table_keeps_the_other_default_sides() {
        let config: Config = toml::from_str("[bars_glow.cutout]\nx0 = 20\n").unwrap();
        let c = config.bars_glow.cutout;
        assert_eq!(c.x0, 20.0);
        assert_eq!(c.y0, Cutout::default().y0);
        assert_eq!(c.x1, Cutout::default().x1);
    }

    #[test]
    fn a_file_without_the_cutout_has_it_off_with_the_default_area() {
        let config: Config = toml::from_str("[bars_glow]\nenabled = true\n").unwrap();
        assert!(!config.bars_glow.cutout_enabled);
        assert_eq!(config.bars_glow.cutout, Cutout::default());
        assert_eq!(config.bars_glow.opacity, 1.0);
    }

    #[test]
    fn the_cutout_round_trips_without_float_noise_and_is_sanitized_on_load() {
        let mut config = Config::default();
        config.bars_glow.cutout_enabled = true;
        config.bars_glow.cutout = cut(12.3, 80.1, 70.7, 99.9);
        let text = toml::to_string(&config).unwrap();
        assert!(text.contains("x0 = 12.3\n"), "{text}");
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.bars_glow, config.bars_glow);

        let mut broken = back;
        broken.bars_glow.cutout = cut(90.0, 50.0, 10.0, 500.0);
        broken.sanitize();
        assert_eq!(broken.bars_glow.cutout, cut(10.0, 50.0, 90.0, 100.0));
    }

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
