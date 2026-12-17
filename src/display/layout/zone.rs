//! The part of the source monitor an output samples, in virtual desktop pixels.

use super::{Insets, ResolvedOutput, capture_zone_in, content_rect, project_onto_content};
use crate::config::SegmentMapping;
use crate::display::PxRect;

/// The sampled part of the source monitor, in virtual desktop pixels, for a picture with
/// the bars `insets`.
pub fn zone_rect(output: &ResolvedOutput, insets: Insets) -> PxRect {
    let src = &output.source.rect;
    let (width, height) = src.size_u32();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::bars::ManualBars;
    use crate::config::{BlackBarsConfig, BlackBarsMode, Config, Edge};
    use crate::display::layout::{auto_outputs, resolve, source_insets, source_monitors};
    use crate::display::test_support::center_and_right;

    /// `source_insets` for the monitor of `output`.
    fn preview_insets(output: &ResolvedOutput, reported: Option<(Insets, (u32, u32))>) -> Insets {
        source_insets(&output.bars, output.source.rect.size_u32(), reported)
    }

    fn zone_output(mapping: SegmentMapping, bars: BlackBarsConfig) -> ResolvedOutput {
        let monitors = center_and_right();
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
        let (w, h) = output.source.rect.size_u32();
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
}
