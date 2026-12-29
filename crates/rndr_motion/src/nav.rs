//! Navigation meshes, A* portal pathfinding, funnel string-pulling, and crowd steering.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, VecDeque};

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::Terrain;

/// Tolerance used when matching shared polygon edges in [`NavMesh::from_polygons`].
const EDGE_MATCH_TOLERANCE: f32 = 1e-3;

/// Spatial hash bucket width for edge matching (must be strictly larger than `EDGE_MATCH_TOLERANCE`).
const EDGE_BUCKET_SIZE: f32 = 0.05;

/// Squared XZ distance threshold for considering two funnel vertices coincident.
const FUNNEL_EPS_SQ: f32 = 1e-10;

/// Maximum substep duration in seconds for [`CrowdSim::step`] stability.
const MAX_CROWD_SUBSTEP: f32 = 0.05;

/// Default standing agent height used when testing obstacles against walkable cells.
const DEFAULT_AGENT_HEIGHT: f32 = 1.8;

/// Axis-aligned blocked volume in 3D/XZ space excluded from walkable navigation meshes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NavObstacle {
    /// Minimum world-space corner `(x, y, z)` of the blocked volume.
    pub min: Vec3,
    /// Maximum world-space corner `(x, y, z)` of the blocked volume.
    pub max: Vec3,
}

impl NavObstacle {
    /// Creates a new axis-aligned obstacle, normalizing component-wise bounds so `min <= max`.
    pub fn new(min: Vec3, max: Vec3) -> Self {
        Self {
            min: min.min(max),
            max: min.max(max),
        }
    }

    /// Returns `true` if this obstacle overlaps the cell `[x0, x1] × [z0, z1]` across vertical span `[y0, y1]`.
    fn overlaps_cell(&self, x0: f32, x1: f32, z0: f32, z1: f32, y0: f32, y1: f32) -> bool {
        let lo = self.min.min(self.max);
        let hi = self.min.max(self.max);
        let y_lo = y0.min(y1);
        let y_hi = y0.max(y1);

        if lo.y > y_hi + 1e-4 || hi.y < y_lo - 1e-4 {
            return false;
        }

        let eps = 1e-5;
        let overlap_x = if hi.x - lo.x > 2.0 * eps {
            x0 < hi.x - eps && x1 > lo.x + eps
        } else {
            x0 <= hi.x + eps && x1 >= lo.x - eps
        };
        if !overlap_x {
            return false;
        }

        if hi.z - lo.z > 2.0 * eps {
            z0 < hi.z - eps && z1 > lo.z + eps
        } else {
            z0 <= hi.z + eps && z1 >= lo.z - eps
        }
    }
}

/// Directed walkable portal edge linking a [`NavPoly`] to an adjacent polygon.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NavPortal {
    /// Index of the adjacent polygon in [`NavMesh::polygons`].
    pub neighbor: usize,
    /// Left endpoint of the portal edge when looking from the owning polygon toward `neighbor`.
    pub left: Vec3,
    /// Right endpoint of the portal edge when looking from the owning polygon toward `neighbor`.
    pub right: Vec3,
}

/// Single convex walkable polygon within a [`NavMesh`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NavPoly {
    /// Ordered 3D boundary vertices of the polygon.
    pub vertices: Vec<Vec3>,
    /// Geometric centroid of [`Self::vertices`].
    pub center: Vec3,
    /// Walkable portal edges connecting this polygon to its neighbors.
    pub portals: Vec<NavPortal>,
}

/// Polygon navigation mesh supporting A* portal search, funnel string-pulling, and height queries.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct NavMesh {
    polygons: Vec<NavPoly>,
    snap_distance: f32,
    /// Rebuilt from the immutable geometry on first use, including after deserialization.
    #[serde(skip)]
    grid: std::sync::OnceLock<Option<GridRows>>,
}

impl PartialEq for NavMesh {
    fn eq(&self, other: &Self) -> bool {
        self.snap_distance == other.snap_distance && self.polygons == other.polygons
    }
}

/// Sparse row offsets only. Polygon order breaks ties, even at shared corners.
#[derive(Clone, Debug)]
struct GridRows {
    starts: Vec<usize>,
    search_margin: f32,
}

impl GridRows {
    fn build(polys: &[NavPoly]) -> Option<Self> {
        if polys.len() < 32 {
            return None;
        }
        let mut starts = Vec::new();
        let mut shortest = 1.0_f32;
        let mut last = None;
        for (i, poly) in polys.iter().enumerate() {
            let [a, b, c, d] = poly.vertices.as_slice() else {
                return None;
            };
            // Require the exact XZ winding and order of grid and terrain cells.
            // Heights can vary. Limit the fast path to well-scaled coordinates.
            if !poly
                .vertices
                .iter()
                .all(|v| v.is_finite() && v.x.abs().max(v.z.abs()) <= 1e12)
                || a.x != b.x
                || b.z != c.z
                || c.x != d.x
                || d.z != a.z
                || c.x - a.x < 1e-5
                || c.z - a.z < 1e-5
            {
                return None;
            }
            shortest = shortest.min(c.x - a.x).min(c.z - a.z);
            match last {
                None => starts.push(i),
                Some((_, _, end_z)) if a.z >= end_z => starts.push(i),
                Some((x, z, end_z)) if a.x >= x && a.z == z && c.z == end_z => {}
                _ => return None,
            }
            last = Some((c.x, a.z, c.z));
        }
        // point_in_poly_xz tolerates eps * max(length, 1) in cross-product
        // units. Cover both eps values, including short clipped edge cells,
        // and leave a factor of two for rounding before the exact test.
        Some(Self {
            starts,
            search_margin: 2e-4 / shortest,
        })
    }
}

impl NavMesh {
    /// Visit all containing polygons in storage order, preserving overlapping
    /// levels, ties and the original epsilon test on every candidate.
    fn containing(&self, pos: Vec3, eps: f32, mut visit: impl FnMut(usize, &NavPoly)) {
        let polys = &self.polygons;
        let mut check = |idx: usize| {
            if point_in_poly_xz(pos, &polys[idx].vertices, eps) {
                visit(idx, &polys[idx]);
            }
        };
        let grid = self.grid.get_or_init(|| GridRows::build(polys));
        let Some(rows) = grid.as_ref().filter(|_| pos.is_finite() && eps <= 1e-4) else {
            (0..polys.len()).for_each(check);
            return;
        };
        let pad = rows.search_margin;
        let first = rows
            .starts
            .partition_point(|&i| pos.z - polys[i].vertices[2].z > pad);
        for r in first..rows.starts.len() {
            let start = rows.starts[r];
            if polys[start].vertices[0].z - pos.z > pad {
                break;
            }
            let end = rows.starts.get(r + 1).copied().unwrap_or(polys.len());
            let skip = polys[start..end].partition_point(|p| pos.x - p.vertices[2].x > pad);
            for (i, p) in polys.iter().enumerate().take(end).skip(start + skip) {
                if p.vertices[0].x - pos.x > pad {
                    break;
                }
                check(i);
            }
        }
    }
}

/// Priority queue entry for deterministic binary-heap A* search.
#[derive(Clone, Copy, Debug)]
struct AStarNode {
    poly: usize,
    f_score: f32,
    h_score: f32,
}

impl PartialEq for AStarNode {
    fn eq(&self, other: &Self) -> bool {
        self.poly == other.poly
            && self.f_score.to_bits() == other.f_score.to_bits()
            && self.h_score.to_bits() == other.h_score.to_bits()
    }
}

impl Eq for AStarNode {}

impl Ord for AStarNode {
    fn cmp(&self, other: &Self) -> Ordering {
        // Reverse ordering so BinaryHeap behaves as a min-heap on f_score, then h_score, then index.
        other
            .f_score
            .total_cmp(&self.f_score)
            .then_with(|| other.h_score.total_cmp(&self.h_score))
            .then_with(|| other.poly.cmp(&self.poly))
    }
}

impl PartialOrd for AStarNode {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// 2D orientation determinant in the XZ plane for right-handed Y-up coordinates.
///
/// Positive when `c` lies strictly to the right of the directed ray `a -> b`,
/// negative when `c` lies strictly to the left, and zero when collinear.
#[inline]
fn orient2d_xz(a: Vec3, b: Vec3, c: Vec3) -> f32 {
    (b.x - a.x) * (c.z - a.z) - (b.z - a.z) * (c.x - a.x)
}

/// Squared horizontal (XZ) distance between two 3D points.
#[inline]
fn dist_sq_xz(a: Vec3, b: Vec3) -> f32 {
    let dx = a.x - b.x;
    let dz = a.z - b.z;
    dx * dx + dz * dz
}

/// Horizontal (XZ) distance between two 3D points.
#[inline]
fn dist_xz(a: Vec3, b: Vec3) -> f32 {
    dist_sq_xz(a, b).sqrt()
}

/// Returns `true` when two 3D points are coincident in the XZ plane within funnel tolerance.
#[inline]
fn equal_xz(a: Vec3, b: Vec3) -> bool {
    dist_sq_xz(a, b) <= FUNNEL_EPS_SQ
}

/// Orders portal endpoints `(e0, e1)` into `(left, right)` as viewed from `from_center`
/// looking outward across the edge midpoint.
#[inline]
fn orient_portal(from_center: Vec3, e0: Vec3, e1: Vec3) -> (Vec3, Vec3) {
    let mid = (e0 + e1) * 0.5;
    if orient2d_xz(from_center, mid, e0) < 0.0 {
        (e0, e1)
    } else {
        (e1, e0)
    }
}

/// Computes twice the signed XZ area of a polygon.
///
/// Negative for CCW polygons when viewed from `+Y` (upward normal `+Y`),
/// positive for CW polygons.
fn signed_twice_area_xz(vertices: &[Vec3]) -> f32 {
    if vertices.len() < 3 {
        return 0.0;
    }
    let origin = vertices[0];
    let mut sum = 0.0_f32;
    for i in 1..(vertices.len() - 1) {
        sum += orient2d_xz(origin, vertices[i], vertices[i + 1]);
    }
    sum
}

/// Returns `true` if `pos` lies inside or on the boundary of the polygon in the XZ plane.
///
/// Supports both CCW and CW vertex winding.
fn point_in_poly_xz(pos: Vec3, vertices: &[Vec3], eps: f32) -> bool {
    let n = vertices.len();
    if n < 3 {
        return false;
    }
    let area2 = signed_twice_area_xz(vertices);
    if area2.abs() < 1e-10 {
        return false;
    }
    let sign = if area2 < 0.0 { 1.0 } else { -1.0 };

    for i in 0..n {
        let a = vertices[i];
        let b = vertices[(i + 1) % n];
        let edge_len = dist_xz(a, b);
        let det = sign * orient2d_xz(a, b, pos);
        if det > eps * edge_len.max(1.0) {
            return false;
        }
    }
    true
}

/// Closest point on the 3D segment `[a, b]` evaluated by XZ projection.
fn closest_point_on_segment_xz(pos: Vec3, a: Vec3, b: Vec3) -> Vec3 {
    let abx = b.x - a.x;
    let abz = b.z - a.z;
    let len_sq = abx * abx + abz * abz;
    if len_sq <= 1e-12 {
        return a;
    }
    let t = (((pos.x - a.x) * abx + (pos.z - a.z) * abz) / len_sq).clamp(0.0, 1.0);
    a.lerp(b, t)
}

/// Computes the closest point on a convex polygon to `pos` (in XZ) and its squared XZ distance.
fn closest_point_on_poly_xz(pos: Vec3, poly: &NavPoly) -> (Vec3, f32) {
    if point_in_poly_xz(pos, &poly.vertices, 1e-5) {
        let y = interpolate_poly_height(pos, poly);
        return (Vec3::new(pos.x, y, pos.z), 0.0);
    }

    let n = poly.vertices.len();
    if n == 0 {
        return (poly.center, dist_sq_xz(pos, poly.center));
    }

    let mut best_pt = poly.vertices[0];
    let mut best_dist_sq = f32::INFINITY;
    for i in 0..n {
        let a = poly.vertices[i];
        let b = poly.vertices[(i + 1) % n];
        let candidate = closest_point_on_segment_xz(pos, a, b);
        let d_sq = dist_sq_xz(pos, candidate);
        if d_sq < best_dist_sq {
            best_dist_sq = d_sq;
            best_pt = candidate;
        }
    }
    (best_pt, best_dist_sq)
}

/// Interpolates the Y height of `pos` across a convex polygon via triangle fan barycentrics.
fn interpolate_poly_height(pos: Vec3, poly: &NavPoly) -> f32 {
    let verts = &poly.vertices;
    if verts.len() < 3 {
        return poly.center.y;
    }
    let v0 = verts[0];
    for i in 1..(verts.len() - 1) {
        let v1 = verts[i];
        let v2 = verts[i + 1];
        let denom = orient2d_xz(v0, v1, v2);
        if denom.abs() < 1e-10 {
            continue;
        }
        let inv = 1.0 / denom;
        let w0 = orient2d_xz(v1, v2, pos) * inv;
        let w1 = orient2d_xz(v2, v0, pos) * inv;
        let w2 = 1.0 - w0 - w1;
        if w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4 {
            return v0.y + w1 * (v1.y - v0.y) + w2 * (v2.y - v0.y);
        }
    }
    poly.center.y
}

/// Computes surface slope (`1.0 - normal.y`) from horizontal height derivatives `(dh_dx, dh_dz)`.
#[inline]
fn slope_from_gradient(dh_dx: f32, dh_dz: f32) -> f32 {
    let normal_y = (1.0 + dh_dx * dh_dx + dh_dz * dh_dz).sqrt().recip();
    1.0 - normal_y
}

/// Populates `out` with sorted sample coordinates spanning `[c0, c1]` that include both
/// endpoints and every terrain heightfield grid line strictly inside `(c0, c1)`.
fn fill_terrain_axis_samples(c0: f32, c1: f32, half: f32, spacing: f32, out: &mut Vec<f32>) {
    out.clear();
    out.push(c0);
    if spacing.is_finite() && spacing > 1e-5 {
        let tol = (spacing * 1e-3).max(1e-5);
        let first_idx = ((c0 + half) / spacing).floor().max(0.0) as usize + 1;
        let last_idx = ((c1 + half) / spacing).ceil().max(0.0) as usize;
        for idx in first_idx..last_idx {
            let coord = -half + idx as f32 * spacing;
            if coord > c0 + tol && coord < c1 - tol {
                out.push(coord);
            }
        }
    }
    out.push(c1);
}

/// Clips the 2D XZ segment `a -> b` (`t in [0, 1]`) against a convex polygon.
///
/// Returns `Some((t_enter, t_exit))` if the segment intersects the polygon.
fn clip_segment_to_poly_xz(a: Vec3, b: Vec3, vertices: &[Vec3]) -> Option<(f32, f32)> {
    let n = vertices.len();
    if n < 3 {
        return None;
    }
    let area2 = signed_twice_area_xz(vertices);
    if area2.abs() < 1e-10 {
        return None;
    }
    let sign = if area2 < 0.0 { 1.0 } else { -1.0 };

    let dx = b.x - a.x;
    let dz = b.z - a.z;
    let mut t_min = 0.0_f32;
    let mut t_max = 1.0_f32;

    for i in 0..n {
        let e0 = vertices[i];
        let e1 = vertices[(i + 1) % n];
        let ex = e1.x - e0.x;
        let ez = e1.z - e0.z;
        let edge_len = ex.hypot(ez).max(1.0);
        let eps = 1e-5 * edge_len;

        // f(t) = sign * orient2d_xz(e0, e1, a + t * d) <= 0 inside polygon.
        let f0 = sign * orient2d_xz(e0, e1, a);
        let df = sign * (ex * dz - ez * dx);

        if df.abs() < 1e-12 {
            if f0 > eps {
                return None;
            }
        } else if df > 0.0 {
            let t_hit = -f0 / df;
            if t_hit < t_max {
                t_max = t_hit;
            }
        } else {
            let t_hit = -f0 / df;
            if t_hit > t_min {
                t_min = t_hit;
            }
        }

        if t_min > t_max + 1e-5 {
            return None;
        }
    }

    let clamped_min = t_min.clamp(0.0, 1.0);
    let clamped_max = t_max.clamp(0.0, 1.0);
    if clamped_min > clamped_max + 1e-5 {
        return None;
    }
    Some((clamped_min, clamped_max.max(clamped_min)))
}

/// Computes an appropriate default snap distance from the mesh's typical polygon edge length.
fn compute_snap_distance(polygons: &[NavPoly]) -> f32 {
    let mut edge_sum = 0.0_f32;
    let mut edge_count = 0_usize;
    for poly in polygons {
        let n = poly.vertices.len();
        for i in 0..n {
            let len = dist_xz(poly.vertices[i], poly.vertices[(i + 1) % n]);
            if len.is_finite() && len > 1e-5 {
                edge_sum += len;
                edge_count += 1;
            }
        }
    }
    if edge_count == 0 {
        0.5
    } else {
        let mean_edge = edge_sum / edge_count as f32;
        (mean_edge * 0.35).clamp(0.15, 1.5)
    }
}

/// Simple Stupid Funnel Algorithm (SSFA) string-pulling over an ordered portal sequence.
///
/// Expects `portals[0] == (start, start)` and `portals[len - 1] == (goal, goal)`, with each
/// intermediate portal `(left, right)` oriented relative to travel direction.
fn funnel_string_pull(portals: &[(Vec3, Vec3)]) -> Vec<Vec3> {
    if portals.is_empty() {
        return Vec::new();
    }
    let start = portals[0].0;
    let goal = portals[portals.len() - 1].0;
    if portals.len() <= 2 {
        return vec![start, goal];
    }

    let mut path = Vec::with_capacity(portals.len());
    path.push(start);

    let mut portal_apex = start;
    let mut portal_left = start;
    let mut portal_right = start;
    let mut left_index = 0_usize;
    let mut right_index = 0_usize;

    let mut i = 1_usize;
    while i < portals.len() {
        let (left, right) = portals[i];

        // Update right funnel leg if the new right vertex tightens the funnel.
        if orient2d_xz(portal_apex, portal_right, right) <= 0.0 {
            if equal_xz(portal_apex, portal_left)
                || orient2d_xz(portal_apex, portal_left, right) > 0.0
            {
                portal_right = right;
                right_index = i;
            } else {
                // Right crossed over left: commit left as a taut corner waypoint.
                if path.last().is_none_or(|last| !equal_xz(*last, portal_left)) {
                    path.push(portal_left);
                }
                let apex_index = left_index;
                portal_apex = portal_left;
                portal_right = portal_apex;
                left_index = apex_index;
                right_index = apex_index;
                i = apex_index + 1;
                continue;
            }
        }

        // Update left funnel leg if the new left vertex tightens the funnel.
        if orient2d_xz(portal_apex, portal_left, left) >= 0.0 {
            if equal_xz(portal_apex, portal_right)
                || orient2d_xz(portal_apex, portal_right, left) < 0.0
            {
                portal_left = left;
                left_index = i;
            } else {
                // Left crossed over right: commit right as a taut corner waypoint.
                if path
                    .last()
                    .is_none_or(|last| !equal_xz(*last, portal_right))
                {
                    path.push(portal_right);
                }
                let apex_index = right_index;
                portal_apex = portal_right;
                portal_left = portal_apex;
                left_index = apex_index;
                right_index = apex_index;
                i = apex_index + 1;
                continue;
            }
        }

        i += 1;
    }

    if path.len() == 1 || path.last().is_none_or(|last| !equal_xz(*last, goal)) {
        path.push(goal);
    } else if let Some(last) = path.last_mut() {
        *last = goal;
    }

    path
}

/// Quantizes a 3D point into integer spatial hash coordinates for edge lookup.
#[inline]
fn quantize_point(p: Vec3) -> (i32, i32, i32) {
    let inv = 1.0 / EDGE_BUCKET_SIZE;
    (
        (p.x * inv).floor() as i32,
        (p.y * inv).floor() as i32,
        (p.z * inv).floor() as i32,
    )
}

impl NavMesh {
    /// Builds a uniform grid navigation mesh on the horizontal plane `y`, skipping cells
    /// whose standing clearance span `[y, y + 1.8]` intersects any obstacle in `obstacles`
    /// and wiring exact left/right portals between 4-connected walkable neighbors.
    pub fn from_grid(
        min_xz: [f32; 2],
        max_xz: [f32; 2],
        cell_size: f32,
        y: f32,
        obstacles: &[NavObstacle],
    ) -> Self {
        if !cell_size.is_finite()
            || cell_size <= 1e-4
            || !y.is_finite()
            || !min_xz[0].is_finite()
            || !min_xz[1].is_finite()
            || !max_xz[0].is_finite()
            || !max_xz[1].is_finite()
        {
            return Self::default();
        }

        let min_x = min_xz[0].min(max_xz[0]);
        let max_x = min_xz[0].max(max_xz[0]);
        let min_z = min_xz[1].min(max_xz[1]);
        let max_z = min_xz[1].max(max_xz[1]);

        let span_x = max_x - min_x;
        let span_z = max_z - min_z;
        if span_x <= 1e-5 || span_z <= 1e-5 {
            return Self::default();
        }

        let cols = ((span_x / cell_size) - 1e-5).ceil().max(1.0) as usize;
        let rows = ((span_z / cell_size) - 1e-5).ceil().max(1.0) as usize;

        let mut cell_to_poly: Vec<Option<usize>> = vec![None; cols * rows];
        let mut polygons: Vec<NavPoly> = Vec::with_capacity(cols * rows);

        for iz in 0..rows {
            let z0 = min_z + iz as f32 * cell_size;
            let z1 = (min_z + (iz + 1) as f32 * cell_size).min(max_z);
            if z1 - z0 <= 1e-5 {
                continue;
            }
            for ix in 0..cols {
                let x0 = min_x + ix as f32 * cell_size;
                let x1 = (min_x + (ix + 1) as f32 * cell_size).min(max_x);
                if x1 - x0 <= 1e-5 {
                    continue;
                }

                if obstacles
                    .iter()
                    .any(|obs| obs.overlaps_cell(x0, x1, z0, z1, y, y + DEFAULT_AGENT_HEIGHT))
                {
                    continue;
                }

                // CCW quad when viewed from +Y: NW -> SW -> SE -> NE.
                let v0 = Vec3::new(x0, y, z0);
                let v1 = Vec3::new(x0, y, z1);
                let v2 = Vec3::new(x1, y, z1);
                let v3 = Vec3::new(x1, y, z0);
                let center = Vec3::new(0.5 * (x0 + x1), y, 0.5 * (z0 + z1));

                let poly_idx = polygons.len();
                cell_to_poly[iz * cols + ix] = Some(poly_idx);
                polygons.push(NavPoly {
                    vertices: vec![v0, v1, v2, v3],
                    center,
                    portals: Vec::new(),
                });
            }
        }

        Self::wire_grid_portals(cols, rows, &cell_to_poly, &mut polygons);

        let snap_distance = compute_snap_distance(&polygons);
        Self {
            polygons,
            snap_distance,
            grid: Default::default(),
        }
    }

    /// Builds a navigation mesh over a [`Terrain`] heightfield, skipping cells where any
    /// terrain-resolution sample or corner slope (`1.0 - normal.y`) exceeds `max_slope`, or
    /// whose standing clearance span `[y_min, y_max + 1.8]` intersects any obstacle in `obstacles`.
    pub fn from_terrain(
        terrain: &Terrain,
        cell_size: f32,
        max_slope: f32,
        obstacles: &[NavObstacle],
    ) -> Self {
        if !cell_size.is_finite() || cell_size <= 1e-4 {
            return Self::default();
        }
        let size = if terrain.size.is_finite() && terrain.size > 1e-3 {
            terrain.size
        } else {
            1.0
        };
        let half = size * 0.5;
        let max_slope = if max_slope.is_finite() {
            max_slope.max(0.0)
        } else {
            0.0
        };

        let terrain_res = terrain
            .heights
            .as_ref()
            .and_then(|h| {
                let side = (h.len() as f64).sqrt().round() as usize;
                (side >= 2 && side * side == h.len()).then_some(side)
            })
            .unwrap_or_else(|| terrain.resolution.clamp(2, 512) as usize);
        let terrain_spacing = size / (terrain_res - 1) as f32;

        let cols = ((size / cell_size) - 1e-5).ceil().max(1.0) as usize;
        let rows = ((size / cell_size) - 1e-5).ceil().max(1.0) as usize;

        let mut cell_to_poly: Vec<Option<usize>> = vec![None; cols * rows];
        let mut polygons: Vec<NavPoly> = Vec::with_capacity(cols * rows);
        let mut xs = Vec::new();
        let mut zs = Vec::new();
        let mut prev_row = Vec::new();
        let mut curr_row = Vec::new();

        for iz in 0..rows {
            let z0 = -half + iz as f32 * cell_size;
            let z1 = (-half + (iz + 1) as f32 * cell_size).min(half);
            if z1 - z0 <= 1e-5 {
                continue;
            }
            let cz = 0.5 * (z0 + z1);
            fill_terrain_axis_samples(z0, z1, half, terrain_spacing, &mut zs);

            for ix in 0..cols {
                let x0 = -half + ix as f32 * cell_size;
                let x1 = (-half + (ix + 1) as f32 * cell_size).min(half);
                if x1 - x0 <= 1e-5 {
                    continue;
                }
                let cx = 0.5 * (x0 + x1);

                let normal = terrain.normal_at(cx, cz);
                let center_slope = 1.0 - normal.y;
                if !center_slope.is_finite() || center_slope > max_slope {
                    continue;
                }

                fill_terrain_axis_samples(x0, x1, half, terrain_spacing, &mut xs);

                let mut steep = false;
                let mut y_min = f32::INFINITY;
                let mut y_max = f32::NEG_INFINITY;
                let mut y00 = 0.0_f32;
                let mut y10 = 0.0_f32;
                let mut y01 = 0.0_f32;
                let mut y11 = 0.0_f32;

                for (rz, &z) in zs.iter().enumerate() {
                    curr_row.clear();
                    for &x in &xs {
                        let h = terrain.height_at(x, z);
                        if !h.is_finite() {
                            steep = true;
                            break;
                        }
                        y_min = y_min.min(h);
                        y_max = y_max.max(h);
                        curr_row.push(h);
                    }
                    if steep {
                        break;
                    }
                    if rz == 0 {
                        y00 = curr_row[0];
                        y10 = curr_row[curr_row.len() - 1];
                    }
                    if rz + 1 == zs.len() {
                        y01 = curr_row[0];
                        y11 = curr_row[curr_row.len() - 1];
                    }
                    if rz > 0 {
                        let dz = z - zs[rz - 1];
                        for rx in 0..(xs.len() - 1) {
                            let dx = xs[rx + 1] - xs[rx];
                            let h00 = prev_row[rx];
                            let h10 = prev_row[rx + 1];
                            let h01 = curr_row[rx];
                            let h11 = curr_row[rx + 1];
                            let s_a = slope_from_gradient((h10 - h00) / dx, (h01 - h00) / dz);
                            let s_b = slope_from_gradient((h11 - h01) / dx, (h11 - h10) / dz);
                            if !s_a.is_finite()
                                || !s_b.is_finite()
                                || s_a > max_slope
                                || s_b > max_slope
                            {
                                steep = true;
                                break;
                            }
                        }
                        if steep {
                            break;
                        }
                    }
                    std::mem::swap(&mut prev_row, &mut curr_row);
                }
                if steep {
                    continue;
                }

                // Also verify the emitted cell quad's own corner/edge slopes.
                let cell_w = x1 - x0;
                let cell_d = z1 - z0;
                let quad_slope_a = slope_from_gradient((y11 - y01) / cell_w, (y01 - y00) / cell_d);
                let quad_slope_b = slope_from_gradient((y10 - y00) / cell_w, (y11 - y10) / cell_d);
                if !quad_slope_a.is_finite()
                    || !quad_slope_b.is_finite()
                    || quad_slope_a > max_slope
                    || quad_slope_b > max_slope
                {
                    continue;
                }

                let cy = terrain.height_at(cx, cz);
                if !cy.is_finite() {
                    continue;
                }
                y_min = y_min.min(cy);
                y_max = y_max.max(cy);

                if obstacles.iter().any(|obs| {
                    obs.overlaps_cell(x0, x1, z0, z1, y_min, y_max + DEFAULT_AGENT_HEIGHT)
                }) {
                    continue;
                }

                // CCW quad when viewed from +Y: NW -> SW -> SE -> NE.
                let v0 = Vec3::new(x0, y00, z0);
                let v1 = Vec3::new(x0, y01, z1);
                let v2 = Vec3::new(x1, y11, z1);
                let v3 = Vec3::new(x1, y10, z0);
                let center = Vec3::new(cx, cy, cz);

                let poly_idx = polygons.len();
                cell_to_poly[iz * cols + ix] = Some(poly_idx);
                polygons.push(NavPoly {
                    vertices: vec![v0, v1, v2, v3],
                    center,
                    portals: Vec::new(),
                });
            }
        }

        Self::wire_grid_portals(cols, rows, &cell_to_poly, &mut polygons);

        let snap_distance = compute_snap_distance(&polygons);
        Self {
            polygons,
            snap_distance,
            grid: Default::default(),
        }
    }

    /// Wires exact left/right portals between 4-connected grid quads whose vertices are
    /// ordered `[NW, SW, SE, NE]`.
    fn wire_grid_portals(
        cols: usize,
        rows: usize,
        cell_to_poly: &[Option<usize>],
        polygons: &mut [NavPoly],
    ) {
        for iz in 0..rows {
            for ix in 0..cols {
                let Some(poly_idx) = cell_to_poly[iz * cols + ix] else {
                    continue;
                };
                let v0 = polygons[poly_idx].vertices[0]; // NW (x0, z0)
                let v1 = polygons[poly_idx].vertices[1]; // SW (x0, z1)
                let v2 = polygons[poly_idx].vertices[2]; // SE (x1, z1)
                let v3 = polygons[poly_idx].vertices[3]; // NE (x1, z0)

                let mut portals = Vec::with_capacity(4);
                // North (-Z): looking -Z, left is -X (v0), right is +X (v3).
                if iz > 0 {
                    if let Some(neighbor) = cell_to_poly[(iz - 1) * cols + ix] {
                        portals.push(NavPortal {
                            neighbor,
                            left: v0,
                            right: v3,
                        });
                    }
                }
                // South (+Z): looking +Z, left is +X (v2), right is -X (v1).
                if iz + 1 < rows {
                    if let Some(neighbor) = cell_to_poly[(iz + 1) * cols + ix] {
                        portals.push(NavPortal {
                            neighbor,
                            left: v2,
                            right: v1,
                        });
                    }
                }
                // West (-X): looking -X, left is +Z (v1), right is -Z (v0).
                if ix > 0 {
                    if let Some(neighbor) = cell_to_poly[iz * cols + (ix - 1)] {
                        portals.push(NavPortal {
                            neighbor,
                            left: v1,
                            right: v0,
                        });
                    }
                }
                // East (+X): looking +X, left is -Z (v3), right is +Z (v2).
                if ix + 1 < cols {
                    if let Some(neighbor) = cell_to_poly[iz * cols + (ix + 1)] {
                        portals.push(NavPortal {
                            neighbor,
                            left: v3,
                            right: v2,
                        });
                    }
                }

                polygons[poly_idx].portals = portals;
            }
        }
    }

    /// Builds a navigation mesh from arbitrary convex polygons, automatically discovering
    /// shared edges within tolerance to wire bidirectional left/right neighbor portals.
    pub fn from_polygons(polygons_in: Vec<Vec<Vec3>>) -> Self {
        let mut polygons: Vec<NavPoly> = Vec::with_capacity(polygons_in.len());
        for vertices in polygons_in {
            if vertices.len() < 3 || vertices.iter().any(|v| !v.is_finite()) {
                continue;
            }
            let sum: Vec3 = vertices.iter().copied().sum();
            let center = sum / vertices.len() as f32;
            polygons.push(NavPoly {
                vertices,
                center,
                portals: Vec::new(),
            });
        }

        type EdgeBucketKey = (i32, i32, i32);
        type EdgeEntry = (usize, Vec3, Vec3);

        let tol_sq = EDGE_MATCH_TOLERANCE * EDGE_MATCH_TOLERANCE;
        // Spatial hash buckets storing `(poly_idx, edge_start, edge_end)` keyed by quantized midpoint.
        let mut buckets: HashMap<EdgeBucketKey, Vec<EdgeEntry>> = HashMap::new();

        for poly_idx in 0..polygons.len() {
            let verts = polygons[poly_idx].vertices.clone();
            let center_i = polygons[poly_idx].center;
            let n = verts.len();

            for edge_idx in 0..n {
                let a0 = verts[edge_idx];
                let a1 = verts[(edge_idx + 1) % n];
                if a0.distance_squared(a1) <= tol_sq {
                    continue;
                }
                let mid = (a0 + a1) * 0.5;
                let (bx, by, bz) = quantize_point(mid);

                let mut matched: Option<(usize, Vec3, Vec3)> = None;
                'search: for dx in -1..=1 {
                    for dy in -1..=1 {
                        for dz in -1..=1 {
                            if let Some(entries) = buckets.get(&(bx + dx, by + dy, bz + dz)) {
                                for &(other_idx, b0, b1) in entries {
                                    if other_idx == poly_idx {
                                        continue;
                                    }
                                    let same_dir = a0.distance_squared(b0) <= tol_sq
                                        && a1.distance_squared(b1) <= tol_sq;
                                    let rev_dir = a0.distance_squared(b1) <= tol_sq
                                        && a1.distance_squared(b0) <= tol_sq;
                                    if same_dir || rev_dir {
                                        let (e0, e1) = if same_dir {
                                            ((a0 + b0) * 0.5, (a1 + b1) * 0.5)
                                        } else {
                                            ((a0 + b1) * 0.5, (a1 + b0) * 0.5)
                                        };
                                        matched = Some((other_idx, e0, e1));
                                        break 'search;
                                    }
                                }
                            }
                        }
                    }
                }

                if let Some((other_idx, e0, e1)) = matched {
                    let already_linked = polygons[poly_idx]
                        .portals
                        .iter()
                        .any(|p| p.neighbor == other_idx);
                    if !already_linked {
                        let (left_i, right_i) = orient_portal(center_i, e0, e1);
                        let (left_j, right_j) = orient_portal(polygons[other_idx].center, e0, e1);
                        polygons[poly_idx].portals.push(NavPortal {
                            neighbor: other_idx,
                            left: left_i,
                            right: right_i,
                        });
                        polygons[other_idx].portals.push(NavPortal {
                            neighbor: poly_idx,
                            left: left_j,
                            right: right_j,
                        });
                    }
                }

                buckets
                    .entry((bx, by, bz))
                    .or_default()
                    .push((poly_idx, a0, a1));
            }
        }

        let snap_distance = compute_snap_distance(&polygons);
        Self {
            polygons,
            snap_distance,
            grid: Default::default(),
        }
    }

    /// Returns all walkable polygons in this navigation mesh.
    pub fn polygons(&self) -> &[NavPoly] {
        &self.polygons
    }

    /// Returns the number of walkable polygons in this navigation mesh.
    pub fn poly_count(&self) -> usize {
        self.polygons.len()
    }

    /// Finds the polygon containing `pos` in XZ, or falls back to the nearest walkable
    /// polygon within a reasonable snap distance if `pos` is slightly outside the mesh.
    pub fn find_polygon(&self, pos: Vec3) -> Option<usize> {
        if !pos.is_finite() || self.polygons.is_empty() {
            return None;
        }
        if let Some(exact) = self.find_polygon_containing(pos) {
            return Some(exact);
        }

        let max_snap_sq = self.snap_distance * self.snap_distance;
        let mut best: Option<(usize, f32)> = None;
        for (idx, poly) in self.polygons.iter().enumerate() {
            let (pt, xz_sq) = closest_point_on_poly_xz(pos, poly);
            if xz_sq <= max_snap_sq {
                let dy = pt.y - pos.y;
                let score = xz_sq + dy * dy * 0.25;
                if best.is_none_or(|(_, best_score)| score < best_score) {
                    best = Some((idx, score));
                }
            }
        }
        best.map(|(idx, _)| idx)
    }

    /// Returns the nearest walkable polygon to `pos` regardless of distance, or `None` if empty.
    pub fn find_nearest_polygon(&self, pos: Vec3) -> Option<usize> {
        if !pos.is_finite() || self.polygons.is_empty() {
            return None;
        }
        if let Some(exact) = self.find_polygon_containing(pos) {
            return Some(exact);
        }

        let mut best: Option<(usize, f32)> = None;
        for (idx, poly) in self.polygons.iter().enumerate() {
            let (pt, xz_sq) = closest_point_on_poly_xz(pos, poly);
            let dy = pt.y - pos.y;
            let score = xz_sq + dy * dy * 0.25;
            if best.is_none_or(|(_, best_score)| score < best_score) {
                best = Some((idx, score));
            }
        }
        best.map(|(idx, _)| idx)
    }

    /// Samples the interpolated Y height of the navigation mesh at `pos`, if `pos` is on
    /// or within snap distance of a walkable polygon.
    pub fn sample_height(&self, pos: Vec3) -> Option<f32> {
        let poly_idx = self.find_polygon(pos)?;
        let (pt, _) = closest_point_on_poly_xz(pos, &self.polygons[poly_idx]);
        Some(pt.y)
    }

    /// Exact XZ point-in-polygon search, breaking vertical overlaps by closest Y height.
    fn find_polygon_containing(&self, pos: Vec3) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        self.containing(pos, 1e-5, |idx, poly| {
            let y = interpolate_poly_height(pos, poly);
            let dy = (y - pos.y).abs();
            if best.is_none_or(|(_, best_dy)| dy < best_dy) {
                best = Some((idx, dy));
            }
        });
        best.map(|(idx, _)| idx)
    }

    /// Clamps `pos` onto the nearest walkable polygon, returning the clamped 3D surface position.
    fn closest_surface_point(&self, pos: Vec3) -> Option<Vec3> {
        let idx = self.find_nearest_polygon(pos)?;
        let (pt, _) = closest_point_on_poly_xz(pos, &self.polygons[idx]);
        Some(pt)
    }

    /// Runs binary-heap A* search over polygon centroids using a Euclidean heuristic.
    ///
    /// Returns the ordered sequence of polygon indices `[start_poly, ..., goal_poly]`,
    /// or `None` if disconnected or out of bounds.
    pub fn find_poly_path(&self, start_poly: usize, goal_poly: usize) -> Option<Vec<usize>> {
        let count = self.polygons.len();
        if start_poly >= count || goal_poly >= count {
            return None;
        }
        if start_poly == goal_poly {
            return Some(vec![start_poly]);
        }

        let goal_center = self.polygons[goal_poly].center;
        let mut g_score = vec![f32::INFINITY; count];
        let mut came_from: Vec<Option<usize>> = vec![None; count];
        let mut closed = vec![false; count];
        let mut open = BinaryHeap::new();

        let start_h = self.polygons[start_poly].center.distance(goal_center);
        g_score[start_poly] = 0.0;
        open.push(AStarNode {
            poly: start_poly,
            f_score: start_h,
            h_score: start_h,
        });

        while let Some(current) = open.pop() {
            if current.poly == goal_poly {
                let mut rev_path = Vec::new();
                let mut cursor = Some(goal_poly);
                while let Some(idx) = cursor {
                    rev_path.push(idx);
                    cursor = came_from[idx];
                }
                rev_path.reverse();
                return Some(rev_path);
            }

            if closed[current.poly] {
                continue;
            }
            closed[current.poly] = true;

            let curr_center = self.polygons[current.poly].center;
            let curr_g = g_score[current.poly];

            for portal in &self.polygons[current.poly].portals {
                let next = portal.neighbor;
                if next >= count || closed[next] {
                    continue;
                }
                let step_cost = curr_center.distance(self.polygons[next].center);
                let tentative_g = curr_g + step_cost;
                if tentative_g < g_score[next] {
                    came_from[next] = Some(current.poly);
                    g_score[next] = tentative_g;
                    let h = self.polygons[next].center.distance(goal_center);
                    open.push(AStarNode {
                        poly: next,
                        f_score: tentative_g + h,
                        h_score: h,
                    });
                }
            }
        }

        None
    }

    /// Computes a minimal, taut, corner-hugging 3D waypoint path `[start, ..., goal]`
    /// using A* portal search followed by Simple Stupid Funnel Algorithm (SSFA) string-pulling.
    ///
    /// Endpoints that match a polygon via snap distance are projected onto that polygon's
    /// walkable surface so the returned waypoints stay reachable on the navigation mesh.
    ///
    /// Returns `None` if either endpoint cannot be mapped onto the navigation mesh or if
    /// no walkable corridor connects them.
    pub fn find_path(&self, start: Vec3, goal: Vec3) -> Option<Vec<Vec3>> {
        if self.polygons.is_empty() || !start.is_finite() || !goal.is_finite() {
            return None;
        }
        let start_poly = self.find_polygon(start)?;
        let goal_poly = self.find_polygon(goal)?;

        let (start_pt, _) = closest_point_on_poly_xz(start, &self.polygons[start_poly]);
        let (goal_pt, _) = closest_point_on_poly_xz(goal, &self.polygons[goal_poly]);

        if start_poly == goal_poly {
            return Some(vec![start_pt, goal_pt]);
        }

        let poly_path = self.find_poly_path(start_poly, goal_poly)?;

        let mut portals: Vec<(Vec3, Vec3)> = Vec::with_capacity(poly_path.len() + 1);
        portals.push((start_pt, start_pt));
        for pair in poly_path.windows(2) {
            let from_poly = pair[0];
            let to_poly = pair[1];
            let portal = self.polygons[from_poly]
                .portals
                .iter()
                .find(|p| p.neighbor == to_poly)?;
            portals.push((portal.left, portal.right));
        }
        portals.push((goal_pt, goal_pt));

        let funnel_path = funnel_string_pull(&portals);
        Some(self.smooth_line_of_sight(funnel_path))
    }

    /// Verifies whether the straight XZ segment from `a` to `b` stays continuously inside
    /// connected walkable polygons of this navigation mesh (never crossing obstacles or holes).
    fn has_line_of_sight(&self, a: Vec3, b: Vec3) -> bool {
        if equal_xz(a, b) {
            return self.find_polygon_containing(a).is_some();
        }

        // Gather all walkable polygons containing `a` (important when `a` lies on a shared corner).
        let mut start_candidates = Vec::new();
        self.containing(a, 1e-4, |idx, poly| {
            let y = interpolate_poly_height(a, poly);
            start_candidates.push((idx, (y - a.y).abs()));
        });
        if start_candidates.is_empty() {
            return false;
        }
        start_candidates.sort_by(|lhs, rhs| lhs.1.total_cmp(&rhs.1));

        // Pick a starting polygon through which the segment immediately makes forward progress.
        let mut curr_poly = None;
        let mut t_curr = 0.0_f32;
        for (idx, _) in &start_candidates {
            if let Some((t_in, t_out)) =
                clip_segment_to_poly_xz(a, b, &self.polygons[*idx].vertices)
            {
                if t_in <= 1e-4 && t_out > 1e-5 {
                    curr_poly = Some(*idx);
                    t_curr = t_out;
                    break;
                }
            }
        }
        let Some(mut curr) = curr_poly else {
            return false;
        };

        let max_steps = self.polygons.len().saturating_add(2);
        let mut visited_local = vec![false; self.polygons.len()];
        let mut touched_local = Vec::new();
        let mut queue = VecDeque::new();

        for _ in 0..max_steps {
            if t_curr >= 1.0 - 1e-4 {
                // Confirm endpoint height consistency on the final polygon.
                let end_y = interpolate_poly_height(b, &self.polygons[curr]);
                let span_y = (b.y - a.y).abs().max(2.0);
                return (end_y - b.y).abs() <= span_y + 2.0;
            }

            let p_exit = a.lerp(b, t_curr);

            // Local portal BFS around `p_exit` handles both standard edge crossings (depth 1)
            // and exact corner-vertex crossings between 4-connected cells (depth 2), while
            // strictly refusing checkerboard diagonal pinches with no connecting portals.
            queue.clear();
            touched_local.clear();
            queue.push_back(curr);
            visited_local[curr] = true;
            touched_local.push(curr);

            let mut next_match: Option<(usize, f32)> = None;
            while let Some(u) = queue.pop_front() {
                for portal in &self.polygons[u].portals {
                    let v = portal.neighbor;
                    if v >= self.polygons.len() || visited_local[v] {
                        continue;
                    }
                    if !point_in_poly_xz(p_exit, &self.polygons[v].vertices, 1e-4) {
                        continue;
                    }
                    visited_local[v] = true;
                    touched_local.push(v);
                    if let Some((t_in, t_out)) =
                        clip_segment_to_poly_xz(a, b, &self.polygons[v].vertices)
                    {
                        if t_in <= t_curr + 1e-4
                            && t_out > t_curr + 1e-5
                            && next_match.is_none_or(|(_, best_out)| t_out > best_out)
                        {
                            next_match = Some((v, t_out));
                        }
                    }
                    queue.push_back(v);
                }
            }

            for idx in &touched_local {
                visited_local[*idx] = false;
            }

            if let Some((next_poly, next_t)) = next_match {
                curr = next_poly;
                t_curr = next_t;
            } else {
                return false;
            }
        }

        false
    }

    /// Removes unnecessary corridor bends when two non-adjacent waypoints share strict
    /// walkable line-of-sight across the navigation mesh.
    fn smooth_line_of_sight(&self, waypoints: Vec<Vec3>) -> Vec<Vec3> {
        if waypoints.len() <= 2 {
            return waypoints;
        }
        let mut smoothed = Vec::with_capacity(waypoints.len());
        smoothed.push(waypoints[0]);

        let mut anchor = 0_usize;
        while anchor + 1 < waypoints.len() {
            let mut furthest = anchor + 1;
            for cand in ((anchor + 2)..waypoints.len()).rev() {
                if self.has_line_of_sight(waypoints[anchor], waypoints[cand]) {
                    furthest = cand;
                    break;
                }
            }
            smoothed.push(waypoints[furthest]);
            anchor = furthest;
        }
        smoothed
    }
}

/// Autonomous crowd agent following a 3D navigation path with smooth local avoidance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NavAgent {
    /// Current world-space position.
    pub position: Vec3,
    /// Current world-space velocity in units per second.
    pub velocity: Vec3,
    /// Maximum horizontal movement speed in units per second.
    pub max_speed: f32,
    /// Maximum horizontal steering acceleration in units per second squared.
    pub max_accel: f32,
    /// Horizontal agent clearance extent used for waypoint advancement and crowd separation.
    pub clearance: f32,
    /// Active 3D waypoint path computed by [`NavMesh::find_path`].
    pub path: Vec<Vec3>,
    /// Index of the current lookahead waypoint within [`Self::path`].
    pub waypoint: usize,
}

impl NavAgent {
    /// Creates a new stationary navigation agent at `position` with the given speed and clearance.
    pub fn new(position: Vec3, max_speed: f32, clearance: f32) -> Self {
        let safe_pos = if position.is_finite() {
            position
        } else {
            Vec3::ZERO
        };
        let safe_speed = if max_speed.is_finite() {
            max_speed.max(0.0)
        } else {
            0.0
        };
        let safe_clearance = if clearance.is_finite() {
            clearance.max(0.05)
        } else {
            0.35
        };
        let default_accel = (safe_speed * 4.0).max(8.0);

        Self {
            position: safe_pos,
            velocity: Vec3::ZERO,
            max_speed: safe_speed,
            max_accel: default_accel,
            clearance: safe_clearance,
            path: Vec::new(),
            waypoint: 0,
        }
    }

    /// Plans a path from the agent's current position to `goal` on `nav`.
    ///
    /// Returns `true` if a walkable path was found and assigned, or `false` if unreachable.
    pub fn set_destination(&mut self, nav: &NavMesh, goal: Vec3) -> bool {
        if let Some(path) = nav.find_path(self.position, goal) {
            self.waypoint = usize::from(path.len() > 1);
            self.path = path;
            true
        } else {
            self.path.clear();
            self.waypoint = 0;
            false
        }
    }

    /// Returns `true` when the agent has no remaining waypoints or has reached its destination.
    pub fn has_arrived(&self) -> bool {
        self.path.is_empty() || self.waypoint >= self.path.len()
    }

    /// Returns the total remaining 3D path distance from the agent's current position to its goal.
    pub fn remaining_distance(&self) -> f32 {
        if self.has_arrived() {
            return 0.0;
        }
        let mut total = self.position.distance(self.path[self.waypoint]);
        for pair in self.path[self.waypoint..].windows(2) {
            total += pair[0].distance(pair[1]);
        }
        total
    }
}

/// Multi-agent crowd simulator with RVO-style lateral/radial separation and navmesh clamping.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CrowdSim {
    /// Active agents simulated together.
    pub agents: Vec<NavAgent>,
    /// Multiplier scaling inter-agent separation steering (defaults to `2.5`).
    pub separation_weight: f32,
}

impl Default for CrowdSim {
    fn default() -> Self {
        Self::new()
    }
}

/// Immutable per-agent snapshot captured at the start of each crowd substep.
#[derive(Clone, Copy)]
struct AgentSnapshot {
    position: Vec3,
    velocity: Vec3,
    desired_vel: Vec3,
    clearance: f32,
    arrived: bool,
    goal: Option<Vec3>,
    on_final_leg: bool,
}

impl CrowdSim {
    /// Creates an empty crowd simulation with default [`Self::separation_weight`] (`2.5`).
    pub fn new() -> Self {
        Self {
            agents: Vec::new(),
            separation_weight: 2.5,
        }
    }

    /// Adds an agent to the simulation and returns its stable index in [`Self::agents`].
    pub fn add_agent(&mut self, agent: NavAgent) -> usize {
        let idx = self.agents.len();
        self.agents.push(agent);
        idx
    }

    /// Advances all agents by `dt` seconds, updating waypoint progress, local separation
    /// avoidance, velocity integration, and smooth navmesh height snapping.
    pub fn step(&mut self, nav: &NavMesh, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 || self.agents.is_empty() {
            return;
        }
        let substeps = ((dt / MAX_CROWD_SUBSTEP).ceil() as usize).max(1);
        let sub_dt = dt / substeps as f32;
        for _ in 0..substeps {
            self.step_substep(nav, sub_dt);
        }
    }

    /// Executes one fixed-stability crowd steering substep of duration `dt`.
    fn step_substep(&mut self, nav: &NavMesh, dt: f32) {
        let sep_weight = if self.separation_weight.is_finite() {
            self.separation_weight.max(0.0)
        } else {
            0.0
        };

        // Pass 1: advance waypoints and compute desired velocity for every agent.
        let mut snapshots = Vec::with_capacity(self.agents.len());
        for agent in &mut self.agents {
            let clearance = agent.clearance.max(0.05);
            let max_speed = agent.max_speed.max(0.0);
            let goal = agent.path.last().copied();

            let desired_vel = if agent.has_arrived() {
                Vec3::ZERO
            } else {
                // Only skip an intermediate corner waypoint when the next waypoint is in
                // walkable line-of-sight (or the agent is right on the corner), preventing
                // wide agents from dropping both corners of a wall end and steering into it.
                let advance_dist = clearance * 1.1;
                while agent.waypoint + 1 < agent.path.len() {
                    let curr_wp = agent.path[agent.waypoint];
                    let next_wp = agent.path[agent.waypoint + 1];
                    let dist_curr = dist_xz(agent.position, curr_wp);
                    if dist_curr <= 1e-4 {
                        agent.waypoint += 1;
                        continue;
                    }
                    let has_los =
                        nav.polygons.is_empty() || nav.has_line_of_sight(agent.position, next_wp);
                    if !has_los {
                        break;
                    }
                    let passed_corner = if !nav.polygons.is_empty() && agent.waypoint > 0 {
                        let prev_wp = agent.path[agent.waypoint - 1];
                        let seg_in_x = curr_wp.x - prev_wp.x;
                        let seg_in_z = curr_wp.z - prev_wp.z;
                        let seg_out_x = next_wp.x - curr_wp.x;
                        let seg_out_z = next_wp.z - curr_wp.z;
                        let rel_x = agent.position.x - curr_wp.x;
                        let rel_z = agent.position.z - curr_wp.z;
                        (rel_x * seg_in_x + rel_z * seg_in_z) >= 0.0
                            && (rel_x * seg_out_x + rel_z * seg_out_z) > 0.0
                    } else {
                        false
                    };
                    if dist_curr <= advance_dist || passed_corner {
                        agent.waypoint += 1;
                    } else {
                        break;
                    }
                }

                let target = agent.path[agent.waypoint];
                let to_target = Vec3::new(
                    target.x - agent.position.x,
                    0.0,
                    target.z - agent.position.z,
                );
                let dist = to_target.length();
                let is_final = agent.waypoint + 1 >= agent.path.len();

                if is_final && dist <= clearance * 0.5 {
                    agent.waypoint = agent.path.len();
                    agent.velocity = Vec3::ZERO;
                    Vec3::ZERO
                } else if dist > 1e-5 {
                    let dir = to_target / dist;
                    let slow_dist = (clearance * 2.0).max(max_speed * 0.25);
                    let speed = if is_final && dist < slow_dist {
                        max_speed * (dist / slow_dist).clamp(0.2, 1.0)
                    } else {
                        max_speed
                    };
                    dir * speed
                } else if is_final {
                    agent.waypoint = agent.path.len();
                    agent.velocity = Vec3::ZERO;
                    Vec3::ZERO
                } else {
                    agent.waypoint += 1;
                    Vec3::ZERO
                }
            };

            let arrived = agent.has_arrived();
            let on_final_leg = !arrived && agent.waypoint + 1 >= agent.path.len();

            snapshots.push(AgentSnapshot {
                position: agent.position,
                velocity: agent.velocity,
                desired_vel,
                clearance,
                arrived,
                goal,
                on_final_leg,
            });
        }

        // Pass 2: compute RVO-style lateral + radial separation and integrate motion.
        for i in 0..self.agents.len() {
            let snap_i = snapshots[i];
            let max_speed = self.agents[i].max_speed.max(0.0);
            let max_accel = self.agents[i].max_accel.max(0.1);

            let goal_info = if snap_i.on_final_leg {
                snap_i.goal.map(|goal_i| {
                    let to_goal = Vec3::new(
                        goal_i.x - snap_i.position.x,
                        0.0,
                        goal_i.z - snap_i.position.z,
                    );
                    let dist_to_goal = to_goal.length();
                    let to_goal_dir = if dist_to_goal > 1e-5 {
                        to_goal / dist_to_goal
                    } else {
                        Vec3::ZERO
                    };
                    (goal_i, dist_to_goal, to_goal_dir)
                })
            } else {
                None
            };

            let mut sep_vec = Vec3::ZERO;
            let mut goal_peers = 0_usize;
            let mut blocked_by_goal_peer = false;
            let eff_vel_i = if snap_i.velocity.length_squared() > 1e-4 {
                Vec3::new(snap_i.velocity.x, 0.0, snap_i.velocity.z)
            } else {
                snap_i.desired_vel
            };

            for (j, snap_j) in snapshots.iter().enumerate() {
                if i == j {
                    continue;
                }

                let combined = snap_i.clearance + snap_j.clearance;
                let mut is_goal_peer = false;
                if let Some((goal_i, dist_to_goal, _)) = goal_info {
                    let shares_goal = snap_j
                        .goal
                        .is_some_and(|gj| dist_xz(gj, goal_i) <= combined * 1.5);
                    let arrived_at_goal =
                        snap_j.arrived && dist_xz(snap_j.position, goal_i) <= combined * 1.5;
                    if shares_goal || arrived_at_goal {
                        let dist_j_to_goal = dist_xz(snap_j.position, goal_i);
                        if snap_j.arrived || dist_j_to_goal <= dist_to_goal + combined * 2.5 {
                            goal_peers += 1;
                            is_goal_peer = true;
                        }
                    }
                }

                let rel_pos = Vec3::new(
                    snap_i.position.x - snap_j.position.x,
                    0.0,
                    snap_i.position.z - snap_j.position.z,
                );
                let dist = rel_pos.length();
                let avoid_range = combined * 2.5;
                if dist >= avoid_range {
                    continue;
                }

                // Unit vector pointing away from neighbor `j`.
                let away = if dist > 1e-4 {
                    rel_pos / dist
                } else if i < j {
                    Vec3::X
                } else {
                    -Vec3::X
                };

                // Arrived agents only resolve direct physical overlap so they stay on their goal.
                if snap_i.arrived {
                    if dist < combined {
                        let penetration = (combined - dist) / combined.max(1e-3);
                        sep_vec += away * (penetration * 2.0);
                    }
                    continue;
                }

                if is_goal_peer {
                    if let Some((goal_i, dist_to_goal, to_goal_dir)) = goal_info {
                        let dist_j_to_goal = dist_xz(snap_j.position, goal_i);
                        let closer_or_settled =
                            snap_j.arrived || dist_j_to_goal <= dist_to_goal + combined * 0.6;
                        if dist < combined * 1.9
                            && closer_or_settled
                            && ((-away).dot(to_goal_dir) > 0.1 || dist < combined * 1.35)
                        {
                            blocked_by_goal_peer = true;
                        }
                    }
                }

                let prox = ((avoid_range - dist) / avoid_range.max(1e-3)).clamp(0.0, 1.0);

                // Smooth radial repulsion, stiffening strongly if inside `combined`.
                let radial_strength = if dist < combined {
                    let penetration = (combined - dist) / combined.max(1e-3);
                    1.5 + penetration * 4.5
                } else {
                    let t = 1.0 - (dist - combined) / (avoid_range - combined).max(1e-3);
                    t * t
                };
                sep_vec += away * radial_strength;

                // Predictive RVO-style lateral sidestep with deterministic right-hand bias.
                let eff_vel_j = if snap_j.velocity.length_squared() > 1e-4 {
                    Vec3::new(snap_j.velocity.x, 0.0, snap_j.velocity.z)
                } else {
                    snap_j.desired_vel
                };
                let rel_vel = eff_vel_i - eff_vel_j;
                let closing = rel_vel.dot(-away);

                if closing > 0.0 {
                    let rel_speed_sq = rel_vel.length_squared();
                    let t_cpa = if rel_speed_sq > 1e-4 {
                        ((-rel_pos).dot(rel_vel) / rel_speed_sq).clamp(0.0, 1.5)
                    } else {
                        0.0
                    };
                    let cpa_offset = rel_pos + rel_vel * t_cpa;
                    let cpa_dist = cpa_offset.length();
                    let safe_cpa = combined * 1.45;

                    if cpa_dist < safe_cpa {
                        // Forward direction of agent `i` and its right-hand normal (`fwd × +Y`).
                        let fwd = if eff_vel_i.length_squared() > 1e-4 {
                            eff_vel_i.normalize()
                        } else {
                            -away
                        };
                        let right_dir = Vec3::new(-fwd.z, 0.0, fwd.x);

                        // Deterministic right-hand bias breaks exact head-on symmetry cleanly.
                        let lat_dir = if cpa_offset.dot(right_dir) >= -0.2 * combined {
                            right_dir
                        } else {
                            -right_dir
                        };

                        let urgency = (1.0 - cpa_dist / safe_cpa).clamp(0.0, 1.0);
                        let lat_strength = urgency * (0.75 + 1.35 * prox);
                        sep_vec += lat_dir * lat_strength;
                    }
                }
            }

            // Combine path-following desired velocity with local separation steering.
            let raw_target_vel =
                snap_i.desired_vel + sep_vec * (sep_weight * max_speed.max(1.0) * 0.45);

            // Count agents crowded near a shared destination as arrived once peers block
            // further forward progress, eliminating endless jostling while keeping exact
            // arrival radius for uncontested single agents.
            if blocked_by_goal_peer && goal_peers >= 1 {
                if let Some((goal_i, dist_to_goal, to_goal_dir)) = goal_info {
                    let crowd_count = (goal_peers + 1) as f32;
                    let crowd_radius = snap_i.clearance * (2.2 + 2.0 * crowd_count.sqrt());
                    if dist_to_goal <= crowd_radius
                        && raw_target_vel.dot(to_goal_dir) <= max_speed * 0.15
                        && (nav.polygons.is_empty()
                            || nav.has_line_of_sight(snap_i.position, goal_i))
                    {
                        let agent = &mut self.agents[i];
                        agent.waypoint = agent.path.len();
                        agent.velocity = Vec3::ZERO;
                        continue;
                    }
                }
            }

            let mut target_vel = raw_target_vel;
            target_vel.y = 0.0;
            let target_speed_sq = target_vel.length_squared();
            if target_speed_sq > max_speed * max_speed {
                target_vel = target_vel / target_speed_sq.sqrt() * max_speed;
            }

            let agent = &mut self.agents[i];
            let mut steer = (target_vel - Vec3::new(agent.velocity.x, 0.0, agent.velocity.z)) / dt;
            steer.y = 0.0;
            let steer_sq = steer.length_squared();
            if steer_sq > max_accel * max_accel {
                steer = steer / steer_sq.sqrt() * max_accel;
            }

            agent.velocity.x += steer.x * dt;
            agent.velocity.y = 0.0;
            agent.velocity.z += steer.z * dt;
            let speed_sq =
                agent.velocity.x * agent.velocity.x + agent.velocity.z * agent.velocity.z;
            if speed_sq > max_speed * max_speed {
                let inv = max_speed / speed_sq.sqrt();
                agent.velocity.x *= inv;
                agent.velocity.z *= inv;
            }

            let candidate = Vec3::new(
                agent.position.x + agent.velocity.x * dt,
                agent.position.y,
                agent.position.z + agent.velocity.z * dt,
            );

            // Keep agent on the walkable navmesh and smoothly snap Y to the polygon surface.
            if !nav.polygons.is_empty() {
                let y_blend = (dt * 18.0).clamp(0.0, 1.0);
                if let Some(poly_idx) = nav.find_polygon_containing(candidate) {
                    let target_y = interpolate_poly_height(candidate, &nav.polygons[poly_idx]);
                    agent.position.x = candidate.x;
                    agent.position.z = candidate.z;
                    agent.position.y += (target_y - agent.position.y) * y_blend;
                } else if let Some(clamped) = nav.closest_surface_point(candidate) {
                    agent.position.x = clamped.x;
                    agent.position.z = clamped.z;
                    agent.position.y += (clamped.y - agent.position.y) * y_blend;
                }
            } else {
                agent.position = candidate;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns `true` if the 2D XZ segment `a -> b` enters the open interior of `obs`.
    fn segment_intersects_obstacle_interior_xz(a: Vec3, b: Vec3, obs: &NavObstacle) -> bool {
        let eps = 1e-3;
        let lo = obs.min.min(obs.max);
        let hi = obs.min.max(obs.max);
        let min_x = lo.x + eps;
        let max_x = hi.x - eps;
        let min_z = lo.z + eps;
        let max_z = hi.z - eps;
        if min_x >= max_x || min_z >= max_z {
            return false;
        }

        let dx = b.x - a.x;
        let dz = b.z - a.z;
        let mut t_min = 0.0_f32;
        let mut t_max = 1.0_f32;

        for &(origin, dir, lo_b, hi_b) in &[(a.x, dx, min_x, max_x), (a.z, dz, min_z, max_z)] {
            if dir.abs() < 1e-12 {
                if origin < lo_b || origin > hi_b {
                    return false;
                }
            } else {
                let mut t1 = (lo_b - origin) / dir;
                let mut t2 = (hi_b - origin) / dir;
                if t1 > t2 {
                    std::mem::swap(&mut t1, &mut t2);
                }
                t_min = t_min.max(t1);
                t_max = t_max.min(t2);
                if t_min > t_max {
                    return false;
                }
            }
        }
        true
    }

    #[test]
    fn unobstructed_grid_funnel_collapses_to_taut_two_point_line() {
        let nav = NavMesh::from_grid([0.0, 0.0], [10.0, 10.0], 1.0, 0.0, &[]);
        assert_eq!(nav.poly_count(), 100);

        // Straight axis-aligned path.
        let start_axis = Vec3::new(0.5, 0.0, 0.5);
        let goal_axis = Vec3::new(9.5, 0.0, 0.5);
        let path_axis = nav.find_path(start_axis, goal_axis).expect("axis path");
        assert_eq!(path_axis, vec![start_axis, goal_axis]);

        // 45-degree diagonal path.
        let start_diag = Vec3::new(0.5, 0.0, 0.5);
        let goal_diag = Vec3::new(9.5, 0.0, 9.5);
        let path_diag = nav.find_path(start_diag, goal_diag).expect("diag path");
        assert_eq!(path_diag, vec![start_diag, goal_diag]);

        // Arbitrary off-axis diagonal path.
        let start_any = Vec3::new(0.4, 0.0, 1.3);
        let goal_any = Vec3::new(8.7, 0.0, 6.2);
        let path_any = nav
            .find_path(start_any, goal_any)
            .expect("arbitrary diag path");
        assert_eq!(path_any, vec![start_any, goal_any]);
    }

    #[test]
    fn single_poly_direct_path_returns_start_and_goal() {
        let nav = NavMesh::from_grid([0.0, 0.0], [4.0, 4.0], 2.0, 1.5, &[]);
        let start = Vec3::new(0.3, 1.5, 0.4);
        let goal = Vec3::new(1.7, 1.5, 1.6);
        let path = nav.find_path(start, goal).expect("single poly path");
        assert_eq!(path, vec![start, goal]);
    }

    #[test]
    fn wall_and_l_shaped_obstacle_detour_avoids_all_intersections() {
        // L-shaped wall blocking direct route from (1.5, 5.5) to (8.5, 5.5).
        let vertical_wall = NavObstacle::new(Vec3::new(4.0, -1.0, 2.0), Vec3::new(5.0, 2.0, 8.0));
        let horizontal_wing = NavObstacle::new(Vec3::new(5.0, -1.0, 7.0), Vec3::new(8.0, 2.0, 8.0));
        let obstacles = [vertical_wall, horizontal_wing];

        let nav = NavMesh::from_grid([0.0, 0.0], [10.0, 10.0], 1.0, 0.0, &obstacles);
        let start = Vec3::new(1.5, 0.0, 5.5);
        let goal = Vec3::new(7.5, 0.0, 5.5);

        let path = nav.find_path(start, goal).expect("detour path");
        assert!(
            path.len() >= 3 && path.len() <= 5,
            "expected minimal corner waypoints around L-wall, got {} waypoints: {path:?}",
            path.len()
        );
        assert_eq!(path[0], start);
        assert_eq!(*path.last().unwrap(), goal);

        // Verify ZERO segment intersections with either obstacle volume.
        for seg in path.windows(2) {
            for obs in &obstacles {
                assert!(
                    !segment_intersects_obstacle_interior_xz(seg[0], seg[1], obs),
                    "path segment {:?} -> {:?} intersected obstacle {:?}",
                    seg[0],
                    seg[1],
                    obs
                );
            }
        }
    }

    #[test]
    fn completely_enclosed_obstacle_room_returns_none() {
        // Four walls enclosing the center region [3..7] x [3..7].
        let obstacles = [
            NavObstacle::new(Vec3::new(2.0, -1.0, 2.0), Vec3::new(8.0, 2.0, 3.0)),
            NavObstacle::new(Vec3::new(2.0, -1.0, 7.0), Vec3::new(8.0, 2.0, 8.0)),
            NavObstacle::new(Vec3::new(2.0, -1.0, 3.0), Vec3::new(3.0, 2.0, 7.0)),
            NavObstacle::new(Vec3::new(7.0, -1.0, 3.0), Vec3::new(8.0, 2.0, 7.0)),
        ];
        let nav = NavMesh::from_grid([0.0, 0.0], [10.0, 10.0], 1.0, 0.0, &obstacles);

        let inside = Vec3::new(5.0, 0.0, 5.0);
        let outside = Vec3::new(0.5, 0.0, 0.5);
        assert!(nav.find_polygon(inside).is_some());
        assert!(nav.find_polygon(outside).is_some());
        assert!(nav.find_path(inside, outside).is_none());

        let mut agent = NavAgent::new(inside, 3.0, 0.4);
        assert!(!agent.set_destination(&nav, outside));
        assert!(agent.has_arrived());
    }

    #[test]
    fn from_terrain_skips_steep_cliff_and_routes_through_flat_valley() {
        // Build a deterministic 16x16 terrain patch [-8..8] x [-8..8] with a steep cliff wall
        // across x in [-1.5..1.5], z in [-8..3.5], leaving a flat valley pass for z > 4.0.
        let res = 33_u32;
        let size = 16.0_f32;
        let half = size * 0.5;
        let mut heights = Vec::with_capacity((res * res) as usize);
        for iz in 0..res {
            let z = -half + (iz as f32 / (res - 1) as f32) * size;
            for ix in 0..res {
                let x = -half + (ix as f32 / (res - 1) as f32) * size;
                let h = if x.abs() <= 1.5 && z <= 3.5 {
                    8.0
                } else {
                    0.2 * (x * 0.1).sin()
                };
                heights.push(h);
            }
        }

        let terrain = Terrain {
            size,
            resolution: res,
            heights: Some(heights),
            ..Terrain::default()
        };

        let max_slope = 0.25;
        let nav = NavMesh::from_terrain(&terrain, 1.0, max_slope, &[]);
        assert!(nav.poly_count() > 0);

        // Every accepted polygon center must satisfy `1.0 - normal.y <= max_slope`.
        for poly in nav.polygons() {
            let n = terrain.normal_at(poly.center.x, poly.center.z);
            assert!(
                1.0 - n.y <= max_slope + 1e-5,
                "accepted steep cell at {:?} with slope {}",
                poly.center,
                1.0 - n.y
            );
        }

        // Route from west flatland (-5.5, -2.5) to east flatland (5.5, -2.5):
        // must go around the cliff through the flat valley at z > 3.5!
        let start = Vec3::new(-5.5, terrain.height_at(-5.5, -2.5), -2.5);
        let goal = Vec3::new(5.5, terrain.height_at(5.5, -2.5), -2.5);
        let path = nav
            .find_path(start, goal)
            .expect("valley path around cliff");

        assert!(
            path.len() >= 3,
            "path must detour around steep cliff, got {path:?}"
        );
        let max_z = path.iter().map(|p| p.z).fold(f32::NEG_INFINITY, f32::max);
        assert!(
            max_z > 3.0,
            "expected detour through southern valley (z > 3.0), got max_z = {max_z} in {path:?}"
        );
    }

    #[test]
    fn from_polygons_auto_links_shared_edges_and_paths_across_custom_quads() {
        // Three custom convex quads forming a bent corridor (including mixed winding).
        let q0 = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 2.0),
            Vec3::new(2.0, 0.0, 2.0),
            Vec3::new(2.0, 0.0, 0.0),
        ];
        // Intentionally CW winding on middle quad to verify winding-agnostic edge linking.
        let q1 = vec![
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(4.0, 0.5, 0.0),
            Vec3::new(4.0, 0.5, 2.0),
            Vec3::new(2.0, 0.0, 2.0),
        ];
        let q2 = vec![
            Vec3::new(4.0, 0.5, 0.0),
            Vec3::new(4.0, 0.5, 2.0),
            Vec3::new(6.0, 0.5, 4.0),
            Vec3::new(6.0, 0.5, 2.0),
        ];

        let nav = NavMesh::from_polygons(vec![q0, q1, q2]);
        assert_eq!(nav.poly_count(), 3);
        assert_eq!(nav.polygons()[0].portals.len(), 1);
        assert_eq!(nav.polygons()[1].portals.len(), 2);
        assert_eq!(nav.polygons()[2].portals.len(), 1);

        let poly_path = nav.find_poly_path(0, 2).expect("poly path 0 -> 2");
        assert_eq!(poly_path, vec![0, 1, 2]);

        let start = Vec3::new(0.5, 0.0, 1.0);
        let goal = Vec3::new(5.5, 0.5, 3.0);
        let path = nav.find_path(start, goal).expect("custom polygon path");
        assert_eq!(path[0], start);
        assert_eq!(*path.last().unwrap(), goal);
        assert!(path.len() >= 2 && path.len() <= 4);
    }

    #[test]
    fn crowd_sim_head_on_agents_sidestep_without_deadlock_and_keep_clearance() {
        let nav = NavMesh::from_grid([-8.0, -8.0], [8.0, 8.0], 1.0, 0.0, &[]);

        let start_a = Vec3::new(-5.0, 0.0, 0.0);
        let start_b = Vec3::new(5.0, 0.0, 0.0);
        let clearance = 0.5;
        let combined_clearance = clearance * 2.0;

        let mut agent_a = NavAgent::new(start_a, 3.0, clearance);
        let mut agent_b = NavAgent::new(start_b, 3.0, clearance);
        assert!(agent_a.set_destination(&nav, start_b));
        assert!(agent_b.set_destination(&nav, start_a));

        let mut crowd = CrowdSim::new();
        let idx_a = crowd.add_agent(agent_a);
        let idx_b = crowd.add_agent(agent_b);

        let dt = 1.0 / 60.0;
        let mut min_dist = f32::INFINITY;
        let mut max_lateral_a = 0.0_f32;
        let mut max_lateral_b = 0.0_f32;

        for _ in 0..600 {
            crowd.step(&nav, dt);
            let pos_a = crowd.agents[idx_a].position;
            let pos_b = crowd.agents[idx_b].position;
            let d = dist_xz(pos_a, pos_b);
            min_dist = min_dist.min(d);
            max_lateral_a = max_lateral_a.max(pos_a.z.abs());
            max_lateral_b = max_lateral_b.max(pos_b.z.abs());

            if crowd.agents[idx_a].has_arrived() && crowd.agents[idx_b].has_arrived() {
                break;
            }
        }

        assert!(
            crowd.agents[idx_a].has_arrived(),
            "agent A did not arrive (pos={:?}, rem={})",
            crowd.agents[idx_a].position,
            crowd.agents[idx_a].remaining_distance()
        );
        assert!(
            crowd.agents[idx_b].has_arrived(),
            "agent B did not arrive (pos={:?}, rem={})",
            crowd.agents[idx_b].position,
            crowd.agents[idx_b].remaining_distance()
        );
        assert!(
            min_dist > combined_clearance * 0.6,
            "agents came too close: min_dist={min_dist}, threshold={}",
            combined_clearance * 0.6
        );
        assert!(
            max_lateral_a > 0.2 && max_lateral_b > 0.2,
            "expected symmetric lateral sidestep: lat_a={max_lateral_a}, lat_b={max_lateral_b}"
        );
        assert_eq!(crowd.agents[idx_a].remaining_distance(), 0.0);
        assert_eq!(crowd.agents[idx_b].remaining_distance(), 0.0);
    }

    #[test]
    fn crowd_sim_snaps_agent_height_to_sloped_navmesh() {
        // Two sloped quads climbing from y=0 at x=0 to y=2 at x=4.
        let q0 = vec![
            Vec3::new(0.0, 0.0, -2.0),
            Vec3::new(0.0, 0.0, 2.0),
            Vec3::new(2.0, 1.0, 2.0),
            Vec3::new(2.0, 1.0, -2.0),
        ];
        let q1 = vec![
            Vec3::new(2.0, 1.0, -2.0),
            Vec3::new(2.0, 1.0, 2.0),
            Vec3::new(4.0, 2.0, 2.0),
            Vec3::new(4.0, 2.0, -2.0),
        ];
        let nav = NavMesh::from_polygons(vec![q0, q1]);

        let mut agent = NavAgent::new(Vec3::new(0.5, 0.0, 0.0), 2.5, 0.3);
        assert!(agent.set_destination(&nav, Vec3::new(3.5, 1.75, 0.0)));

        let mut crowd = CrowdSim::new();
        crowd.add_agent(agent);

        for _ in 0..240 {
            crowd.step(&nav, 1.0 / 60.0);
            if crowd.agents[0].has_arrived() {
                break;
            }
        }

        assert!(crowd.agents[0].has_arrived());
        let expected_y = crowd.agents[0].position.x * 0.5;
        assert!(
            (crowd.agents[0].position.y - expected_y).abs() < 0.1,
            "expected agent Y near {expected_y}, got {}",
            crowd.agents[0].position.y
        );
    }

    #[test]
    fn find_polygon_snap_and_empty_navmesh_edge_cases() {
        let empty = NavMesh::default();
        assert_eq!(empty.poly_count(), 0);
        assert!(empty.find_polygon(Vec3::ZERO).is_none());
        assert!(empty.find_nearest_polygon(Vec3::ZERO).is_none());
        assert!(empty.find_path(Vec3::ZERO, Vec3::X).is_none());

        let nav = NavMesh::from_grid([0.0, 0.0], [4.0, 4.0], 1.0, 0.0, &[]);
        // Slightly outside mesh snaps cleanly via `find_polygon`.
        assert!(nav.find_polygon(Vec3::new(-0.15, 0.0, 1.5)).is_some());
        // Far outside mesh returns `None` from `find_polygon`, `Some` from `find_nearest_polygon`.
        assert!(nav.find_polygon(Vec3::new(-10.0, 0.0, 1.5)).is_none());
        assert!(nav
            .find_nearest_polygon(Vec3::new(-10.0, 0.0, 1.5))
            .is_some());
    }

    #[test]
    fn raw_funnel_collapses_straight_portals_and_hugs_corner() {
        // Straight corridor of 4 portals along +X: SSFA alone must collapse to [start, goal].
        let start = Vec3::new(0.2, 0.0, 0.4);
        let goal = Vec3::new(4.8, 0.0, 0.6);
        let straight_portals = [
            (start, start),
            (Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 1.0)),
            (Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 1.0)),
            (Vec3::new(3.0, 0.0, 0.0), Vec3::new(3.0, 0.0, 1.0)),
            (Vec3::new(4.0, 0.0, 0.0), Vec3::new(4.0, 0.0, 1.0)),
            (goal, goal),
        ];
        assert_eq!(funnel_string_pull(&straight_portals), vec![start, goal]);

        // 90-degree bent corridor turning right around corner (2.0, 0.0, 1.0).
        let corner_start = Vec3::new(0.5, 0.0, 0.5);
        let corner_goal = Vec3::new(2.5, 0.0, 3.5);
        let corner_portals = [
            (corner_start, corner_start),
            (Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 1.0)),
            (Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 1.0)),
            (Vec3::new(3.0, 0.0, 1.0), Vec3::new(2.0, 0.0, 1.0)),
            (Vec3::new(3.0, 0.0, 2.0), Vec3::new(2.0, 0.0, 2.0)),
            (corner_goal, corner_goal),
        ];
        assert_eq!(
            funnel_string_pull(&corner_portals),
            vec![corner_start, Vec3::new(2.0, 0.0, 1.0), corner_goal]
        );
    }

    #[test]
    fn snapped_off_mesh_goal_projects_onto_edge_and_arrives() {
        // 10x10 grid with 1.0 cells and obstacle over x 5..6, z 4..6.
        let obstacle = NavObstacle::new(Vec3::new(5.0, -1.0, 4.0), Vec3::new(6.0, 2.0, 6.0));
        let nav = NavMesh::from_grid([0.0, 0.0], [10.0, 10.0], 1.0, 0.0, &[obstacle]);

        let mut agent = NavAgent::new(Vec3::new(2.5, 0.0, 5.0), 3.0, 0.35);
        assert!(agent.set_destination(&nav, Vec3::new(5.3, 0.0, 5.0)));

        let final_wp = *agent.path.last().expect("path must have a goal waypoint");
        assert!(
            (final_wp.x - 5.0).abs() < 1e-4 && (final_wp.z - 5.0).abs() < 1e-4,
            "expected snapped goal on walkable mesh edge (5.0, 0.0, 5.0), got {final_wp:?}"
        );

        let mut crowd = CrowdSim::new();
        crowd.add_agent(agent);

        let dt = 1.0 / 60.0;
        for _ in 0..1200 {
            crowd.step(&nav, dt);
            if crowd.agents[0].has_arrived() {
                break;
            }
        }

        assert!(
            crowd.agents[0].has_arrived(),
            "agent did not arrive at snapped mesh edge (pos={:?}, rem={})",
            crowd.agents[0].position,
            crowd.agents[0].remaining_distance()
        );
        assert!(
            dist_xz(crowd.agents[0].position, Vec3::new(5.0, 0.0, 5.0)) <= 0.35 * 0.5 + 1e-3,
            "expected agent settled at mesh edge (5.0, 0.0, 5.0), got {:?}",
            crowd.agents[0].position
        );
    }

    #[test]
    fn crowd_sim_shared_destination_settles_without_jostling() {
        let nav = NavMesh::from_grid([0.0, 0.0], [20.0, 20.0], 1.0, 0.0, &[]);
        let goal = Vec3::new(10.5, 0.0, 15.5);
        let clearance = 0.35;
        let speed = 3.0;
        let dt = 1.0 / 60.0;

        // Single-agent arrival distance must remain exact (within clearance * 0.5).
        let mut solo_crowd = CrowdSim::new();
        let mut solo = NavAgent::new(Vec3::new(10.5, 0.0, 5.5), speed, clearance);
        assert!(solo.set_destination(&nav, goal));
        solo_crowd.add_agent(solo);
        for _ in 0..1200 {
            solo_crowd.step(&nav, dt);
            if solo_crowd.agents[0].has_arrived() {
                break;
            }
        }
        assert!(solo_crowd.agents[0].has_arrived());
        assert!(
            dist_xz(solo_crowd.agents[0].position, goal) <= clearance * 0.5 + 1e-3,
            "single agent should still arrive within exact clearance * 0.5, got dist={}",
            dist_xz(solo_crowd.agents[0].position, goal)
        );

        // 2-agent symmetric shared-goal case.
        let mut two_crowd = CrowdSim::new();
        for start in [Vec3::new(9.5, 0.0, 5.5), Vec3::new(11.5, 0.0, 5.5)] {
            let mut agent = NavAgent::new(start, speed, clearance);
            assert!(agent.set_destination(&nav, goal));
            two_crowd.add_agent(agent);
        }
        for _ in 0..1200 {
            two_crowd.step(&nav, dt);
            if two_crowd.agents.iter().all(NavAgent::has_arrived) {
                break;
            }
        }
        for (idx, agent) in two_crowd.agents.iter().enumerate() {
            assert!(
                agent.has_arrived(),
                "2-agent case: agent {idx} did not arrive (pos={:?}, rem={})",
                agent.position,
                agent.remaining_distance()
            );
        }

        // 5-agent shared-goal case.
        let mut five_crowd = CrowdSim::new();
        for x in [8.5, 9.5, 10.5, 11.5, 12.5] {
            let mut agent = NavAgent::new(Vec3::new(x, 0.0, 5.5), speed, clearance);
            assert!(agent.set_destination(&nav, goal));
            five_crowd.add_agent(agent);
        }
        for _ in 0..1200 {
            five_crowd.step(&nav, dt);
            if five_crowd.agents.iter().all(NavAgent::has_arrived) {
                break;
            }
        }
        for (idx, agent) in five_crowd.agents.iter().enumerate() {
            assert!(
                agent.has_arrived(),
                "5-agent case: agent {idx} did not arrive (pos={:?}, rem={})",
                agent.position,
                agent.remaining_distance()
            );
        }

        // Verify settled agents stop jostling on subsequent ticks.
        let settled_positions: Vec<Vec3> = five_crowd.agents.iter().map(|a| a.position).collect();
        for _ in 0..60 {
            five_crowd.step(&nav, dt);
        }
        for (idx, (before, agent)) in settled_positions
            .iter()
            .zip(five_crowd.agents.iter())
            .enumerate()
        {
            assert!(
                dist_xz(*before, agent.position) < 0.05,
                "5-agent case: settled agent {idx} kept jostling from {before:?} to {:?}",
                agent.position
            );
        }
    }

    #[test]
    fn wide_agent_navigates_around_l_wall_without_skipping_corners() {
        let vertical_wall = NavObstacle::new(Vec3::new(4.0, -1.0, 2.0), Vec3::new(5.0, 2.0, 8.0));
        let horizontal_wing = NavObstacle::new(Vec3::new(5.0, -1.0, 7.0), Vec3::new(8.0, 2.0, 8.0));
        let obstacles = [vertical_wall, horizontal_wing];
        let nav = NavMesh::from_grid([0.0, 0.0], [10.0, 10.0], 1.0, 0.0, &obstacles);

        let start = Vec3::new(1.5, 0.0, 5.5);
        let goal = Vec3::new(7.5, 0.0, 5.5);
        let mut agent = NavAgent::new(start, 3.0, 1.0);
        assert!(agent.set_destination(&nav, goal));

        let mut crowd = CrowdSim::new();
        crowd.add_agent(agent);

        let dt = 1.0 / 60.0;
        for _ in 0..3600 {
            crowd.step(&nav, dt);
            if crowd.agents[0].has_arrived() {
                break;
            }
        }

        assert!(
            crowd.agents[0].has_arrived(),
            "wide agent got stuck against wall (pos={:?}, wp={}/{}, rem={})",
            crowd.agents[0].position,
            crowd.agents[0].waypoint,
            crowd.agents[0].path.len(),
            crowd.agents[0].remaining_distance()
        );
        assert!(
            dist_xz(crowd.agents[0].position, goal) <= 1.0 * 0.5 + 1e-3,
            "expected wide agent at goal {goal:?}, got {:?}",
            crowd.agents[0].position
        );
    }

    #[test]
    fn from_grid_and_terrain_respect_agent_height_for_raised_and_overhead_obstacles() {
        // 2m tall wall whose base rests slightly above the y=0 plane must carve out cells.
        let raised_wall = NavObstacle::new(Vec3::new(4.0, 0.01, 2.0), Vec3::new(5.0, 2.01, 8.0));
        let nav_wall = NavMesh::from_grid([0.0, 0.0], [10.0, 10.0], 1.0, 0.0, &[raised_wall]);
        assert!(
            nav_wall.poly_count() < 100,
            "expected raised wall at y=0.01..2.01 to carve obstacle cells, got {}",
            nav_wall.poly_count()
        );
        assert_eq!(nav_wall.poly_count(), 94);

        // Overhead lintel starting at y=3.0 (above standing clearance) must NOT block ground cells.
        let overhead_lintel = NavObstacle::new(Vec3::new(4.0, 3.0, 2.0), Vec3::new(5.0, 4.0, 8.0));
        let nav_lintel = NavMesh::from_grid([0.0, 0.0], [10.0, 10.0], 1.0, 0.0, &[overhead_lintel]);
        assert_eq!(
            nav_lintel.poly_count(),
            100,
            "overhead lintel at y=3.0..4.0 must not block ground cells"
        );

        // Verify matching vertical-span behavior in NavMesh::from_terrain.
        let flat_terrain = Terrain {
            size: 10.0,
            resolution: 11,
            heights: Some(vec![0.0; 121]),
            ..Terrain::default()
        };
        let terrain_wall = NavObstacle::new(Vec3::new(-1.0, 0.01, -2.0), Vec3::new(1.0, 2.01, 2.0));
        let nav_t_wall = NavMesh::from_terrain(&flat_terrain, 1.0, 0.25, &[terrain_wall]);
        assert!(
            nav_t_wall.poly_count() < 100,
            "expected raised terrain wall at y=0.01..2.01 to carve cells, got {}",
            nav_t_wall.poly_count()
        );

        let terrain_lintel = NavObstacle::new(Vec3::new(-1.0, 3.0, -2.0), Vec3::new(1.0, 4.0, 2.0));
        let nav_t_lintel = NavMesh::from_terrain(&flat_terrain, 1.0, 0.25, &[terrain_lintel]);
        assert_eq!(
            nav_t_lintel.poly_count(),
            100,
            "overhead terrain lintel at y=3.0..4.0 must not block ground cells"
        );
    }

    #[test]
    fn from_terrain_rejects_off_center_cliff_and_narrow_wall_in_coarse_cell() {
        // 16m terrain with resolution 33 gives 0.5m spacing. With 4m nav cells
        // ([-8..-4], [-4..0], [0..4], [4..8]), the cell [0..4] has center at x=2.0,
        // placing an 8m cliff at x=3.5 exactly 1.5m from the cell center.
        let res = 33_u32;
        let size = 16.0_f32;
        let half = size * 0.5;
        let mut cliff_heights = Vec::with_capacity((res * res) as usize);
        let mut ridge_heights = Vec::with_capacity((res * res) as usize);
        for _iz in 0..res {
            for ix in 0..res {
                let x = -half + (ix as f32 / (res - 1) as f32) * size;
                cliff_heights.push(if x >= 3.5 { 8.0 } else { 0.0 });
                ridge_heights.push(if (x - 3.5).abs() < 0.1 { 8.0 } else { 0.0 });
            }
        }

        let cliff_terrain = Terrain {
            size,
            resolution: res,
            heights: Some(cliff_heights),
            ..Terrain::default()
        };
        let nav_cliff = NavMesh::from_terrain(&cliff_terrain, 4.0, 0.25, &[]);
        assert!(
            nav_cliff
                .polygons()
                .iter()
                .all(|p| !(p.center.x > 0.0 && p.center.x < 4.0)),
            "cliff cells in x=[0..4] must be rejected even though center x=2.0 is flat"
        );
        assert!(
            nav_cliff
                .find_path(Vec3::new(-2.0, 0.0, 0.0), Vec3::new(6.0, 8.0, 0.0))
                .is_none(),
            "agents must not be able to path up the rejected 8m cliff"
        );

        // Narrow 0.5m wall at x=3.5 where all 4 corners and center of [0..4] remain at y=0.
        let ridge_terrain = Terrain {
            size,
            resolution: res,
            heights: Some(ridge_heights),
            ..Terrain::default()
        };
        let nav_ridge = NavMesh::from_terrain(&ridge_terrain, 4.0, 0.25, &[]);
        assert!(
            nav_ridge
                .polygons()
                .iter()
                .all(|p| !(p.center.x > 0.0 && p.center.x < 4.0)),
            "narrow 8m wall inside x=[0..4] must be rejected by terrain-resolution subsampling"
        );
        assert!(
            nav_ridge
                .find_path(Vec3::new(-2.0, 0.0, 0.0), Vec3::new(6.0, 0.0, 0.0))
                .is_none(),
            "agents must not be able to path through the narrow 8m wall"
        );
    }
}

#[cfg(test)]
mod grid_tests {
    use super::*;

    fn compare(mesh: &NavMesh, at: Vec3) {
        for eps in [1e-5, 1e-4] {
            let full: Vec<_> = mesh
                .polygons
                .iter()
                .enumerate()
                .filter(|(_, p)| point_in_poly_xz(at, &p.vertices, eps))
                .map(|(i, _)| i)
                .collect();
            let mut found = Vec::new();
            mesh.containing(at, eps, |i, _| found.push(i));
            assert_eq!(found, full, "{at:?} at {eps}");
        }
    }

    #[test]
    fn grid_matches_scan_in_holes_corners_and_thin_last_cells() {
        let blocker = NavObstacle::new(Vec3::new(-0.3, -1., -0.3), Vec3::new(0.3, 1., 0.3));
        let nav = NavMesh::from_grid([-1.; 2], [1.0002, 1.001], 0.125, 0., &[blocker]);
        let encoded = serde_json::to_string(&nav).unwrap();
        let copy: NavMesh = serde_json::from_str(&encoded).unwrap();
        for i in -10..=10 {
            for j in -10..=10 {
                for d in [0., 0.00001, -0.0001, 0.00025, 0.01] {
                    compare(
                        &nav,
                        Vec3::new(i as f32 * 0.125 + d, 0., j as f32 * 0.125 - d),
                    );
                }
            }
        }
        assert!(nav.grid.get().unwrap().is_some());
        assert_eq!(nav, copy);
        assert_eq!(encoded, serde_json::to_string(&nav).unwrap());
        compare(&copy, Vec3::new(1., 0., 1.));
        assert!(copy.grid.get().unwrap().is_some());
    }

    #[test]
    fn overlapping_floors_keep_vertical_selection_and_ties() {
        let mut nav = NavMesh::from_grid([0.; 2], [8.; 2], 1., 0., &[]);
        let other = NavMesh::from_grid([0.; 2], [8.; 2], 1., 2., &[]);
        nav.polygons.extend(other.polygons);
        compare(&nav, Vec3::ONE);
        assert!(nav.grid.get().unwrap().is_none());
        assert_eq!(nav.find_polygon(Vec3::ONE), Some(0));
        assert_eq!(nav.find_polygon(Vec3::new(1., 1.8, 1.)), Some(64));
    }
}
