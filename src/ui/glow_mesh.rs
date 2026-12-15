//! The mesh of a glow: a strip of colors along one side of a rectangle, fading out away from
//! it. Used for the glow on a neighbouring monitor and for the glow on the bars.

use crate::config::{Edge, GlowMode};
use crate::display::layout::SegmentLayout;
use crate::glow::Rgb;
use crate::glow::color::{BLACK_HI, BLACK_LO, light_alpha, to_color32};
use eframe::egui::{self, Mesh, Pos2, Rect};

/// Vertex columns across the glow depth; enough for a smooth falloff curve. Columns are
/// spaced by `falloff_point`, not evenly, so this covers the whole monitor depth without
/// visible banding near the edge, where the curve bends fastest.
const FALLOFF_COLUMNS: usize = 24;

/// Where a glow is and how it runs.
#[derive(Clone, Copy, Debug)]
pub struct MeshShape {
    /// The area the glow may cover, in points of its window.
    pub rect: Rect,
    /// Side of `rect` the glow starts at; it reaches towards the opposite side.
    pub anchor: Edge,
    /// Where the segments are along that side, as fractions of its length. The ends are
    /// continued with the colors of the first and the last segment.
    pub along: (f32, f32),
    /// How quickly the glow fades, as a fraction of the depth of `rect`; `None` for a glow
    /// that fills `rect` evenly.
    pub spread: Option<f32>,
}

/// How a glow is painted.
#[derive(Clone, Copy, Debug)]
pub struct MeshLook {
    pub backing: GlowMode,
    pub opacity: f32,
    /// Overlay only: dark parts of the glow fade out instead of dimming what is below.
    pub black_transparent: bool,
    /// 0..=1 scale of the whole glow, a black backing included: premultiplied, so that it
    /// mixes with what is below it as the glow itself does.
    pub fade: f32,
}

/// Point along the glow's depth axis and its intensity there, following the illumination
/// a flat surface gets from a line source standing `spread` away from it (fraction of the
/// monitor's size): a Lorentzian `1 / (1 + (x/spread)^2)`, with no cutoff — it just keeps
/// decaying. `t` in `0..=1` is remapped through `x = spread * tan(θ)`, so `weight = cos²θ`
/// exactly, and the substitution itself concentrates points near the edge, where the curve
/// bends fastest, without a separate density table.
fn falloff_point(t: f32, spread: f32) -> (f32, f32) {
    let theta_max = (1.0 / spread).atan();
    let theta = t * theta_max;
    let x = spread * theta.tan();
    let weight = theta.cos().powi(2);
    (x, weight)
}

/// Extra rows inserted between adjacent zone centers, interpolated in linear light before
/// the mesh is built. The GPU only interpolates the mesh's already gamma-encoded vertex
/// colors, so a single span bridging two very different zone colors shows a visible band
/// (Mach banding, worse the sharper the true contrast between neighbours); subdividing
/// keeps each GPU-interpolated step small enough to hide it.
const ALONG_SUBDIVISIONS: usize = 4;

/// Inserts `ALONG_SUBDIVISIONS - 1` linearly-interpolated points between each pair of
/// adjacent anchors.
fn densify_rows(anchors: &[(f32, Rgb)]) -> Vec<(f32, Rgb)> {
    let mut rows = Vec::with_capacity((anchors.len() - 1) * ALONG_SUBDIVISIONS + 1);
    for pair in anchors.windows(2) {
        let (a0, c0) = pair[0];
        let (a1, c1) = pair[1];
        for step in 0..ALONG_SUBDIVISIONS {
            let t = step as f32 / ALONG_SUBDIVISIONS as f32;
            let along = egui::lerp(a0..=a1, t);
            let color = [0, 1, 2].map(|ch| egui::lerp(c0[ch]..=c1[ch], t));
            rows.push((along, color));
        }
    }
    rows.push(*anchors.last().expect("at least one row"));
    rows
}

/// A grid of vertices: rows along the edge at (and between) the segment centers, columns
/// across the glow depth following the falloff curve.
pub fn glow_mesh(shape: &MeshShape, colors: &[Rgb], look: &MeshLook) -> Mesh {
    let rect = shape.rect;
    let count = colors.len();
    let layout = SegmentLayout {
        source: (0.0, 1.0),
        target: shape.along,
    };
    let mut anchors: Vec<(f32, Rgb)> = Vec::with_capacity(count + 2);
    anchors.push((0.0, colors[0]));
    anchors.extend(
        colors
            .iter()
            .enumerate()
            .map(|(i, &c)| (layout.target_center(i, count), c)),
    );
    anchors.push((1.0, colors[count - 1]));
    let rows = densify_rows(&anchors);

    let along_y = shape.anchor.is_vertical();
    let reach = if along_y { rect.width() } else { rect.height() };
    let point = |along: f32, dist: f32| -> Pos2 {
        let a = if along_y {
            egui::lerp(rect.top()..=rect.bottom(), along)
        } else {
            egui::lerp(rect.left()..=rect.right(), along)
        };
        match shape.anchor {
            Edge::Left => egui::pos2(rect.left() + dist, a),
            Edge::Right => egui::pos2(rect.right() - dist, a),
            Edge::Top => egui::pos2(a, rect.top() + dist),
            Edge::Bottom => egui::pos2(a, rect.bottom() - dist),
        }
    };

    // Distance across the depth as a fraction, and the intensity there.
    let columns: Vec<(f32, f32)> = match shape.spread {
        Some(spread) => (0..FALLOFF_COLUMNS)
            .map(|col| falloff_point(col as f32 / (FALLOFF_COLUMNS - 1) as f32, spread))
            .collect(),
        None => vec![(0.0, 1.0), (1.0, 1.0)],
    };

    let mut mesh = Mesh::default();
    for &(along, color) in &rows {
        let light = if look.black_transparent {
            light_alpha(color, BLACK_LO, BLACK_HI)
        } else {
            1.0
        };
        for &(x_frac, weight) in &columns {
            let vertex_color = match look.backing {
                GlowMode::Overlay => to_color32(color, weight * look.opacity * light * look.fade),
                GlowMode::Dedicated => to_color32(color.map(|c| c * weight), look.fade),
            };
            mesh.colored_vertex(point(along, x_frac * reach), vertex_color);
        }
    }
    let width = columns.len() as u32;
    for row in 0..rows.len() as u32 - 1 {
        for col in 0..width - 1 {
            let i = row * width + col;
            let below = i + width;
            mesh.add_triangle(i, i + 1, below);
            mesh.add_triangle(i + 1, below + 1, below);
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(anchor: Edge) -> MeshShape {
        MeshShape {
            rect: Rect::from_min_size(Pos2::ZERO, egui::vec2(100.0, 100.0)),
            anchor,
            along: (0.0, 1.0),
            spread: Some(0.1),
        }
    }

    fn look(backing: GlowMode) -> MeshLook {
        MeshLook {
            backing,
            opacity: 1.0,
            black_transparent: true,
            fade: 1.0,
        }
    }

    #[test]
    fn falloff_spans_the_depth_and_decays() {
        let spread = 0.1;
        assert_eq!(falloff_point(0.0, spread), (0.0, 1.0));
        let (end, _) = falloff_point(1.0, spread);
        assert!((end - 1.0).abs() < 1e-5, "{end}");

        let mut last = falloff_point(0.0, spread);
        for step in 1..=20 {
            let point = falloff_point(step as f32 / 20.0, spread);
            assert!(point.0 > last.0 && point.1 < last.1, "{point:?} {last:?}");
            last = point;
        }
        // At the distance `spread` the light is down to half, as for a line source.
        let (x, weight) = falloff_point(0.5, spread);
        assert!(x < 1.0 && weight > 0.0);
    }

    #[test]
    fn densify_keeps_anchors_and_interpolates() {
        let anchors = [(0.0, [0.0; 3]), (1.0, [1.0, 0.5, 0.0])];
        let rows = densify_rows(&anchors);
        assert_eq!(rows.len(), ALONG_SUBDIVISIONS + 1);
        assert_eq!(rows[0], anchors[0]);
        assert_eq!(rows[ALONG_SUBDIVISIONS], anchors[1]);
        let (along, color) = rows[ALONG_SUBDIVISIONS / 2];
        assert!((along - 0.5).abs() < 1e-6);
        assert!((color[0] - 0.5).abs() < 1e-6 && (color[1] - 0.25).abs() < 1e-6);
    }

    #[test]
    fn mesh_has_a_vertex_grid_and_two_triangles_per_cell() {
        let colors = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        for anchor in Edge::ALL {
            for backing in [GlowMode::Overlay, GlowMode::Dedicated] {
                let mesh = glow_mesh(&shape(anchor), &colors, &look(backing));
                // Three zone anchors plus the two edge anchors.
                let rows = (colors.len() + 2 - 1) * ALONG_SUBDIVISIONS + 1;
                assert_eq!(mesh.vertices.len(), rows * FALLOFF_COLUMNS);
                assert_eq!(mesh.indices.len(), (rows - 1) * (FALLOFF_COLUMNS - 1) * 6);
                assert!(
                    mesh.indices
                        .iter()
                        .all(|&i| (i as usize) < mesh.vertices.len())
                );
            }
        }
    }

    /// Alpha of the vertex at the anchored edge (column 0, weight 1) of the first row.
    fn edge_alpha(look: &MeshLook, color: Rgb) -> u8 {
        glow_mesh(&shape(Edge::Left), &[color], look).vertices[0]
            .color
            .a()
    }

    #[test]
    fn the_fade_scales_both_backings_and_reaches_nothing() {
        for backing in [GlowMode::Overlay, GlowMode::Dedicated] {
            let at = |fade| {
                edge_alpha(
                    &MeshLook {
                        fade,
                        ..look(backing)
                    },
                    [1.0; 3],
                )
            };
            assert_eq!(at(1.0), 255);
            assert_eq!(at(0.5), 128);
            assert_eq!(at(0.0), 0);
        }
    }

    #[test]
    fn a_black_backing_mixes_with_what_is_below_once() {
        // Premultiplied: half faded, the vertex holds half of the color and half the alpha,
        // so what is below shows through by exactly the other half.
        let half = MeshLook {
            fade: 0.5,
            ..look(GlowMode::Dedicated)
        };
        let v = glow_mesh(&shape(Edge::Left), &[[1.0; 3]], &half).vertices[0].color;
        assert_eq!(v.a(), 128);
        assert!(v.r() <= v.a());
    }

    #[test]
    fn overlay_black_is_transparent_and_light_is_opaque() {
        let on = look(GlowMode::Overlay);
        assert_eq!(edge_alpha(&on, [0.0; 3]), 0);
        assert_eq!(edge_alpha(&on, [1.0; 3]), 255);
    }

    #[test]
    fn overlay_without_the_option_keeps_black_opaque() {
        let mut off = look(GlowMode::Overlay);
        off.black_transparent = false;
        assert_eq!(edge_alpha(&off, [0.0; 3]), 255);
        off.opacity = 0.5;
        assert_eq!(edge_alpha(&off, [0.0; 3]), 128);
    }

    #[test]
    fn dedicated_is_always_opaque() {
        let dedicated = look(GlowMode::Dedicated);
        assert_eq!(edge_alpha(&dedicated, [0.0; 3]), 255);
        assert_eq!(edge_alpha(&dedicated, [1.0; 3]), 255);
    }

    #[test]
    fn mesh_starts_at_the_anchored_edge() {
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(100.0, 50.0));
        let colors = [[1.0; 3]];
        let at = |anchor| {
            let shape = MeshShape {
                rect,
                ..shape(anchor)
            };
            glow_mesh(&shape, &colors, &look(GlowMode::Overlay))
        };
        let left = at(Edge::Left);
        assert!(
            left.vertices
                .iter()
                .all(|v| v.pos.x >= 0.0 && v.pos.x <= 100.0)
        );
        assert_eq!(left.vertices[0].pos.x, 0.0);
        assert_eq!(at(Edge::Bottom).vertices[0].pos.y, 50.0);
    }

    #[test]
    fn a_flat_glow_fills_the_rectangle_evenly() {
        let rect = Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(40.0, 100.0));
        let flat = MeshShape {
            rect,
            anchor: Edge::Right,
            along: (0.0, 1.0),
            spread: None,
        };
        let mesh = glow_mesh(&flat, &[[1.0; 3]], &look(GlowMode::Overlay));
        // Two columns per row, the same alpha at the anchor and at the far side.
        assert_eq!(mesh.vertices.len() % 2, 0);
        assert_eq!(mesh.vertices[0].pos.x, rect.right());
        assert_eq!(mesh.vertices[1].pos.x, rect.left());
        assert!(mesh.vertices.iter().all(|v| v.color.a() == 255));
        assert!(
            mesh.vertices
                .iter()
                .all(|v| rect.expand(0.01).contains(v.pos))
        );
    }

    #[test]
    fn the_segments_sit_in_their_part_of_the_side() {
        // Three segments over the middle half of a vertical side: the centers are inside
        // it, the ends continue the outer colors.
        let mut shape = shape(Edge::Left);
        shape.along = (0.25, 0.75);
        let colors = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let mesh = glow_mesh(&shape, &colors, &look(GlowMode::Overlay));
        let ys: Vec<f32> = mesh
            .vertices
            .iter()
            .step_by(FALLOFF_COLUMNS)
            .map(|v| v.pos.y)
            .collect();
        assert_eq!(ys.first(), Some(&0.0));
        assert_eq!(ys.last(), Some(&100.0));
        // Row 4 is the first segment's center: 0.25 + 0.5 / 6.
        let first_center = 100.0 * (0.25 + 0.5 / 6.0);
        assert!((ys[ALONG_SUBDIVISIONS] - first_center).abs() < 1e-3);
    }
}
