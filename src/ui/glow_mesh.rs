//! The mesh of a glow: a strip of colors along one side of a rectangle, fading out away from
//! it. Used for the glow on a neighbouring monitor and for the glow on the bars.

use super::glow::to_color32;
use crate::colors::Rgb;
use crate::colors::color::{BLACK_HI, BLACK_LO, light_alpha};
use crate::config::{Edge, GlowMode};
use crate::display::layout::SegmentLayout;
use eframe::egui::{self, Mesh, Pos2, Rangef, Rect};
use std::sync::Arc;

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
    /// An area of `rect` (points of the window) the glow keeps free. Only for a flat glow
    /// (`spread: None`): the grid is cut along the sides of the area, so its edges are exact.
    pub hole: Option<Rect>,
}

/// Grid lines closer than this (a fraction of the glow) are the same line.
const LINE_EPS: f32 = 1e-4;

/// A hole in grid coordinates: a range along the edge and a range across the depth, both as
/// fractions, where the depth is counted from the anchored side.
#[derive(Clone, Copy, Debug)]
struct GridHole {
    along: (f32, f32),
    dist: (f32, f32),
}

impl GridHole {
    /// Whether the point is strictly inside: a cell whose center lies on a border of the hole
    /// is kept.
    fn contains(&self, along: f32, dist: f32) -> bool {
        along > self.along.0 && along < self.along.1 && dist > self.dist.0 && dist < self.dist.1
    }
}

fn grid_hole(shape: &MeshShape, hole: Rect) -> Option<GridHole> {
    let rect = shape.rect;
    let cut = hole.intersect(rect);
    if rect.width() <= 0.0 || rect.height() <= 0.0 || cut.width() < 0.0 || cut.height() < 0.0 {
        return None;
    }
    let (w, h) = (rect.width(), rect.height());
    let x = |v: f32| (v - rect.left()) / w;
    let y = |v: f32| (v - rect.top()) / h;
    let fractions = (
        (x(cut.left()), x(cut.right())),
        (y(cut.top()), y(cut.bottom())),
    );
    let along = shape.anchor.along(fractions);
    // Seen from a far anchor, the far side of the cut is the near one.
    let (near, far) = shape.anchor.across(fractions);
    let dist = if shape.anchor.is_far() {
        (1.0 - far, 1.0 - near)
    } else {
        (near, far)
    };
    let thin = |r: (f32, f32)| r.1 - r.0 <= LINE_EPS;
    (!thin(along) && !thin(dist)).then_some(GridHole { along, dist })
}

/// Makes sure there is a grid line at `at`, mixing the neighbours' values for a new one, and
/// returns where the line is: an existing line within `LINE_EPS` is used instead.
fn cut_line<T: Copy>(lines: &mut Vec<(f32, T)>, at: f32, mix: impl Fn(T, T, f32) -> T) -> f32 {
    let Some(i) = lines
        .windows(2)
        .position(|pair| pair[0].0 <= at && at <= pair[1].0)
    else {
        return at;
    };
    let (a, ta) = lines[i];
    let (b, tb) = lines[i + 1];
    if at - a <= LINE_EPS {
        return a;
    }
    if b - at <= LINE_EPS {
        return b;
    }
    lines.insert(i + 1, (at, mix(ta, tb, (at - a) / (b - a))));
    at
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

/// Mixes two colors in linear light, as the colors are linear here.
fn mix_rgb(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [0, 1, 2].map(|ch| egui::lerp(a[ch]..=b[ch], t))
}

/// Fills `rows` with the anchors and `ALONG_SUBDIVISIONS - 1` linearly-interpolated points
/// between each pair of adjacent anchors.
fn densify_rows(anchors: &[(f32, Rgb)], rows: &mut Vec<(f32, Rgb)>) {
    rows.clear();
    rows.reserve((anchors.len() - 1) * ALONG_SUBDIVISIONS + 1);
    for pair in anchors.windows(2) {
        let (a0, c0) = pair[0];
        let (a1, c1) = pair[1];
        for step in 0..ALONG_SUBDIVISIONS {
            let t = step as f32 / ALONG_SUBDIVISIONS as f32;
            let along = egui::lerp(a0..=a1, t);
            rows.push((along, mix_rgb(c0, c1, t)));
        }
    }
    rows.push(*anchors.last().expect("at least one row"));
}

/// Builds glow meshes into the buffers of the previous call, so a glow redrawn every frame
/// allocates nothing for its mesh. One per glow a window draws.
///
/// The mesh is a grid of vertices: rows along the edge at (and between) the segment
/// centers, columns across the glow depth following the falloff curve.
#[derive(Default)]
pub struct MeshBuilder {
    anchors: Vec<(f32, Rgb)>,
    rows: Vec<(f32, Rgb)>,
    columns: Vec<(f32, f32)>,
    /// The last mesh built. egui drops its shapes once they are painted, so by the next
    /// call this is the only reference left, and the vertices and indices are reused.
    mesh: Arc<Mesh>,
}

impl MeshBuilder {
    pub fn build(&mut self, shape: &MeshShape, colors: &[Rgb], look: &MeshLook) -> Arc<Mesh> {
        build_rows(shape.along, colors, &mut self.anchors, &mut self.rows);
        build_columns(shape.spread, &mut self.columns);
        let hole = cut_hole(shape, &mut self.rows, &mut self.columns);

        // Still shared (the last one was not painted yet): a new one, the old is untouched.
        if Arc::get_mut(&mut self.mesh).is_none() {
            self.mesh = Arc::default();
        }
        let mesh = Arc::get_mut(&mut self.mesh).expect("a new mesh is not shared");
        // Not `Mesh::clear`: it frees the vertices (egui 0.38.1).
        mesh.vertices.clear();
        mesh.indices.clear();
        let (rows, columns) = (self.rows.len(), self.columns.len());
        mesh.reserve_vertices(rows * columns);
        mesh.reserve_triangles((rows - 1) * (columns - 1) * 2);
        emit_vertices(mesh, shape, &self.rows, &self.columns, look);
        emit_triangles(mesh, &self.rows, &self.columns, hole.as_ref());
        self.mesh.clone()
    }
}

/// Fills `rows` with the rows along the edge at (and between) the segment centers, the ends
/// continued with the first and the last color. `anchors` is a scratch buffer.
fn build_rows(
    along: (f32, f32),
    colors: &[Rgb],
    anchors: &mut Vec<(f32, Rgb)>,
    rows: &mut Vec<(f32, Rgb)>,
) {
    let count = colors.len();
    let layout = SegmentLayout {
        source: (0.0, 1.0),
        target: along,
    };
    anchors.clear();
    anchors.push((0.0, colors[0]));
    anchors.extend(
        colors
            .iter()
            .enumerate()
            .map(|(i, &c)| (layout.target_center(i, count), c)),
    );
    anchors.push((1.0, colors[count - 1]));
    densify_rows(anchors, rows);
}

/// Fills `columns` with distances across the depth as fractions, and the intensity there:
/// the falloff curve, or two columns of full intensity for a flat glow.
fn build_columns(spread: Option<f32>, columns: &mut Vec<(f32, f32)>) {
    columns.clear();
    match spread {
        Some(spread) => columns.extend(
            (0..FALLOFF_COLUMNS)
                .map(|col| falloff_point(col as f32 / (FALLOFF_COLUMNS - 1) as f32, spread)),
        ),
        None => columns.extend([(0.0, 1.0), (1.0, 1.0)]),
    }
}

/// Cuts the grid along the sides of the shape's hole, if it has one that is not degenerate,
/// and returns the hole in the grid's lines.
fn cut_hole(
    shape: &MeshShape,
    rows: &mut Vec<(f32, Rgb)>,
    columns: &mut Vec<(f32, f32)>,
) -> Option<GridHole> {
    debug_assert!(
        shape.hole.is_none() || shape.spread.is_none(),
        "a hole is only supported in a flat glow"
    );
    shape
        .hole
        .filter(|_| shape.spread.is_none())
        .and_then(|hole| grid_hole(shape, hole))
        .map(|hole| {
            let mix_weight = |a: f32, b: f32, t: f32| egui::lerp(a..=b, t);
            GridHole {
                along: (
                    cut_line(rows, hole.along.0, mix_rgb),
                    cut_line(rows, hole.along.1, mix_rgb),
                ),
                dist: (
                    cut_line(columns, hole.dist.0, mix_weight),
                    cut_line(columns, hole.dist.1, mix_weight),
                ),
            }
        })
}

/// The glow's rectangle seen from its anchored side, worked out once per mesh rather than
/// per vertex.
struct GridFrame {
    anchor: Edge,
    span: Rangef,
    depth: Rangef,
}

impl GridFrame {
    fn new(rect: Rect, anchor: Edge) -> Self {
        let ranges = (rect.x_range(), rect.y_range());
        Self {
            anchor,
            span: anchor.along(ranges),
            depth: anchor.across(ranges),
        }
    }

    /// The point `along` the edge (a fraction) and `dist` points away from the anchored side.
    fn point(&self, along: f32, dist: f32) -> Pos2 {
        let a = egui::lerp(self.span.min..=self.span.max, along);
        let d = if self.anchor.is_far() {
            self.depth.max - dist
        } else {
            self.depth.min + dist
        };
        let (x, y) = self.anchor.to_xy(a, d);
        egui::pos2(x, y)
    }
}

/// One vertex per crossing of a row and a column, row by row.
fn emit_vertices(
    mesh: &mut Mesh,
    shape: &MeshShape,
    rows: &[(f32, Rgb)],
    columns: &[(f32, f32)],
    look: &MeshLook,
) {
    let grid = GridFrame::new(shape.rect, shape.anchor);
    let reach = grid.depth.span();
    for &(along, color) in rows {
        let light = if look.black_transparent {
            light_alpha(color, BLACK_LO, BLACK_HI)
        } else {
            1.0
        };
        for &(x_frac, weight) in columns {
            let vertex_color = match look.backing {
                GlowMode::Overlay => to_color32(color, weight * look.opacity * light * look.fade),
                GlowMode::Dedicated => to_color32(color.map(|c| c * weight), look.fade),
            };
            mesh.colored_vertex(grid.point(along, x_frac * reach), vertex_color);
        }
    }
}

/// Two triangles per grid cell, except the cells inside the hole.
fn emit_triangles(
    mesh: &mut Mesh,
    rows: &[(f32, Rgb)],
    columns: &[(f32, f32)],
    hole: Option<&GridHole>,
) {
    let width = columns.len() as u32;
    for row in 0..rows.len() as u32 - 1 {
        for col in 0..width - 1 {
            if let Some(hole) = hole {
                let along = f32::midpoint(rows[row as usize].0, rows[row as usize + 1].0);
                let dist = f32::midpoint(columns[col as usize].0, columns[col as usize + 1].0);
                if hole.contains(along, dist) {
                    continue;
                }
            }
            let i = row * width + col;
            let below = i + width;
            mesh.add_triangle(i, i + 1, below);
            mesh.add_triangle(i + 1, below + 1, below);
        }
    }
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
            hole: None,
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

    /// A mesh from a builder of its own.
    fn glow_mesh(shape: &MeshShape, colors: &[Rgb], look: &MeshLook) -> Mesh {
        Arc::unwrap_or_clone(MeshBuilder::default().build(shape, colors, look))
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
        // What was in the buffer before goes.
        let mut rows = vec![(0.5, [1.0; 3])];
        densify_rows(&anchors, &mut rows);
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
            hole: None,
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

    // A bar of 100 x 40 points at (10, 20) with a flat glow, as the bars glow draws it.
    fn bar(anchor: Edge, hole: Option<Rect>) -> MeshShape {
        MeshShape {
            rect: Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(100.0, 40.0)),
            anchor,
            along: (0.0, 1.0),
            spread: None,
            hole,
        }
    }

    const COLORS: [Rgb; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

    fn cut_mesh(anchor: Edge, hole: Option<Rect>) -> Mesh {
        glow_mesh(&bar(anchor, hole), &COLORS, &look(GlowMode::Overlay))
    }

    fn triangle_centers(mesh: &Mesh) -> Vec<Pos2> {
        mesh.indices
            .chunks(3)
            .map(|t| {
                let p = |i: u32| mesh.vertices[i as usize].pos.to_vec2();
                ((p(t[0]) + p(t[1]) + p(t[2])) / 3.0).to_pos2()
            })
            .collect()
    }

    fn area(mesh: &Mesh) -> f32 {
        mesh.indices
            .chunks(3)
            .map(|t| {
                let p = |i: u32| mesh.vertices[i as usize].pos;
                let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
                ((b - a).x * (c - a).y - (b - a).y * (c - a).x).abs() / 2.0
            })
            .sum()
    }

    fn hole_rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Rect {
        Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1))
    }

    #[test]
    fn no_hole_or_one_outside_is_the_same_mesh() {
        for anchor in Edge::ALL {
            let plain = cut_mesh(anchor, None);
            for outside in [
                hole_rect(200.0, 200.0, 300.0, 300.0),
                // Touches the bar along a line only.
                hole_rect(110.0, 20.0, 150.0, 60.0),
            ] {
                let mesh = cut_mesh(anchor, Some(outside));
                assert_eq!(mesh.vertices, plain.vertices, "{anchor:?}");
                assert_eq!(mesh.indices, plain.indices, "{anchor:?}");
            }
        }
    }

    #[test]
    fn a_hole_takes_exactly_its_area_out_of_every_bar() {
        // Off center, towards the outer edge of each bar, so a mirrored depth shows.
        let rect = bar(Edge::Left, None).rect;
        let holes = [
            hole_rect(20.0, 25.0, 50.0, 40.0),
            hole_rect(60.0, 45.0, 100.0, 58.0),
            hole_rect(15.0, 22.0, 35.0, 33.0),
            hole_rect(80.0, 48.0, 105.0, 55.0),
        ];
        for anchor in Edge::ALL {
            let full = area(&cut_mesh(anchor, None));
            assert!((full - rect.area()).abs() < 1e-2);
            for hole in holes {
                let mesh = cut_mesh(anchor, Some(hole));
                for center in triangle_centers(&mesh) {
                    assert!(!hole.contains(center), "{anchor:?} {hole:?} {center:?}");
                }
                let expected = rect.area() - hole.intersect(rect).area();
                assert!(
                    (area(&mesh) - expected).abs() < 1e-1,
                    "{anchor:?} {hole:?}: {} vs {expected}",
                    area(&mesh)
                );
                // The cut is on grid lines: vertices on all four sides of the hole.
                for x in [hole.left(), hole.right()] {
                    assert!(mesh.vertices.iter().any(|v| (v.pos.x - x).abs() < 1e-3));
                }
                for y in [hole.top(), hole.bottom()] {
                    assert!(mesh.vertices.iter().any(|v| (v.pos.y - y).abs() < 1e-3));
                }
            }
        }
    }

    #[test]
    fn a_hole_adds_two_rows_and_two_columns() {
        let plain = cut_mesh(Edge::Bottom, None);
        let cut = cut_mesh(Edge::Bottom, Some(hole_rect(33.0, 30.0, 71.0, 45.0)));
        let rows = (COLORS.len() + 2 - 1) * ALONG_SUBDIVISIONS + 1;
        assert_eq!(plain.vertices.len(), rows * 2);
        assert_eq!(cut.vertices.len(), (rows + 2) * (2 + 2));
    }

    #[test]
    fn a_hole_on_an_existing_row_adds_no_row() {
        // The bar is 100 wide at x = 10: its left side is the first row, and x = 60 is the
        // center of the middle segment. Only the right side (x = 75) is a new row.
        let rows = (COLORS.len() + 2 - 1) * ALONG_SUBDIVISIONS + 1;
        let mesh = cut_mesh(Edge::Bottom, Some(hole_rect(10.0, 30.0, 75.0, 45.0)));
        assert_eq!(mesh.vertices.len(), (rows + 1) * 4);
        let mesh = cut_mesh(Edge::Bottom, Some(hole_rect(10.0, 30.0, 60.0, 45.0)));
        assert_eq!(mesh.vertices.len(), rows * 4);
    }

    #[test]
    fn the_colors_of_a_new_row_are_mixed_in_linear_light() {
        let plain = cut_mesh(Edge::Bottom, None);
        let cut = cut_mesh(Edge::Bottom, Some(hole_rect(40.0, 30.0, 41.0, 45.0)));
        // Every vertex of the plain mesh is still there, unchanged.
        for v in &plain.vertices {
            assert!(cut.vertices.contains(v), "{v:?}");
        }
        let new_row = cut
            .vertices
            .iter()
            .find(|v| (v.pos.x - 40.0).abs() < 1e-3)
            .expect("a vertex on the new line");
        // The color is a mix of two plain rows: it is between them in every channel.
        let lo = plain
            .vertices
            .iter()
            .filter(|v| v.pos.x < 40.0)
            .max_by(|a, b| a.pos.x.total_cmp(&b.pos.x))
            .unwrap();
        let hi = plain
            .vertices
            .iter()
            .filter(|v| v.pos.x > 40.0)
            .min_by(|a, b| a.pos.x.total_cmp(&b.pos.x))
            .unwrap();
        let between = |c: u8, a: u8, b: u8| c >= a.min(b).saturating_sub(1) && c <= a.max(b) + 1;
        assert!(between(new_row.color.r(), lo.color.r(), hi.color.r()));
        assert!(between(new_row.color.g(), lo.color.g(), hi.color.g()));
    }

    #[test]
    fn a_hole_over_the_whole_bar_leaves_nothing() {
        let rect = bar(Edge::Bottom, None).rect;
        for anchor in Edge::ALL {
            let mesh = cut_mesh(anchor, Some(rect.expand(5.0)));
            assert!(mesh.indices.is_empty(), "{anchor:?}");
        }
    }

    #[test]
    fn a_hole_across_the_whole_depth_cuts_the_bar_in_two() {
        // Left bar (anchored at its right side): a band of full height, 30..60 across.
        let rect = bar(Edge::Bottom, None).rect;
        let hole = hole_rect(40.0, rect.top() - 5.0, 70.0, rect.bottom() + 5.0);
        let mesh = cut_mesh(Edge::Bottom, Some(hole));
        let expected = rect.area() - 30.0 * rect.height();
        assert!((area(&mesh) - expected).abs() < 1e-1);
        assert!(triangle_centers(&mesh).iter().all(|c| !hole.contains(*c)));
    }

    #[test]
    fn a_hole_in_a_corner_is_cut_off_the_corner() {
        let rect = bar(Edge::Top, None).rect;
        let hole = hole_rect(rect.right() - 20.0, rect.bottom() - 10.0, 500.0, 500.0);
        let mesh = cut_mesh(Edge::Top, Some(hole));
        assert!((area(&mesh) - (rect.area() - 200.0)).abs() < 1e-1);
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

    type Corner = ([f32; 2], [u8; 4]);

    #[derive(Debug)]
    struct Fingerprint {
        vertices: usize,
        indices: usize,
        sum_x: f64,
        sum_y: f64,
        sum_rgba: [u64; 4],
        sum_indices: u64,
        /// First vertex, last of the first row, first of the last row, last vertex.
        corners: [Corner; 4],
    }

    fn corner(mesh: &Mesh, i: usize) -> Corner {
        let v = &mesh.vertices[i];
        ([v.pos.x, v.pos.y], v.color.to_array())
    }

    fn fingerprint(mesh: &Mesh, cols: usize) -> Fingerprint {
        let len = mesh.vertices.len();
        assert_eq!(len % cols, 0, "{cols} columns do not fit {len} vertices");
        let mut sum_rgba = [0u64; 4];
        for v in &mesh.vertices {
            for (sum, channel) in sum_rgba.iter_mut().zip(v.color.to_array()) {
                *sum += u64::from(channel);
            }
        }
        Fingerprint {
            vertices: len,
            indices: mesh.indices.len(),
            sum_x: mesh.vertices.iter().map(|v| f64::from(v.pos.x)).sum(),
            sum_y: mesh.vertices.iter().map(|v| f64::from(v.pos.y)).sum(),
            sum_rgba,
            sum_indices: mesh.indices.iter().map(|&i| u64::from(i)).sum(),
            corners: [
                corner(mesh, 0),
                corner(mesh, cols - 1),
                corner(mesh, len - cols),
                corner(mesh, len - 1),
            ],
        }
    }

    fn assert_fingerprint(name: &str, actual: &Fingerprint, expected: &Fingerprint) {
        let msg = format!("{name}: mesh changed\n actual: {actual:#?}\n expected: {expected:#?}");
        assert_eq!(actual.vertices, expected.vertices, "{msg}");
        assert_eq!(actual.indices, expected.indices, "{msg}");
        assert_eq!(actual.sum_rgba, expected.sum_rgba, "{msg}");
        assert_eq!(actual.sum_indices, expected.sum_indices, "{msg}");
        assert!((actual.sum_x - expected.sum_x).abs() < 1e-3, "{msg}");
        assert!((actual.sum_y - expected.sum_y).abs() < 1e-3, "{msg}");
        for (a, e) in actual.corners.iter().zip(&expected.corners) {
            assert!(
                (a.0[0] - e.0[0]).abs() < 1e-3 && (a.0[1] - e.0[1]).abs() < 1e-3,
                "{msg}"
            );
            assert_eq!(a.1, e.1, "{msg}");
        }
    }

    struct Golden {
        name: &'static str,
        shape: MeshShape,
        colors: Vec<Rgb>,
        look: MeshLook,
        cols: usize,
        expected: Fingerprint,
    }

    fn check_golden(case: &Golden) {
        let mesh = glow_mesh(&case.shape, &case.colors, &case.look);
        let actual = fingerprint(&mesh, case.cols);
        assert_fingerprint(case.name, &actual, &case.expected);
    }

    fn sized(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
    }

    // The expected values of the `golden_*` tests were recorded from the code at 3a2190b; a
    // change in them means the mesh changed (stage 13 of the refactor must keep them).
    #[test]
    fn golden_overlay_falloff_black_transparent() {
        check_golden(&Golden {
            name: "overlay, falloff, black transparent",
            shape: shape(Edge::Left),
            colors: COLORS.to_vec(),
            look: look(GlowMode::Overlay),
            cols: FALLOFF_COLUMNS,
            expected: Fingerprint {
                vertices: 408,
                indices: 2208,
                sum_x: 7_070.486_655_712_128,
                sum_y: 20_399.999_656_677_246,
                sum_rgba: [23322, 17313, 23322, 55403],
                sum_indices: 449_328,
                corners: [
                    ([0.0, 0.0], [255, 0, 0, 255]),
                    ([99.999_954, 0.0], [3, 0, 0, 3]),
                    ([0.0, 100.0], [0, 0, 255, 255]),
                    ([99.999_954, 100.0], [0, 0, 3, 3]),
                ],
            },
        });
    }

    #[test]
    fn golden_dedicated_falloff_partial_along() {
        check_golden(&Golden {
            name: "dedicated, falloff, partial along",
            shape: MeshShape {
                rect: sized(10.0, 20.0, 300.0, 80.0),
                anchor: Edge::Top,
                along: (0.2, 0.8),
                spread: Some(0.25),
                hole: None,
            },
            colors: vec![[0.9, 0.5, 0.1], [0.05, 0.05, 0.05]],
            look: MeshLook {
                fade: 0.7,
                ..look(GlowMode::Dedicated)
            },
            cols: FALLOFF_COLUMNS,
            expected: Fingerprint {
                vertices: 312,
                indices: 1656,
                sum_x: 49_920.001_190_185_55,
                sum_y: 13_169.368_585_586_548,
                sum_rgba: [25749, 20685, 11958, 55848],
                sum_indices: 257_508,
                corners: [
                    ([10.0, 20.0], [170, 132, 62, 179]),
                    ([10.0, 100.00001], [46, 34, 13, 179]),
                    ([310.0, 20.0], [44, 44, 44, 179]),
                    ([310.0, 100.00001], [7, 7, 7, 179]),
                ],
            },
        });
    }

    #[test]
    fn golden_overlay_flat_opaque_black() {
        check_golden(&Golden {
            name: "overlay, flat, opaque black",
            shape: bar(Edge::Right, None),
            colors: COLORS.to_vec(),
            look: MeshLook {
                opacity: 0.6,
                black_transparent: false,
                ..look(GlowMode::Overlay)
            },
            cols: 2,
            expected: Fingerprint {
                vertices: 34,
                indices: 96,
                sum_x: 2040.0,
                sum_y: 1_359.999_988_555_908_2,
                sum_rgba: [2190, 1626, 2190, 5202],
                sum_indices: 1584,
                corners: [
                    ([110.0, 20.0], [153, 0, 0, 153]),
                    ([10.0, 20.0], [153, 0, 0, 153]),
                    ([110.0, 60.0], [0, 0, 153, 153]),
                    ([10.0, 60.0], [0, 0, 153, 153]),
                ],
            },
        });
    }

    #[test]
    fn golden_overlay_flat_with_a_cutout() {
        check_golden(&Golden {
            name: "overlay, flat, with a cutout",
            shape: bar(Edge::Bottom, Some(hole_rect(33.0, 30.0, 71.0, 45.0))),
            colors: COLORS.to_vec(),
            look: MeshLook {
                opacity: 0.6,
                black_transparent: false,
                ..look(GlowMode::Overlay)
            },
            cols: 4,
            expected: Fingerprint {
                vertices: 76,
                indices: 288,
                sum_x: 4_495.999_923_706_055,
                sum_y: 2945.0,
                sum_rgba: [4936, 4056, 4752, 11628],
                sum_indices: 10944,
                corners: [
                    ([10.0, 60.0], [153, 0, 0, 153]),
                    ([10.0, 20.0], [153, 0, 0, 153]),
                    ([110.0, 60.0], [0, 0, 153, 153]),
                    ([110.0, 20.0], [0, 0, 153, 153]),
                ],
            },
        });
    }

    #[test]
    fn golden_overlay_flat_corner_cutout_dark_color() {
        check_golden(&Golden {
            name: "overlay, flat, corner cutout, dark color",
            shape: bar(Edge::Top, {
                let rect = bar(Edge::Top, None).rect;
                Some(hole_rect(
                    rect.right() - 20.0,
                    rect.bottom() - 10.0,
                    500.0,
                    500.0,
                ))
            }),
            colors: vec![[0.02, 0.02, 0.02], [1.0, 1.0, 1.0]],
            look: look(GlowMode::Overlay),
            cols: 3,
            expected: Fingerprint {
                vertices: 42,
                indices: 132,
                sum_x: 2610.0,
                sum_y: 1820.0,
                sum_rgba: [6465, 6465, 6465, 8235],
                sum_indices: 2370,
                corners: [
                    ([10.0, 20.0], [14, 14, 14, 90]),
                    ([10.0, 60.0], [14, 14, 14, 90]),
                    ([110.0, 20.0], [255, 255, 255, 255]),
                    ([110.0, 60.0], [255, 255, 255, 255]),
                ],
            },
        });
    }

    #[test]
    fn a_reused_builder_builds_what_a_new_one_does() {
        let hole = Some(sized(30.0, 25.0, 40.0, 20.0));
        let five = [[0.2, 0.4, 0.6]; 5];
        // Grids that grow, shrink, get cut and lose the cut, so stale rows, columns or
        // vertices would show.
        let cases: [(MeshShape, &[Rgb], GlowMode); 5] = [
            (shape(Edge::Left), &COLORS, GlowMode::Overlay),
            (bar(Edge::Top, hole), &COLORS, GlowMode::Overlay),
            (shape(Edge::Bottom), &five, GlowMode::Dedicated),
            (bar(Edge::Right, None), &COLORS[..1], GlowMode::Overlay),
            (bar(Edge::Bottom, hole), &five, GlowMode::Overlay),
        ];
        let mut builder = MeshBuilder::default();
        for (i, (shape, colors, backing)) in cases.iter().enumerate() {
            let reused = builder.build(shape, colors, &look(*backing));
            assert_eq!(
                *reused,
                glow_mesh(shape, colors, &look(*backing)),
                "case {i}"
            );
        }
    }

    #[test]
    fn a_painted_mesh_gives_its_buffers_to_the_next_one() {
        let mut builder = MeshBuilder::default();
        let first = builder.build(&shape(Edge::Left), &COLORS, &look(GlowMode::Overlay));
        let vertices = first.vertices.as_ptr();
        drop(first);
        let second = builder.build(&shape(Edge::Right), &COLORS, &look(GlowMode::Overlay));
        assert_eq!(second.vertices.as_ptr(), vertices);
    }

    #[test]
    fn a_mesh_still_held_is_left_alone() {
        let mut builder = MeshBuilder::default();
        let held = builder.build(&shape(Edge::Left), &COLORS, &look(GlowMode::Overlay));
        let before = Mesh::clone(&held);
        let next = builder.build(&bar(Edge::Top, None), &COLORS, &look(GlowMode::Overlay));
        assert_eq!(*held, before);
        assert!(!Arc::ptr_eq(&held, &next));
    }
}
