//! Catmull-Clark subdivision surfaces and 3D mesh sculpting brush engine with GLB export.

use std::collections::{BTreeMap, BinaryHeap, HashMap, VecDeque};
use std::f32::consts::{PI, TAU};
use std::fmt;
use std::sync::RwLock;

use glam::Vec3;
use rndr_core::Color;
use serde_json::{json, Map, Value};

use crate::Look;

/// Maximum number of sparse undo/redo entries retained in history.
const MAX_UNDO_HISTORY: usize = 32;

/// Maximum polygon faces stored in a single [`SculptBvh`] leaf node.
const MAX_LEAF_FACES: usize = 4;

/// Small geometric padding applied during ray-AABB slab tests so grazing rays on flat
/// faces never suffer floating-point false misses.
const BVH_RAY_EPS: f32 = 1e-5;

/// glTF 2.0 binary container constants.
const GLB_MAGIC: u32 = 0x4654_6C67; // "glTF"
const GLB_VERSION: u32 = 2;
const CHUNK_JSON: u32 = 0x4E4F_534A; // "JSON"
const CHUNK_BIN: u32 = 0x004E_4942; // "BIN\0"

/// glTF 2.0 WebGL / accessor enum constants.
const TARGET_ARRAY_BUFFER: u32 = 34962;
const TARGET_ELEMENT_ARRAY_BUFFER: u32 = 34963;
const COMPONENT_UNSIGNED_INT: u32 = 5125;
const COMPONENT_FLOAT: u32 = 5126;
const MODE_TRIANGLES: u32 = 4;

/// A single vertex on a [`SculptMesh`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SculptVertex {
    /// 3D world-space position.
    pub position: Vec3,
    /// Unit area-weighted smooth surface normal.
    pub normal: Vec3,
    /// Texture coordinates in normalized UV space.
    pub uv: [f32; 2],
    /// Sculpt freeze mask in `0.0..=1.0` (`0.0` = fully free, `1.0` = completely frozen).
    pub mask: f32,
}

/// Result of intersecting a ray with a [`SculptMesh`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SculptHit {
    /// World-space intersection point on the mesh surface.
    pub position: Vec3,
    /// Interpolated unit surface normal at the hit point.
    pub normal: Vec3,
    /// Index of the intersected polygon face in [`SculptMesh::faces`].
    pub face: usize,
    /// Positive Euclidean distance from ray origin to the hit point.
    pub distance: f32,
}

/// Sculpting deformation mode used by [`SculptBrush`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SculptBrushKind {
    /// Displaces vertices along the hit surface normal (or inward when inverted).
    Draw,
    /// Builds organic clay by projecting vertices toward an elevated offset plane.
    Clay,
    /// Expands or contracts vertices along each vertex's own smooth normal.
    Inflate,
    /// Applies Laplacian smoothing toward each vertex's 1-ring neighbor average.
    Smooth,
    /// Pulls vertices laterally toward the brush center along the surface tangent plane.
    Pinch,
    /// Projects vertices onto the tangent plane defined by the brush center and normal.
    Flatten,
    /// Translates vertices along the pointer drag delta weighted by brush falloff.
    Grab,
    /// Pinches vertices toward the brush center while indenting inward for crisp folds.
    Crease,
}

/// Parameters controlling a 3D sculpting brush stamp on a [`SculptMesh`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SculptBrush {
    /// Sculpting brush behavior.
    pub kind: SculptBrushKind,
    /// Spatial influence distance from the brush center in world units.
    pub extent: f32,
    /// Intensity multiplier for each brush application (typically `0.0..=1.0`).
    pub strength: f32,
    /// Falloff curve sharpness (`1.0` = smooth quartic, larger = tighter core).
    pub falloff: f32,
    /// Reverses the directional effect of the brush.
    pub invert: bool,
    /// Mirrors every brush stamp across the `X = 0` plane.
    pub symmetry_x: bool,
}

impl Default for SculptBrush {
    fn default() -> Self {
        Self {
            kind: SculptBrushKind::Draw,
            extent: 0.5,
            strength: 0.35,
            falloff: 1.0,
            invert: false,
            symmetry_x: false,
        }
    }
}

/// Per-vertex before/after record stored inside a [`SparseUndoDelta`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VertexDelta {
    /// Index of the modified vertex in [`SculptMesh::vertices`].
    pub index: u32,
    /// Position (or layer displacement when editing a [`SculptLayer`]) before the edit.
    pub before_position: Vec3,
    /// Position (or layer displacement when editing a [`SculptLayer`]) after the edit.
    pub after_position: Vec3,
    /// Sculpt freeze mask before the edit.
    pub before_mask: f32,
    /// Sculpt freeze mask after the edit.
    pub after_mask: f32,
}

/// Sparse undo/redo delta storing only the vertices touched by a brush dab or coalesced stroke.
#[derive(Clone, Debug, PartialEq)]
pub struct SparseUndoDelta {
    /// Per-vertex before/after records sorted by vertex index.
    pub deltas: Vec<VertexDelta>,
    /// Target [`SculptLayer`] index if this delta modified a displacement layer instead of the base mesh.
    pub layer: Option<usize>,
}

impl SparseUndoDelta {
    /// Returns the number of unique vertices captured by this delta.
    pub fn len(&self) -> usize {
        self.deltas.len()
    }

    /// Returns `true` if no vertices were modified in this delta.
    pub fn is_empty(&self) -> bool {
        self.deltas.is_empty()
    }

    /// Returns the heap byte footprint of this sparse delta's vertex records.
    pub fn memory_bytes(&self) -> usize {
        self.deltas.capacity() * std::mem::size_of::<VertexDelta>()
    }
}

/// 2D normalized `[0.0, 1.0]` grayscale stamp grid used to spatially modulate sculpting brushes.
#[derive(Clone, Debug, PartialEq)]
pub struct BrushAlpha {
    /// Horizontal sample resolution of the stamp grid.
    pub width: u32,
    /// Vertical sample resolution of the stamp grid.
    pub height: u32,
    /// Row-major normalized `[0.0, 1.0]` stamp weights (`width * height` entries).
    pub samples: Vec<f32>,
}

impl BrushAlpha {
    /// Creates a brush alpha from an explicit row-major sample grid, clamping values to `0.0..=1.0`.
    pub fn from_grid(width: u32, height: u32, samples: Vec<f32>) -> Self {
        if width == 0 || height == 0 {
            return Self {
                width: 0,
                height: 0,
                samples: Vec::new(),
            };
        }
        let expected = (width as usize).saturating_mul(height as usize);
        let mut clean = Vec::with_capacity(expected);
        for val in samples.into_iter().take(expected) {
            clean.push(if val.is_finite() {
                val.clamp(0.0, 1.0)
            } else {
                0.0
            });
        }
        clean.resize(expected, 0.0);
        Self {
            width,
            height,
            samples: clean,
        }
    }

    /// Creates a smooth circular dome alpha peaking at `1.0` in the center and fading to `0.0` at the edge.
    pub fn radial_soft(size: u32) -> Self {
        let n = size.max(2);
        let denom = (n - 1) as f32;
        let mut samples = Vec::with_capacity((n as usize) * (n as usize));
        for iy in 0..n {
            let ny = (iy as f32 / denom) * 2.0 - 1.0;
            for ix in 0..n {
                let nx = (ix as f32 / denom) * 2.0 - 1.0;
                let r_sq = (nx * nx + ny * ny).min(1.0);
                let val = (1.0 - r_sq) * (1.0 - r_sq);
                samples.push(val.clamp(0.0, 1.0));
            }
        }
        Self {
            width: n,
            height: n,
            samples,
        }
    }

    /// Creates an organic overlapping creature/reptile scale stamp enclosed in a soft circular mask.
    pub fn scales(size: u32) -> Self {
        let n = size.max(4);
        let denom = (n - 1) as f32;
        let mut samples = Vec::with_capacity((n as usize) * (n as usize));
        let cols = 4.0_f32;
        let rows = 4.0_f32;

        for iy in 0..n {
            let ny = (iy as f32 / denom) * 2.0 - 1.0;
            let v = iy as f32 / denom;
            for ix in 0..n {
                let nx = (ix as f32 / denom) * 2.0 - 1.0;
                let u = ix as f32 / denom;
                let r_sq = nx * nx + ny * ny;
                if r_sq >= 1.0 {
                    samples.push(0.0);
                    continue;
                }
                let env = (1.0 - r_sq) * (1.0 - r_sq);

                // Evaluate two staggered overlapping scale lattices so scales shingle cleanly.
                let mut peak = 0.0_f32;
                for pass in 0..2 {
                    let y_shift = if pass == 0 { 0.0 } else { 0.5 };
                    let gy = v * rows + y_shift;
                    let row_idx = gy.floor() as i32;
                    let stagger = if row_idx % 2 == 0 { 0.0 } else { 0.5 };
                    let gx = u * cols + stagger;

                    let lx = gx.fract() - 0.5;
                    let ly = gy.fract() - 0.5;
                    // Shield-like oval lobe with crisp crease along its lower rim.
                    let dist = (lx * lx * 4.4 + (ly + 0.12) * (ly + 0.12) * 3.6).sqrt();
                    let lobe = (1.0 - dist).clamp(0.0, 1.0);
                    let shaped = lobe.powf(0.65) * (0.35 + 0.65 * (0.5 - ly).clamp(0.0, 1.0));
                    peak = peak.max(shaped);
                }

                samples.push((peak * env).clamp(0.0, 1.0));
            }
        }

        Self {
            width: n,
            height: n,
            samples,
        }
    }

    /// Creates a hard-surface mechanical ring stamp accented with eight evenly spaced rivet bosses.
    pub fn rivet_ring(size: u32) -> Self {
        let n = size.max(4);
        let denom = (n - 1) as f32;
        let mut samples = Vec::with_capacity((n as usize) * (n as usize));
        let ring_center = 0.62_f32;
        let ring_half_width = 0.15_f32;
        let rivet_extent = 0.12_f32;
        let rivet_count = 8usize;

        for iy in 0..n {
            let ny = (iy as f32 / denom) * 2.0 - 1.0;
            for ix in 0..n {
                let nx = (ix as f32 / denom) * 2.0 - 1.0;
                let dist = (nx * nx + ny * ny).sqrt();
                if dist >= 1.0 {
                    samples.push(0.0);
                    continue;
                }

                let ring_t = ((dist - ring_center).abs() / ring_half_width).min(1.0);
                let ring = (1.0 - ring_t * ring_t).powi(2) * 0.55;

                let mut rivet = 0.0_f32;
                for k in 0..rivet_count {
                    let angle = (k as f32) * TAU / (rivet_count as f32);
                    let rx = angle.cos() * ring_center;
                    let ry = angle.sin() * ring_center;
                    let rd = ((nx - rx).powi(2) + (ny - ry).powi(2)).sqrt();
                    if rd < rivet_extent {
                        let rt = rd / rivet_extent;
                        let boss = (1.0 - rt * rt).powi(2);
                        rivet = rivet.max(boss);
                    }
                }

                let outer_fade = ((1.0 - dist) / 0.08).clamp(0.0, 1.0);
                samples.push((ring.max(rivet) * outer_fade).clamp(0.0, 1.0));
            }
        }

        Self {
            width: n,
            height: n,
            samples,
        }
    }

    /// Bilinearly samples the alpha grid at normalized `(u, v)`, returning `0.0` outside `[0.0, 1.0]`.
    pub fn sample_uv(&self, u: f32, v: f32) -> f32 {
        if self.width == 0
            || self.height == 0
            || self.samples.is_empty()
            || !u.is_finite()
            || !v.is_finite()
            || !(0.0..=1.0).contains(&u)
            || !(0.0..=1.0).contains(&v)
        {
            return 0.0;
        }
        let w = self.width as usize;
        let h = self.height as usize;
        let fx = u * (w.saturating_sub(1)) as f32;
        let fy = v * (h.saturating_sub(1)) as f32;
        let x0 = (fx.floor() as usize).min(w - 1);
        let y0 = (fy.floor() as usize).min(h - 1);
        let x1 = (x0 + 1).min(w - 1);
        let y1 = (y0 + 1).min(h - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;

        let s00 = self.samples[y0 * w + x0];
        let s10 = self.samples[y0 * w + x1];
        let s01 = self.samples[y1 * w + x0];
        let s11 = self.samples[y1 * w + x1];

        let top = s00 + (s10 - s00) * tx;
        let bot = s01 + (s11 - s01) * tx;
        (top + (bot - top) * ty).clamp(0.0, 1.0)
    }
}

/// Non-destructive sparse sculpt displacement layer evaluated additively over the base mesh.
#[derive(Clone, Debug, PartialEq)]
pub struct SculptLayer {
    /// Human-readable layer name.
    pub name: String,
    /// Whether this layer contributes to the live mesh positions.
    pub visible: bool,
    /// Scalar multiplier applied to this layer's vertex displacements (`1.0` = full recorded height).
    pub strength: f32,
    /// Sparse per-vertex displacement map keyed by vertex index.
    pub displacements: BTreeMap<u32, Vec3>,
}

/// Axis-aligned bounding box used inside [`SculptBvh`].
#[derive(Clone, Copy, Debug, PartialEq)]
struct Aabb {
    min: Vec3,
    max: Vec3,
}

impl Aabb {
    const EMPTY: Self = Self {
        min: Vec3::splat(f32::INFINITY),
        max: Vec3::splat(f32::NEG_INFINITY),
    };

    fn expand_point(&mut self, p: Vec3) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }

    fn union(self, other: Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    fn centroid(self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    fn overlaps(self, min: Vec3, max: Vec3) -> bool {
        self.max.x >= min.x
            && self.min.x <= max.x
            && self.max.y >= min.y
            && self.min.y <= max.y
            && self.max.z >= min.z
            && self.min.z <= max.z
    }

    fn intersects_ray(self, origin: Vec3, dir: Vec3, max_t: f32) -> Option<f32> {
        let mut t_near = 0.0_f32;
        let mut t_far = max_t;

        for axis in 0..3 {
            let o = origin[axis];
            let d = dir[axis];
            let lo = self.min[axis] - BVH_RAY_EPS;
            let hi = self.max[axis] + BVH_RAY_EPS;
            if d.abs() < 1e-12 {
                if o < lo || o > hi {
                    return None;
                }
            } else {
                let inv = 1.0 / d;
                let mut t0 = (lo - o) * inv;
                let mut t1 = (hi - o) * inv;
                if t0 > t1 {
                    std::mem::swap(&mut t0, &mut t1);
                }
                t_near = t_near.max(t0);
                t_far = t_far.min(t1);
                if t_far < t_near {
                    return None;
                }
            }
        }

        if t_far >= 0.0 && t_near <= max_t {
            Some(t_near)
        } else {
            None
        }
    }
}

/// Flat node inside [`SculptBvh`].
#[derive(Clone, Copy, Debug)]
struct BvhNode {
    bounds: Aabb,
    parent: u32,
    left: u32,
    right: u32,
    is_leaf: bool,
}

/// Compact deterministic flat AABB bounding-volume hierarchy over a [`SculptMesh`]'s polygon faces.
///
/// Supports localized bottom-up AABB refitting via [`SculptBvh::refit_dirty_faces`], fast AABB
/// overlap queries for localized brush stamps, and exact Möller-Trumbore ray picking.
#[derive(Clone, Debug)]
pub struct SculptBvh {
    nodes: Vec<BvhNode>,
    face_order: Vec<u32>,
    face_bounds: Vec<Aabb>,
    face_to_leaf: Vec<u32>,
    orphan_vertices: Vec<u32>,
}

impl SculptBvh {
    /// Builds a flat deterministic AABB BVH over all valid polygon faces in `faces`.
    pub fn build(vertices: &[SculptVertex], faces: &[Vec<u32>]) -> Self {
        let mut face_bounds = vec![Aabb::EMPTY; faces.len()];
        let mut face_centroids = vec![Vec3::ZERO; faces.len()];
        let mut face_order = Vec::with_capacity(faces.len());
        let mut used_vertex = vec![false; vertices.len()];

        for (fi, face) in faces.iter().enumerate() {
            if let Some(aabb) = compute_face_aabb(face, vertices) {
                face_bounds[fi] = aabb;
                face_centroids[fi] = aabb.centroid();
                face_order.push(fi as u32);
                for &vi in face {
                    used_vertex[vi as usize] = true;
                }
            }
        }

        let orphan_vertices: Vec<u32> = used_vertex
            .into_iter()
            .enumerate()
            .filter_map(|(i, used)| (!used).then_some(i as u32))
            .collect();

        let mut face_to_leaf = vec![u32::MAX; faces.len()];
        let mut nodes = Vec::with_capacity(face_order.len().saturating_mul(2));

        if !face_order.is_empty() {
            let count = face_order.len();
            build_bvh_node(
                &mut nodes,
                &mut face_order,
                &face_bounds,
                &face_centroids,
                &mut face_to_leaf,
                0,
                count,
                u32::MAX,
            );
        }

        Self {
            nodes,
            face_order,
            face_bounds,
            face_to_leaf,
            orphan_vertices,
        }
    }

    /// Returns the total number of flat BVH nodes (internal + leaf).
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Returns the number of valid polygon faces indexed by this BVH.
    pub fn face_count(&self) -> usize {
        self.face_order.len()
    }

    /// Locally recomputes leaf and ancestor AABBs for only the specified `dirty_faces`.
    pub fn refit_dirty_faces(
        &mut self,
        vertices: &[SculptVertex],
        faces: &[Vec<u32>],
        dirty_faces: &[usize],
    ) {
        if self.nodes.is_empty() || dirty_faces.is_empty() {
            return;
        }

        let mut dirty_leaves = Vec::with_capacity(dirty_faces.len());
        for &fi in dirty_faces {
            if fi >= self.face_to_leaf.len() || fi >= faces.len() {
                continue;
            }
            let leaf = self.face_to_leaf[fi];
            if leaf == u32::MAX {
                continue;
            }
            if let Some(aabb) = compute_face_aabb(&faces[fi], vertices) {
                self.face_bounds[fi] = aabb;
                dirty_leaves.push(leaf);
            }
        }
        if dirty_leaves.is_empty() {
            return;
        }
        dirty_leaves.sort_unstable();
        dirty_leaves.dedup();

        // Pre-order construction guarantees `parent < child`, so popping from a max-heap
        // processes every child before its parent.
        let mut pending_parents: BinaryHeap<u32> = BinaryHeap::with_capacity(dirty_leaves.len());
        for leaf_idx in dirty_leaves {
            let leaf = &mut self.nodes[leaf_idx as usize];
            let start = leaf.left as usize;
            let end = start + leaf.right as usize;
            let mut bounds = Aabb::EMPTY;
            for &fi in &self.face_order[start..end] {
                bounds = bounds.union(self.face_bounds[fi as usize]);
            }
            if leaf.bounds != bounds {
                leaf.bounds = bounds;
                if leaf.parent != u32::MAX {
                    pending_parents.push(leaf.parent);
                }
            }
        }

        let mut last_processed = u32::MAX;
        while let Some(node_idx) = pending_parents.pop() {
            if node_idx == last_processed {
                continue;
            }
            last_processed = node_idx;
            let left_idx = self.nodes[node_idx as usize].left as usize;
            let right_idx = self.nodes[node_idx as usize].right as usize;
            let new_bounds = self.nodes[left_idx]
                .bounds
                .union(self.nodes[right_idx].bounds);
            let node = &mut self.nodes[node_idx as usize];
            if node.bounds != new_bounds {
                node.bounds = new_bounds;
                if node.parent != u32::MAX {
                    pending_parents.push(node.parent);
                }
            }
        }
    }

    /// Appends every candidate face index whose AABB overlaps `[min, max]` into `out_faces`.
    pub fn query_aabb(&self, min: Vec3, max: Vec3, out_faces: &mut Vec<u32>) {
        if self.nodes.is_empty() {
            return;
        }
        if !self.nodes[0].bounds.overlaps(min, max) {
            return;
        }
        let mut stack = Vec::with_capacity(64);
        stack.push(0u32);
        while let Some(node_idx) = stack.pop() {
            let node = &self.nodes[node_idx as usize];
            if node.is_leaf {
                let start = node.left as usize;
                let end = start + node.right as usize;
                for &fi in &self.face_order[start..end] {
                    if self.face_bounds[fi as usize].overlaps(min, max) {
                        out_faces.push(fi);
                    }
                }
            } else {
                let left = node.left;
                let right = node.right;
                if self.nodes[right as usize].bounds.overlaps(min, max) {
                    stack.push(right);
                }
                if self.nodes[left as usize].bounds.overlaps(min, max) {
                    stack.push(left);
                }
            }
        }
    }

    /// Casts a ray against the BVH and intersects candidate polygon faces with Möller-Trumbore.
    pub fn ray_hit(
        &self,
        vertices: &[SculptVertex],
        faces: &[Vec<u32>],
        origin: Vec3,
        direction: Vec3,
    ) -> Option<SculptHit> {
        let dir = direction.normalize_or_zero();
        if dir == Vec3::ZERO || !origin.is_finite() || !dir.is_finite() || self.nodes.is_empty() {
            return None;
        }

        let mut best_t = f32::INFINITY;
        let mut best_face = usize::MAX;
        let mut best_hit: Option<SculptHit> = None;

        let root_t = self.nodes[0].bounds.intersects_ray(origin, dir, best_t)?;

        let mut stack: Vec<(u32, f32)> = Vec::with_capacity(64);
        stack.push((0, root_t));

        while let Some((node_idx, node_t)) = stack.pop() {
            if node_t > best_t {
                continue;
            }
            let node = &self.nodes[node_idx as usize];
            if node.is_leaf {
                let start = node.left as usize;
                let end = start + node.right as usize;
                for &fi in &self.face_order[start..end] {
                    let face_idx = fi as usize;
                    if let Some(hit) = intersect_face_ray(
                        &faces[face_idx],
                        face_idx,
                        vertices,
                        origin,
                        dir,
                        best_t,
                    ) {
                        if hit.distance < best_t || (hit.distance == best_t && face_idx < best_face)
                        {
                            best_t = hit.distance;
                            best_face = face_idx;
                            best_hit = Some(hit);
                        }
                    }
                }
            } else {
                let left = node.left;
                let right = node.right;
                let lt = self.nodes[left as usize]
                    .bounds
                    .intersects_ray(origin, dir, best_t);
                let rt = self.nodes[right as usize]
                    .bounds
                    .intersects_ray(origin, dir, best_t);
                match (lt, rt) {
                    (Some(tl), Some(tr)) => {
                        if tl <= tr {
                            stack.push((right, tr));
                            stack.push((left, tl));
                        } else {
                            stack.push((left, tl));
                            stack.push((right, tr));
                        }
                    }
                    (Some(tl), None) => stack.push((left, tl)),
                    (None, Some(tr)) => stack.push((right, tr)),
                    (None, None) => {}
                }
            }
        }

        best_hit
    }
}

/// Active multi-dab stroke accumulator coalescing vertex edits into one [`SparseUndoDelta`].
#[derive(Clone, Debug)]
struct ActiveStroke {
    layer: Option<usize>,
    deltas: HashMap<u32, VertexDelta>,
}

impl ActiveStroke {
    fn new(layer: Option<usize>) -> Self {
        Self {
            layer,
            deltas: HashMap::new(),
        }
    }

    fn record(&mut self, delta: VertexDelta) {
        self.deltas
            .entry(delta.index)
            .and_modify(|existing| {
                existing.after_position = delta.after_position;
                existing.after_mask = delta.after_mask;
            })
            .or_insert(delta);
    }

    fn into_sparse_delta(self) -> SparseUndoDelta {
        let mut entries: Vec<VertexDelta> = Vec::with_capacity(self.deltas.len());
        entries.extend(self.deltas.into_values());
        entries.sort_unstable_by_key(|d| d.index);
        SparseUndoDelta {
            deltas: entries,
            layer: self.layer,
        }
    }
}

/// Lazily populated spatial acceleration and vertex-face adjacency cache.
#[derive(Clone, Debug, Default)]
struct SpatialCache {
    bvh: Option<SculptBvh>,
    vertex_face_offsets: Vec<u32>,
    vertex_faces: Vec<u32>,
    adjacency_valid: bool,
}

impl SpatialCache {
    fn invalidate_bvh(&mut self) {
        self.bvh = None;
    }

    fn invalidate_all(&mut self) {
        self.bvh = None;
        self.vertex_face_offsets.clear();
        self.vertex_faces.clear();
        self.adjacency_valid = false;
    }

    fn ensure_adjacency(&mut self, vertex_count: usize, faces: &[Vec<u32>]) {
        if self.adjacency_valid && self.vertex_face_offsets.len() == vertex_count + 1 {
            return;
        }
        let mut counts = vec![0u32; vertex_count];
        for face in faces {
            if face.len() < 3 || face.iter().any(|&vi| (vi as usize) >= vertex_count) {
                continue;
            }
            for &vi in face {
                counts[vi as usize] += 1;
            }
        }

        let mut offsets = Vec::with_capacity(vertex_count + 1);
        let mut total = 0u32;
        offsets.push(0);
        for &c in &counts {
            total += c;
            offsets.push(total);
        }

        let mut vertex_faces = vec![0u32; total as usize];
        let mut cursor = offsets[..vertex_count].to_vec();
        for (fi, face) in faces.iter().enumerate() {
            if face.len() < 3 || face.iter().any(|&vi| (vi as usize) >= vertex_count) {
                continue;
            }
            for &vi in face {
                let slot = cursor[vi as usize] as usize;
                vertex_faces[slot] = fi as u32;
                cursor[vi as usize] += 1;
            }
        }

        self.vertex_face_offsets = offsets;
        self.vertex_faces = vertex_faces;
        self.adjacency_valid = true;
    }

    fn incident_faces(&self, vi: usize) -> &[u32] {
        let start = self.vertex_face_offsets[vi] as usize;
        let end = self.vertex_face_offsets[vi + 1] as usize;
        &self.vertex_faces[start..end]
    }
}

/// Interior-mutable wrapper allowing lazy BVH construction on `&self` ray queries while keeping
/// [`SculptMesh`] `Send + Sync + Clone + Debug`.
struct MeshAccel(RwLock<SpatialCache>);

impl Default for MeshAccel {
    fn default() -> Self {
        Self(RwLock::new(SpatialCache::default()))
    }
}

impl Clone for MeshAccel {
    fn clone(&self) -> Self {
        // Rebuilt lazily on demand so mesh clones stay O(1) with respect to acceleration state.
        Self::default()
    }
}

impl fmt::Debug for MeshAccel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MeshAccel").finish_non_exhaustive()
    }
}

/// Editable polygon mesh supporting Catmull-Clark subdivision, BVH-accelerated 3D sculpting
/// brushes, brush alphas, non-destructive displacement layers, sparse undo/redo history,
/// ray picking, and binary glTF 2.0 (`.glb`) export.
#[derive(Clone, Debug)]
pub struct SculptMesh {
    vertices: Vec<SculptVertex>,
    faces: Vec<Vec<u32>>,
    undo_stack: VecDeque<SparseUndoDelta>,
    redo_stack: VecDeque<SparseUndoDelta>,
    active_stroke: Option<ActiveStroke>,
    base_positions: Vec<Vec3>,
    layers: Vec<SculptLayer>,
    active_layer: Option<usize>,
    accel: MeshAccel,
}

impl SculptMesh {
    /// Construct a [`SculptMesh`] directly from explicit vertices and polygon faces.
    ///
    /// Recomputes smooth normals for any vertex whose input normal is near-zero,
    /// builds vertex-face adjacency, and initializes empty sparse undo/layer state.
    pub fn from_parts(vertices: Vec<SculptVertex>, faces: Vec<Vec<u32>>) -> Self {
        let mut mesh = Self {
            vertices,
            faces,
            undo_stack: VecDeque::new(),
            redo_stack: VecDeque::new(),
            active_stroke: None,
            base_positions: Vec::new(),
            layers: Vec::new(),
            active_layer: None,
            accel: MeshAccel::default(),
        };
        {
            let cache = mesh.accel.0.get_mut().unwrap_or_else(|e| e.into_inner());
            cache.ensure_adjacency(mesh.vertices.len(), &mesh.faces);
        }
        let missing_normals: Vec<u32> = mesh
            .vertices
            .iter()
            .enumerate()
            .filter_map(|(i, v)| {
                (!v.normal.is_finite() || v.normal.length_squared() < 1e-8).then_some(i as u32)
            })
            .collect();
        if missing_normals.len() == mesh.vertices.len() && !missing_normals.is_empty() {
            mesh.recompute_normals();
        } else if !missing_normals.is_empty() {
            mesh.recompute_normals_exact_set(&missing_normals);
        }
        mesh
    }

    /// Creates an axis-aligned cube control cage centered at the origin with 8 vertices
    /// and 6 outward counter-clockwise quad faces.
    pub fn cube(size: f32) -> Self {
        let half = size.abs().max(1e-6) * 0.5;
        let coords = [
            Vec3::new(-half, -half, half),  // 0: front-bottom-left
            Vec3::new(half, -half, half),   // 1: front-bottom-right
            Vec3::new(half, half, half),    // 2: front-top-right
            Vec3::new(-half, half, half),   // 3: front-top-left
            Vec3::new(-half, -half, -half), // 4: back-bottom-left
            Vec3::new(half, -half, -half),  // 5: back-bottom-right
            Vec3::new(half, half, -half),   // 6: back-top-right
            Vec3::new(-half, half, -half),  // 7: back-top-left
        ];
        let vertices = coords
            .into_iter()
            .map(|position| SculptVertex {
                position,
                normal: position.normalize_or(Vec3::Y),
                uv: spherical_uv(position),
                mask: 0.0,
            })
            .collect();
        let faces = vec![
            vec![0, 1, 2, 3], // +Z front
            vec![5, 4, 7, 6], // -Z back
            vec![1, 5, 6, 2], // +X right
            vec![4, 0, 3, 7], // -X left
            vec![3, 2, 6, 7], // +Y top
            vec![4, 5, 1, 0], // -Y bottom
        ];
        let mut mesh = Self::from_parts(vertices, faces);
        mesh.recompute_normals();
        mesh
    }

    /// Creates a cube control cage and applies `levels` iterations of Catmull-Clark subdivision.
    pub fn subdivided_cube(size: f32, levels: u32) -> Self {
        let mut mesh = Self::cube(size);
        mesh.subdivide_catmull_clark(levels);
        mesh
    }

    /// Creates an open quad grid lying on the `Y = 0` plane facing `+Y`.
    pub fn plane(size: f32, segments: u32) -> Self {
        let segs = segments.max(1);
        let span = size.abs().max(1e-6);
        let half = span * 0.5;
        let stride = segs + 1;
        let mut vertices = Vec::with_capacity((stride * stride) as usize);

        for iz in 0..=segs {
            let v = iz as f32 / segs as f32;
            let z = -half + v * span;
            for ix in 0..=segs {
                let u = ix as f32 / segs as f32;
                let x = -half + u * span;
                vertices.push(SculptVertex {
                    position: Vec3::new(x, 0.0, z),
                    normal: Vec3::Y,
                    uv: [u, v],
                    mask: 0.0,
                });
            }
        }

        let mut faces = Vec::with_capacity((segs * segs) as usize);
        for iz in 0..segs {
            for ix in 0..segs {
                let v00 = iz * stride + ix;
                let v10 = iz * stride + (ix + 1);
                let v11 = (iz + 1) * stride + (ix + 1);
                let v01 = (iz + 1) * stride + ix;
                // Outward CCW winding facing +Y: (v01 - v00) x (v11 - v00) = +Y.
                faces.push(vec![v00, v01, v11, v10]);
            }
        }

        let mut mesh = Self::from_parts(vertices, faces);
        mesh.recompute_normals();
        mesh
    }

    /// Creates a geodesic triangle sphere by midpoint-subdividing a regular icosahedron.
    pub fn icosphere(extent: f32, subdivisions: u32) -> Self {
        let scale = extent.abs().max(1e-6);
        let phi = (1.0 + 5.0_f32.sqrt()) * 0.5;

        let mut positions: Vec<Vec3> = [
            Vec3::new(-1.0, phi, 0.0),
            Vec3::new(1.0, phi, 0.0),
            Vec3::new(-1.0, -phi, 0.0),
            Vec3::new(1.0, -phi, 0.0),
            Vec3::new(0.0, -1.0, phi),
            Vec3::new(0.0, 1.0, phi),
            Vec3::new(0.0, -1.0, -phi),
            Vec3::new(0.0, 1.0, -phi),
            Vec3::new(phi, 0.0, -1.0),
            Vec3::new(phi, 0.0, 1.0),
            Vec3::new(-phi, 0.0, -1.0),
            Vec3::new(-phi, 0.0, 1.0),
        ]
        .into_iter()
        .map(|p| p.normalize() * scale)
        .collect();

        let mut tris: Vec<[u32; 3]> = vec![
            [0, 11, 5],
            [0, 5, 1],
            [0, 1, 7],
            [0, 7, 10],
            [0, 10, 11],
            [1, 5, 9],
            [5, 11, 4],
            [11, 10, 2],
            [10, 7, 6],
            [7, 1, 8],
            [3, 9, 4],
            [3, 4, 2],
            [3, 2, 6],
            [3, 6, 8],
            [3, 8, 9],
            [4, 9, 5],
            [2, 4, 11],
            [6, 2, 10],
            [8, 6, 7],
            [9, 8, 1],
        ];

        for _ in 0..subdivisions {
            let mut midpoint_cache: HashMap<(u32, u32), u32> = HashMap::new();
            let mut next_tris = Vec::with_capacity(tris.len() * 4);

            let mut get_midpoint = |a: u32, b: u32, verts: &mut Vec<Vec3>| -> u32 {
                let key = edge_key(a, b);
                if let Some(&idx) = midpoint_cache.get(&key) {
                    return idx;
                }
                let mid = (verts[a as usize] + verts[b as usize]).normalize_or(Vec3::Y) * scale;
                let idx = verts.len() as u32;
                verts.push(mid);
                midpoint_cache.insert(key, idx);
                idx
            };

            for [a, b, c] in tris {
                let ab = get_midpoint(a, b, &mut positions);
                let bc = get_midpoint(b, c, &mut positions);
                let ca = get_midpoint(c, a, &mut positions);
                next_tris.push([a, ab, ca]);
                next_tris.push([b, bc, ab]);
                next_tris.push([c, ca, bc]);
                next_tris.push([ab, bc, ca]);
            }
            tris = next_tris;
        }

        let vertices = positions
            .into_iter()
            .map(|position| SculptVertex {
                position,
                normal: position.normalize_or(Vec3::Y),
                uv: spherical_uv(position),
                mask: 0.0,
            })
            .collect();
        let faces = tris.into_iter().map(|t| vec![t[0], t[1], t[2]]).collect();

        let mut mesh = Self::from_parts(vertices, faces);
        mesh.recompute_normals();
        mesh
    }

    /// Returns a read-only slice of all mesh vertices.
    pub fn vertices(&self) -> &[SculptVertex] {
        &self.vertices
    }

    /// Returns a mutable slice of all mesh vertices (for example to paint vertex masks).
    ///
    /// Invalidates the cached surface BVH so subsequent queries reflect any manual position edits.
    pub fn vertices_mut(&mut self) -> &mut [SculptVertex] {
        let cache = self.accel.0.get_mut().unwrap_or_else(|e| e.into_inner());
        cache.invalidate_bvh();
        &mut self.vertices
    }

    /// Returns a read-only slice of all polygon faces (quads, triangles, or n-gons).
    pub fn faces(&self) -> &[Vec<u32>] {
        &self.faces
    }

    /// Returns the number of vertices in the mesh.
    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }

    /// Returns the number of polygon faces in the mesh.
    pub fn face_count(&self) -> usize {
        self.faces.len()
    }

    /// Recomputes area-weighted smooth unit normals for every vertex.
    pub fn recompute_normals(&mut self) {
        let count = self.vertices.len();
        if count == 0 {
            return;
        }

        let mut accum = vec![glam::DVec3::ZERO; count];
        for face in &self.faces {
            if face.len() < 3 {
                continue;
            }
            let i0 = face[0] as usize;
            if i0 >= count {
                continue;
            }
            let p0 = self.vertices[i0].position.as_dvec3();
            for k in 1..(face.len() - 1) {
                let i1 = face[k] as usize;
                let i2 = face[k + 1] as usize;
                if i1 >= count || i2 >= count {
                    continue;
                }
                let p1 = self.vertices[i1].position.as_dvec3();
                let p2 = self.vertices[i2].position.as_dvec3();
                // Cross product magnitude equals 2 * triangle area; DVec3 avoids f32 area underflow.
                let weighted = (p1 - p0).cross(p2 - p0);
                accum[i0] += weighted;
                accum[i1] += weighted;
                accum[i2] += weighted;
            }
        }

        for (v, n) in self.vertices.iter_mut().zip(accum) {
            let len = n.length();
            if len.is_finite() && len > 0.0 {
                v.normal = (n / len).as_vec3();
            } else {
                let prev_len = v.normal.length();
                if prev_len.is_finite() && prev_len > 0.0 {
                    v.normal /= prev_len;
                } else {
                    v.normal = Vec3::Y;
                }
            }
        }
    }

    /// Recomputes area-weighted smooth unit normals strictly for the 1-ring neighborhood
    /// around `touched` vertices (all vertices sharing any face incident to `touched`) and
    /// locally refits those faces in the cached [`SculptBvh`] if built.
    pub fn recompute_normals_for_vertices(&mut self, touched: &[u32]) {
        if touched.is_empty() || self.vertices.is_empty() {
            return;
        }
        let v_count = self.vertices.len();
        let (dirty_faces, affected_verts) = {
            let cache = self.accel.0.get_mut().unwrap_or_else(|e| e.into_inner());
            cache.ensure_adjacency(v_count, &self.faces);

            let mut dirty_faces: Vec<usize> = Vec::with_capacity(touched.len() * 4);
            for &vi in touched {
                let idx = vi as usize;
                if idx < v_count {
                    for &fi in cache.incident_faces(idx) {
                        dirty_faces.push(fi as usize);
                    }
                }
            }
            dirty_faces.sort_unstable();
            dirty_faces.dedup();

            let mut affected_verts: Vec<u32> = Vec::with_capacity(dirty_faces.len() * 4);
            for &fi in &dirty_faces {
                for &vi in &self.faces[fi] {
                    if (vi as usize) < v_count {
                        affected_verts.push(vi);
                    }
                }
            }
            affected_verts.sort_unstable();
            affected_verts.dedup();

            if let Some(ref mut bvh) = cache.bvh {
                bvh.refit_dirty_faces(&self.vertices, &self.faces, &dirty_faces);
            }

            (dirty_faces, affected_verts)
        };

        let _ = dirty_faces;
        self.recompute_normals_exact_set(&affected_verts);
    }

    fn recompute_normals_exact_set(&mut self, vertex_indices: &[u32]) {
        if vertex_indices.is_empty() || self.vertices.is_empty() {
            return;
        }
        let v_count = self.vertices.len();
        let cache = self.accel.0.get_mut().unwrap_or_else(|e| e.into_inner());
        cache.ensure_adjacency(v_count, &self.faces);

        let mut updated: Vec<(usize, Vec3)> = Vec::with_capacity(vertex_indices.len());
        for &vi in vertex_indices {
            let target = vi as usize;
            if target >= v_count {
                continue;
            }
            let mut accum = glam::DVec3::ZERO;
            for &fi in cache.incident_faces(target) {
                let face = &self.faces[fi as usize];
                if face.len() < 3 {
                    continue;
                }
                let i0 = face[0] as usize;
                if i0 >= v_count {
                    continue;
                }
                let p0 = self.vertices[i0].position.as_dvec3();
                for k in 1..(face.len() - 1) {
                    let i1 = face[k] as usize;
                    let i2 = face[k + 1] as usize;
                    if i1 >= v_count || i2 >= v_count {
                        continue;
                    }
                    if i0 == target || i1 == target || i2 == target {
                        let p1 = self.vertices[i1].position.as_dvec3();
                        let p2 = self.vertices[i2].position.as_dvec3();
                        accum += (p1 - p0).cross(p2 - p0);
                    }
                }
            }

            let len = accum.length();
            let normal = if len.is_finite() && len > 0.0 {
                (accum / len).as_vec3()
            } else {
                let prev = self.vertices[target].normal;
                let prev_len = prev.length();
                if prev_len.is_finite() && prev_len > 0.0 {
                    prev / prev_len
                } else {
                    Vec3::Y
                }
            };
            updated.push((target, normal));
        }

        for (idx, normal) in updated {
            self.vertices[idx].normal = normal;
        }
    }

    /// Returns the axis-aligned `(min, max)` bounding box of all vertices.
    pub fn bounding_box(&self) -> (Vec3, Vec3) {
        if self.vertices.is_empty() {
            return (Vec3::ZERO, Vec3::ZERO);
        }
        let mut min_p = Vec3::splat(f32::INFINITY);
        let mut max_p = Vec3::splat(f32::NEG_INFINITY);
        for v in &self.vertices {
            min_p = min_p.min(v.position);
            max_p = max_p.max(v.position);
        }
        (min_p, max_p)
    }

    /// Applies `levels` iterations of Catmull-Clark subdivision, converting every `k`-gon face
    /// into `k` quad faces while preserving outward counter-clockwise winding and open-boundary
    /// crease rules. Flattens any active displacement layers and clears undo/redo history because
    /// topology changes.
    pub fn subdivide_catmull_clark(&mut self, levels: u32) {
        if levels == 0 || self.vertices.is_empty() || self.faces.is_empty() {
            return;
        }

        if !self.layers.is_empty() {
            self.flatten_layers();
        }

        for _ in 0..levels {
            self.subdivide_catmull_clark_once();
        }

        {
            let cache = self.accel.0.get_mut().unwrap_or_else(|e| e.into_inner());
            cache.invalidate_all();
        }
        self.recompute_normals();
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.active_stroke = None;
    }

    fn subdivide_catmull_clark_once(&mut self) {
        let old_v_count = self.vertices.len();
        let valid_faces: Vec<&Vec<u32>> = self
            .faces
            .iter()
            .filter(|f| f.len() >= 3 && f.iter().all(|&i| (i as usize) < old_v_count))
            .collect();
        let old_f_count = valid_faces.len();
        if old_f_count == 0 {
            return;
        }

        // 1. Compute face points F_f (average of each face's vertices).
        let mut face_points = Vec::with_capacity(old_f_count);
        let mut vertex_faces: Vec<Vec<usize>> = vec![Vec::new(); old_v_count];
        let mut edge_lookup: HashMap<(u32, u32), usize> = HashMap::new();
        let mut edges: Vec<SubdivEdge> = Vec::new();
        let mut vertex_edges: Vec<Vec<usize>> = vec![Vec::new(); old_v_count];

        for (fi, face) in valid_faces.iter().enumerate() {
            let mut pos_sum = Vec3::ZERO;
            let mut uv_sum = [0.0_f32; 2];
            let mut mask_sum = 0.0_f32;
            let k = face.len();
            let inv_k = 1.0 / (k as f32);

            for i in 0..k {
                let a = face[i];
                let b = face[(i + 1) % k];
                let va = &self.vertices[a as usize];
                pos_sum += va.position;
                uv_sum[0] += va.uv[0];
                uv_sum[1] += va.uv[1];
                mask_sum += va.mask;
                vertex_faces[a as usize].push(fi);

                let key = edge_key(a, b);
                let edge_idx = *edge_lookup.entry(key).or_insert_with(|| {
                    let idx = edges.len();
                    edges.push(SubdivEdge {
                        v0: key.0,
                        v1: key.1,
                        faces: Vec::with_capacity(2),
                    });
                    vertex_edges[key.0 as usize].push(idx);
                    vertex_edges[key.1 as usize].push(idx);
                    idx
                });
                edges[edge_idx].faces.push(fi);
            }

            face_points.push(SculptVertex {
                position: pos_sum * inv_k,
                normal: Vec3::Y,
                uv: [uv_sum[0] * inv_k, uv_sum[1] * inv_k],
                mask: (mask_sum * inv_k).clamp(0.0, 1.0),
            });
        }

        // 2. Compute edge points E_e.
        let mut edge_points = Vec::with_capacity(edges.len());
        let mut edge_midpoints = Vec::with_capacity(edges.len());
        let mut edge_mid_uvs = Vec::with_capacity(edges.len());
        let mut edge_mid_masks = Vec::with_capacity(edges.len());

        for edge in &edges {
            let a = &self.vertices[edge.v0 as usize];
            let b = &self.vertices[edge.v1 as usize];
            let mid_pos = (a.position + b.position) * 0.5;
            let mid_uv = [(a.uv[0] + b.uv[0]) * 0.5, (a.uv[1] + b.uv[1]) * 0.5];
            let mid_mask = ((a.mask + b.mask) * 0.5).clamp(0.0, 1.0);
            edge_midpoints.push(mid_pos);
            edge_mid_uvs.push(mid_uv);
            edge_mid_masks.push(mid_mask);

            let (pos, uv, mask) = if edge.faces.len() == 2 {
                let fa = &face_points[edge.faces[0]];
                let fb = &face_points[edge.faces[1]];
                (
                    (a.position + b.position + fa.position + fb.position) * 0.25,
                    [
                        (a.uv[0] + b.uv[0] + fa.uv[0] + fb.uv[0]) * 0.25,
                        (a.uv[1] + b.uv[1] + fa.uv[1] + fb.uv[1]) * 0.25,
                    ],
                    ((a.mask + b.mask + fa.mask + fb.mask) * 0.25).clamp(0.0, 1.0),
                )
            } else {
                // Boundary edge (1 incident face) or non-manifold crease fallback.
                (mid_pos, mid_uv, mid_mask)
            };

            edge_points.push(SculptVertex {
                position: pos,
                normal: Vec3::Y,
                uv,
                mask,
            });
        }

        // 3. Update original vertices V' using interior or boundary Catmull-Clark rules.
        let mut new_vertices = Vec::with_capacity(old_v_count + old_f_count + edges.len());
        for vi in 0..old_v_count {
            let orig = &self.vertices[vi];
            let inc_edges = &vertex_edges[vi];
            let inc_faces = &vertex_faces[vi];

            let mut boundary_neighbors = Vec::new();
            for &ei in inc_edges {
                let e = &edges[ei];
                if e.faces.len() == 1 {
                    let other = if e.v0 as usize == vi { e.v1 } else { e.v0 };
                    boundary_neighbors.push(other as usize);
                }
            }

            let updated = if !boundary_neighbors.is_empty() {
                if boundary_neighbors.len() == 2 {
                    let b0 = &self.vertices[boundary_neighbors[0]];
                    let b1 = &self.vertices[boundary_neighbors[1]];
                    SculptVertex {
                        position: (orig.position * 6.0 + b0.position + b1.position) * 0.125,
                        normal: orig.normal,
                        uv: [
                            (orig.uv[0] * 6.0 + b0.uv[0] + b1.uv[0]) * 0.125,
                            (orig.uv[1] * 6.0 + b0.uv[1] + b1.uv[1]) * 0.125,
                        ],
                        mask: ((orig.mask * 6.0 + b0.mask + b1.mask) * 0.125).clamp(0.0, 1.0),
                    }
                } else {
                    *orig
                }
            } else if inc_edges.len() >= 3 && !inc_faces.is_empty() {
                let n = inc_edges.len() as f32;
                let inv_f = 1.0 / (inc_faces.len() as f32);
                let inv_e = 1.0 / n;

                let mut f_pos = Vec3::ZERO;
                let mut f_uv = [0.0_f32; 2];
                let mut f_mask = 0.0_f32;
                for &fi in inc_faces {
                    let fp = &face_points[fi];
                    f_pos += fp.position;
                    f_uv[0] += fp.uv[0];
                    f_uv[1] += fp.uv[1];
                    f_mask += fp.mask;
                }
                f_pos *= inv_f;
                f_uv[0] *= inv_f;
                f_uv[1] *= inv_f;
                f_mask *= inv_f;

                let mut r_pos = Vec3::ZERO;
                let mut r_uv = [0.0_f32; 2];
                let mut r_mask = 0.0_f32;
                for &ei in inc_edges {
                    r_pos += edge_midpoints[ei];
                    r_uv[0] += edge_mid_uvs[ei][0];
                    r_uv[1] += edge_mid_uvs[ei][1];
                    r_mask += edge_mid_masks[ei];
                }
                r_pos *= inv_e;
                r_uv[0] *= inv_e;
                r_uv[1] *= inv_e;
                r_mask *= inv_e;

                SculptVertex {
                    position: (f_pos + r_pos * 2.0 + orig.position * (n - 3.0)) * inv_e,
                    normal: orig.normal,
                    uv: [
                        (f_uv[0] + r_uv[0] * 2.0 + orig.uv[0] * (n - 3.0)) * inv_e,
                        (f_uv[1] + r_uv[1] * 2.0 + orig.uv[1] * (n - 3.0)) * inv_e,
                    ],
                    mask: ((f_mask + r_mask * 2.0 + orig.mask * (n - 3.0)) * inv_e).clamp(0.0, 1.0),
                }
            } else {
                *orig
            };

            new_vertices.push(updated);
        }

        let face_offset = old_v_count as u32;
        let edge_offset = (old_v_count + old_f_count) as u32;
        new_vertices.extend(face_points);
        new_vertices.extend(edge_points);

        // 4. Emit k new quad faces per k-gon face preserving outward CCW winding.
        let total_new_faces: usize = valid_faces.iter().map(|f| f.len()).sum();
        let mut new_faces = Vec::with_capacity(total_new_faces);
        for (fi, face) in valid_faces.iter().enumerate() {
            let fp_idx = face_offset + fi as u32;
            let k = face.len();
            for i in 0..k {
                let v_curr = face[i];
                let v_next = face[(i + 1) % k];
                let v_prev = face[(i + k - 1) % k];
                let e_next = edge_offset + edge_lookup[&edge_key(v_curr, v_next)] as u32;
                let e_prev = edge_offset + edge_lookup[&edge_key(v_prev, v_curr)] as u32;
                new_faces.push(vec![v_curr, e_next, fp_idx, e_prev]);
            }
        }

        self.vertices = new_vertices;
        self.faces = new_faces;
    }

    /// Starts a coalesced sculpting stroke so subsequent brush dabs merge into a single
    /// [`SparseUndoDelta`] entry, clearing redo history.
    ///
    /// If a previous stroke was still open, it is finalized onto the undo stack first.
    pub fn begin_stroke(&mut self) {
        if self.active_stroke.is_some() {
            self.end_stroke();
        }
        self.active_stroke = Some(ActiveStroke::new(self.active_layer));
        self.redo_stack.clear();
    }

    /// Finalizes the active coalesced sculpting stroke into a single [`SparseUndoDelta`] on the
    /// undo stack, returning the number of unique vertices coalesced into that entry.
    pub fn end_stroke(&mut self) -> usize {
        let Some(active) = self.active_stroke.take() else {
            return 0;
        };
        let entry = active.into_sparse_delta();
        let count = entry.len();
        if count > 0 {
            self.push_undo_entry(entry);
        }
        count
    }

    fn push_undo_entry(&mut self, entry: SparseUndoDelta) {
        if self.undo_stack.len() >= MAX_UNDO_HISTORY {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(entry);
    }

    fn push_redo_entry(&mut self, entry: SparseUndoDelta) {
        if self.redo_stack.len() >= MAX_UNDO_HISTORY {
            self.redo_stack.pop_front();
        }
        self.redo_stack.push_back(entry);
    }

    /// Restores the previous sparse delta from the undo stack (or finalizes and reverts an open
    /// stroke), updating affected normals and refitting the BVH locally. Returns `true` on success.
    pub fn undo(&mut self) -> bool {
        let entry = if let Some(active) = self.active_stroke.take() {
            active.into_sparse_delta()
        } else {
            let Some(popped) = self.undo_stack.pop_back() else {
                return false;
            };
            popped
        };

        if !self.apply_sparse_delta(&entry, false) {
            return false;
        }
        self.push_redo_entry(entry);
        true
    }

    /// Re-applies the most recently undone sparse delta, updating affected normals and refitting
    /// the BVH locally. Returns `true` on success.
    pub fn redo(&mut self) -> bool {
        let Some(entry) = self.redo_stack.pop_back() else {
            return false;
        };
        if !self.apply_sparse_delta(&entry, true) {
            return false;
        }
        self.push_undo_entry(entry);
        true
    }

    fn apply_sparse_delta(&mut self, entry: &SparseUndoDelta, forward: bool) -> bool {
        let v_count = self.vertices.len();
        if let Some(layer_idx) = entry.layer {
            if layer_idx >= self.layers.len() {
                return false;
            }
        }
        for d in &entry.deltas {
            if (d.index as usize) >= v_count {
                return false;
            }
        }

        let mut touched = Vec::with_capacity(entry.deltas.len());
        match entry.layer {
            Some(layer_idx) => {
                for d in &entry.deltas {
                    let pos = if forward {
                        d.after_position
                    } else {
                        d.before_position
                    };
                    let mask = if forward { d.after_mask } else { d.before_mask };
                    if pos.length_squared() > 0.0 {
                        self.layers[layer_idx].displacements.insert(d.index, pos);
                    } else {
                        self.layers[layer_idx].displacements.remove(&d.index);
                    }
                    self.vertices[d.index as usize].mask = mask;
                    touched.push(d.index);
                }
                self.re_evaluate_vertices(&touched);
            }
            None => {
                let has_base = self.base_positions.len() == v_count;
                for d in &entry.deltas {
                    let idx = d.index as usize;
                    let pos = if forward {
                        d.after_position
                    } else {
                        d.before_position
                    };
                    let mask = if forward { d.after_mask } else { d.before_mask };
                    if has_base {
                        self.base_positions[idx] = pos;
                    } else {
                        self.vertices[idx].position = pos;
                    }
                    self.vertices[idx].mask = mask;
                    touched.push(d.index);
                }
                if has_base {
                    self.re_evaluate_vertices(&touched);
                }
            }
        }

        if !touched.is_empty() {
            self.recompute_normals_for_vertices(&touched);
        }
        true
    }

    /// Returns `true` if at least one undo entry (or an active stroke) is available.
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty() || self.active_stroke.is_some()
    }

    /// Returns `true` if at least one redo entry is available.
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Returns the heap memory in bytes currently retained by the sparse undo/redo stacks
    /// (including any in-progress coalesced stroke).
    pub fn undo_memory_bytes(&self) -> usize {
        let undo_bytes: usize = self
            .undo_stack
            .iter()
            .map(SparseUndoDelta::memory_bytes)
            .sum();
        let redo_bytes: usize = self
            .redo_stack
            .iter()
            .map(SparseUndoDelta::memory_bytes)
            .sum();
        let active_bytes = self
            .active_stroke
            .as_ref()
            .map_or(0, |s| s.deltas.len() * std::mem::size_of::<VertexDelta>());
        undo_bytes + redo_bytes + active_bytes
    }

    /// Returns the number of unique vertices stored in the most recent undo entry
    /// (or the in-progress stroke when one is open and non-empty).
    pub fn last_undo_touched_vertices(&self) -> usize {
        if let Some(ref active) = self.active_stroke {
            if !active.deltas.is_empty() {
                return active.deltas.len();
            }
        }
        self.undo_stack.back().map_or(0, SparseUndoDelta::len)
    }

    /// Returns the most recently committed [`SparseUndoDelta`] on the undo stack, if any.
    pub fn last_undo_delta(&self) -> Option<&SparseUndoDelta> {
        self.undo_stack.back()
    }

    /// Builds and returns a standalone [`SculptBvh`] over this mesh's current vertex positions
    /// and polygon faces.
    pub fn build_bvh(&self) -> SculptBvh {
        SculptBvh::build(&self.vertices, &self.faces)
    }

    /// Adds a new visible non-destructive displacement layer at `strength = 1.0` and returns its index.
    pub fn add_layer(&mut self, name: impl Into<String>) -> usize {
        if self.base_positions.len() != self.vertices.len() {
            self.base_positions = self.vertices.iter().map(|v| v.position).collect();
        }
        let idx = self.layers.len();
        self.layers.push(SculptLayer {
            name: name.into(),
            visible: true,
            strength: 1.0,
            displacements: BTreeMap::new(),
        });
        idx
    }

    /// Selects the active displacement layer targeted by subsequent brush strokes, or `None`
    /// to sculpt directly onto the base mesh.
    pub fn set_active_layer(&mut self, layer: Option<usize>) {
        let resolved = layer.filter(|&idx| idx < self.layers.len());
        if self.active_layer != resolved && self.active_stroke.is_some() {
            self.end_stroke();
        }
        self.active_layer = resolved;
    }

    /// Returns the currently active displacement layer index, if any.
    pub fn active_layer(&self) -> Option<usize> {
        self.active_layer
    }

    /// Toggles visibility for `layer`, re-evaluating affected vertices, normals, and BVH bounds.
    pub fn set_layer_visibility(&mut self, layer: usize, visible: bool) {
        let Some(target) = self.layers.get_mut(layer) else {
            return;
        };
        if target.visible == visible {
            return;
        }
        target.visible = visible;
        let touched: Vec<u32> = target.displacements.keys().copied().collect();
        if !touched.is_empty() {
            self.re_evaluate_vertices(&touched);
            self.recompute_normals_for_vertices(&touched);
        }
    }

    /// Sets the scalar strength multiplier for `layer`, re-evaluating affected vertices, normals,
    /// and BVH bounds.
    pub fn set_layer_strength(&mut self, layer: usize, strength: f32) {
        if !strength.is_finite() {
            return;
        }
        let Some(target) = self.layers.get_mut(layer) else {
            return;
        };
        if (target.strength - strength).abs() == 0.0 {
            return;
        }
        target.strength = strength;
        let touched: Vec<u32> = target.displacements.keys().copied().collect();
        if !touched.is_empty() {
            self.re_evaluate_vertices(&touched);
            self.recompute_normals_for_vertices(&touched);
        }
    }

    /// Returns a read-only slice of all non-destructive sculpt displacement layers.
    pub fn layers(&self) -> &[SculptLayer] {
        &self.layers
    }

    /// Bakes all currently visible displacement layers into the base mesh and clears all layers.
    pub fn flatten_layers(&mut self) {
        if self.layers.is_empty() && self.base_positions.is_empty() {
            self.active_layer = None;
            return;
        }
        // Live vertex positions already equal base + sum(visible layers); clear layer metadata.
        self.layers.clear();
        self.base_positions.clear();
        self.active_layer = None;
        self.active_stroke = None;
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    fn re_evaluate_vertices(&mut self, indices: &[u32]) {
        if self.base_positions.len() != self.vertices.len() {
            return;
        }
        for &vi in indices {
            let idx = vi as usize;
            if idx >= self.vertices.len() {
                continue;
            }
            let mut pos = self.base_positions[idx];
            for layer in &self.layers {
                if layer.visible {
                    if let Some(&disp) = layer.displacements.get(&vi) {
                        pos += disp * layer.strength;
                    }
                }
            }
            self.vertices[idx].position = pos;
        }
    }

    /// Applies a single 3D sculpting brush stamp at `center` with `surface_normal` and
    /// `drag_delta`, mirroring across `X = 0` when `brush.symmetry_x` is enabled.
    ///
    /// Uses the surface [`SculptBvh`] to inspect only vertices within `brush.extent`, respects
    /// each vertex's `mask` (`1.0` completely freezes the vertex), records a sparse undo delta
    /// (or coalesces into the active stroke between [`Self::begin_stroke`] and [`Self::end_stroke`]),
    /// recomputes smooth normals locally, refits dirty BVH faces, and returns the count of
    /// modified vertices.
    pub fn apply_brush(
        &mut self,
        center: Vec3,
        surface_normal: Vec3,
        drag_delta: Vec3,
        brush: &SculptBrush,
    ) -> usize {
        self.apply_brush_internal(brush, center, surface_normal, drag_delta, None)
    }

    /// Applies a 3D sculpting brush stamp modulated spatially by a 2D [`BrushAlpha`] projected
    /// onto the local `(tangent, bitangent)` frame at `center`.
    ///
    /// Mirrors across `X = 0` when `brush.symmetry_x` is enabled, records sparse undo deltas,
    /// updates affected normals and BVH bounds locally, and returns the count of modified vertices.
    pub fn apply_brush_with_alpha(
        &mut self,
        brush: &SculptBrush,
        center: Vec3,
        normal: Vec3,
        tangent: Vec3,
        delta: Vec3,
        alpha: &BrushAlpha,
    ) -> usize {
        if !tangent.is_finite() {
            return 0;
        }
        self.apply_brush_internal(brush, center, normal, delta, Some((tangent, alpha)))
    }

    fn apply_brush_internal(
        &mut self,
        brush: &SculptBrush,
        center: Vec3,
        surface_normal: Vec3,
        drag_delta: Vec3,
        alpha_frame: Option<(Vec3, &BrushAlpha)>,
    ) -> usize {
        if self.vertices.is_empty()
            || !brush.extent.is_finite()
            || brush.extent <= 1e-6
            || !brush.strength.is_finite()
            || brush.strength <= 1e-7
            || !center.is_finite()
            || !surface_normal.is_finite()
            || !drag_delta.is_finite()
        {
            return 0;
        }

        let extent_vec = Vec3::splat(brush.extent);
        let mirror = |v: Vec3| Vec3::new(-v.x, v.y, v.z);

        // 1. Query BVH with brush AABB(s) to gather only localized candidate vertices.
        let (candidates, smooth_targets) = {
            let v_count = self.vertices.len();
            let cache = self.accel.0.get_mut().unwrap_or_else(|e| e.into_inner());
            cache.ensure_adjacency(v_count, &self.faces);
            if cache.bvh.is_none() {
                cache.bvh = Some(SculptBvh::build(&self.vertices, &self.faces));
            }

            let mut candidate_faces: Vec<u32> = Vec::new();
            if let Some(ref bvh) = cache.bvh {
                bvh.query_aabb(
                    center - extent_vec,
                    center + extent_vec,
                    &mut candidate_faces,
                );
                if brush.symmetry_x {
                    let m_center = mirror(center);
                    bvh.query_aabb(
                        m_center - extent_vec,
                        m_center + extent_vec,
                        &mut candidate_faces,
                    );
                }
            }

            let mut candidates: Vec<u32> = Vec::with_capacity(candidate_faces.len() * 3);
            for &fi in &candidate_faces {
                for &vi in &self.faces[fi as usize] {
                    if (vi as usize) < v_count {
                        candidates.push(vi);
                    }
                }
            }
            if let Some(ref bvh) = cache.bvh {
                candidates.extend_from_slice(&bvh.orphan_vertices);
            }
            candidates.sort_unstable();
            candidates.dedup();

            let smooth_targets = if brush.kind == SculptBrushKind::Smooth && !candidates.is_empty()
            {
                Some(compute_local_laplacian_targets(
                    &candidates,
                    &self.vertices,
                    &self.faces,
                    cache,
                ))
            } else {
                None
            };

            (candidates, smooth_targets)
        };

        if candidates.is_empty() {
            return 0;
        }

        let m = candidates.len();
        let mut accum_disp = vec![Vec3::ZERO; m];
        let mut accum_alpha = vec![0.0f32; m];
        let mut accum_weight = vec![0.0f32; m];
        let mut max_weight = vec![0.0f32; m];
        let mut touched = vec![false; m];

        let primary_basis = alpha_frame.map(|(tangent, alpha)| {
            let n = surface_normal.normalize_or(Vec3::Y);
            let (t_axis, b_axis) = build_tangent_basis(n, tangent);
            (t_axis, b_axis, alpha)
        });

        let primary_stamp = StampFrame {
            center,
            surface_normal,
            drag_delta,
            alpha_basis: primary_basis,
        };
        accumulate_stamp_candidates(
            &self.vertices,
            &candidates,
            brush,
            &primary_stamp,
            smooth_targets.as_deref(),
            &mut accum_disp,
            &mut accum_alpha,
            &mut accum_weight,
            &mut max_weight,
            &mut touched,
        );

        if brush.symmetry_x {
            let mirror_basis = primary_basis
                .map(|(t_axis, b_axis, alpha)| (mirror(t_axis), mirror(b_axis), alpha));
            let mirror_stamp = StampFrame {
                center: mirror(center),
                surface_normal: mirror(surface_normal),
                drag_delta: mirror(drag_delta),
                alpha_basis: mirror_basis,
            };
            accumulate_stamp_candidates(
                &self.vertices,
                &candidates,
                brush,
                &mirror_stamp,
                smooth_targets.as_deref(),
                &mut accum_disp,
                &mut accum_alpha,
                &mut accum_weight,
                &mut max_weight,
                &mut touched,
            );
        }

        let is_blend_brush = matches!(
            brush.kind,
            SculptBrushKind::Clay
                | SculptBrushKind::Smooth
                | SculptBrushKind::Pinch
                | SculptBrushKind::Flatten
        );

        let target_layer = self.active_layer.filter(|&li| li < self.layers.len());
        let has_base = self.base_positions.len() == self.vertices.len();

        let mut modified_verts: Vec<u32> = Vec::new();
        let mut vertex_deltas: Vec<VertexDelta> = Vec::new();

        for (slot, &vi) in candidates.iter().enumerate() {
            if !touched[slot] {
                continue;
            }
            let mut disp = accum_disp[slot];
            // Normalise symmetric overlap so the centreline (w1 == w2) applies single-stamp strength.
            if brush.symmetry_x
                && accum_weight[slot] > max_weight[slot]
                && accum_weight[slot] > 1e-7
            {
                let scale = max_weight[slot] / accum_weight[slot];
                disp *= scale;
                accum_alpha[slot] *= scale;
            }
            // Prevent overshoot in the overlap band for target-projection brushes.
            if is_blend_brush && accum_alpha[slot] > 1.0 {
                disp /= accum_alpha[slot];
            }
            if !disp.is_finite() || disp.length_squared() <= 0.0 {
                continue;
            }

            let idx = vi as usize;
            let mask = self.vertices[idx].mask;
            match target_layer {
                Some(layer_idx) => {
                    let before_disp = self.layers[layer_idx]
                        .displacements
                        .get(&vi)
                        .copied()
                        .unwrap_or(Vec3::ZERO);
                    let after_disp = before_disp + disp;
                    if after_disp.length_squared() > 0.0 {
                        self.layers[layer_idx].displacements.insert(vi, after_disp);
                    } else {
                        self.layers[layer_idx].displacements.remove(&vi);
                    }
                    vertex_deltas.push(VertexDelta {
                        index: vi,
                        before_position: before_disp,
                        after_position: after_disp,
                        before_mask: mask,
                        after_mask: mask,
                    });
                }
                None => {
                    let before_pos = if has_base {
                        self.base_positions[idx]
                    } else {
                        self.vertices[idx].position
                    };
                    let after_pos = before_pos + disp;
                    if has_base {
                        self.base_positions[idx] = after_pos;
                    } else {
                        self.vertices[idx].position = after_pos;
                    }
                    vertex_deltas.push(VertexDelta {
                        index: vi,
                        before_position: before_pos,
                        after_position: after_pos,
                        before_mask: mask,
                        after_mask: mask,
                    });
                }
            }
            modified_verts.push(vi);
        }

        let modified = modified_verts.len();
        if modified > 0 {
            if target_layer.is_some() || has_base {
                self.re_evaluate_vertices(&modified_verts);
            }

            if let Some(ref mut active) = self.active_stroke {
                for delta in vertex_deltas {
                    active.record(delta);
                }
            } else {
                vertex_deltas.shrink_to_fit();
                self.push_undo_entry(SparseUndoDelta {
                    deltas: vertex_deltas,
                    layer: target_layer,
                });
                self.redo_stack.clear();
            }

            self.recompute_normals_for_vertices(&modified_verts);
        }

        modified
    }

    /// Casts a ray from `origin` along `direction` using the lazily constructed [`SculptBvh`]
    /// and Möller-Trumbore face intersection, returning the nearest positive hit with interpolated
    /// unit normal.
    pub fn pick(&self, origin: Vec3, direction: Vec3) -> Option<SculptHit> {
        let dir = direction.normalize_or_zero();
        if dir == Vec3::ZERO || !origin.is_finite() || !dir.is_finite() || self.faces.is_empty() {
            return None;
        }

        {
            let cache = self.accel.0.read().unwrap_or_else(|e| e.into_inner());
            if let Some(ref bvh) = cache.bvh {
                return bvh.ray_hit(&self.vertices, &self.faces, origin, dir);
            }
        }

        let mut cache = self.accel.0.write().unwrap_or_else(|e| e.into_inner());
        let bvh = cache
            .bvh
            .get_or_insert_with(|| SculptBvh::build(&self.vertices, &self.faces));
        bvh.ray_hit(&self.vertices, &self.faces, origin, dir)
    }

    /// Casts a ray from `origin` along `direction` against the mesh using the BVH-accelerated
    /// Möller-Trumbore intersection, returning the nearest positive hit with interpolated unit
    /// normal. Equivalent to [`SculptMesh::pick`].
    pub fn ray_hit(&self, origin: Vec3, direction: Vec3) -> Option<SculptHit> {
        self.pick(origin, direction)
    }

    /// Exports vertex positions, smooth normals, UVs, and fan-triangulated triangle indices.
    #[allow(clippy::type_complexity)]
    pub fn to_triangles(&self) -> (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<[f32; 2]>, Vec<u32>) {
        let count = self.vertices.len();
        let mut positions = Vec::with_capacity(count);
        let mut normals = Vec::with_capacity(count);
        let mut uvs = Vec::with_capacity(count);

        for v in &self.vertices {
            let n = v.normal.normalize_or(Vec3::Y);
            positions.push([
                canon_f32(v.position.x),
                canon_f32(v.position.y),
                canon_f32(v.position.z),
            ]);
            normals.push([canon_f32(n.x), canon_f32(n.y), canon_f32(n.z)]);
            uvs.push([canon_f32(v.uv[0]), canon_f32(v.uv[1])]);
        }

        let tri_est: usize = self
            .faces
            .iter()
            .map(|f| f.len().saturating_sub(2) * 3)
            .sum();
        let mut indices = Vec::with_capacity(tri_est);

        for face in &self.faces {
            if face.len() < 3 {
                continue;
            }
            let v0 = face[0];
            if (v0 as usize) >= count {
                continue;
            }
            for k in 1..(face.len() - 1) {
                let v1 = face[k];
                let v2 = face[k + 1];
                if (v1 as usize) < count && (v2 as usize) < count {
                    indices.push(v0);
                    indices.push(v1);
                    indices.push(v2);
                }
            }
        }

        (positions, normals, uvs, indices)
    }

    /// Serializes this mesh into a 4-byte-aligned binary glTF 2.0 (`.glb`) buffer with
    /// `POSITION`, `NORMAL`, `TEXCOORD_0`, triangle indices, and a PBR `metallicRoughness`
    /// material compatible with [`crate::Model::read`].
    pub fn to_glb(&self, name: &str, color: Color, look: Look) -> Vec<u8> {
        let (positions, normals, uvs, indices) = self.to_triangles();
        let vert_count = positions.len();
        let index_count = indices.len();
        if vert_count == 0 || index_count < 3 {
            return Vec::new();
        }

        let (min_pos, max_pos) = self.bounding_box();
        let min_clean = [
            canon_f32(min_pos.x),
            canon_f32(min_pos.y),
            canon_f32(min_pos.z),
        ];
        let max_clean = [
            canon_f32(max_pos.x),
            canon_f32(max_pos.y),
            canon_f32(max_pos.z),
        ];

        // Pack binary buffer: POSITION | NORMAL | TEXCOORD_0 | INDICES (all 4-byte aligned).
        let pos_bytes = vert_count * 3 * 4;
        let normal_bytes = vert_count * 3 * 4;
        let uv_bytes = vert_count * 2 * 4;
        let idx_bytes = index_count * 4;

        let pos_offset = 0usize;
        let normal_offset = pos_offset + pos_bytes;
        let uv_offset = normal_offset + normal_bytes;
        let idx_offset = uv_offset + uv_bytes;
        let bin_len = idx_offset + idx_bytes;

        let mut bin = Vec::with_capacity((bin_len + 3) & !3);
        for p in &positions {
            for c in p {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        for n in &normals {
            for c in n {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        for t in &uvs {
            for c in t {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        for &idx in &indices {
            bin.extend_from_slice(&idx.to_le_bytes());
        }
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }

        // Build glTF 2.0 PBR metallic-roughness material.
        let base_r = srgb_to_linear(color.r);
        let base_g = srgb_to_linear(color.g);
        let base_b = srgb_to_linear(color.b);
        let alpha = (color.a * look.opacity).clamp(0.0, 1.0);
        let metallic = look.metallic.clamp(0.0, 1.0);
        let roughness = look.effective_roughness();

        let mut material = Map::new();
        material.insert("name".into(), json!(name));
        material.insert(
            "pbrMetallicRoughness".into(),
            json!({
                "baseColorFactor": [base_r, base_g, base_b, alpha],
                "metallicFactor": metallic,
                "roughnessFactor": roughness,
            }),
        );
        if look.glow > 0.0 {
            let glow = look.glow.clamp(0.0, 1.0);
            material.insert(
                "emissiveFactor".into(),
                json!([
                    (base_r * glow).clamp(0.0, 1.0),
                    (base_g * glow).clamp(0.0, 1.0),
                    (base_b * glow).clamp(0.0, 1.0),
                ]),
            );
        }
        if look.opacity < 0.995 {
            material.insert("alphaMode".into(), json!("BLEND"));
        }

        let doc = json!({
            "asset": {
                "version": "2.0",
                "generator": "rndr_motion",
            },
            "scene": 0,
            "scenes": [{
                "name": name,
                "nodes": [0],
            }],
            "nodes": [{
                "name": name,
                "mesh": 0,
            }],
            "meshes": [{
                "name": name,
                "primitives": [{
                    "attributes": {
                        "POSITION": 0,
                        "NORMAL": 1,
                        "TEXCOORD_0": 2,
                    },
                    "indices": 3,
                    "material": 0,
                    "mode": MODE_TRIANGLES,
                }],
            }],
            "materials": [Value::Object(material)],
            "accessors": [
                {
                    "bufferView": 0,
                    "byteOffset": 0,
                    "componentType": COMPONENT_FLOAT,
                    "count": vert_count,
                    "type": "VEC3",
                    "min": min_clean,
                    "max": max_clean,
                },
                {
                    "bufferView": 1,
                    "byteOffset": 0,
                    "componentType": COMPONENT_FLOAT,
                    "count": vert_count,
                    "type": "VEC3",
                },
                {
                    "bufferView": 2,
                    "byteOffset": 0,
                    "componentType": COMPONENT_FLOAT,
                    "count": vert_count,
                    "type": "VEC2",
                },
                {
                    "bufferView": 3,
                    "byteOffset": 0,
                    "componentType": COMPONENT_UNSIGNED_INT,
                    "count": index_count,
                    "type": "SCALAR",
                },
            ],
            "bufferViews": [
                {
                    "buffer": 0,
                    "byteOffset": pos_offset,
                    "byteLength": pos_bytes,
                    "target": TARGET_ARRAY_BUFFER,
                },
                {
                    "buffer": 0,
                    "byteOffset": normal_offset,
                    "byteLength": normal_bytes,
                    "target": TARGET_ARRAY_BUFFER,
                },
                {
                    "buffer": 0,
                    "byteOffset": uv_offset,
                    "byteLength": uv_bytes,
                    "target": TARGET_ARRAY_BUFFER,
                },
                {
                    "buffer": 0,
                    "byteOffset": idx_offset,
                    "byteLength": idx_bytes,
                    "target": TARGET_ELEMENT_ARRAY_BUFFER,
                },
            ],
            "buffers": [{
                "byteLength": bin.len(),
            }],
        });

        let mut json_bytes = serde_json::to_vec(&doc).expect("glTF JSON serialization cannot fail");
        while !json_bytes.len().is_multiple_of(4) {
            json_bytes.push(b' ');
        }

        let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
        let mut glb = Vec::with_capacity(total_len);
        // 12-byte GLB header.
        glb.extend_from_slice(&GLB_MAGIC.to_le_bytes());
        glb.extend_from_slice(&GLB_VERSION.to_le_bytes());
        glb.extend_from_slice(&(total_len as u32).to_le_bytes());
        // JSON chunk.
        glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
        glb.extend_from_slice(&CHUNK_JSON.to_le_bytes());
        glb.extend_from_slice(&json_bytes);
        // BIN chunk.
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&CHUNK_BIN.to_le_bytes());
        glb.extend_from_slice(&bin);
        glb
    }
}

/// Local frame parameters for a single sculpting brush stamp pass.
struct StampFrame<'a> {
    center: Vec3,
    surface_normal: Vec3,
    drag_delta: Vec3,
    alpha_basis: Option<(Vec3, Vec3, &'a BrushAlpha)>,
}

fn build_tangent_basis(normal: Vec3, tangent: Vec3) -> (Vec3, Vec3) {
    let t_proj = tangent - normal * tangent.dot(normal);
    let t_axis = if t_proj.length_squared() > 1e-10 {
        t_proj.normalize()
    } else {
        let fallback = if normal.y.abs() < 0.9 {
            Vec3::Y
        } else {
            Vec3::X
        };
        fallback.cross(normal).normalize_or(Vec3::X)
    };
    let b_axis = normal.cross(t_axis).normalize_or(Vec3::Z);
    (t_axis, b_axis)
}

#[allow(clippy::too_many_arguments)]
fn accumulate_stamp_candidates(
    vertices: &[SculptVertex],
    candidates: &[u32],
    brush: &SculptBrush,
    stamp: &StampFrame<'_>,
    smooth_targets: Option<&[Vec3]>,
    accum_disp: &mut [Vec3],
    accum_alpha: &mut [f32],
    accum_weight: &mut [f32],
    max_weight: &mut [f32],
    touched: &mut [bool],
) {
    let extent = brush.extent;
    let extent_sq = extent * extent;
    let inv_two_extent = 1.0 / (2.0 * extent);
    let n = stamp.surface_normal.normalize_or(Vec3::Y);
    let sign = if brush.invert { -1.0 } else { 1.0 };
    let strength = brush.strength.max(0.0);
    let falloff_exp = brush.falloff.clamp(0.05, 8.0);

    for (slot, &vi) in candidates.iter().enumerate() {
        let vert = &vertices[vi as usize];
        let pos = vert.position;
        let dist_sq = pos.distance_squared(stamp.center);
        if dist_sq >= extent_sq {
            continue;
        }

        let unmasked = 1.0 - vert.mask.clamp(0.0, 1.0);
        if unmasked <= 1e-7 {
            continue;
        }

        let t = (dist_sq.sqrt() / extent).clamp(0.0, 1.0);
        let kernel = (1.0 - t * t).powi(2).powf(falloff_exp);
        let alpha_mod = if let Some((t_axis, b_axis, alpha)) = stamp.alpha_basis {
            let rel = pos - stamp.center;
            let u = 0.5 + rel.dot(t_axis) * inv_two_extent;
            let v = 0.5 + rel.dot(b_axis) * inv_two_extent;
            alpha.sample_uv(u, v)
        } else {
            1.0
        };
        let weight = kernel * unmasked * alpha_mod;
        if weight <= 1e-7 {
            continue;
        }

        let (disp, alpha) = match brush.kind {
            SculptBrushKind::Draw => {
                let delta = n * (sign * strength * extent * 0.25 * weight);
                (delta, strength * weight)
            }
            SculptBrushKind::Clay => {
                let plane_origin = stamp.center + n * (sign * extent * 0.25);
                let to_plane = (plane_origin - pos).dot(n);
                let a = (strength * weight).clamp(0.0, 1.0);
                (n * (to_plane * a), a)
            }
            SculptBrushKind::Inflate => {
                let vn = vert.normal.normalize_or(n);
                let delta = vn * (sign * strength * extent * 0.25 * weight);
                (delta, strength * weight)
            }
            SculptBrushKind::Smooth => {
                let target = smooth_targets.map_or(pos, |targets| targets[slot]);
                let a = (strength * weight).clamp(0.0, 1.0);
                ((target - pos) * (sign * a), a)
            }
            SculptBrushKind::Pinch => {
                let to_center = stamp.center - pos;
                let tangent = to_center - n * to_center.dot(n);
                let a = (strength * weight).clamp(0.0, 1.0);
                (tangent * (sign * a), a)
            }
            SculptBrushKind::Flatten => {
                let to_plane = (stamp.center - pos).dot(n);
                let a = (strength * weight).clamp(0.0, 1.0);
                (n * (to_plane * a), a)
            }
            SculptBrushKind::Grab => {
                let a = (strength * weight).clamp(0.0, 1.0);
                (stamp.drag_delta * (sign * a), a)
            }
            SculptBrushKind::Crease => {
                let to_center = stamp.center - pos;
                let tangent = to_center - n * to_center.dot(n);
                let pinch_a = (strength * weight * 0.5).clamp(0.0, 0.75);
                let indent = -n * (sign * strength * extent * 0.25 * weight);
                (tangent * pinch_a + indent, strength * weight)
            }
        };

        accum_disp[slot] += disp;
        accum_alpha[slot] += alpha;
        accum_weight[slot] += weight;
        if weight > max_weight[slot] {
            max_weight[slot] = weight;
        }
        touched[slot] = true;
    }
}

fn compute_local_laplacian_targets(
    candidates: &[u32],
    vertices: &[SculptVertex],
    faces: &[Vec<u32>],
    cache: &SpatialCache,
) -> Vec<Vec3> {
    let v_count = vertices.len();
    let mut targets = Vec::with_capacity(candidates.len());
    let mut neighbor_counts: Vec<(u32, u32)> = Vec::with_capacity(12);
    let mut boundary_nbs: Vec<usize> = Vec::with_capacity(4);

    for &vi in candidates {
        let idx = vi as usize;
        let pos = vertices[idx].position;
        neighbor_counts.clear();
        boundary_nbs.clear();

        for &fi in cache.incident_faces(idx) {
            let face = &faces[fi as usize];
            let k = face.len();
            if k < 3 {
                continue;
            }
            for i in 0..k {
                let a = face[i];
                let b = face[(i + 1) % k];
                let nb = if a == vi {
                    b
                } else if b == vi {
                    a
                } else {
                    continue;
                };
                if (nb as usize) >= v_count || nb == vi {
                    continue;
                }
                if let Some(entry) = neighbor_counts.iter_mut().find(|(n, _)| *n == nb) {
                    entry.1 += 1;
                } else {
                    neighbor_counts.push((nb, 1));
                }
            }
        }

        for &(nb, face_count) in &neighbor_counts {
            if face_count == 1 {
                boundary_nbs.push(nb as usize);
            }
        }

        if !boundary_nbs.is_empty() {
            if boundary_nbs.len() == 2 {
                let d0 = (vertices[boundary_nbs[0]].position - pos).normalize_or_zero();
                let d1 = (vertices[boundary_nbs[1]].position - pos).normalize_or_zero();
                // Keep sharp boundary corners pinned; smooth collinear boundary edges.
                if d0.dot(d1) < -0.5 {
                    targets.push(
                        (vertices[boundary_nbs[0]].position + vertices[boundary_nbs[1]].position)
                            * 0.5,
                    );
                } else {
                    targets.push(pos);
                }
            } else {
                targets.push(pos);
            }
        } else if !neighbor_counts.is_empty() {
            let mut sum = Vec3::ZERO;
            for &(nb, _) in &neighbor_counts {
                sum += vertices[nb as usize].position;
            }
            targets.push(sum / (neighbor_counts.len() as f32));
        } else {
            targets.push(pos);
        }
    }

    targets
}

fn compute_face_aabb(face: &[u32], vertices: &[SculptVertex]) -> Option<Aabb> {
    if face.len() < 3 {
        return None;
    }
    let count = vertices.len();
    let mut aabb = Aabb::EMPTY;
    for &vi in face {
        let idx = vi as usize;
        if idx >= count {
            return None;
        }
        aabb.expand_point(vertices[idx].position);
    }
    Some(aabb)
}

#[allow(clippy::too_many_arguments)]
fn build_bvh_node(
    nodes: &mut Vec<BvhNode>,
    face_order: &mut [u32],
    face_bounds: &[Aabb],
    face_centroids: &[Vec3],
    face_to_leaf: &mut [u32],
    start: usize,
    count: usize,
    parent: u32,
) -> u32 {
    let node_idx = nodes.len() as u32;
    let mut bounds = Aabb::EMPTY;
    let mut centroid_bounds = Aabb::EMPTY;
    for &fi in &face_order[start..start + count] {
        bounds = bounds.union(face_bounds[fi as usize]);
        centroid_bounds.expand_point(face_centroids[fi as usize]);
    }

    if count <= MAX_LEAF_FACES {
        nodes.push(BvhNode {
            bounds,
            parent,
            left: start as u32,
            right: count as u32,
            is_leaf: true,
        });
        for &fi in &face_order[start..start + count] {
            face_to_leaf[fi as usize] = node_idx;
        }
        return node_idx;
    }

    let diag = centroid_bounds.max - centroid_bounds.min;
    let axis = if diag.x >= diag.y && diag.x >= diag.z {
        0
    } else if diag.y >= diag.z {
        1
    } else {
        2
    };

    let slice = &mut face_order[start..start + count];
    let axis_span = diag[axis];
    let mut split = 0usize;
    if axis_span > 1e-7 {
        let mid_val = 0.5 * (centroid_bounds.min[axis] + centroid_bounds.max[axis]);
        for i in 0..slice.len() {
            if face_centroids[slice[i] as usize][axis] < mid_val {
                slice.swap(split, i);
                split += 1;
            }
        }
    }

    if split == 0 || split == count {
        split = count / 2;
        slice.select_nth_unstable_by(split, |&a, &b| {
            face_centroids[a as usize][axis]
                .total_cmp(&face_centroids[b as usize][axis])
                .then_with(|| a.cmp(&b))
        });
    }

    nodes.push(BvhNode {
        bounds,
        parent,
        left: 0,
        right: 0,
        is_leaf: false,
    });

    let left = build_bvh_node(
        nodes,
        face_order,
        face_bounds,
        face_centroids,
        face_to_leaf,
        start,
        split,
        node_idx,
    );
    let right = build_bvh_node(
        nodes,
        face_order,
        face_bounds,
        face_centroids,
        face_to_leaf,
        start + split,
        count - split,
        node_idx,
    );
    nodes[node_idx as usize].left = left;
    nodes[node_idx as usize].right = right;
    node_idx
}

fn intersect_face_ray(
    face: &[u32],
    face_idx: usize,
    vertices: &[SculptVertex],
    origin: Vec3,
    dir: Vec3,
    max_t: f32,
) -> Option<SculptHit> {
    const BARY_EPS: f32 = 1e-6;
    let count = vertices.len();
    if face.len() < 3 {
        return None;
    }
    let i0 = face[0] as usize;
    if i0 >= count {
        return None;
    }
    let v0 = &vertices[i0];
    let mut best_t = max_t;
    let mut best_hit: Option<SculptHit> = None;

    for k in 1..(face.len() - 1) {
        let i1 = face[k] as usize;
        let i2 = face[k + 1] as usize;
        if i1 >= count || i2 >= count {
            continue;
        }
        let v1 = &vertices[i1];
        let v2 = &vertices[i2];

        let e1 = v1.position - v0.position;
        let e2 = v2.position - v0.position;
        let h = dir.cross(e2);
        let det = e1.dot(h);
        if det.abs() < 1e-8 {
            continue;
        }

        let inv_det = 1.0 / det;
        let s = origin - v0.position;
        let u = inv_det * s.dot(h);
        if !(-BARY_EPS..=(1.0 + BARY_EPS)).contains(&u) {
            continue;
        }

        let q = s.cross(e1);
        let v = inv_det * dir.dot(q);
        if v < -BARY_EPS || u + v > 1.0 + BARY_EPS {
            continue;
        }

        let t = inv_det * e2.dot(q);
        if t > 1e-6 && t <= best_t {
            let uc = u.clamp(0.0, 1.0);
            let vc = v.clamp(0.0, 1.0);
            let wc = (1.0 - uc - vc).clamp(0.0, 1.0);
            let interp = v0.normal * wc + v1.normal * uc + v2.normal * vc;
            let normal = if interp.length_squared() > 1e-12 {
                interp.normalize()
            } else {
                e1.cross(e2).normalize_or(Vec3::Y)
            };
            best_t = t;
            best_hit = Some(SculptHit {
                position: origin + dir * t,
                normal,
                face: face_idx,
                distance: t,
            });
        }
    }

    best_hit
}

/// Internal undirected edge record used during Catmull-Clark subdivision.
struct SubdivEdge {
    v0: u32,
    v1: u32,
    faces: Vec<usize>,
}

fn edge_key(a: u32, b: u32) -> (u32, u32) {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}

fn spherical_uv(pos: Vec3) -> [f32; 2] {
    let dir = pos.normalize_or(Vec3::Y);
    let u = 0.5 + dir.z.atan2(dir.x) / TAU;
    let v = 0.5 - dir.y.clamp(-1.0, 1.0).asin() / PI;
    [u.clamp(0.0, 1.0), v.clamp(0.0, 1.0)]
}

fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn canon_f32(v: f32) -> f32 {
    if v == 0.0 {
        0.0
    } else {
        v
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use glam::Vec3;
    use rndr_core::Color;

    use super::*;
    use crate::{Look, Model};

    fn unique_edge_count(mesh: &SculptMesh) -> usize {
        let mut edges = HashSet::new();
        for face in mesh.faces() {
            let k = face.len();
            for i in 0..k {
                edges.insert(edge_key(face[i], face[(i + 1) % k]));
            }
        }
        edges.len()
    }

    #[test]
    fn catmull_clark_on_cube_preserves_euler_winding_and_smooth_shrinkage() {
        let mut mesh = SculptMesh::cube(2.0);
        assert_eq!(mesh.vertex_count(), 8);
        assert_eq!(mesh.face_count(), 6);
        let max_r0 = mesh
            .vertices()
            .iter()
            .map(|v| v.position.length())
            .fold(0.0_f32, f32::max);

        // Level 1: 24 quads, 26 vertices, Euler V - E + F == 2.
        mesh.subdivide_catmull_clark(1);
        assert_eq!(mesh.face_count(), 24);
        assert_eq!(mesh.vertex_count(), 26);
        assert!(mesh.faces().iter().all(|f| f.len() == 4));
        let e1 = unique_edge_count(&mesh);
        assert_eq!(
            mesh.vertex_count() as isize - e1 as isize + mesh.face_count() as isize,
            2
        );

        // Level 2: 96 quads, 98 vertices, outward normals, smooth spherical shrinkage.
        mesh.subdivide_catmull_clark(1);
        assert_eq!(mesh.face_count(), 96);
        assert_eq!(mesh.vertex_count(), 98);
        assert!(mesh.faces().iter().all(|f| f.len() == 4));
        let e2 = unique_edge_count(&mesh);
        assert_eq!(
            mesh.vertex_count() as isize - e2 as isize + mesh.face_count() as isize,
            2
        );

        let mut max_r2 = 0.0_f32;
        let mut min_r2 = f32::INFINITY;
        for v in mesh.vertices() {
            let len = v.position.length();
            max_r2 = max_r2.max(len);
            min_r2 = min_r2.min(len);
            let alignment = v.position.normalize().dot(v.normal);
            assert!(
                alignment > 0.9,
                "expected outward normal alignment > 0.9, got {alignment} at {:?}",
                v.position
            );
        }
        assert!(
            max_r2 < max_r0,
            "expected smooth spherical shrinkage: {max_r2} < {max_r0}"
        );
        assert!(
            max_r2 - min_r2 < 0.25,
            "expected near-spherical radius spread, got min={min_r2}, max={max_r2}"
        );
    }

    #[test]
    fn catmull_clark_on_open_plane_keeps_boundary_on_y_zero_without_collapsing() {
        let mut mesh = SculptMesh::plane(4.0, 2);
        assert_eq!(mesh.vertex_count(), 9);
        assert_eq!(mesh.face_count(), 4);

        mesh.subdivide_catmull_clark(2);
        assert_eq!(mesh.face_count(), 64);
        assert!(mesh.faces().iter().all(|f| f.len() == 4));

        for v in mesh.vertices() {
            assert!(
                v.position.y.abs() < 1e-6,
                "vertex left y=0 plane: {:?}",
                v.position
            );
            assert!(
                (v.normal - Vec3::Y).length() < 1e-5,
                "expected +Y normal on flat plane, got {:?}",
                v.normal
            );
        }

        let (min_b, max_b) = mesh.bounding_box();
        assert!(
            (max_b.x - min_b.x) > 3.5 && (max_b.z - min_b.z) > 3.5,
            "open plane collapsed unexpectedly: min={min_b:?}, max={max_b:?}"
        );
    }

    #[test]
    fn all_eight_sculpt_brushes_deform_as_expected_and_respect_mask() {
        // 1. Draw: lifts plane vertices along +Y (and freezes masked vertices).
        let mut draw_mesh = SculptMesh::plane(4.0, 8);
        let center_idx = draw_mesh
            .vertices()
            .iter()
            .position(|v| v.position.length() < 1e-5)
            .expect("center vertex");
        let masked_idx = draw_mesh
            .vertices()
            .iter()
            .position(|v| (v.position - Vec3::new(0.5, 0.0, 0.0)).length() < 1e-5)
            .expect("neighbor vertex");
        draw_mesh.vertices_mut()[masked_idx].mask = 1.0;

        let draw_brush = SculptBrush {
            kind: SculptBrushKind::Draw,
            extent: 1.2,
            strength: 0.8,
            falloff: 1.0,
            invert: false,
            symmetry_x: false,
        };
        let touched = draw_mesh.apply_brush(Vec3::ZERO, Vec3::Y, Vec3::ZERO, &draw_brush);
        assert!(touched > 0);
        assert!(
            draw_mesh.vertices()[center_idx].position.y > 0.1,
            "Draw should push center upward along +Y"
        );
        assert!(
            draw_mesh.vertices()[masked_idx].position.y.abs() < 1e-6,
            "Mask = 1.0 must completely freeze vertex"
        );

        // 2. Clay: builds plane upward toward elevated offset plane (+Y).
        let mut clay_mesh = SculptMesh::plane(4.0, 8);
        let clay_brush = SculptBrush {
            kind: SculptBrushKind::Clay,
            extent: 1.2,
            strength: 0.8,
            ..SculptBrush::default()
        };
        assert!(clay_mesh.apply_brush(Vec3::ZERO, Vec3::Y, Vec3::ZERO, &clay_brush) > 0);
        assert!(
            clay_mesh.vertices()[center_idx].position.y > 0.1,
            "Clay should build center upward toward offset plane"
        );

        // 3. Inflate: expands icosphere radially along each vertex's own normal.
        let mut inflate_mesh = SculptMesh::icosphere(1.0, 2);
        let top_idx = inflate_mesh
            .vertices()
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.position.y.total_cmp(&b.position.y))
            .unwrap()
            .0;
        let orig_r = inflate_mesh.vertices()[top_idx].position.length();
        let top_pos = inflate_mesh.vertices()[top_idx].position;
        let inflate_brush = SculptBrush {
            kind: SculptBrushKind::Inflate,
            extent: 0.8,
            strength: 0.8,
            ..SculptBrush::default()
        };
        assert!(inflate_mesh.apply_brush(top_pos, Vec3::Y, Vec3::ZERO, &inflate_brush) > 0);
        assert!(
            inflate_mesh.vertices()[top_idx].position.length() > orig_r + 0.05,
            "Inflate should expand vertices along their own normals"
        );

        // 4. Smooth: relaxes a spike back toward its 1-ring neighbor average.
        let mut smooth_mesh = SculptMesh::plane(4.0, 8);
        smooth_mesh.vertices_mut()[center_idx].position.y = 1.0;
        smooth_mesh.recompute_normals();
        let smooth_brush = SculptBrush {
            kind: SculptBrushKind::Smooth,
            extent: 1.5,
            strength: 0.8,
            ..SculptBrush::default()
        };
        assert!(
            smooth_mesh.apply_brush(Vec3::new(0.0, 1.0, 0.0), Vec3::Y, Vec3::ZERO, &smooth_brush)
                > 0
        );
        assert!(
            smooth_mesh.vertices()[center_idx].position.y < 0.5,
            "Smooth should relax spike down toward neighbor average"
        );

        // 5. Pinch: pulls vertices laterally toward center in the XZ tangent plane.
        let mut pinch_mesh = SculptMesh::plane(4.0, 8);
        let ring_idx = pinch_mesh
            .vertices()
            .iter()
            .position(|v| (v.position - Vec3::new(0.5, 0.0, 0.0)).length() < 1e-5)
            .unwrap();
        let before_x = pinch_mesh.vertices()[ring_idx].position.x;
        let pinch_brush = SculptBrush {
            kind: SculptBrushKind::Pinch,
            extent: 1.5,
            strength: 0.8,
            ..SculptBrush::default()
        };
        assert!(pinch_mesh.apply_brush(Vec3::ZERO, Vec3::Y, Vec3::ZERO, &pinch_brush) > 0);
        assert!(
            pinch_mesh.vertices()[ring_idx].position.x < before_x - 0.05,
            "Pinch should pull neighbor closer to center"
        );
        assert!(
            pinch_mesh.vertices()[ring_idx].position.y.abs() < 1e-6,
            "Pinch should stay on the tangent plane"
        );

        // 6. Flatten: projects displaced vertices toward the (center, normal) plane.
        let mut flat_mesh = SculptMesh::plane(4.0, 8);
        flat_mesh.vertices_mut()[center_idx].position.y = 0.6;
        flat_mesh.recompute_normals();
        let flat_brush = SculptBrush {
            kind: SculptBrushKind::Flatten,
            extent: 1.5,
            strength: 0.8,
            ..SculptBrush::default()
        };
        assert!(flat_mesh.apply_brush(Vec3::ZERO, Vec3::Y, Vec3::ZERO, &flat_brush) > 0);
        assert!(
            flat_mesh.vertices()[center_idx].position.y < 0.35,
            "Flatten should move raised vertex toward y=0 plane"
        );

        // 7. Grab: translates vertices along drag_delta.
        let mut grab_mesh = SculptMesh::plane(4.0, 8);
        let drag = Vec3::new(0.3, 0.4, -0.2);
        let grab_brush = SculptBrush {
            kind: SculptBrushKind::Grab,
            extent: 1.2,
            strength: 1.0,
            ..SculptBrush::default()
        };
        assert!(grab_mesh.apply_brush(Vec3::ZERO, Vec3::Y, drag, &grab_brush) > 0);
        assert!(
            (grab_mesh.vertices()[center_idx].position - drag).length() < 1e-5,
            "Grab at center with strength=1 should translate by exact drag_delta"
        );

        // 8. Crease: pinches tangentially toward center AND indents along -normal.
        let mut crease_mesh = SculptMesh::plane(4.0, 8);
        let crease_brush = SculptBrush {
            kind: SculptBrushKind::Crease,
            extent: 1.5,
            strength: 0.8,
            ..SculptBrush::default()
        };
        assert!(crease_mesh.apply_brush(Vec3::ZERO, Vec3::Y, Vec3::ZERO, &crease_brush) > 0);
        assert!(
            crease_mesh.vertices()[center_idx].position.y < -0.1,
            "Crease should indent center along -normal"
        );
        assert!(
            crease_mesh.vertices()[ring_idx].position.x < 0.5 - 0.02,
            "Crease should pinch nearby vertex toward center"
        );
        assert!(
            crease_mesh.vertices()[ring_idx].position.y < -0.02,
            "Crease should indent nearby vertex along -normal"
        );
    }

    #[test]
    fn symmetry_x_produces_mirrored_deformation_within_1e_5() {
        let mut mesh = SculptMesh::plane(4.0, 8);
        let brush = SculptBrush {
            kind: SculptBrushKind::Draw,
            extent: 0.9,
            strength: 0.75,
            falloff: 1.2,
            invert: false,
            symmetry_x: true,
        };
        let modified = mesh.apply_brush(
            Vec3::new(1.0, 0.0, 0.5),
            Vec3::new(0.2, 1.0, 0.0).normalize(),
            Vec3::ZERO,
            &brush,
        );
        assert!(modified > 0);

        // Every vertex at (x, y, z) must have a mirrored counterpart at (-x, y, z).
        for v in mesh.vertices() {
            let expected = Vec3::new(-v.position.x, v.position.y, v.position.z);
            let min_err = mesh
                .vertices()
                .iter()
                .map(|o| o.position.distance(expected))
                .fold(f32::INFINITY, f32::min);
            assert!(
                min_err < 1e-5,
                "broken X symmetry for {:?}: nearest mirror error {min_err}",
                v.position
            );
        }
    }

    #[test]
    fn undo_redo_restores_exact_positions_and_clears_redo_on_new_stroke() {
        let mut mesh = SculptMesh::subdivided_cube(2.0, 2);
        let original: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();
        assert!(!mesh.can_undo());
        assert!(!mesh.can_redo());

        let brush = SculptBrush {
            kind: SculptBrushKind::Draw,
            extent: 0.8,
            strength: 0.7,
            ..SculptBrush::default()
        };

        // Stroke 1.
        mesh.begin_stroke();
        assert!(mesh.can_undo());
        assert!(!mesh.can_redo());
        assert!(mesh.apply_brush(Vec3::Z, Vec3::Z, Vec3::ZERO, &brush) > 0);
        let after_stroke1: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();
        assert_ne!(after_stroke1, original);

        // Undo restores exact original positions.
        assert!(mesh.undo());
        assert!(!mesh.can_undo());
        assert!(mesh.can_redo());
        let after_undo: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();
        assert_eq!(after_undo, original);

        // Redo restores exact stroke 1 positions.
        assert!(mesh.redo());
        assert!(mesh.can_undo());
        assert!(!mesh.can_redo());
        let after_redo: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();
        assert_eq!(after_redo, after_stroke1);

        // Undo again, then begin a new stroke -> redo stack must clear.
        assert!(mesh.undo());
        assert!(mesh.can_redo());
        mesh.begin_stroke();
        assert!(!mesh.can_redo());
        assert!(!mesh.redo());
    }

    #[test]
    fn ray_hit_intersects_front_face_at_exact_distance_and_misses_cleanly() {
        let mesh = SculptMesh::cube(2.0);
        let hit = mesh
            .ray_hit(Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, -1.0))
            .expect("ray aimed at cube center must hit front face");
        assert!(
            (hit.distance - 4.0).abs() < 1e-5,
            "expected hit distance 4.0, got {}",
            hit.distance
        );
        assert!(
            (hit.position - Vec3::new(0.0, 0.0, 1.0)).length() < 1e-5,
            "expected hit position (0,0,1), got {:?}",
            hit.position
        );
        assert_eq!(hit.face, 0);
        assert!(
            hit.normal.z > 0.5,
            "expected outward +Z normal, got {:?}",
            hit.normal
        );

        let miss = mesh.ray_hit(Vec3::new(5.0, 5.0, 5.0), Vec3::new(0.0, 0.0, -1.0));
        assert!(miss.is_none(), "ray missing cube should return None");
    }

    #[test]
    fn to_glb_round_trips_subdivided_sculpted_mesh_through_model_read() {
        let mut mesh = SculptMesh::subdivided_cube(2.0, 2);
        let brush = SculptBrush {
            kind: SculptBrushKind::Inflate,
            extent: 0.9,
            strength: 0.6,
            symmetry_x: true,
            ..SculptBrush::default()
        };
        mesh.apply_brush(
            Vec3::new(0.6, 0.2, 0.6),
            Vec3::new(0.6, 0.2, 0.6).normalize(),
            Vec3::ZERO,
            &brush,
        );

        let color = Color {
            r: 0.72,
            g: 0.48,
            b: 0.36,
            a: 1.0,
        };
        let look = Look {
            metallic: 0.15,
            roughness: Some(0.55),
            ..Look::default()
        };

        let glb = mesh.to_glb("SculptedClay", color, look);
        assert!(glb.starts_with(b"glTF"));
        assert_eq!(glb.len() % 4, 0);

        let (min_b, max_b) = mesh.bounding_box();
        let expected_size = max_b - min_b;

        let model = Model::read(glb).expect("Model::read must parse sculpted GLB");
        assert!(
            (model.size().x - expected_size.x).abs() < 1e-4
                && (model.size().y - expected_size.y).abs() < 1e-4
                && (model.size().z - expected_size.z).abs() < 1e-4,
            "Model::read size {:?} did not match sculpt bounds {:?}",
            model.size(),
            expected_size
        );
    }

    #[test]
    fn symmetry_x_does_not_double_strength_on_centerline_for_grab_draw_inflate_crease() {
        // Regression test for 252-6: with X symmetry on, a stroke centered at x = 0 must move
        // the centerline vertex by single-stamp strength, matching symmetry_x = false.
        for kind in [
            SculptBrushKind::Grab,
            SculptBrushKind::Draw,
            SculptBrushKind::Inflate,
            SculptBrushKind::Crease,
        ] {
            let mut no_sym = SculptMesh::subdivided_cube(2.0, 2);
            let mut with_sym = no_sym.clone();

            // Pick a vertex right on the x = 0 centerline on the +Z face.
            let center_idx = no_sym
                .vertices
                .iter()
                .enumerate()
                .filter(|(_, v)| v.position.x.abs() < 1e-4 && v.position.z > 0.5)
                .min_by(|(_, a), (_, b)| {
                    a.position.y.abs().partial_cmp(&b.position.y.abs()).unwrap()
                })
                .expect("centerline vertex on +Z face")
                .0;
            let hit = no_sym.vertices[center_idx].position;
            let normal = no_sym.vertices[center_idx].normal;
            let drag = Vec3::new(0.0, 0.1, 0.0);

            let brush_single = SculptBrush {
                kind,
                extent: 0.5,
                strength: 1.0,
                falloff: 1.0,
                invert: false,
                symmetry_x: false,
            };
            let brush_sym = SculptBrush {
                symmetry_x: true,
                ..brush_single
            };

            no_sym.apply_brush(hit, normal, drag, &brush_single);
            with_sym.apply_brush(hit, normal, drag, &brush_sym);

            let d_single = no_sym.vertices[center_idx].position - hit;
            let d_sym = with_sym.vertices[center_idx].position - hit;
            assert!(
                (d_sym - d_single).length() < 1e-4,
                "{kind:?} centerline displacement with symmetry_x must match single stamp: single={d_single:?} sym={d_sym:?}"
            );
        }
    }

    #[test]
    fn tiny_dense_subdivided_cube_computes_accurate_outward_normals() {
        // Regression test for 252-12: subdivided_cube(0.01, 5) has tiny triangles whose cross
        // product squared length is far below 1e-12; normals must still point outward, not Vec3::Y.
        let mesh = SculptMesh::subdivided_cube(0.01, 5);
        assert!(mesh.vertex_count() > 1000);
        let mut checked = 0usize;
        for v in &mesh.vertices {
            let radial = v.position.normalize_or_zero();
            if radial.length_squared() > 0.5 {
                let alignment = v.normal.dot(radial);
                assert!(
                    alignment > 0.7,
                    "tiny dense mesh vertex at {:?} must have outward normal, got {:?} (dot={alignment})",
                    v.position,
                    v.normal
                );
                checked += 1;
            }
        }
        assert!(checked > 1000);
    }

    fn brute_force_ray_hit(mesh: &SculptMesh, origin: Vec3, direction: Vec3) -> Option<SculptHit> {
        let dir = direction.normalize_or_zero();
        if dir == Vec3::ZERO || !origin.is_finite() || !dir.is_finite() {
            return None;
        }
        let mut best_t = f32::INFINITY;
        let mut best_hit = None;
        for (face_idx, face) in mesh.faces().iter().enumerate() {
            if let Some(hit) =
                intersect_face_ray(face, face_idx, mesh.vertices(), origin, dir, best_t)
            {
                if hit.distance < best_t {
                    best_t = hit.distance;
                    best_hit = Some(hit);
                }
            }
        }
        best_hit
    }

    #[test]
    fn sparse_undo_memory_is_under_ten_percent_and_restores_bit_for_bit() {
        // Level-5 subdivided cube has 6,146 vertices and 6,144 quad faces.
        let mut mesh = SculptMesh::subdivided_cube(2.0, 5);
        assert!(
            mesh.vertex_count() >= 6_000,
            "expected >= 6,000 verts, got {}",
            mesh.vertex_count()
        );

        let original_positions: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();
        let original_normals: Vec<Vec3> = mesh.vertices().iter().map(|v| v.normal).collect();

        let hit = mesh
            .pick(Vec3::new(0.0, 0.0, 4.0), Vec3::new(0.0, 0.0, -1.0))
            .expect("center +Z ray must hit dense sphere");

        let brush = SculptBrush {
            kind: SculptBrushKind::Draw,
            extent: 0.22,
            strength: 0.65,
            falloff: 1.0,
            invert: false,
            symmetry_x: false,
        };

        let touched = mesh.apply_brush(hit.position, hit.normal, Vec3::ZERO, &brush);
        assert!(touched > 10, "expected localized vertices to move");
        assert!(
            touched < mesh.vertex_count() / 10,
            "expected localized stroke, got {touched} / {}",
            mesh.vertex_count()
        );
        assert_eq!(mesh.last_undo_touched_vertices(), touched);
        let delta = mesh.last_undo_delta().expect("sparse undo entry");
        assert!(!delta.is_empty());
        assert_eq!(delta.len(), touched);

        let full_snapshot_bytes = mesh.vertex_count() * std::mem::size_of::<Vec3>();
        let sparse_bytes = mesh.undo_memory_bytes();
        println!(
            "sparse_undo_measurement: verts={} touched={} sparse_bytes={} full_snapshot_bytes={} ratio={:.2}%",
            mesh.vertex_count(),
            touched,
            sparse_bytes,
            full_snapshot_bytes,
            (sparse_bytes as f64 / full_snapshot_bytes as f64) * 100.0
        );
        assert!(
            sparse_bytes * 10 < full_snapshot_bytes,
            "expected sparse undo ({sparse_bytes} B) < 10% of full snapshot ({full_snapshot_bytes} B)"
        );

        let sculpted_positions: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();
        assert_ne!(sculpted_positions, original_positions);

        // Verify local normal recomputation matches full-mesh recompute_normals().
        let mut full_norm_check = mesh.clone();
        full_norm_check.recompute_normals();
        for (a, b) in mesh
            .vertices()
            .iter()
            .zip(full_norm_check.vertices().iter())
        {
            assert!(
                (a.normal - b.normal).length() < 1e-6,
                "local normal {:?} diverged from full recompute {:?}",
                a.normal,
                b.normal
            );
        }

        // Undo restores positions bit-for-bit and normals accurately.
        assert!(mesh.undo());
        let restored_positions: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();
        assert_eq!(restored_positions, original_positions);
        for (v, orig_n) in mesh.vertices().iter().zip(original_normals.iter()) {
            assert!(
                (v.normal - *orig_n).length() < 1e-5,
                "restored normal {:?} diverged from original {:?}",
                v.normal,
                orig_n
            );
        }

        // Redo restores sculpted positions bit-for-bit.
        assert!(mesh.redo());
        let redone_positions: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();
        assert_eq!(redone_positions, sculpted_positions);
    }

    #[test]
    fn begin_and_end_stroke_coalesce_multiple_dabs_into_single_undo_step() {
        let mut mesh = SculptMesh::subdivided_cube(2.0, 3);
        let original: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();

        let brush = SculptBrush {
            kind: SculptBrushKind::Draw,
            extent: 0.35,
            strength: 0.5,
            ..SculptBrush::default()
        };

        mesh.begin_stroke();
        let mut sum_touched = 0usize;
        for step in 0..4 {
            let angle = (step as f32 - 1.5) * 0.12;
            let dir = Vec3::new(angle.sin(), 0.0, angle.cos()).normalize();
            let hit = mesh.pick(dir * 4.0, -dir).expect("hit on subdivided cube");
            sum_touched += mesh.apply_brush(hit.position, hit.normal, Vec3::ZERO, &brush);
        }
        let coalesced = mesh.end_stroke();
        assert!(coalesced > 0);
        assert!(
            coalesced < sum_touched,
            "overlapping dabs should deduplicate vertices: coalesced={coalesced}, sum={sum_touched}"
        );
        assert_eq!(mesh.last_undo_touched_vertices(), coalesced);

        let after_stroke: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();
        assert_ne!(after_stroke, original);

        // One single undo reverts all 4 dabs.
        assert!(mesh.undo());
        assert!(!mesh.can_undo());
        assert!(mesh.can_redo());
        let after_undo: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();
        assert_eq!(after_undo, original);

        // One single redo restores all 4 dabs.
        assert!(mesh.redo());
        assert!(mesh.can_undo());
        assert!(!mesh.can_redo());
        let after_redo: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();
        assert_eq!(after_redo, after_stroke);

        // Standalone apply_brush outside begin_stroke/end_stroke pushes its own sparse entry.
        let hit = mesh
            .pick(Vec3::new(0.0, 4.0, 0.0), Vec3::new(0.0, -1.0, 0.0))
            .expect("top hit");
        assert!(mesh.apply_brush(hit.position, hit.normal, Vec3::ZERO, &brush) > 0);
        assert!(mesh.undo());
        let back_to_first_stroke: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();
        assert_eq!(back_to_first_stroke, after_stroke);
    }

    #[test]
    fn bvh_pick_matches_brute_force_before_and_after_strokes_and_undo() {
        let mut mesh = SculptMesh::subdivided_cube(2.0, 3);
        let bvh = mesh.build_bvh();
        assert_eq!(bvh.face_count(), mesh.face_count());
        assert!(bvh.node_count() > 1);

        let rays: Vec<(Vec3, Vec3)> = vec![
            (Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, -1.0)),
            (Vec3::new(0.0, 0.0, -5.0), Vec3::new(0.0, 0.0, 1.0)),
            (Vec3::new(5.0, 0.0, 0.0), Vec3::new(-1.0, 0.0, 0.0)),
            (Vec3::new(-5.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)),
            (Vec3::new(0.0, 5.0, 0.0), Vec3::new(0.0, -1.0, 0.0)),
            (Vec3::new(0.0, -5.0, 0.0), Vec3::new(0.0, 1.0, 0.0)),
            (Vec3::new(3.0, 2.5, 4.0), Vec3::new(-3.0, -2.5, -4.0)),
            (Vec3::new(-2.0, 3.0, 2.0), Vec3::new(1.8, -2.8, -2.0)),
            (Vec3::new(0.25, 0.15, 4.0), Vec3::new(0.0, 0.0, -1.0)),
            (Vec3::new(-0.4, -0.3, 4.0), Vec3::new(0.05, 0.05, -1.0)),
            (Vec3::new(0.7, 0.6, 4.0), Vec3::new(-0.1, -0.1, -1.0)),
            // Grazing / miss rays.
            (Vec3::new(5.0, 5.0, 5.0), Vec3::new(0.0, 0.0, -1.0)),
            (Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, 1.0)),
            (Vec3::new(2.5, 0.0, 4.0), Vec3::new(0.0, 0.0, -1.0)),
            (Vec3::new(0.0, 2.2, 4.0), Vec3::new(0.0, 0.0, -1.0)),
        ];

        let assert_all_rays_match = |m: &SculptMesh, stage: &str| {
            for &(origin, dir) in &rays {
                let bvh_hit = m.pick(origin, dir);
                let ref_hit = brute_force_ray_hit(m, origin, dir);
                match (bvh_hit, ref_hit) {
                    (Some(a), Some(b)) => {
                        assert!(
                            (a.distance - b.distance).abs() < 1e-5,
                            "{stage}: distance mismatch for ray ({origin:?}, {dir:?}): bvh={} ref={}",
                            a.distance,
                            b.distance
                        );
                        assert!(
                            (a.position - b.position).length() < 1e-5,
                            "{stage}: position mismatch: bvh={:?} ref={:?}",
                            a.position,
                            b.position
                        );
                        assert!(
                            (a.normal - b.normal).length() < 1e-4,
                            "{stage}: normal mismatch: bvh={:?} ref={:?}",
                            a.normal,
                            b.normal
                        );
                    }
                    (None, None) => {}
                    (a, b) => panic!(
                        "{stage}: hit/miss mismatch for ray ({origin:?}, {dir:?}): bvh={a:?} ref={b:?}"
                    ),
                }
            }
        };

        // 1. Before any stroke.
        assert_all_rays_match(&mesh, "initial");

        // 2. After outward spike + inward dent (triggers local BVH refit).
        let draw_brush = SculptBrush {
            kind: SculptBrushKind::Draw,
            extent: 0.45,
            strength: 0.9,
            ..SculptBrush::default()
        };
        let hit_front = mesh
            .pick(Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, -1.0))
            .unwrap();
        mesh.apply_brush(
            hit_front.position,
            hit_front.normal,
            Vec3::ZERO,
            &draw_brush,
        );
        let crease_brush = SculptBrush {
            kind: SculptBrushKind::Crease,
            extent: 0.45,
            strength: 0.85,
            ..SculptBrush::default()
        };
        let hit_side = mesh
            .pick(Vec3::new(5.0, 0.0, 0.0), Vec3::new(-1.0, 0.0, 0.0))
            .unwrap();
        mesh.apply_brush(
            hit_side.position,
            hit_side.normal,
            Vec3::ZERO,
            &crease_brush,
        );
        assert_all_rays_match(&mesh, "after_strokes");

        // 3. After undoing both strokes (BVH shrinks back via local refit).
        assert!(mesh.undo());
        assert!(mesh.undo());
        assert_all_rays_match(&mesh, "after_undo");
    }

    #[test]
    fn brush_alpha_modulates_displacement_spatially_compared_to_uniform_stamp() {
        let radial = BrushAlpha::radial_soft(64);
        let scales = BrushAlpha::scales(64);
        let rivet = BrushAlpha::rivet_ring(64);
        let custom = BrushAlpha::from_grid(2, 2, vec![0.0, 1.0, 1.0, 0.0]);

        assert_eq!(radial.sample_uv(-0.1, 0.5), 0.0);
        assert_eq!(radial.sample_uv(1.1, 0.5), 0.0);
        assert_eq!(radial.sample_uv(0.5, f32::NAN), 0.0);
        assert!(radial.sample_uv(0.5, 0.5) > 0.95);
        assert!((custom.sample_uv(0.5, 0.5) - 0.5).abs() < 1e-5);

        let base = SculptMesh::plane(4.0, 32);
        let brush = SculptBrush {
            kind: SculptBrushKind::Draw,
            extent: 1.5,
            strength: 0.8,
            falloff: 0.5,
            invert: false,
            symmetry_x: false,
        };

        let mut uniform_mesh = base.clone();
        let mut radial_mesh = base.clone();
        let mut scales_mesh = base.clone();
        let mut rivet_mesh = base.clone();

        uniform_mesh.apply_brush(Vec3::ZERO, Vec3::Y, Vec3::ZERO, &brush);
        radial_mesh.apply_brush_with_alpha(
            &brush,
            Vec3::ZERO,
            Vec3::Y,
            Vec3::X,
            Vec3::ZERO,
            &radial,
        );
        scales_mesh.apply_brush_with_alpha(
            &brush,
            Vec3::ZERO,
            Vec3::Y,
            Vec3::X,
            Vec3::ZERO,
            &scales,
        );
        rivet_mesh.apply_brush_with_alpha(&brush, Vec3::ZERO, Vec3::Y, Vec3::X, Vec3::ZERO, &rivet);

        // Radial soft alpha attenuates outer vertices more strongly than uniform stamp.
        let uniform_sum: f32 = uniform_mesh.vertices().iter().map(|v| v.position.y).sum();
        let radial_sum: f32 = radial_mesh.vertices().iter().map(|v| v.position.y).sum();
        assert!(radial_sum > 0.0);
        assert!(
            radial_sum < uniform_sum * 0.85,
            "radial_soft alpha should attenuate footprint: radial_sum={radial_sum}, uniform_sum={uniform_sum}"
        );

        // Scales alpha creates clear spatial difference compared to both uniform and radial_soft.
        let scales_diff: f32 = scales_mesh
            .vertices()
            .iter()
            .zip(uniform_mesh.vertices().iter())
            .map(|(a, b)| (a.position.y - b.position.y).abs())
            .sum();
        let scales_vs_radial_diff: f32 = scales_mesh
            .vertices()
            .iter()
            .zip(radial_mesh.vertices().iter())
            .map(|(a, b)| (a.position.y - b.position.y).abs())
            .sum();
        assert!(scales_diff > 1.0, "scales must differ from uniform stamp");
        assert!(
            scales_vs_radial_diff > 0.5,
            "scales must modulate spatially relative to radial_soft"
        );

        // Rivet ring peaks on the ring perimeter (~0.62 * extent) rather than the center.
        let center_y = rivet_mesh
            .vertices()
            .iter()
            .min_by(|a, b| {
                a.position
                    .x
                    .hypot(a.position.z)
                    .total_cmp(&b.position.x.hypot(b.position.z))
            })
            .unwrap()
            .position
            .y;
        let ring_max_y = rivet_mesh
            .vertices()
            .iter()
            .filter(|v| {
                let r = v.position.x.hypot(v.position.z);
                r > 0.6 && r < 1.2
            })
            .map(|v| v.position.y)
            .fold(0.0_f32, f32::max);
        assert!(
            ring_max_y > center_y + 0.05,
            "rivet_ring should raise ring bosses above center: ring_max={ring_max_y}, center={center_y}"
        );
    }

    #[test]
    fn sculpt_layers_support_visibility_strength_scaling_and_flattening() {
        let mut mesh = SculptMesh::plane(4.0, 16);
        let base_positions: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();

        let detail_idx = mesh.add_layer("Detail");
        assert_eq!(detail_idx, 0);
        assert_eq!(mesh.layers().len(), 1);
        mesh.set_active_layer(Some(detail_idx));
        assert_eq!(mesh.active_layer(), Some(0));

        let brush = SculptBrush {
            kind: SculptBrushKind::Draw,
            extent: 1.0,
            strength: 0.8,
            ..SculptBrush::default()
        };
        let modified = mesh.apply_brush(Vec3::ZERO, Vec3::Y, Vec3::ZERO, &brush);
        assert!(modified > 0);
        assert_eq!(mesh.layers()[0].displacements.len(), modified);

        let full_positions: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();
        let center_idx = mesh
            .vertices()
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                a.position
                    .x
                    .hypot(a.position.z)
                    .total_cmp(&b.position.x.hypot(b.position.z))
            })
            .unwrap()
            .0;
        let full_y = full_positions[center_idx].y;
        assert!(full_y > 0.1);

        // Hiding the layer restores exact base positions.
        mesh.set_layer_visibility(detail_idx, false);
        let hidden_positions: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();
        assert_eq!(hidden_positions, base_positions);

        // Showing the layer restores full height.
        mesh.set_layer_visibility(detail_idx, true);
        let shown_positions: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();
        assert_eq!(shown_positions, full_positions);

        // Strength scaling 0.5 vs 1.0 scales live displacement linearly.
        mesh.set_layer_strength(detail_idx, 0.5);
        let half_y = mesh.vertices()[center_idx].position.y;
        assert!(
            (half_y - full_y * 0.5).abs() < 1e-5,
            "expected half strength height {}, got {half_y}",
            full_y * 0.5
        );
        mesh.set_layer_strength(detail_idx, 1.0);
        assert!((mesh.vertices()[center_idx].position.y - full_y).abs() < 1e-5);

        // Add a hidden second layer, then flatten: only visible layer bakes into base.
        let hidden_layer = mesh.add_layer("HiddenDraft");
        mesh.set_active_layer(Some(hidden_layer));
        mesh.apply_brush(Vec3::new(1.0, 0.0, 0.0), Vec3::Y, Vec3::ZERO, &brush);
        mesh.set_layer_visibility(hidden_layer, false);

        let before_flatten: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();
        assert_eq!(before_flatten, full_positions);

        mesh.flatten_layers();
        assert!(mesh.layers().is_empty());
        assert_eq!(mesh.active_layer(), None);
        let after_flatten: Vec<Vec3> = mesh.vertices().iter().map(|v| v.position).collect();
        assert_eq!(after_flatten, before_flatten);
    }

    #[test]
    fn from_parts_recomputes_missing_normals_preserves_valid_ones_and_supports_sculpting() {
        // 1. Quad with zero normals -> recomputes outward +Y normals automatically.
        let verts_zero = vec![
            SculptVertex {
                position: Vec3::new(-1.0, 0.0, -1.0),
                normal: Vec3::ZERO,
                uv: [0.0, 0.0],
                mask: 0.0,
            },
            SculptVertex {
                position: Vec3::new(-1.0, 0.0, 1.0),
                normal: Vec3::ZERO,
                uv: [0.0, 1.0],
                mask: 0.0,
            },
            SculptVertex {
                position: Vec3::new(1.0, 0.0, 1.0),
                normal: Vec3::ZERO,
                uv: [1.0, 1.0],
                mask: 0.0,
            },
            SculptVertex {
                position: Vec3::new(1.0, 0.0, -1.0),
                normal: Vec3::ZERO,
                uv: [1.0, 0.0],
                mask: 0.0,
            },
        ];
        let faces = vec![vec![0, 1, 2, 3]];
        let mut mesh = SculptMesh::from_parts(verts_zero, faces.clone());
        assert_eq!(mesh.vertex_count(), 4);
        assert_eq!(mesh.face_count(), 1);
        assert!(!mesh.can_undo());
        assert!(mesh.layers().is_empty());
        for v in mesh.vertices() {
            assert!(
                (v.normal - Vec3::Y).length() < 1e-5,
                "expected recomputed +Y normal, got {:?}",
                v.normal
            );
        }

        // Ray pick & brush work immediately on from_parts meshes.
        let hit = mesh
            .pick(Vec3::new(0.0, 3.0, 0.0), Vec3::new(0.0, -1.0, 0.0))
            .expect("ray must hit from_parts quad");
        assert!((hit.distance - 3.0).abs() < 1e-5);
        let brush = SculptBrush {
            kind: SculptBrushKind::Draw,
            extent: 2.0,
            strength: 0.5,
            ..SculptBrush::default()
        };
        assert!(mesh.apply_brush(hit.position, hit.normal, Vec3::ZERO, &brush) > 0);

        // 2. Mixed valid and near-zero normals: preserve valid custom normals, fix near-zero.
        let custom_normal = Vec3::new(0.3, 0.9, 0.1).normalize();
        let verts_mixed = vec![
            SculptVertex {
                position: Vec3::new(-1.0, 0.0, -1.0),
                normal: custom_normal,
                uv: [0.0, 0.0],
                mask: 0.0,
            },
            SculptVertex {
                position: Vec3::new(-1.0, 0.0, 1.0),
                normal: Vec3::ZERO,
                uv: [0.0, 1.0],
                mask: 0.0,
            },
            SculptVertex {
                position: Vec3::new(1.0, 0.0, 1.0),
                normal: custom_normal,
                uv: [1.0, 1.0],
                mask: 0.0,
            },
            SculptVertex {
                position: Vec3::new(1.0, 0.0, -1.0),
                normal: Vec3::ZERO,
                uv: [1.0, 0.0],
                mask: 0.0,
            },
        ];
        let mixed = SculptMesh::from_parts(verts_mixed, faces);
        assert!((mixed.vertices()[0].normal - custom_normal).length() < 1e-6);
        assert!((mixed.vertices()[1].normal - Vec3::Y).length() < 1e-5);
        assert!((mixed.vertices()[2].normal - custom_normal).length() < 1e-6);
        assert!((mixed.vertices()[3].normal - Vec3::Y).length() < 1e-5);
    }
}
