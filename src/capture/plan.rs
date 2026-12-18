//! What to capture: the zones of each source monitor, planned from the resolved outputs.
//! Pure: no capture API.

use crate::colors::{SourceId, ZoneKey};
use crate::config::{BlackBarsConfig, CaptureConfig, Edge, SegmentMapping};
use crate::display::MonitorInfo;
use crate::display::layout::{FrameRect, ResolvedOutput, capture_zone_in, project_onto_content};

/// Everything a capture session needs to know about one source monitor.
#[derive(Clone, Debug, PartialEq)]
pub struct SourcePlan {
    pub monitor: MonitorInfo,
    /// `SourceId::of(&monitor)`, worked out once here rather than on every frame.
    pub source: SourceId,
    pub target_fps: u32,
    pub sample_stride: u32,
    /// Black bars around the picture; the zones are placed inside it.
    pub bars: BlackBarsConfig,
    pub zones: Vec<ZonePlan>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ZonePlan {
    pub key: ZoneKey,
    pub edge: Edge,
    pub depth_px: u32,
    /// Segment spans along the edge. Stretched ones are fractions of the zone; aligned ones
    /// (`project_spans`) are fractions of the whole frame, where the monitors face each other.
    pub spans: Vec<(f32, f32)>,
    pub project_spans: bool,
}

/// Where a zone is inside `content`, the picture of a frame of `frame` pixels, and its
/// segments as fractions of the zone.
pub fn zone_geometry(
    frame: (u32, u32),
    content: FrameRect,
    zone: &ZonePlan,
) -> (FrameRect, Vec<(f32, f32)>) {
    let rect = capture_zone_in(content, zone.edge, zone.depth_px);
    if !zone.project_spans {
        return (rect, zone.spans.clone());
    }
    let (start, end) = zone.edge.along(content.ranges());
    let len = zone.edge.along(frame);
    let project = |f| project_onto_content(f, len, start, end - start);
    let spans = zone
        .spans
        .iter()
        .map(|&(a, b)| (project(a), project(b)))
        .collect();
    (rect, spans)
}

/// Groups outputs by their source monitor.
pub fn plan_sources(outputs: &[ResolvedOutput], target_fps: u32, stride: u32) -> Vec<SourcePlan> {
    let mut plans: Vec<SourcePlan> = Vec::new();
    for output in outputs {
        let zone = ZonePlan {
            key: ZoneKey::Output(output.key),
            edge: output.config.source_edge,
            depth_px: output.zone_depth_px,
            spans: output.segments.source_spans(output.segment_count),
            project_spans: output.config.mapping == SegmentMapping::Aligned,
        };
        plan_of(&mut plans, &output.source, target_fps, stride, &output.bars)
            .zones
            .push(zone);
    }
    plans
}

/// The plan of `monitor`; if there is none yet, one with these settings and no zones is
/// added at the end.
fn plan_of<'a>(
    plans: &'a mut Vec<SourcePlan>,
    monitor: &MonitorInfo,
    target_fps: u32,
    sample_stride: u32,
    bars: &BlackBarsConfig,
) -> &'a mut SourcePlan {
    if let Some(index) = plans
        .iter()
        .position(|p| p.monitor.is_same_monitor(monitor))
    {
        return &mut plans[index];
    }
    plans.push(SourcePlan {
        monitor: monitor.clone(),
        source: SourceId::of(monitor),
        target_fps,
        sample_stride,
        bars: bars.clone(),
        zones: Vec::new(),
    });
    plans.last_mut().expect("a plan was just added")
}

/// Adds the four edges of the picture of every monitor in `sources` to its plan, for the
/// glow on the bars. A monitor without a plan gets one (and so a capture session). The zones
/// come after the zones of the outputs, so the sampler of a zone keeps its index when this is
/// switched on or off.
pub fn add_bars_zones(
    plans: &mut Vec<SourcePlan>,
    sources: &[MonitorInfo],
    capture: &CaptureConfig,
) {
    for monitor in sources {
        let plan = plan_of(
            plans,
            monitor,
            capture.target_fps,
            capture.sample_stride,
            &capture.black_bars,
        );
        plan.zones.extend(bars_zones(plan.source, capture));
    }
}

/// The zones of the glow on the bars of `source`: the four edges of the picture, each
/// `capture.zone_depth_px` deep with `capture.segments` even segments. The zone preview places
/// them with `zone_geometry`, as the capture does, so it shows what is sampled.
pub fn bars_zones(source: SourceId, capture: &CaptureConfig) -> [ZonePlan; 4] {
    Edge::ALL.map(|edge| ZonePlan {
        key: ZoneKey::Bars(source, edge),
        edge,
        depth_px: capture.zone_depth_px,
        spans: even_spans(capture.segments),
        project_spans: false,
    })
}

fn even_spans(count: u32) -> Vec<(f32, f32)> {
    let count = count.max(1);
    (0..count)
        .map(|i| (i as f32 / count as f32, (i + 1) as f32 / count as f32))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::config::bars::ManualBars;
    use crate::display::test_support::frame as rect_of;

    fn monitor(name: &str, left: i32, primary: bool) -> MonitorInfo {
        use crate::config::MonitorId;
        use crate::display::PxRect;
        MonitorInfo {
            id: MonitorId {
                device_path: format!("path-{name}"),
                device_name: format!(r"\\.\{name}"),
                name: name.into(),
            },
            handle: crate::display::MonitorHandle(left as isize + 1),
            rect: PxRect::new(left, 0, 1920, 1080),
            scale: 1.0,
            is_primary: primary,
        }
    }

    #[test]
    fn outputs_of_one_source_share_a_plan() {
        use crate::display::layout::{auto_outputs, resolve, source_monitors};

        let monitors = [
            monitor("L", -1920, false),
            monitor("M", 0, true),
            monitor("R", 1920, false),
        ];
        let mut config = Config::default();
        let sources = source_monitors(&config, &monitors);
        config.outputs = auto_outputs(&monitors, &sources, &[]);
        let outputs = resolve(&config, &monitors);
        assert_eq!(outputs.len(), 2);

        let plans = plan_sources(&outputs, 30, 4);
        assert_eq!(plans.len(), 1);
        let plan = &plans[0];
        assert_eq!(plan.monitor.id.name, "M");
        assert_eq!((plan.target_fps, plan.sample_stride), (30, 4));
        let keys: std::collections::HashSet<_> = plan.zones.iter().map(|z| z.key).collect();
        assert_eq!(keys.len(), 2);
        assert!(plan.zones.iter().all(|z| !z.spans.is_empty()));

        // Two sources, both next to the middle monitor, get a plan each.
        config.sources = vec![monitors[0].id.clone(), monitors[2].id.clone()];
        let sources = source_monitors(&config, &monitors);
        config.outputs = auto_outputs(&monitors, &sources, &[]);
        let plans = plan_sources(&resolve(&config, &monitors), 30, 4);
        assert_eq!(plans.len(), 2);
    }

    fn zone(edge: Edge, project_spans: bool, spans: Vec<(f32, f32)>) -> ZonePlan {
        ZonePlan {
            key: ZoneKey::Output(crate::config::OutputKey(1)),
            edge,
            depth_px: 100,
            spans,
            project_spans,
        }
    }

    #[test]
    fn without_bars_the_zone_is_the_edge_of_the_frame() {
        let spans = vec![(0.0, 0.5), (0.5, 1.0)];
        let frame = (1920, 1080);
        for project in [false, true] {
            let (rect, got) = zone_geometry(
                frame,
                FrameRect::whole(1920, 1080),
                &zone(Edge::Right, project, spans.clone()),
            );
            assert_eq!(rect, rect_of(1820, 0, 1920, 1080));
            assert_eq!(got, spans);
        }
    }

    #[test]
    fn stretched_segments_cover_the_picture_whatever_the_bars_are() {
        let spans = vec![(0.0, 0.5), (0.5, 1.0)];
        // 12% letterbox: the zone is as tall as the picture and the spans are not touched.
        let (rect, got) = zone_geometry(
            (1920, 1080),
            rect_of(0, 130, 1920, 950),
            &zone(Edge::Left, false, spans.clone()),
        );
        assert_eq!(rect, rect_of(0, 130, 100, 950));
        assert_eq!(got, spans);
    }

    #[test]
    fn aligned_segments_stay_on_the_physical_border() {
        // The neighbour faces 0.25..0.75 of the height, in two segments; the picture is
        // 130..950 of 1080 px, which contains that range, so the segments stay where they are
        // on the screen, only measured against the picture.
        let spans = vec![(0.25, 0.5), (0.5, 0.75)];
        let (rect, got) = zone_geometry(
            (1920, 1080),
            rect_of(0, 130, 1920, 950),
            &zone(Edge::Right, true, spans),
        );
        assert_eq!(rect, rect_of(1820, 130, 1920, 950));
        let px = |f: f32| 130.0 + f * 820.0;
        let want = [(270.0, 540.0), (540.0, 810.0)];
        for ((a, b), (from, to)) in got.into_iter().zip(want) {
            assert!((px(a) - from).abs() < 0.01 && (px(b) - to).abs() < 0.01);
        }
    }

    #[test]
    fn aligned_segments_facing_a_bar_get_the_edge_of_the_picture() {
        // The neighbour faces the top 0.1..0.4 of the screen, but the picture starts at 0.25.
        let (_, got) = zone_geometry(
            (1000, 1000),
            rect_of(0, 250, 1000, 750),
            &zone(Edge::Left, true, vec![(0.1, 0.2), (0.2, 0.4)]),
        );
        assert_eq!(got[0], (0.0, 0.0));
        assert_eq!(got[1].0, 0.0);
        assert!((got[1].1 - 0.3).abs() < 1e-6);
    }

    #[test]
    fn horizontal_edges_use_the_width() {
        let (rect, got) = zone_geometry(
            (1000, 500),
            rect_of(200, 0, 800, 500),
            &zone(Edge::Top, true, vec![(0.2, 0.5), (0.5, 0.8)]),
        );
        assert_eq!(rect, rect_of(200, 0, 800, 100));
        assert_eq!(got, vec![(0.0, 0.5), (0.5, 1.0)]);
    }

    #[test]
    fn bars_reach_the_plan_and_the_zones_know_their_mapping() {
        use crate::config::{BlackBarsMode, Config};
        use crate::display::layout::{auto_outputs, resolve, source_monitors};

        let monitors = [monitor("M", 0, true), monitor("R", 1920, false)];
        let mut config = Config::default();
        config.capture.black_bars.mode = BlackBarsMode::Manual;
        config.capture.black_bars.manual.top = 12.0;
        let sources = source_monitors(&config, &monitors);
        config.outputs = auto_outputs(&monitors, &sources, &[]);
        config.outputs[0].mapping = SegmentMapping::Aligned;
        let plans = plan_sources(&resolve(&config, &monitors), 30, 4);
        assert_eq!(plans[0].bars, config.capture.black_bars);
        assert!(plans[0].zones[0].project_spans);

        config.outputs[0].mapping = SegmentMapping::Stretch;
        let plans = plan_sources(&resolve(&config, &monitors), 30, 4);
        assert!(!plans[0].zones[0].project_spans);
    }

    fn auto_plans(monitors: &[MonitorInfo], bars_glow: bool) -> (Config, Vec<SourcePlan>) {
        use crate::display::layout::{auto_outputs, bars_sources, resolve, source_monitors};

        let mut config = Config::default();
        config.bars_glow.enabled = bars_glow;
        config.capture.black_bars.mode = crate::config::BlackBarsMode::Auto;
        let sources = source_monitors(&config, monitors);
        config.outputs = auto_outputs(monitors, &sources, &[]);
        let outputs = resolve(&config, monitors);
        let mut plans = plan_sources(&outputs, 30, 4);
        add_bars_zones(
            &mut plans,
            &bars_sources(&config, monitors, &outputs),
            &config.capture,
        );
        (config, plans)
    }

    #[test]
    fn nothing_is_added_while_the_glow_on_bars_is_off() {
        let monitors = [monitor("M", 0, true), monitor("R", 1920, false)];
        let (_, plans) = auto_plans(&monitors, false);
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].zones.len(), 1);
        assert!(matches!(plans[0].zones[0].key, ZoneKey::Output(_)));
    }

    #[test]
    fn the_four_edges_come_after_the_zones_of_the_outputs() {
        let monitors = [monitor("M", 0, true), monitor("R", 1920, false)];
        let (config, plans) = auto_plans(&monitors, true);
        assert_eq!(plans.len(), 1);
        let zones = &plans[0].zones;
        assert_eq!(zones.len(), 5);
        assert!(matches!(zones[0].key, ZoneKey::Output(_)));

        let handle = SourceId::of(&plans[0].monitor);
        assert_eq!(plans[0].source, handle);
        let bars: Vec<_> = zones[1..].iter().map(|z| (z.key, z.edge)).collect();
        for edge in Edge::ALL {
            assert!(bars.contains(&(ZoneKey::Bars(handle, edge), edge)));
        }
        let keys: std::collections::HashSet<_> = zones.iter().map(|z| z.key).collect();
        assert_eq!(keys.len(), 5);

        let capture = &config.capture;
        for zone in &zones[1..] {
            assert_eq!(zone.depth_px, capture.zone_depth_px);
            assert_eq!(zone.spans.len(), capture.segments as usize);
            assert!(!zone.project_spans);
            assert_eq!(zone.spans.first().unwrap().0, 0.0);
            assert_eq!(zone.spans.last().unwrap().1, 1.0);
        }
    }

    #[test]
    fn a_lone_monitor_is_captured_for_the_bars_alone() {
        let monitors = [monitor("M", 0, true)];
        let (_, plans) = auto_plans(&monitors, false);
        assert!(plans.is_empty());

        let (config, plans) = auto_plans(&monitors, true);
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].zones.len(), 4);
        assert_eq!(plans[0].monitor.handle, monitors[0].handle);
        assert_eq!(plans[0].target_fps, config.capture.target_fps);
        assert_eq!(plans[0].bars, config.capture.black_bars);
    }

    #[test]
    fn the_bars_follow_the_sources_of_a_manual_layout() {
        use crate::display::layout::{bars_sources, resolve};

        // The outputs take B as the source, while `sources` is empty (so the primary monitor
        // A would be taken for it); with the auto layout off the bars go to B only.
        let monitors = [
            monitor("A", 0, true),
            monitor("B", 1920, false),
            monitor("C", 3840, false),
        ];
        let mut config = Config {
            auto_layout: false,
            bars_glow: crate::config::BarsGlowConfig {
                enabled: true,
                ..Default::default()
            },
            ..Config::default()
        };
        config.capture.black_bars.mode = crate::config::BlackBarsMode::Auto;
        config.outputs = crate::display::layout::auto_outputs(&monitors, &[&monitors[1]], &[]);
        assert!(!config.outputs.is_empty());
        let outputs = resolve(&config, &monitors);
        let sources = bars_sources(&config, &monitors, &outputs);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].handle, monitors[1].handle);

        // With the auto layout on, the primary monitor needs a capture too.
        config.auto_layout = true;
        let sources = bars_sources(&config, &monitors, &outputs);
        let handles: Vec<_> = sources.iter().map(|s| s.handle).collect();
        assert_eq!(handles, vec![monitors[1].handle, monitors[0].handle]);
    }

    #[test]
    fn nothing_is_captured_for_bars_that_are_not_there() {
        use crate::config::BlackBarsMode;
        use crate::display::layout::{bars_sources, resolve};

        let monitors = [monitor("M", 0, true), monitor("R", 1920, false)];
        let (mut config, _) = auto_plans(&monitors, true);
        let outputs = resolve(&config, &monitors);
        assert!(!bars_sources(&config, &monitors, &outputs).is_empty());

        config.capture.black_bars.mode = BlackBarsMode::Off;
        assert!(bars_sources(&config, &monitors, &outputs).is_empty());

        config.capture.black_bars.mode = BlackBarsMode::Manual;
        config.capture.black_bars.manual = ManualBars::default();
        assert!(bars_sources(&config, &monitors, &outputs).is_empty());
        config.capture.black_bars.manual.left = 10.0;
        assert!(!bars_sources(&config, &monitors, &outputs).is_empty());
    }
}
