//! Which outputs exist: monitors that touch, the outputs the auto layout builds from them,
//! and the manual ones the user adds.

use crate::config::{Edge, GlowMode, OutputConfig};
use crate::display::{MonitorInfo, PxRect};

/// Gap in pixels still treated as "touching" (some drivers leave off-by-one seams).
const ADJACENCY_TOLERANCE: i32 = 2;

/// Returns the edge of `src` that `dst` is attached to, if the monitors share a border.
pub fn adjacent_edge(src: &PxRect, dst: &PxRect) -> Option<Edge> {
    let overlap_x = src.right.min(dst.right) - src.left.max(dst.left);
    let overlap_y = src.bottom.min(dst.bottom) - src.top.max(dst.top);
    let touches = |a: i32, b: i32| (a - b).abs() <= ADJACENCY_TOLERANCE;

    if overlap_y > 0 && touches(dst.right, src.left) {
        Some(Edge::Left)
    } else if overlap_y > 0 && touches(dst.left, src.right) {
        Some(Edge::Right)
    } else if overlap_x > 0 && touches(dst.bottom, src.top) {
        Some(Edge::Top)
    } else if overlap_x > 0 && touches(dst.top, src.bottom) {
        Some(Edge::Bottom)
    } else {
        None
    }
}

/// Builds one output per monitor that touches a source monitor.
///
/// Settings of outputs that already exist are kept. Outputs whose monitors are currently
/// disconnected are kept too, so their settings survive until the monitor comes back.
pub fn auto_outputs(
    monitors: &[MonitorInfo],
    sources: &[&MonitorInfo],
    existing: &[OutputConfig],
) -> Vec<OutputConfig> {
    let is_source = |m: &MonitorInfo| sources.iter().any(|s| s.id.matches(&m.id));
    let is_connected = |id| monitors.iter().any(|m| m.id.matches(id));

    let mut outputs = Vec::new();
    for source in sources {
        for target in monitors.iter().filter(|m| !is_source(m)) {
            let Some(edge) = adjacent_edge(&source.rect, &target.rect) else {
                continue;
            };
            // The first outputs follow the global backing. A link that shows up later (a TV
            // or projector plugged in) starts transparent, so it can't suddenly cover a
            // monitor with a black window that swallows clicks.
            let fresh = OutputConfig {
                source: source.id.clone(),
                target: target.id.clone(),
                source_edge: edge,
                mode: (!existing.is_empty()).then_some(GlowMode::Overlay),
                ..Default::default()
            };
            let output = match existing.iter().find(|o| o.same_link(&fresh)) {
                // Keep the user's tuning but refresh names and paths.
                Some(old) => OutputConfig {
                    source: fresh.source,
                    target: fresh.target,
                    ..old.clone()
                },
                None => fresh,
            };
            outputs.push(output);
        }
    }

    let disconnected: Vec<OutputConfig> = existing
        .iter()
        .filter(|o| !is_connected(&o.source) || !is_connected(&o.target))
        .filter(|o| !outputs.iter().any(|n| n.same_link(o)))
        .cloned()
        .collect();
    outputs.extend(disconnected);
    outputs
}

/// Whether an earlier output in the list describes the same link as the one at `index`.
pub fn is_duplicate(outputs: &[OutputConfig], index: usize) -> bool {
    let key = outputs[index].key();
    outputs[..index].iter().any(|o| o.key() == key)
}

/// A fresh manual output: the primary monitor as the source and another monitor as the
/// target, on the first edge that isn't linked yet.
/// The edge that touches the target is tried first. `None` when every link exists already
/// or there is no other monitor.
pub fn new_manual_output(
    monitors: &[MonitorInfo],
    existing: &[OutputConfig],
) -> Option<OutputConfig> {
    let source = monitors
        .iter()
        .find(|m| m.is_primary)
        .or(monitors.first())?;
    for target in monitors.iter().filter(|m| !m.is_same_monitor(source)) {
        let facing = adjacent_edge(&source.rect, &target.rect);
        let edges = facing
            .into_iter()
            .chain(Edge::ALL.into_iter().filter(|&e| Some(e) != facing));
        for edge in edges {
            let output = OutputConfig {
                source: source.id.clone(),
                target: target.id.clone(),
                source_edge: edge,
                ..Default::default()
            };
            if !existing.iter().any(|o| o.key() == output.key()) {
                return Some(output);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, MonitorId};
    use crate::display::layout::source_monitors;
    use crate::display::test_support::monitor;

    #[test]
    fn manual_output_links_primary_to_another_monitor() {
        let left = monitor("A", PxRect::new(-1920, 0, 1920, 1080), false);
        let main = monitor("B", PxRect::new(0, 0, 1920, 1080), true);
        let monitors = [left.clone(), main.clone()];
        let first = new_manual_output(&monitors, &[]).unwrap();
        assert_eq!(first.source, main.id);
        assert_eq!(first.target, left.id);
        // The edge facing the target comes first.
        assert_eq!(first.source_edge, Edge::Left);

        // The next one takes a free edge instead of duplicating the link.
        let second = new_manual_output(&monitors, std::slice::from_ref(&first)).unwrap();
        assert_eq!(second.target, left.id);
        assert_ne!(second.source_edge, first.source_edge);
        assert_ne!(second.key(), first.key());

        // With every edge taken, there is nothing left to add.
        let all: Vec<_> = Edge::ALL
            .iter()
            .map(|&source_edge| OutputConfig {
                source_edge,
                ..first.clone()
            })
            .collect();
        assert!(new_manual_output(&monitors, &all).is_none());

        // A single monitor has nothing to link to.
        assert!(new_manual_output(std::slice::from_ref(&main), &[]).is_none());
    }

    fn links(outputs: &[OutputConfig]) -> Vec<(String, Edge)> {
        outputs
            .iter()
            .map(|o| (o.target.name.clone(), o.source_edge))
            .collect()
    }

    #[test]
    fn three_in_a_row() {
        let monitors = [
            monitor("L", PxRect::new(-2560, 0, 2560, 1440), false),
            monitor("C", PxRect::new(0, 0, 2560, 1440), true),
            monitor("R", PxRect::new(2560, 0, 2560, 1440), false),
        ];
        let sources = source_monitors(&Config::default(), &monitors);
        let outputs = auto_outputs(&monitors, &sources, &[]);
        assert_eq!(
            links(&outputs),
            [("L".into(), Edge::Left), ("R".into(), Edge::Right)]
        );
    }

    #[test]
    fn mixed_sizes_offsets_and_portrait() {
        let monitors = [
            // 1080p monitor sitting lower than the main one.
            monitor("L", PxRect::new(-1920, 600, 1920, 1080), false),
            monitor("C", PxRect::new(0, 0, 3840, 2160), true),
            // Portrait monitor, taller than the main one.
            monitor("R", PxRect::new(3840, -400, 1440, 2560), false),
            // Laptop screen below, horizontally centered.
            monitor("B", PxRect::new(960, 2160, 1920, 1200), false),
            // Not touching anything.
            monitor("X", PxRect::new(10000, 0, 1920, 1080), false),
        ];
        let sources = source_monitors(&Config::default(), &monitors);
        let outputs = auto_outputs(&monitors, &sources, &[]);
        assert_eq!(
            links(&outputs),
            [
                ("L".into(), Edge::Left),
                ("R".into(), Edge::Right),
                ("B".into(), Edge::Bottom),
            ]
        );
    }

    #[test]
    fn corner_contact_is_not_adjacent() {
        let src = PxRect::new(0, 0, 100, 100);
        assert_eq!(adjacent_edge(&src, &PxRect::new(100, 100, 100, 100)), None);
        assert_eq!(
            adjacent_edge(&src, &PxRect::new(0, -100, 100, 100)),
            Some(Edge::Top)
        );
        assert_eq!(
            adjacent_edge(&src, &PxRect::new(101, 50, 100, 100)),
            Some(Edge::Right)
        );
    }

    #[test]
    fn two_sources_do_not_glow_on_each_other() {
        let monitors = [
            monitor("A", PxRect::new(0, 0, 1920, 1080), true),
            monitor("B", PxRect::new(1920, 0, 1920, 1080), false),
            monitor("C", PxRect::new(3840, 0, 1920, 1080), false),
        ];
        let config = Config {
            sources: vec![monitors[0].id.clone(), monitors[1].id.clone()],
            ..Default::default()
        };
        let sources = source_monitors(&config, &monitors);
        let outputs = auto_outputs(&monitors, &sources, &[]);
        assert_eq!(links(&outputs), [("C".into(), Edge::Right)]);
        assert_eq!(outputs[0].source.name, "B");
    }

    #[test]
    fn auto_layout_keeps_user_settings_and_disconnected_outputs() {
        let monitors = [
            monitor("C", PxRect::new(0, 0, 1920, 1080), true),
            monitor("R", PxRect::new(1920, 0, 1920, 1080), false),
        ];
        let sources = source_monitors(&Config::default(), &monitors);
        let mut tuned = auto_outputs(&monitors, &sources, &[]);
        tuned[0].segments = Some(3);
        tuned[0].mode = Some(GlowMode::Dedicated);
        tuned[0].fade_on_hover = Some(true);
        let unplugged = OutputConfig {
            source: monitors[0].id.clone(),
            target: MonitorId {
                device_path: "path-gone".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        tuned.push(unplugged.clone());

        let outputs = auto_outputs(&monitors, &sources, &tuned);
        assert_eq!(outputs.len(), 2);
        assert_eq!(outputs[0].segments, Some(3));
        assert_eq!(outputs[0].mode, Some(GlowMode::Dedicated));
        assert_eq!(outputs[0].fade_on_hover, Some(true));
        assert_eq!(outputs[1], unplugged);
    }

    #[test]
    fn a_link_added_later_starts_transparent() {
        let monitors = [
            monitor("C", PxRect::new(0, 0, 1920, 1080), true),
            monitor("R", PxRect::new(1920, 0, 1920, 1080), false),
            monitor("L", PxRect::new(-1920, 0, 1920, 1080), false),
        ];
        let sources = source_monitors(&Config::default(), &monitors);
        // The first outputs follow the global backing.
        let first = auto_outputs(&monitors, &sources, &[]);
        assert_eq!(first.len(), 2);
        assert!(first.iter().all(|o| o.mode.is_none()));

        // A monitor that appears later gets an explicit Transparent.
        let kept = vec![first[0].clone()];
        let outputs = auto_outputs(&monitors, &sources, &kept);
        assert_eq!(outputs.len(), 2);
        assert_eq!(outputs[0].mode, None);
        assert_eq!(outputs[1].mode, Some(GlowMode::Overlay));
    }
}
