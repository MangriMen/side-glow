//! Pure geometry: which monitors touch, which outputs the auto layout creates, and how
//! capture segments on a source edge map onto the target monitor.

use super::{MonitorInfo, PxRect};
use crate::config::bars::ManualBars;
use crate::config::{
    BARS_MANUAL_RANGE, BlackBarsConfig, BlackBarsMode, Config, Edge, GlowMode, OutputConfig,
    OutputKey, SegmentMapping,
};
use std::collections::HashSet;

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

/// Where the segments live along the edge axis (y for left/right edges, x for top/bottom),
/// as fractions of the source and target monitor sizes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SegmentLayout {
    pub source: (f32, f32),
    pub target: (f32, f32),
}

impl SegmentLayout {
    pub const FULL: Self = Self {
        source: (0.0, 1.0),
        target: (0.0, 1.0),
    };

    pub fn new(mapping: SegmentMapping, edge: Edge, src: &PxRect, dst: &PxRect) -> Self {
        if mapping == SegmentMapping::Stretch {
            return Self::FULL;
        }
        let (src_range, dst_range) = if edge.is_vertical() {
            ((src.top, src.bottom), (dst.top, dst.bottom))
        } else {
            ((src.left, src.right), (dst.left, dst.right))
        };
        let lo = src_range.0.max(dst_range.0);
        let hi = src_range.1.min(dst_range.1);
        if hi <= lo {
            return Self::FULL;
        }
        let fraction = |(start, end): (i32, i32)| {
            let len = (end - start) as f32;
            ((lo - start) as f32 / len, (hi - start) as f32 / len)
        };
        Self {
            source: fraction(src_range),
            target: fraction(dst_range),
        }
    }

    /// Splits the source range into `count` equal spans.
    pub fn source_spans(&self, count: u32) -> Vec<(f32, f32)> {
        let (start, end) = self.source;
        let step = (end - start) / count.max(1) as f32;
        (0..count.max(1))
            .map(|i| (start + step * i as f32, start + step * (i + 1) as f32))
            .collect()
    }

    /// Position of segment `index`'s center on the target edge, as a fraction.
    pub fn target_center(&self, index: usize, count: usize) -> f32 {
        let (start, end) = self.target;
        start + (end - start) * (index as f32 + 0.5) / count.max(1) as f32
    }
}

/// A rectangle `(x0, y0, x1, y1)` inside a frame, end-exclusive.
pub type FrameRect = (u32, u32, u32, u32);

/// Black bars on each side of a frame, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Insets {
    pub top: u32,
    pub bottom: u32,
    pub left: u32,
    pub right: u32,
}

impl Insets {
    /// The same bar on both sides of each axis, as the automatic detection finds them.
    pub fn symmetric(vertical: u32, horizontal: u32) -> Self {
        Self {
            top: vertical,
            bottom: vertical,
            left: horizontal,
            right: horizontal,
        }
    }

    /// Manual bars, given in percent of the frame size.
    pub fn from_manual(width: u32, height: u32, manual: &ManualBars) -> Self {
        let px = |pct: f32, size: u32| (f64::from(pct) / 100.0 * f64::from(size)).round() as u32;
        Self {
            top: px(manual.top, height),
            bottom: px(manual.bottom, height),
            left: px(manual.left, width),
            right: px(manual.right, width),
        }
    }

    /// These bars in percent of a `width`×`height` frame, rounded to 0.1 and limited to the
    /// manual range.
    pub fn to_manual(self, width: u32, height: u32) -> ManualBars {
        let pct = |px: u32, size: u32| {
            let value = (f64::from(px) / f64::from(size.max(1)) * 1000.0).round() / 10.0;
            (value as f32).clamp(*BARS_MANUAL_RANGE.start(), *BARS_MANUAL_RANGE.end())
        };
        ManualBars {
            top: pct(self.top, height),
            bottom: pct(self.bottom, height),
            left: pct(self.left, width),
            right: pct(self.right, width),
        }
    }
}

/// The largest bar on one side of an axis of `size` pixels: two of them leave a fifth.
pub fn max_inset(size: u32) -> u32 {
    size * 2 / 5
}

/// The picture inside a `width`×`height` frame. Every bar is limited to `max_inset`, so the
/// result is never empty, whatever the insets or the frame size are.
pub fn content_rect(width: u32, height: u32, insets: Insets) -> FrameRect {
    let (max_x, max_y) = (max_inset(width), max_inset(height));
    (
        insets.left.min(max_x),
        insets.top.min(max_y),
        width - insets.right.min(max_x),
        height - insets.bottom.min(max_y),
    )
}

/// Capture zone along one edge of `content`, `depth` pixels deep (at least 1, at most the
/// size of `content`).
pub fn capture_zone_in(content: FrameRect, edge: Edge, depth: u32) -> FrameRect {
    let (x0, y0, x1, y1) = content;
    let depth_x = depth.clamp(1, (x1 - x0).max(1));
    let depth_y = depth.clamp(1, (y1 - y0).max(1));
    match edge {
        Edge::Left => (x0, y0, x0 + depth_x, y1),
        Edge::Right => (x1 - depth_x, y0, x1, y1),
        Edge::Top => (x0, y0, x1, y0 + depth_y),
        Edge::Bottom => (x0, y1 - depth_y, x1, y1),
    }
}

/// A black bar of a monitor, where the glow on the bars is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarRect {
    /// The edge of the picture the bar lies at.
    pub edge: Edge,
    /// The bar in pixels of the monitor (its top left is the origin).
    pub rect: PxRect,
    /// Where the segments of that edge are along the bar, as fractions of its length.
    pub along: (f32, f32),
}

/// The bars of a monitor of `size` pixels with a picture bounded by `insets`, in the order of
/// `Edge::ALL`; the sides without a bar are left out. The left and right bars are as high
/// as the picture, so the top and bottom bars take the corners (and span the whole width).
pub fn bar_rects((width, height): (u32, u32), insets: Insets) -> Vec<BarRect> {
    let (x0, y0, x1, y1) = content_rect(width, height, insets);
    let w = width.max(1) as f32;
    let rect = |left: u32, top: u32, right: u32, bottom: u32| PxRect {
        left: left as i32,
        top: top as i32,
        right: right as i32,
        bottom: bottom as i32,
    };
    let across = (x0 as f32 / w, x1 as f32 / w);
    let mut bars = Vec::new();
    for edge in Edge::ALL {
        let (rect, along) = match edge {
            Edge::Left if x0 > 0 => (rect(0, y0, x0, y1), (0.0, 1.0)),
            Edge::Right if x1 < width => (rect(x1, y0, width, y1), (0.0, 1.0)),
            Edge::Top if y0 > 0 => (rect(0, 0, width, y0), across),
            Edge::Bottom if y1 < height => (rect(0, y1, width, height), across),
            _ => continue,
        };
        bars.push(BarRect { edge, rect, along });
    }
    bars
}

/// Maps a fraction of a frame axis of `len` pixels onto the picture that starts at `start`
/// and is `content_len` pixels long, clamped to the picture. The segments of an aligned
/// output are fractions of the physical monitor, so a bar must not shift them: what faces
/// a bar gets the color at the edge of the picture.
pub fn project_onto_content(fraction: f32, len: u32, start: u32, content_len: u32) -> f32 {
    let px = fraction * len as f32 - start as f32;
    (px / content_len.max(1) as f32).clamp(0.0, 1.0)
}

/// The bars known without a capture: only manual ones, as the detected bars live in the
/// capture session.
pub fn static_insets(bars: &BlackBarsConfig, width: u32, height: u32) -> Insets {
    match bars.mode {
        BlackBarsMode::Manual => Insets::from_manual(width, height, &bars.manual),
        BlackBarsMode::Off | BlackBarsMode::Auto => Insets::default(),
    }
}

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

/// The bars the capture is using for the source of `output`, in the pixels of its frame
/// (`reported`: the bars and the frame size), scaled to the monitor's rectangle if the
/// frame is of another size. Only detected bars are taken from the capture: the others
/// follow the settings at once, and a still screen sends no frame to report a change.
/// Before the first frame, the static bars.
#[cfg(test)]
fn preview_insets(output: &ResolvedOutput, reported: Option<(Insets, (u32, u32))>) -> Insets {
    let src = &output.source.rect;
    let (width, height) = (src.width().max(0) as u32, src.height().max(0) as u32);
    source_insets(&output.bars, (width, height), reported)
}

/// `preview_insets` for a monitor of `(width, height)` pixels and the bar settings `bars`.
pub fn source_insets(
    bars: &BlackBarsConfig,
    (width, height): (u32, u32),
    reported: Option<(Insets, (u32, u32))>,
) -> Insets {
    let reported = reported.filter(|_| bars.mode == BlackBarsMode::Auto);
    let Some((insets, (frame_w, frame_h))) = reported else {
        return static_insets(bars, width, height);
    };
    if (frame_w, frame_h) == (width, height) || frame_w == 0 || frame_h == 0 {
        return insets;
    }
    let scale =
        |px: u32, from: u32, to: u32| (u64::from(px) * u64::from(to) / u64::from(from)) as u32;
    Insets {
        top: scale(insets.top, frame_h, height),
        bottom: scale(insets.bottom, frame_h, height),
        left: scale(insets.left, frame_w, width),
        right: scale(insets.right, frame_w, width),
    }
}

/// The sampled part of the source monitor, in virtual desktop pixels, for a picture with
/// the bars `insets`.
pub fn zone_rect(output: &ResolvedOutput, insets: Insets) -> PxRect {
    let src = &output.source.rect;
    let (width, height) = (src.width().max(0) as u32, src.height().max(0) as u32);
    let content = content_rect(width, height, insets);
    let (x0, y0, x1, y1) =
        capture_zone_in(content, output.config.source_edge, output.zone_depth_px);
    let mut rect = PxRect {
        left: src.left + x0 as i32,
        top: src.top + y0 as i32,
        right: src.left + x1 as i32,
        bottom: src.top + y1 as i32,
    };
    // Segments of a stretched output span the picture, of an aligned one the shared border.
    let (from, to) = output.segments.source;
    let aligned = output.config.mapping == SegmentMapping::Aligned;
    if output.config.source_edge.is_vertical() {
        let (a, b) = if aligned {
            (
                project_onto_content(from, height, content.1, content.3 - content.1),
                project_onto_content(to, height, content.1, content.3 - content.1),
            )
        } else {
            (0.0, 1.0)
        };
        let h = (content.3 - content.1) as f32;
        rect.top = src.top + content.1 as i32 + (h * a).round() as i32;
        rect.bottom = src.top + content.1 as i32 + (h * b).round() as i32;
    } else {
        let (a, b) = if aligned {
            (
                project_onto_content(from, width, content.0, content.2 - content.0),
                project_onto_content(to, width, content.0, content.2 - content.0),
            )
        } else {
            (0.0, 1.0)
        };
        let w = (content.2 - content.0) as f32;
        rect.left = src.left + content.0 as i32 + (w * a).round() as i32;
        rect.right = src.left + content.0 as i32 + (w * b).round() as i32;
    }
    rect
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
    for target in monitors.iter().filter(|m| m.handle != source.handle) {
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
    use crate::config::MonitorId;

    fn monitor(name: &str, rect: PxRect, primary: bool) -> MonitorInfo {
        MonitorInfo {
            id: MonitorId {
                device_path: format!("path-{name}"),
                device_name: format!(r"\\.\{name}"),
                name: name.into(),
            },
            handle: rect.left as isize * 7 + rect.top as isize + 1,
            rect,
            scale: 1.0,
            is_primary: primary,
        }
    }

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

    #[test]
    fn aligned_segments_use_the_shared_border() {
        let src = PxRect::new(0, 0, 2560, 1440);
        // Shorter monitor on the right, starting 360 px lower.
        let dst = PxRect::new(2560, 360, 1920, 720);
        let layout = SegmentLayout::new(SegmentMapping::Aligned, Edge::Right, &src, &dst);
        assert_eq!(layout.source, (0.25, 0.75));
        assert_eq!(layout.target, (0.0, 1.0));
        assert_eq!(layout.source_spans(2), [(0.25, 0.5), (0.5, 0.75)]);

        let stretched = SegmentLayout::new(SegmentMapping::Stretch, Edge::Right, &src, &dst);
        assert_eq!(stretched, SegmentLayout::FULL);
        assert_eq!(stretched.target_center(0, 4), 0.125);
    }

    /// The zone of a whole frame, i.e. without bars.
    fn capture_zone(width: u32, height: u32, edge: Edge, depth: u32) -> FrameRect {
        capture_zone_in((0, 0, width, height), edge, depth)
    }

    #[test]
    fn capture_zone_is_clamped_to_the_frame() {
        assert_eq!(capture_zone(1920, 1080, Edge::Left, 120), (0, 0, 120, 1080));
        assert_eq!(
            capture_zone(1920, 1080, Edge::Right, 120),
            (1800, 0, 1920, 1080)
        );
        assert_eq!(
            capture_zone(1920, 1080, Edge::Top, 5000),
            (0, 0, 1920, 1080)
        );
        assert_eq!(
            capture_zone(1920, 1080, Edge::Bottom, 100),
            (0, 980, 1920, 1080)
        );
    }

    #[test]
    fn content_rect_is_the_frame_without_bars() {
        assert_eq!(
            content_rect(1920, 1080, Insets::default()),
            (0, 0, 1920, 1080)
        );
        let bars = Insets {
            top: 130,
            bottom: 130,
            left: 10,
            right: 20,
        };
        assert_eq!(content_rect(1920, 1080, bars), (10, 130, 1900, 950));
    }

    #[test]
    fn content_rect_is_never_empty() {
        let huge = Insets {
            top: u32::MAX,
            bottom: u32::MAX,
            left: u32::MAX,
            right: u32::MAX,
        };
        // Each bar is cut to two fifths, which leaves a fifth in the middle.
        assert_eq!(content_rect(1000, 500, huge), (400, 200, 600, 300));
        for size in 1..=8 {
            let (x0, y0, x1, y1) = content_rect(size, size, huge);
            assert!(x1 > x0 && y1 > y0, "size {size}");
            assert!(x1 <= size && y1 <= size);
        }
    }

    #[test]
    fn manual_bars_are_rounded_from_percent() {
        let manual = ManualBars {
            top: 12.0,
            bottom: 12.0,
            left: 0.0,
            right: 25.0,
        };
        assert_eq!(
            Insets::from_manual(1920, 1080, &manual),
            Insets {
                top: 130,
                bottom: 130,
                left: 0,
                right: 480
            }
        );
    }

    #[test]
    fn found_bars_become_manual_percent() {
        let found = Insets::symmetric(140, 0);
        let manual = found.to_manual(2560, 1080);
        assert_eq!((manual.top, manual.bottom), (13.0, 13.0));
        assert_eq!((manual.left, manual.right), (0.0, 0.0));
        // Whatever the bars are, the result stays in the range the sliders accept.
        let huge = Insets::symmetric(5000, 5000).to_manual(100, 100);
        assert_eq!((huge.top, huge.left), (40.0, 40.0));
    }

    #[test]
    fn capture_zone_in_stays_inside_the_content() {
        let content = (240, 130, 1680, 950);
        assert_eq!(
            capture_zone_in(content, Edge::Left, 120),
            (240, 130, 360, 950)
        );
        assert_eq!(
            capture_zone_in(content, Edge::Right, 120),
            (1560, 130, 1680, 950)
        );
        assert_eq!(
            capture_zone_in(content, Edge::Top, 100),
            (240, 130, 1680, 230)
        );
        assert_eq!(
            capture_zone_in(content, Edge::Bottom, 100),
            (240, 850, 1680, 950)
        );
        // Deeper than the picture: the whole picture on that axis.
        assert_eq!(capture_zone_in(content, Edge::Left, 5000), content);
        assert_eq!(capture_zone_in(content, Edge::Bottom, 5000), content);
        // A picture one pixel wide still gives a one-pixel zone.
        assert_eq!(
            capture_zone_in((5, 0, 6, 10), Edge::Right, 120),
            (5, 0, 6, 10)
        );
    }

    #[test]
    fn projection_keeps_the_border_where_it_is() {
        // 12% bars on a 1000 px axis: the picture is 120..880.
        let at = |f| project_onto_content(f, 1000, 120, 760);
        assert_eq!(at(0.25), (250.0 - 120.0) / 760.0);
        assert_eq!(at(0.75), (750.0 - 120.0) / 760.0);
        // What faces a bar is pressed to the edge of the picture.
        assert_eq!(at(0.0), 0.0);
        assert_eq!(at(0.05), 0.0);
        assert_eq!(at(1.0), 1.0);
        // No bars, nothing moves.
        assert_eq!(project_onto_content(0.3, 1000, 0, 1000), 0.3);
    }

    fn zone_output(mapping: SegmentMapping, bars: BlackBarsConfig) -> ResolvedOutput {
        let monitors = [
            monitor("C", PxRect::new(0, 0, 2560, 1440), true),
            // Shorter monitor on the right, starting 360 px lower.
            monitor("R", PxRect::new(2560, 360, 1920, 720), false),
        ];
        let sources = source_monitors(&Config::default(), &monitors);
        let mut outputs = auto_outputs(&monitors, &sources, &[]);
        outputs[0].mapping = mapping;
        let mut config = Config {
            outputs,
            ..Default::default()
        };
        config.capture.black_bars = bars;
        resolve(&config, &monitors).remove(0)
    }

    fn transpose_rect(rect: PxRect) -> PxRect {
        PxRect {
            left: rect.top,
            top: rect.left,
            right: rect.bottom,
            bottom: rect.right,
        }
    }

    fn transpose_edge(edge: Edge) -> Edge {
        match edge {
            Edge::Left => Edge::Top,
            Edge::Top => Edge::Left,
            Edge::Right => Edge::Bottom,
            Edge::Bottom => Edge::Right,
        }
    }

    fn transpose_insets(insets: Insets) -> Insets {
        Insets {
            top: insets.left,
            bottom: insets.right,
            left: insets.top,
            right: insets.bottom,
        }
    }

    fn zone_case(
        rect: PxRect,
        edge: Edge,
        mapping: SegmentMapping,
        source: (f32, f32),
        depth: u32,
    ) -> ResolvedOutput {
        let mut output = zone_output(mapping, BlackBarsConfig::default());
        output.source.rect = rect;
        output.config.source_edge = edge;
        output.segments.source = source;
        output.zone_depth_px = depth;
        output
    }

    #[test]
    fn zone_rect_is_symmetric_across_the_diagonal() {
        let rect = PxRect::new(-1920, 200, 1920, 1080);
        let all_insets = [
            Insets::default(),
            Insets::symmetric(140, 0),
            Insets::symmetric(0, 256),
            Insets {
                top: 100,
                bottom: 50,
                left: 200,
                right: 300,
            },
        ];
        let sources = [(0.0, 1.0), (0.25, 0.75), (0.0, 0.75)];
        for edge in Edge::ALL {
            for mapping in [SegmentMapping::Stretch, SegmentMapping::Aligned] {
                for insets in all_insets {
                    for source in sources {
                        let output = zone_case(rect, edge, mapping, source, 100);
                        let flipped = zone_case(
                            transpose_rect(rect),
                            transpose_edge(edge),
                            mapping,
                            source,
                            100,
                        );
                        assert_eq!(
                            zone_rect(&flipped, transpose_insets(insets)),
                            transpose_rect(zone_rect(&output, insets)),
                            "{edge:?} {mapping:?} {insets:?} {source:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn zone_rect_per_edge() {
        // Content: x 200..1620, y 100..1030 of the 1920x1080 monitor at (-1920, 200).
        let rect = PxRect::new(-1920, 200, 1920, 1080);
        let insets = Insets {
            top: 100,
            bottom: 50,
            left: 200,
            right: 300,
        };
        let expected = [
            (Edge::Left, PxRect::new(-1720, 300, 100, 930)),
            (Edge::Right, PxRect::new(-400, 300, 100, 930)),
            (Edge::Top, PxRect::new(-1720, 300, 1420, 100)),
            (Edge::Bottom, PxRect::new(-1720, 1130, 1420, 100)),
        ];
        for (edge, want) in expected {
            let output = zone_case(rect, edge, SegmentMapping::Stretch, (0.0, 1.0), 100);
            assert_eq!(zone_rect(&output, insets), want, "{edge:?}");
        }
    }

    fn area(rect: PxRect) -> i64 {
        i64::from(rect.width()) * i64::from(rect.height())
    }

    fn edges(bars: &[BarRect]) -> Vec<Edge> {
        bars.iter().map(|b| b.edge).collect()
    }

    #[test]
    fn no_bars_no_rectangles() {
        assert!(bar_rects((1920, 1080), Insets::default()).is_empty());
        assert!(bar_rects((0, 0), Insets::default()).is_empty());
    }

    #[test]
    fn a_letterbox_has_a_top_and_a_bottom_bar_over_the_whole_width() {
        let bars = bar_rects((1920, 1080), Insets::symmetric(140, 0));
        assert_eq!(edges(&bars), [Edge::Top, Edge::Bottom]);
        assert_eq!(bars[0].rect, PxRect::new(0, 0, 1920, 140));
        assert_eq!(bars[1].rect, PxRect::new(0, 940, 1920, 140));
        // The segments span the whole picture width, which is the whole bar.
        assert_eq!(bars[0].along, (0.0, 1.0));
    }

    #[test]
    fn a_pillarbox_has_bars_as_high_as_the_picture() {
        let bars = bar_rects((2560, 1440), Insets::symmetric(0, 256));
        assert_eq!(edges(&bars), [Edge::Left, Edge::Right]);
        assert_eq!(bars[0].rect, PxRect::new(0, 0, 256, 1440));
        assert_eq!(bars[1].rect, PxRect::new(2304, 0, 256, 1440));
        assert_eq!(bars[1].along, (0.0, 1.0));
    }

    #[test]
    fn bars_on_both_axes_cover_the_monitor_without_overlap() {
        let insets = Insets {
            top: 100,
            bottom: 50,
            left: 200,
            right: 300,
        };
        let bars = bar_rects((1920, 1080), insets);
        assert_eq!(edges(&bars), Edge::ALL);
        // The corners belong to the top and bottom bars.
        assert_eq!(bars[0].rect, PxRect::new(0, 100, 200, 930));
        assert_eq!(bars[2].rect, PxRect::new(0, 0, 1920, 100));
        assert_eq!(bars[3].rect, PxRect::new(0, 1030, 1920, 50));
        let (x0, x1) = bars[2].along;
        assert!((x0 - 200.0 / 1920.0).abs() < 1e-6 && (x1 - 1620.0 / 1920.0).abs() < 1e-6);

        let picture = i64::from(1920 - 200 - 300) * i64::from(1080 - 100 - 50);
        let total: i64 = bars.iter().map(|b| area(b.rect)).sum();
        assert_eq!(total + picture, 1920 * 1080);
    }

    #[test]
    fn an_enormous_bar_is_limited_like_the_picture_is() {
        // The bars of a frame of another size are scaled by `source_insets` first; what is
        // too large is clamped to 40% of the axis, as `content_rect` does.
        let bars = bar_rects((1000, 500), Insets::symmetric(400, 900));
        assert_eq!(bars[0].rect, PxRect::new(0, 200, 400, 100));
        assert_eq!(bars[2].rect, PxRect::new(0, 0, 1000, 200));
    }

    #[test]
    fn bars_of_a_frame_of_another_size_scale_to_the_monitor() {
        let auto = BlackBarsConfig {
            mode: BlackBarsMode::Auto,
            ..Default::default()
        };
        let reported = Some((Insets::symmetric(70, 0), (960, 540)));
        let insets = source_insets(&auto, (1920, 1080), reported);
        let bars = bar_rects((1920, 1080), insets);
        assert_eq!(bars[0].rect, PxRect::new(0, 0, 1920, 140));
    }

    fn manual_bars(top: f32, bottom: f32, left: f32, right: f32) -> BlackBarsConfig {
        BlackBarsConfig {
            mode: BlackBarsMode::Manual,
            manual: ManualBars {
                top,
                bottom,
                left,
                right,
            },
            ..Default::default()
        }
    }

    #[test]
    fn the_preview_zone_follows_manual_bars() {
        let mut output = zone_output(SegmentMapping::Stretch, manual_bars(0.0, 0.0, 10.0, 10.0));
        output.config.source_edge = Edge::Right;
        output.zone_depth_px = 100;
        // Pillarbox 256 px each: the zone is the right edge of the picture, over its height.
        let rect = |output: &ResolvedOutput| zone_rect(output, preview_insets(output, None));
        assert_eq!(rect(&output), PxRect::new(2204, 0, 100, 1440));

        // Auto bars that no frame has reported yet don't move the zone.
        output.bars = BlackBarsConfig {
            mode: BlackBarsMode::Auto,
            ..manual_bars(0.0, 0.0, 10.0, 10.0)
        };
        assert_eq!(rect(&output), PxRect::new(2460, 0, 100, 1440));
    }

    #[test]
    fn the_preview_zone_follows_reported_bars() {
        let auto = BlackBarsConfig {
            mode: BlackBarsMode::Auto,
            ..Default::default()
        };
        let mut output = zone_output(SegmentMapping::Stretch, auto);
        output.config.source_edge = Edge::Right;
        output.zone_depth_px = 100;
        let (w, h) = (
            output.source.rect.width() as u32,
            output.source.rect.height() as u32,
        );
        let found = Insets::symmetric(0, 256);
        let insets = preview_insets(&output, Some((found, (w, h))));
        assert_eq!(insets, found);
        assert_eq!(zone_rect(&output, insets), PxRect::new(2204, 0, 100, 1440));

        // A frame of half the size has bars of half the size on the monitor.
        let half = preview_insets(&output, Some((Insets::symmetric(0, 128), (w / 2, h / 2))));
        assert_eq!(half, found);
        // Nothing is reported for an empty frame.
        assert_eq!(preview_insets(&output, Some((found, (0, 0)))), found);

        // With the bars off, a stale report is ignored.
        output.bars.mode = BlackBarsMode::Off;
        assert_eq!(
            preview_insets(&output, Some((found, (w, h)))),
            Insets::default()
        );
    }

    #[test]
    fn aligned_preview_does_not_shift_with_letterbox() {
        let bars = manual_bars(12.0, 12.0, 0.0, 0.0);
        let mut output = zone_output(SegmentMapping::Aligned, bars);
        output.config.source_edge = Edge::Right;
        output.zone_depth_px = 100;
        // The target faces 0.25..0.75 of the source, 360..1080 px; the picture is 173..1267.
        let rect = zone_rect(&output, preview_insets(&output, None));
        assert_eq!((rect.top, rect.bottom), (360, 1080));

        // A target that starts above the picture is pressed to the picture's top.
        let mut output = zone_output(SegmentMapping::Aligned, manual_bars(40.0, 0.0, 0.0, 0.0));
        output.config.source_edge = Edge::Right;
        output.segments.source = (0.0, 0.75);
        let rect = zone_rect(&output, preview_insets(&output, None));
        assert_eq!((rect.top, rect.bottom), (576, 1080));
    }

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
