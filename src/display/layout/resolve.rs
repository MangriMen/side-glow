//! What is active now: the outputs whose monitors are connected, and the monitors that need
//! a capture session.

use super::SegmentLayout;
use crate::config::{BlackBarsConfig, BlackBarsMode, Config, OutputConfig, OutputKey};
use crate::display::MonitorInfo;
use std::collections::HashSet;

/// Monitors captured by the auto layout: the configured ones, or the primary monitor.
pub fn source_monitors<'a>(config: &Config, monitors: &'a [MonitorInfo]) -> Vec<&'a MonitorInfo> {
    let configured: Vec<_> = monitors
        .iter()
        .filter(|m| config.sources.iter().any(|id| id.matches(&m.id)))
        .collect();
    if !configured.is_empty() {
        return configured;
    }
    monitors
        .iter()
        .find(|m| m.is_primary)
        .or(monitors.first())
        .into_iter()
        .collect()
}

/// Monitors that need a capture session, besides those of the outputs, for what is drawn on
/// the monitor itself: the glow on its bars. Those are the sources of the active outputs and,
/// with the auto layout (which has no outputs for a lone monitor), `source_monitors`.
pub fn bars_sources(
    config: &Config,
    monitors: &[MonitorInfo],
    outputs: &[ResolvedOutput],
) -> Vec<MonitorInfo> {
    // Without bars there is nothing to glow on, so nothing is captured for it.
    let bars = &config.capture.black_bars;
    let manual = &bars.manual;
    let no_bars = match bars.mode {
        BlackBarsMode::Off => true,
        BlackBarsMode::Auto => false,
        BlackBarsMode::Manual => [manual.top, manual.bottom, manual.left, manual.right]
            .iter()
            .all(|&p| p <= 0.0),
    };
    if !config.bars_glow.enabled || no_bars {
        return Vec::new();
    }
    let mut sources: Vec<MonitorInfo> = Vec::new();
    let candidates = outputs.iter().map(|o| &o.source).chain(
        config
            .auto_layout
            .then(|| source_monitors(config, monitors))
            .into_iter()
            .flatten(),
    );
    for monitor in candidates {
        if !sources.iter().any(|s| s.handle == monitor.handle) {
            sources.push(monitor.clone());
        }
    }
    sources
}

/// An enabled output whose monitors are both connected.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedOutput {
    pub key: OutputKey,
    pub config: OutputConfig,
    pub source: MonitorInfo,
    pub target: MonitorInfo,
    pub segments: SegmentLayout,
    /// Effective values: the output's override or the global setting.
    pub segment_count: u32,
    pub zone_depth_px: u32,
    pub bars: BlackBarsConfig,
}

pub fn resolve(config: &Config, monitors: &[MonitorInfo]) -> Vec<ResolvedOutput> {
    let find = |id| monitors.iter().find(|m| m.id.matches(id));
    // Outputs with the same key would share a window and a color slot, so only the first
    // one of a duplicated link is used.
    let mut seen = HashSet::new();
    config
        .outputs
        .iter()
        .filter(|o| o.enabled)
        .filter_map(|o| {
            let source = find(&o.source)?;
            let target = find(&o.target)?;
            if source.handle == target.handle || !seen.insert(o.key()) {
                return None;
            }
            Some(ResolvedOutput {
                key: o.key(),
                config: o.clone(),
                source: source.clone(),
                target: target.clone(),
                segments: SegmentLayout::new(o.mapping, o.source_edge, &source.rect, &target.rect),
                segment_count: o.segments.unwrap_or(config.capture.segments),
                zone_depth_px: o.zone_depth_px.unwrap_or(config.capture.zone_depth_px),
                bars: config.capture.black_bars.clone(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::MonitorId;
    use crate::display::PxRect;
    use crate::display::layout::{auto_outputs, is_duplicate};
    use crate::display::test_support::monitor;

    #[test]
    fn resolve_skips_disabled_and_missing() {
        let monitors = [
            monitor("C", PxRect::new(0, 0, 1920, 1080), true),
            monitor("R", PxRect::new(1920, 0, 1920, 1080), false),
        ];
        let sources = source_monitors(&Config::default(), &monitors);
        let mut outputs = auto_outputs(&monitors, &sources, &[]);
        outputs.push(OutputConfig {
            source: monitors[0].id.clone(),
            target: MonitorId {
                device_path: "path-gone".into(),
                ..Default::default()
            },
            ..Default::default()
        });
        let mut config = Config {
            outputs,
            ..Default::default()
        };
        assert_eq!(resolve(&config, &monitors).len(), 1);

        // Global values apply until an output overrides them.
        config.capture.segments = 1;
        assert_eq!(resolve(&config, &monitors)[0].segment_count, 1);
        config.outputs[0].segments = Some(5);
        assert_eq!(resolve(&config, &monitors)[0].segment_count, 5);

        config.outputs[0].enabled = false;
        assert!(resolve(&config, &monitors).is_empty());
    }

    #[test]
    fn duplicated_links_resolve_once() {
        let monitors = [
            monitor("A", PxRect::new(0, 0, 1920, 1080), true),
            monitor("B", PxRect::new(1920, 0, 1920, 1080), false),
        ];
        let sources = source_monitors(&Config::default(), &monitors);
        let outputs = auto_outputs(&monitors, &sources, &[]);
        assert_eq!(outputs.len(), 1);

        let mut config = Config {
            outputs: vec![outputs[0].clone(), outputs[0].clone()],
            ..Default::default()
        };
        assert!(!is_duplicate(&config.outputs, 0));
        assert!(is_duplicate(&config.outputs, 1));
        assert_eq!(resolve(&config, &monitors).len(), 1);

        // A disabled first copy doesn't hide the second.
        config.outputs[0].enabled = false;
        assert_eq!(resolve(&config, &monitors).len(), 1);
    }
}
