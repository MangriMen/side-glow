//! The source monitors of the zone preview, with the outputs sampling each of them.

use super::ResolvedOutput;
use crate::display::MonitorInfo;

/// One source monitor with a layer of the zone preview over it.
#[derive(Debug)]
pub struct PreviewGroup<'a> {
    pub source: &'a MonitorInfo,
    /// The outputs sampling this monitor, none for one that is captured only for the glow on
    /// its bars.
    pub outputs: Vec<&'a ResolvedOutput>,
    /// The glow on the bars of this monitor is on (it is one of `bars_sources`).
    pub bars_glow: bool,
}

/// The source monitors of `outputs` first, then those only in `bars_sources`; one group per
/// monitor. What exists depends only on the configuration, never on what the capture found.
pub fn preview_groups<'a>(
    outputs: &'a [ResolvedOutput],
    bars_sources: &'a [MonitorInfo],
) -> Vec<PreviewGroup<'a>> {
    let same = |a: &MonitorInfo, b: &MonitorInfo| {
        a.handle == b.handle && a.id.device_path == b.id.device_path
    };
    let mut groups: Vec<PreviewGroup<'a>> = Vec::new();
    for output in outputs {
        match groups.iter_mut().find(|g| same(g.source, &output.source)) {
            Some(group) => group.outputs.push(output),
            None => groups.push(PreviewGroup {
                source: &output.source,
                outputs: vec![output],
                bars_glow: false,
            }),
        }
    }
    for source in bars_sources {
        match groups.iter_mut().find(|g| same(g.source, source)) {
            Some(group) => group.bars_glow = true,
            None => groups.push(PreviewGroup {
                source,
                outputs: Vec::new(),
                bars_glow: true,
            }),
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::display::PxRect;
    use crate::display::layout::{auto_outputs, resolve, source_monitors};
    use crate::display::test_support::monitor;

    #[test]
    fn a_preview_group_is_made_for_every_source_once() {
        let monitors = [
            monitor("C", PxRect::new(0, 0, 1920, 1080), true),
            monitor("R", PxRect::new(1920, 0, 1920, 1080), false),
            monitor("L", PxRect::new(-1920, 0, 1920, 1080), false),
        ];
        let mut config = Config::default();
        let sources = source_monitors(&config, &monitors);
        config.outputs = auto_outputs(&monitors, &sources, &[]);
        let outputs = resolve(&config, &monitors);
        assert!(outputs.len() >= 2);

        // Without the glow on the bars: the sources of the outputs, one layer each.
        let plain = preview_groups(&outputs, &[]);
        assert_eq!(plain.len(), 1);
        assert_eq!(plain[0].outputs.len(), outputs.len());
        assert!(!plain[0].bars_glow);

        // With it, a source of the outputs is the same group, only marked.
        let marked = preview_groups(&outputs, &monitors[..1]);
        assert_eq!(marked.len(), 1);
        assert!(marked[0].bars_glow);

        // A monitor without outputs gets a group of its own, after the others.
        let both = preview_groups(&outputs, &monitors[1..2]);
        assert_eq!(both.len(), 2);
        assert!(!both[0].bars_glow && !both[0].outputs.is_empty());
        assert!(both[1].bars_glow && both[1].outputs.is_empty());
        assert_eq!(both[1].source.id.name, "R");

        // And one with no outputs at all (a lone monitor).
        let lone = preview_groups(&[], &monitors[..1]);
        assert_eq!(lone.len(), 1);
        assert!(lone[0].outputs.is_empty() && lone[0].bars_glow);
    }
}
