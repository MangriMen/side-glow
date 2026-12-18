//! Persistent user configuration. Everything here is plain data: the rest of the app
//! derives capture plans and window specs from it.

pub mod bars;
pub mod store;

use crate::i18n::Language;
pub use bars::{
    BARS_MANUAL_RANGE, BARS_MIN_SIZE_RANGE, BARS_THRESHOLD_RANGE, BlackBarsConfig, BlackBarsMode,
    CUTOUT_RANGE, Cutout,
};
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};

pub const CONFIG_VERSION: u32 = 3;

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

fn legacy_version() -> u32 {
    1
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// A file without this field predates versioning, so it is migrated from version 1.
    #[serde(default = "legacy_version")]
    pub version: u32,
    pub capture: CaptureConfig,
    pub look: LookConfig,
    /// Rebuild `outputs` from the physical monitor layout whenever it changes.
    pub auto_layout: bool,
    /// Monitors that are captured by the auto layout. Empty means the primary monitor.
    pub sources: Vec<MonitorId>,
    pub show_zone_preview: bool,
    /// Keep the glow out of screenshots, recordings and our own capture.
    pub hide_from_capture: bool,
    /// The same for the zone frames; separate so they can be shown in a screenshot (or hidden
    /// from our own capture, where they would be mistaken for content) without the glow.
    pub hide_preview_from_capture: bool,
    /// Interface language. Added without a version bump: a file without it means `auto`, and
    /// older builds ignore it.
    pub language: Language,
    pub bars_glow: BarsGlowConfig,
    pub outputs: Vec<OutputConfig>,
}

/// Glow on the black bars of a source monitor itself.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarsGlowConfig {
    pub enabled: bool,
    /// Maximum opacity of the glow on the bars.
    #[serde(serialize_with = "pretty_f32::serialize")]
    pub opacity: f32,
    /// A bar's glow fades out while the cursor is on that bar (the controls of a player are
    /// under it).
    pub fade_on_hover: bool,
    /// Keep `cutout` free of the glow (the subtitles of a player are there).
    pub cutout_enabled: bool,
    /// Remembered while `cutout_enabled` is off.
    pub cutout: Cutout,
}

// By hand: a derived default would make the opacity 0 for a file that has `enabled` only.
impl Default for BarsGlowConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            opacity: 1.0,
            fade_on_hover: true,
            cutout_enabled: false,
            cutout: Cutout::default(),
        }
    }
}

impl BarsGlowConfig {
    /// The cutout, normalized, while it is on.
    pub fn active_cutout(&self) -> Option<Cutout> {
        self.cutout_enabled.then(|| self.cutout.normalized())
    }

    fn sanitize(&mut self) {
        self.opacity = clamp_to(self.opacity, &OPACITY_RANGE, 1.0);
        self.cutout = self.cutout.normalized();
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            capture: CaptureConfig::default(),
            look: LookConfig::default(),
            auto_layout: true,
            sources: Vec::new(),
            show_zone_preview: false,
            hide_from_capture: true,
            hide_preview_from_capture: true,
            language: Language::default(),
            bars_glow: BarsGlowConfig::default(),
            outputs: Vec::new(),
        }
    }
}

impl Config {
    /// Brings a config read from a file up to date: the migrations from the version the file
    /// declares, then clamping into range. A file from a newer version only gets this
    /// version's number; the store keeps that file read-only.
    pub fn upgrade(&mut self) {
        self.migrate();
        self.sanitize();
    }

    /// Clamps every value into its valid range, so hand-edited files can't break the app.
    pub fn sanitize(&mut self) {
        self.capture.sanitize();
        self.look.sanitize();
        self.bars_glow.sanitize();
        for output in &mut self.outputs {
            output.sanitize();
        }
    }

    /// Adds `id` to the captured monitors, or removes it. `current` is the effective list
    /// (the primary monitor when `sources` is empty). The last monitor can't be removed.
    pub fn toggle_source(&mut self, current: &[MonitorId], id: &MonitorId) {
        let mut sources = current.to_vec();
        if let Some(index) = sources.iter().position(|s| s.matches(id)) {
            if sources.len() == 1 {
                return;
            }
            sources.remove(index);
        } else {
            sources.push(id.clone());
        }
        self.sources = sources;
    }

    /// Moves what older versions stored into today's fields, in version order, and marks the
    /// config as the current version.
    fn migrate(&mut self) {
        if self.version < 2 {
            // Version 1 stored these on every output. Since version 2 they are global
            // settings, and a value on an output is an override.
            for output in &mut self.outputs {
                output.segments = None;
                output.zone_depth_px = None;
                output.opacity = None;
            }
        }
        if self.version < 3 {
            // Version 3 has a global backing; a mode on an output is an override. Every
            // output of an older file had one, and Overlay is the global default, so those
            // are not overrides.
            for output in &mut self.outputs {
                if output.mode == Some(GlowMode::Overlay) {
                    output.mode = None;
                }
            }
        }
        self.version = CONFIG_VERSION;
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureConfig {
    pub target_fps: u32,
    /// Distance in pixels between sampled pixels inside a capture zone.
    pub sample_stride: u32,
    /// Number of independent colors along each edge.
    pub segments: u32,
    /// Depth of the capture zone into the source monitor, in pixels.
    pub zone_depth_px: u32,
    /// Black bars around the picture, which the capture zones stay inside of.
    pub black_bars: BlackBarsConfig,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            target_fps: 30,
            sample_stride: 4,
            segments: 8,
            zone_depth_px: 120,
            black_bars: BlackBarsConfig::default(),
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LookConfig {
    #[serde(serialize_with = "pretty_f32::serialize")]
    pub brightness: f32,
    #[serde(serialize_with = "pretty_f32::serialize")]
    pub saturation: f32,
    /// Time constant of the exponential color smoothing, in milliseconds.
    #[serde(serialize_with = "pretty_f32::serialize")]
    pub smoothing_ms: f32,
    /// How quickly the glow fades from the edge, as a fraction of the target monitor size.
    #[serde(serialize_with = "pretty_f32::serialize")]
    pub glow_spread: f32,
    /// Maximum opacity of overlay glows.
    #[serde(serialize_with = "pretty_f32::serialize")]
    pub opacity: f32,
    /// Overlay glows are transparent where the captured color is black.
    pub black_transparent: bool,
    /// What the glow is drawn on, unless an output overrides it.
    pub backing: GlowMode,
    /// The glow of a monitor fades out while the cursor is on that monitor.
    pub fade_on_hover: bool,
    /// How long that fade takes, in milliseconds.
    #[serde(serialize_with = "pretty_f32::serialize")]
    pub fade_ms: f32,
}

impl Default for LookConfig {
    fn default() -> Self {
        Self {
            brightness: 1.0,
            saturation: 1.0,
            smoothing_ms: 150.0,
            glow_spread: 0.08,
            opacity: 1.0,
            black_transparent: true,
            backing: GlowMode::Overlay,
            fade_on_hover: false,
            fade_ms: 150.0,
        }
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

/// Side of a monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

impl Edge {
    pub const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Top, Self::Bottom];

    /// Position in `ALL`.
    pub const fn index(self) -> usize {
        self as usize
    }

    pub fn opposite(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Top,
        }
    }

    /// Left and right edges run vertically, so their segments are stacked along y.
    pub fn is_vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    /// Right and bottom edges lie at the end of the axis across them, so the depth there is
    /// counted back from the end.
    pub fn is_far(self) -> bool {
        matches!(self, Self::Right | Self::Bottom)
    }

    /// Of an `(x, y)` pair, the part that runs along this edge: y for left and right.
    pub fn along<T>(self, (x, y): (T, T)) -> T {
        if self.is_vertical() { y } else { x }
    }

    /// Of an `(x, y)` pair, the part across this edge, its depth: x for left and right.
    pub fn across<T>(self, (x, y): (T, T)) -> T {
        if self.is_vertical() { x } else { y }
    }

    /// The `(x, y)` pair of what lies `along` and `across` this edge; inverse of the two above.
    pub fn to_xy<T>(self, along: T, across: T) -> (T, T) {
        if self.is_vertical() {
            (across, along)
        } else {
            (along, across)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GlowMode {
    /// Transparent backing: a click-through layer on top of whatever the monitor shows.
    /// Named "Transparent" in the UI; the file keeps the old name so older builds read it.
    #[serde(alias = "Transparent")]
    Overlay,
    /// Black backing: the monitor is used only as a light and the glow fades into black.
    /// Named "Black" in the UI.
    #[serde(alias = "Black")]
    Dedicated,
}

impl GlowMode {
    pub const ALL: [Self; 2] = [Self::Overlay, Self::Dedicated];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SegmentMapping {
    /// The whole source edge is stretched over the whole target edge.
    Stretch,
    /// Only the part of the edges that physically face each other is used.
    Aligned,
}

impl SegmentMapping {
    pub const ALL: [Self; 2] = [Self::Stretch, Self::Aligned];
}

/// Identifies a physical monitor across reboots and reconnects.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct MonitorId {
    /// Device interface path, stable for a given monitor on a given port.
    pub device_path: String,
    /// GDI name such as `\\.\DISPLAY1`; used as a fallback, it may change between boots.
    pub device_name: String,
    /// Human readable name, only for display.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
}

impl MonitorId {
    /// Whether a saved id and the id of a connected monitor name the same monitor. Two
    /// connected monitors are compared with `MonitorInfo::is_same_monitor`.
    pub fn matches(&self, other: &MonitorId) -> bool {
        if !self.device_path.is_empty() && !other.device_path.is_empty() {
            return self.device_path == other.device_path;
        }
        !self.device_name.is_empty() && self.device_name == other.device_name
    }

    pub fn display_name(&self) -> &str {
        if self.name.is_empty() {
            &self.device_name
        } else {
            &self.name
        }
    }
}

/// One glow: a capture zone on the `source` monitor lighting up the `target` monitor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputConfig {
    pub enabled: bool,
    pub source: MonitorId,
    pub target: MonitorId,
    /// Edge of the source monitor that is sampled.
    pub source_edge: Edge,
    pub mapping: SegmentMapping,
    // Per-output overrides of the global settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<GlowMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fade_on_hover: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub segments: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zone_depth_px: Option<u32>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "pretty_f32::serialize_option"
    )]
    pub opacity: Option<f32>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "pretty_f32::serialize_option"
    )]
    pub glow_spread: Option<f32>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "pretty_f32::serialize_option"
    )]
    pub brightness: Option<f32>,
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            source: MonitorId::default(),
            target: MonitorId::default(),
            source_edge: Edge::Left,
            mapping: SegmentMapping::Stretch,
            // Must stay `None`: a missing key is read as this, and `Some` would pin the
            // output to one backing after the first save.
            mode: None,
            fade_on_hover: None,
            segments: None,
            zone_depth_px: None,
            opacity: None,
            glow_spread: None,
            brightness: None,
        }
    }
}

impl OutputConfig {
    /// Stable identity of the output; used for window ids and color routing.
    pub fn key(&self) -> OutputKey {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.source.device_path.hash(&mut hasher);
        self.source.device_name.hash(&mut hasher);
        self.target.device_path.hash(&mut hasher);
        self.target.device_name.hash(&mut hasher);
        self.source_edge.hash(&mut hasher);
        OutputKey(hasher.finish())
    }

    /// The backing this output uses: its override or the global one.
    pub fn effective_mode(&self, look: &LookConfig) -> GlowMode {
        self.mode.unwrap_or(look.backing)
    }

    /// Whether the glow fades out under the cursor: this output's override or the global one.
    pub fn effective_fade(&self, look: &LookConfig) -> bool {
        self.fade_on_hover.unwrap_or(look.fade_on_hover)
    }

    /// Whether `other` describes the same source/target/edge link.
    pub fn same_link(&self, other: &OutputConfig) -> bool {
        self.source_edge == other.source_edge
            && self.source.matches(&other.source)
            && self.target.matches(&other.target)
    }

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct OutputKey(pub u64);

/// TOML floats are f64, so `0.45f32` would be written as `0.44999998807907104`.
/// Going through the shortest decimal representation keeps the file readable.
mod pretty_f32 {
    use serde::Serializer;

    fn widen(value: f32) -> f64 {
        value.to_string().parse().unwrap_or(f64::from(value))
    }

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "the signature serde's `serialize_with` calls"
    )]
    pub fn serialize<S: Serializer>(value: &f32, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(widen(*value))
    }

    #[expect(
        clippy::ref_option,
        clippy::trivially_copy_pass_by_ref,
        reason = "the signature serde's `serialize_with` calls"
    )]
    pub fn serialize_option<S: Serializer>(
        value: &Option<f32>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            Some(value) => serializer.serialize_some(&widen(*value)),
            None => serializer.serialize_none(),
        }
    }
}

fn clamp_range(value: u32, range: &std::ops::RangeInclusive<u32>) -> u32 {
    value.clamp(*range.start(), *range.end())
}

fn clamp_to(value: f32, range: &std::ops::RangeInclusive<f32>, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(*range.start(), *range.end())
    } else {
        fallback
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edge_index_is_the_position_in_all() {
        for (i, edge) in Edge::ALL.into_iter().enumerate() {
            assert_eq!(edge.index(), i);
        }
    }

    #[test]
    fn edges_split_a_pair_into_along_and_across() {
        let xy = ("x", "y");
        for (edge, along, far) in [
            (Edge::Left, "y", false),
            (Edge::Right, "y", true),
            (Edge::Top, "x", false),
            (Edge::Bottom, "x", true),
        ] {
            assert_eq!(edge.along(xy), along, "{edge:?}");
            assert_ne!(edge.across(xy), along, "{edge:?}");
            assert_eq!(edge.to_xy(edge.along(xy), edge.across(xy)), xy, "{edge:?}");
            assert_eq!(edge.is_far(), far, "{edge:?}");
        }
    }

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
    fn version_1_output_values_become_global() {
        let mut config = Config {
            version: 1,
            ..Default::default()
        };
        config.outputs.push(OutputConfig {
            segments: Some(8),
            zone_depth_px: Some(120),
            opacity: Some(1.0),
            glow_spread: Some(0.3),
            ..Default::default()
        });
        config.migrate();
        assert_eq!(config.version, CONFIG_VERSION);
        let output = &config.outputs[0];
        assert_eq!(
            (output.segments, output.zone_depth_px, output.opacity),
            (None, None, None)
        );
        // Overrides that already existed in version 1 are kept.
        assert_eq!(output.glow_spread, Some(0.3));
    }

    #[test]
    fn a_newer_file_is_not_migrated() {
        let mut config = Config {
            version: CONFIG_VERSION + 1,
            ..Default::default()
        };
        config.outputs.push(OutputConfig {
            mode: Some(GlowMode::Overlay),
            segments: Some(8),
            ..Default::default()
        });
        config.migrate();
        assert_eq!(config.version, CONFIG_VERSION);
        let output = &config.outputs[0];
        assert_eq!(
            (output.mode, output.segments),
            (Some(GlowMode::Overlay), Some(8))
        );
    }

    #[test]
    fn monitor_id_prefers_device_path() {
        let a = MonitorId {
            device_path: "path-a".into(),
            device_name: r"\\.\DISPLAY1".into(),
            name: String::new(),
        };
        let renumbered = MonitorId {
            device_name: r"\\.\DISPLAY2".into(),
            ..a.clone()
        };
        let other = MonitorId {
            device_path: "path-b".into(),
            ..a.clone()
        };
        assert!(a.matches(&renumbered));
        assert!(!a.matches(&other));
    }

    fn id(path: &str) -> MonitorId {
        MonitorId {
            device_path: path.into(),
            device_name: String::new(),
            name: String::new(),
        }
    }

    #[test]
    fn toggle_source_adds_removes_and_keeps_the_last() {
        let mut config = Config::default();
        let (a, b) = (id("a"), id("b"));

        config.toggle_source(std::slice::from_ref(&a), &b);
        assert_eq!(config.sources, vec![a.clone(), b.clone()]);

        config.toggle_source(&[a.clone(), b.clone()], &a);
        assert_eq!(config.sources, vec![b.clone()]);

        // The only captured monitor stays.
        config.toggle_source(std::slice::from_ref(&b), &b);
        assert_eq!(config.sources, vec![b]);
    }
}
