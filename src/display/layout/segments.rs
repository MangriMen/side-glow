//! Where the capture segments of a source edge land on the target edge, and how bars shift
//! them.

use crate::config::{Edge, SegmentMapping};
use crate::display::PxRect;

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

/// Maps a fraction of a frame axis of `len` pixels onto the picture that starts at `start`
/// and is `content_len` pixels long, clamped to the picture. The segments of an aligned
/// output are fractions of the physical monitor, so a bar must not shift them: what faces
/// a bar gets the color at the edge of the picture.
pub fn project_onto_content(fraction: f32, len: u32, start: u32, content_len: u32) -> f32 {
    let px = fraction * len as f32 - start as f32;
    (px / content_len.max(1) as f32).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
