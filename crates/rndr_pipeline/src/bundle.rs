//! Physics collision proxy generation, Forsyth vertex-cache optimization, and
//! multi-LOD streaming asset bundles for `rndr_pipeline`.

use glam::Vec3;
use serde::{Deserialize, Serialize};

/// Default post-transform LRU vertex cache capacity used by [`optimize_vertex_cache`].
const FORSYTH_CACHE_SIZE: usize = 32;

/// Forsyth cache-position decay exponent.
const FORSYTH_CACHE_DECAY_POWER: f32 = 1.5;

/// Fixed cache score assigned to the 3 most recently emitted triangle vertices.
const FORSYTH_LAST_TRI_SCORE: f32 = 0.75;

/// Multiplier for the vertex valence bonus term.
const FORSYTH_VALENCE_BOOST_SCALE: f32 = 2.0;

/// Exponent for the vertex valence bonus term (`active_tris^-0.5`).
const FORSYTH_VALENCE_BOOST_POWER: f32 = 0.5;

// =============================================================================
// 1. Forsyth Linear-Speed Vertex Cache Optimizer & ACMR Telemetry
// =============================================================================

/// Computes the Average Cache Miss Ratio (ACMR) for an indexed triangle list
/// simulated against an LRU post-transform vertex cache of capacity `cache_size`.
///
/// Returns `0.0` when `indices` contains fewer than 3 indices (zero triangles).
/// Lower values indicate better vertex reuse (`0.5..=1.0` for well-ordered
/// closed meshes; `3.0` when every triangle vertex misses the cache).
pub fn compute_acmr(indices: &[u32], cache_size: usize) -> f32 {
    let (tris, _) = indices.as_chunks::<3>();
    if tris.is_empty() {
        return 0.0;
    }
    if cache_size == 0 {
        return 3.0;
    }

    let mut cache: Vec<u32> = Vec::with_capacity(cache_size);
    let mut misses: usize = 0;

    for &[a, b, c] in tris {
        for v in [a, b, c] {
            if let Some(pos) = cache.iter().position(|&entry| entry == v) {
                cache[..=pos].rotate_right(1);
            } else {
                misses += 1;
                if cache.len() == cache_size {
                    cache.pop();
                }
                cache.insert(0, v);
            }
        }
    }

    misses as f32 / tris.len() as f32
}

/// Computes the Forsyth vertex score for a vertex at LRU position `cache_pos`
/// (`-1` when not cached) with `active_tris` un-emitted incident triangles.
#[inline]
fn forsyth_vertex_score(cache_pos: i32, active_tris: u32) -> f32 {
    if active_tris == 0 {
        return -1.0;
    }

    let cache_score = if cache_pos < 0 {
        0.0
    } else if cache_pos < 3 {
        FORSYTH_LAST_TRI_SCORE
    } else {
        let scaler = 1.0 / (FORSYTH_CACHE_SIZE - 3) as f32;
        let normalized = (1.0 - (cache_pos - 3) as f32 * scaler).clamp(0.0, 1.0);
        normalized.powf(FORSYTH_CACHE_DECAY_POWER)
    };

    let valence_boost = (active_tris as f32).powf(-FORSYTH_VALENCE_BOOST_POWER);
    cache_score + FORSYTH_VALENCE_BOOST_SCALE * valence_boost
}

/// Extracts up to 3 unique vertex indices belonging to a single triangle while
/// preserving encounter order.
#[inline]
fn unique_tri_verts(tri: [u32; 3]) -> ([u32; 3], usize) {
    let mut out = [0u32; 3];
    let mut len = 0usize;
    for v in tri {
        if !out[..len].contains(&v) {
            out[len] = v;
            len += 1;
        }
    }
    (out, len)
}

/// Reorders triangle indices using Tom Forsyth's deterministic linear-speed
/// post-transform vertex-cache optimization algorithm (`cache_size = 32`).
///
/// The output preserves the exact triangle count, exact vertex indices, and
/// exact counter-clockwise winding order of every triangle while minimizing
/// vertex-shader cache misses.
pub fn optimize_vertex_cache(indices: &[u32], vertex_count: usize) -> Vec<u32> {
    let (tris, _) = indices.as_chunks::<3>();
    let tri_count = tris.len();
    if tri_count == 0 {
        return Vec::new();
    }

    let max_index = tris
        .iter()
        .flat_map(|t| t.iter().copied())
        .max()
        .map_or(0, |m| m as usize + 1);
    let v_count = vertex_count.max(max_index);

    // Count active incident triangles per vertex (deduplicated per triangle).
    let mut active_tris = vec![0u32; v_count];
    for &tri in tris {
        let (uverts, ulen) = unique_tri_verts(tri);
        for &v in &uverts[..ulen] {
            active_tris[v as usize] += 1;
        }
    }

    // Build deterministic CSR vertex -> triangle adjacency table.
    let mut offsets = vec![0usize; v_count + 1];
    for v in 0..v_count {
        offsets[v + 1] = offsets[v] + active_tris[v] as usize;
    }
    let mut write_cursor = offsets[..v_count].to_vec();
    let mut vert_tris = vec![0usize; offsets[v_count]];
    for (ti, &tri) in tris.iter().enumerate() {
        let (uverts, ulen) = unique_tri_verts(tri);
        for &v in &uverts[..ulen] {
            let slot = write_cursor[v as usize];
            vert_tris[slot] = ti;
            write_cursor[v as usize] = slot + 1;
        }
    }

    // Initialize vertex and triangle scores.
    let mut cache_pos = vec![-1i32; v_count];
    let mut vert_score: Vec<f32> = active_tris
        .iter()
        .map(|&count| forsyth_vertex_score(-1, count))
        .collect();

    let mut tri_added = vec![false; tri_count];
    let mut tri_score = vec![0.0f32; tri_count];
    let mut best_tri: Option<usize> = None;
    let mut best_score = f32::NEG_INFINITY;

    for (ti, &tri) in tris.iter().enumerate() {
        let (uverts, ulen) = unique_tri_verts(tri);
        let mut s = 0.0f32;
        for &v in &uverts[..ulen] {
            s += vert_score[v as usize];
        }
        tri_score[ti] = s;
        if best_tri.is_none() || s > best_score {
            best_score = s;
            best_tri = Some(ti);
        }
    }

    let mut lru: Vec<u32> = Vec::with_capacity(FORSYTH_CACHE_SIZE + 3);
    let mut next_lru: Vec<u32> = Vec::with_capacity(FORSYTH_CACHE_SIZE + 3);
    let mut out = Vec::with_capacity(tri_count * 3);
    let mut scan_cursor = 0usize;

    for _ in 0..tri_count {
        let chosen = match best_tri {
            Some(ti) if !tri_added[ti] => ti,
            _ => {
                while scan_cursor < tri_count && tri_added[scan_cursor] {
                    scan_cursor += 1;
                }
                let mut fallback_tri = scan_cursor;
                let mut fallback_score = f32::NEG_INFINITY;
                let mut inspected = 0usize;
                for ti in scan_cursor..tri_count {
                    if tri_added[ti] {
                        continue;
                    }
                    let s = tri_score[ti];
                    if s > fallback_score {
                        fallback_score = s;
                        fallback_tri = ti;
                    }
                    inspected += 1;
                    if inspected >= 256 {
                        break;
                    }
                }
                fallback_tri
            }
        };

        let tri = tris[chosen];
        out.extend_from_slice(&tri);
        tri_added[chosen] = true;

        let (uverts, ulen) = unique_tri_verts(tri);
        for &v in &uverts[..ulen] {
            active_tris[v as usize] = active_tris[v as usize].saturating_sub(1);
        }

        // Move triangle vertices to the front of the LRU cache and preserve relative order.
        next_lru.clear();
        for &v in &uverts[..ulen] {
            next_lru.push(v);
        }
        for &v in &lru {
            if !uverts[..ulen].contains(&v) {
                next_lru.push(v);
            }
        }
        std::mem::swap(&mut lru, &mut next_lru);

        // Pass 1: update vertex scores (including evicted entries) and propagate deltas.
        for (pos, &v) in lru.iter().enumerate() {
            let vi = v as usize;
            let new_pos = if pos < FORSYTH_CACHE_SIZE {
                pos as i32
            } else {
                -1
            };
            cache_pos[vi] = new_pos;
            let old_s = vert_score[vi];
            let new_s = forsyth_vertex_score(new_pos, active_tris[vi]);
            vert_score[vi] = new_s;
            let delta = new_s - old_s;
            if delta != 0.0 {
                for &adj_tri in &vert_tris[offsets[vi]..offsets[vi + 1]] {
                    if !tri_added[adj_tri] {
                        tri_score[adj_tri] += delta;
                    }
                }
            }
        }

        lru.truncate(FORSYTH_CACHE_SIZE);

        // Pass 2: select the highest-scoring un-emitted triangle touching the live cache.
        best_tri = None;
        best_score = f32::NEG_INFINITY;
        for &v in &lru {
            let vi = v as usize;
            if active_tris[vi] == 0 {
                continue;
            }
            for &adj_tri in &vert_tris[offsets[vi]..offsets[vi + 1]] {
                if tri_added[adj_tri] {
                    continue;
                }
                let s = tri_score[adj_tri];
                let better = match best_tri {
                    None => true,
                    Some(prev) => s > best_score || (s == best_score && adj_tri < prev),
                };
                if better {
                    best_score = s;
                    best_tri = Some(adj_tri);
                }
            }
        }
    }

    out
}

// =============================================================================
// 2. Automatic Physics Collision Proxy Generator
// =============================================================================

/// Tight sampled convex hull point cloud ready for `rndr_game::ColliderShape::ConvexHull`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConvexHullProxy {
    /// Sampled convex support vertices in local mesh space.
    pub points: Vec<Vec3>,
    /// Axis-aligned bounding box `[min, max]` of the hull proxy.
    pub bounds: [Vec3; 2],
}

/// Single axis-aligned bounding box part inside a compound physics collider
/// ready for `rndr_game::ColliderShape::Compound`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CompoundBoxPart {
    /// Local-space box center.
    pub center: Vec3,
    /// Non-negative local-space box half-extents `(hx, hy, hz)`.
    pub half_extents: Vec3,
}

/// Tunable budgets for automatic collision proxy generation.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProxyBuildConfig {
    /// Maximum number of vertices emitted in [`ConvexHullProxy::points`].
    pub max_hull_points: usize,
    /// Maximum number of sub-boxes emitted in [`CollisionProxy::compound_boxes`].
    pub max_compound_parts: usize,
    /// Minimum triangle count required in each sub-box before splitting a cluster.
    pub min_triangles_per_part: usize,
}

impl Default for ProxyBuildConfig {
    fn default() -> Self {
        Self {
            max_hull_points: 48,
            max_compound_parts: 8,
            min_triangles_per_part: 12,
        }
    }
}

/// Complete automatic collision proxy bundle pairing tight AABB, bounding sphere,
/// convex hull point set, and compound box decomposition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CollisionProxy {
    /// Axis-aligned bounding box `[min, max]` of the source mesh.
    pub bounds: [Vec3; 2],
    /// Center of the bounding volume.
    pub bounding_center: Vec3,
    /// Maximum distance from [`Self::bounding_center`] to any mesh vertex.
    pub bounding_extent: f32,
    /// Convex hull proxy suitable for dynamic rigid bodies.
    pub convex_hull: ConvexHullProxy,
    /// Compound AABB decomposition suitable for concave or L-shaped rigid bodies.
    pub compound_boxes: Vec<CompoundBoxPart>,
}

/// Computes the tight axis-aligned bounding box `[min, max]` of all finite points.
fn compute_bounds(positions: &[Vec3]) -> Option<[Vec3; 2]> {
    let mut min_p = Vec3::splat(f32::INFINITY);
    let mut max_p = Vec3::splat(f32::NEG_INFINITY);
    let mut any = false;
    for &p in positions {
        if !p.is_finite() {
            continue;
        }
        min_p = min_p.min(p);
        max_p = max_p.max(p);
        any = true;
    }
    any.then_some([min_p, max_p])
}

/// Builds a deterministic convex hull vertex sample from `positions` bounded by
/// `max_points`.
///
/// Sampling proceeds in three deterministic phases:
/// 1. The 6 cardinal axis extrema (`±X, ±Y, ±Z`) so the hull tightly encloses
///    the mesh bounding box extrema.
/// 2. 20 additional octahedral/cube diagonal directions (completing all 26
///    discrete cube directions) plus 12 golden-ratio icosahedral directions.
/// 3. Iterative farthest-point expansion up to `max_points`, deduplicating
///    near-coincident vertices using a scale-relative epsilon.
pub fn build_convex_hull_proxy(positions: &[Vec3], max_points: usize) -> ConvexHullProxy {
    let Some(mesh_bounds) = compute_bounds(positions) else {
        return ConvexHullProxy {
            points: Vec::new(),
            bounds: [Vec3::ZERO, Vec3::ZERO],
        };
    };

    if max_points == 0 {
        return ConvexHullProxy {
            points: Vec::new(),
            bounds: mesh_bounds,
        };
    }

    let diag = (mesh_bounds[1] - mesh_bounds[0]).length();
    let eps = (diag * 1e-4).max(1e-6);
    let eps_sq = eps * eps;

    let mut selected: Vec<Vec3> = Vec::with_capacity(max_points.min(positions.len()));

    let try_push = |candidate: Vec3, out: &mut Vec<Vec3>| {
        if out.len() >= max_points || !candidate.is_finite() {
            return;
        }
        if out
            .iter()
            .all(|&existing| existing.distance_squared(candidate) > eps_sq)
        {
            out.push(candidate);
        }
    };

    let extremal_point = |dir: Vec3| -> Option<Vec3> {
        let mut best_dot = f32::NEG_INFINITY;
        let mut best_pt: Option<Vec3> = None;
        for &p in positions {
            if !p.is_finite() {
                continue;
            }
            let d = p.dot(dir);
            if d > best_dot {
                best_dot = d;
                best_pt = Some(p);
            }
        }
        best_pt
    };

    // Phase 1: 6 axis extrema so the hull always captures tight AABB extrema.
    const AXIS_DIRS: [Vec3; 6] = [
        Vec3::X,
        Vec3::NEG_X,
        Vec3::Y,
        Vec3::NEG_Y,
        Vec3::Z,
        Vec3::NEG_Z,
    ];
    for dir in AXIS_DIRS {
        if selected.len() >= max_points {
            break;
        }
        if let Some(pt) = extremal_point(dir) {
            try_push(pt, &mut selected);
        }
    }

    // Phase 2: 20 remaining octahedral/cube directions (26 total with axes) +
    // 12 golden-ratio icosahedral directions.
    let phi = 0.5 * (1.0 + 5.0_f32.sqrt());
    let mut probe_dirs: Vec<Vec3> = Vec::with_capacity(32);
    for sx in [-1.0_f32, 0.0, 1.0] {
        for sy in [-1.0_f32, 0.0, 1.0] {
            for sz in [-1.0_f32, 0.0, 1.0] {
                let non_zero =
                    usize::from(sx != 0.0) + usize::from(sy != 0.0) + usize::from(sz != 0.0);
                if non_zero >= 2 {
                    probe_dirs.push(Vec3::new(sx, sy, sz).normalize());
                }
            }
        }
    }
    for s1 in [-1.0_f32, 1.0] {
        for s2 in [-1.0_f32, 1.0] {
            probe_dirs.push(Vec3::new(0.0, s1, s2 * phi).normalize());
            probe_dirs.push(Vec3::new(s1, s2 * phi, 0.0).normalize());
            probe_dirs.push(Vec3::new(s2 * phi, 0.0, s1).normalize());
        }
    }

    for dir in probe_dirs {
        if selected.len() >= max_points {
            break;
        }
        if let Some(pt) = extremal_point(dir) {
            try_push(pt, &mut selected);
        }
    }

    // Phase 3: iterative farthest-point expansion up to `max_points`.
    while selected.len() < max_points {
        let mut best_dist_sq = eps_sq;
        let mut best_pt: Option<Vec3> = None;
        for &p in positions {
            if !p.is_finite() {
                continue;
            }
            let min_d2 = selected
                .iter()
                .map(|&s| s.distance_squared(p))
                .fold(f32::INFINITY, f32::min);
            if min_d2 > best_dist_sq {
                best_dist_sq = min_d2;
                best_pt = Some(p);
            }
        }
        match best_pt {
            Some(pt) => selected.push(pt),
            None => break,
        }
    }

    let bounds = compute_bounds(&selected).unwrap_or(mesh_bounds);
    ConvexHullProxy {
        points: selected,
        bounds,
    }
}

/// Internal triangle record used during BVH-style compound box partitioning.
#[derive(Clone, Copy)]
struct TriBoxRecord {
    min_p: Vec3,
    max_p: Vec3,
    centroid: Vec3,
    orig_index: usize,
}

/// Computes the union AABB `[min, max]` of a non-empty triangle slice.
fn cluster_bounds(cluster: &[TriBoxRecord]) -> [Vec3; 2] {
    let mut min_p = Vec3::splat(f32::INFINITY);
    let mut max_p = Vec3::splat(f32::NEG_INFINITY);
    for rec in cluster {
        min_p = min_p.min(rec.min_p);
        max_p = max_p.max(rec.max_p);
    }
    [min_p, max_p]
}

/// Computes a deterministic split priority score for a cluster based on its
/// AABB volume (falling back to surface area / diagonal length for flat shapes).
fn cluster_split_score(bounds: [Vec3; 2]) -> f32 {
    let size = (bounds[1] - bounds[0]).max(Vec3::ZERO);
    let vol = size.x * size.y * size.z;
    if vol > 1e-12 {
        vol
    } else {
        let area = size.x * size.y + size.y * size.z + size.z * size.x;
        if area > 1e-12 {
            area
        } else {
            size.length()
        }
    }
}

/// Returns the 3 coordinate axis indices `[0, 1, 2]` sorted from longest to
/// shortest AABB extent (tie-breaking `X > Y > Z`).
fn axes_longest_first(bounds: [Vec3; 2]) -> [usize; 3] {
    let size = (bounds[1] - bounds[0]).max(Vec3::ZERO);
    let dims = [size.x, size.y, size.z];
    let mut axes = [0usize, 1, 2];
    axes.sort_by(|&a, &b| dims[b].total_cmp(&dims[a]).then_with(|| a.cmp(&b)));
    axes
}

/// Evaluates a candidate split of a sorted cluster at `split_at` and returns
/// the combined bounding score of the two halves (`left_score + right_score`).
fn split_combined_score(sorted: &[TriBoxRecord], split_at: usize) -> f32 {
    let left_score = cluster_split_score(cluster_bounds(&sorted[..split_at]));
    let right_score = cluster_split_score(cluster_bounds(&sorted[split_at..]));
    left_score + right_score
}

/// Finds the best deterministic longest-axis centroid split (evaluating both
/// triangle-count median and spatial midpoint cuts) for `cluster`, returning
/// `(axis, split_index, volume_gain)` when the split strictly reduces bounding volume.
fn best_cluster_split(cluster: &[TriBoxRecord], min_cluster: usize) -> Option<(usize, usize, f32)> {
    let n = cluster.len();
    if n < min_cluster * 2 {
        return None;
    }

    let bounds = cluster_bounds(cluster);
    let parent_score = cluster_split_score(bounds);
    if parent_score <= 1e-12 {
        return None;
    }

    let ordered_axes = axes_longest_first(bounds);
    let mut best: Option<(usize, usize, f32)> = None;
    let mut scratch: Vec<TriBoxRecord> = Vec::with_capacity(n);

    for axis in ordered_axes {
        let mut cmin = f32::INFINITY;
        let mut cmax = f32::NEG_INFINITY;
        for rec in cluster {
            let v = rec.centroid[axis];
            cmin = cmin.min(v);
            cmax = cmax.max(v);
        }
        if cmax - cmin <= 1e-6 {
            continue;
        }

        scratch.clear();
        scratch.extend_from_slice(cluster);
        scratch.sort_by(|a, b| {
            a.centroid[axis]
                .total_cmp(&b.centroid[axis])
                .then_with(|| a.orig_index.cmp(&b.orig_index))
        });

        // Candidate 1: exact triangle-count median.
        let median_idx = n / 2;
        // Candidate 2: spatial midpoint on centroids (clamped to respect `min_cluster`).
        let mid_val = 0.5 * (cmin + cmax);
        let spatial_idx = scratch
            .partition_point(|rec| rec.centroid[axis] < mid_val)
            .clamp(min_cluster, n - min_cluster);

        for cut in [median_idx, spatial_idx] {
            if cut < min_cluster || n - cut < min_cluster {
                continue;
            }
            let combined = split_combined_score(&scratch, cut);
            let gain = parent_score - combined;
            if gain > parent_score * 0.01 {
                let replace = match best {
                    None => true,
                    Some((_, _, prev_gain)) => gain > prev_gain,
                };
                if replace {
                    best = Some((axis, cut, gain));
                }
            }
        }
    }

    best
}

/// Decomposes a triangle mesh into up to `max_parts` tight axis-aligned
/// [`CompoundBoxPart`] sub-boxes using deterministic top-down recursive
/// longest-axis spatial partitioning over triangle centroids.
///
/// Each split requires at least `2 * min_tris.max(1)` triangles in the parent
/// cluster and is committed only when it strictly reduces the combined bounding
/// volume, ensuring compound proxies are always tighter than or equal to the
/// single outer AABB.
pub fn build_compound_box_proxy(
    positions: &[Vec3],
    indices: &[u32],
    max_parts: usize,
    min_tris: usize,
) -> Vec<CompoundBoxPart> {
    if positions.is_empty() || max_parts == 0 {
        return Vec::new();
    }

    let (tris, _) = indices.as_chunks::<3>();
    let mut records: Vec<TriBoxRecord> = Vec::with_capacity(tris.len());
    for (ti, &[a, b, c]) in tris.iter().enumerate() {
        let (Some(&pa), Some(&pb), Some(&pc)) = (
            positions.get(a as usize),
            positions.get(b as usize),
            positions.get(c as usize),
        ) else {
            continue;
        };
        if !pa.is_finite() || !pb.is_finite() || !pc.is_finite() {
            continue;
        }
        let min_p = pa.min(pb).min(pc);
        let max_p = pa.max(pb).max(pc);
        let centroid = (pa + pb + pc) * (1.0 / 3.0);
        records.push(TriBoxRecord {
            min_p,
            max_p,
            centroid,
            orig_index: ti,
        });
    }

    if records.is_empty() {
        return Vec::new();
    }

    let min_cluster = min_tris.max(1);
    let mut clusters: Vec<Vec<TriBoxRecord>> = Vec::with_capacity(max_parts);
    clusters.push(records);

    while clusters.len() < max_parts {
        let mut best_choice: Option<(usize, usize, usize, f32)> = None;
        for (ci, cluster) in clusters.iter().enumerate() {
            if let Some((axis, cut, gain)) = best_cluster_split(cluster, min_cluster) {
                let better = match best_choice {
                    None => true,
                    Some((_, _, _, prev_gain)) => gain > prev_gain,
                };
                if better {
                    best_choice = Some((ci, axis, cut, gain));
                }
            }
        }

        let Some((split_idx, chosen_axis, cut, _)) = best_choice else {
            break;
        };

        let mut cluster = clusters.remove(split_idx);
        cluster.sort_by(|a, b| {
            a.centroid[chosen_axis]
                .total_cmp(&b.centroid[chosen_axis])
                .then_with(|| a.orig_index.cmp(&b.orig_index))
        });

        let right = cluster.split_off(cut);
        clusters.insert(split_idx, right);
        clusters.insert(split_idx, cluster);
    }

    clusters
        .into_iter()
        .map(|cluster| {
            let [bmin, bmax] = cluster_bounds(&cluster);
            let center = (bmin + bmax) * 0.5;
            let half_extents = ((bmax - bmin) * 0.5).max(Vec3::ZERO);
            CompoundBoxPart {
                center,
                half_extents,
            }
        })
        .collect()
}

impl CollisionProxy {
    /// Builds a complete [`CollisionProxy`] from mesh vertex positions, triangle
    /// indices, and proxy budgets.
    pub fn from_mesh(positions: &[Vec3], indices: &[u32], config: &ProxyBuildConfig) -> Self {
        let bounds = compute_bounds(positions).unwrap_or([Vec3::ZERO, Vec3::ZERO]);
        let bounding_center = (bounds[0] + bounds[1]) * 0.5;
        let bounding_extent = positions
            .iter()
            .filter(|p| p.is_finite())
            .map(|&p| p.distance(bounding_center))
            .fold(0.0_f32, f32::max);
        let convex_hull = build_convex_hull_proxy(positions, config.max_hull_points);
        let compound_boxes = build_compound_box_proxy(
            positions,
            indices,
            config.max_compound_parts,
            config.min_triangles_per_part,
        );

        Self {
            bounds,
            bounding_center,
            bounding_extent,
            convex_hull,
            compound_boxes,
        }
    }
}

// =============================================================================
// 3. Multi-LOD Streaming Asset Bundle & PBR Surface Hints
// =============================================================================

/// Optional extended PBR surface shading hints attached to a [`StreamingAssetBundle`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PbrSurfaceHints {
    /// Clearcoat layer intensity (`0.0..=1.0`).
    pub clearcoat_factor: f32,
    /// Clearcoat microsurface roughness (`0.0..=1.0`).
    pub clearcoat_roughness: f32,
    /// Linear RGB grazing sheen tint for cloth and velvet surfaces.
    pub sheen_color: [f32; 3],
    /// Sheen lobe roughness (`0.0..=1.0`).
    pub sheen_roughness: f32,
    /// Brushed-metal / hair specular anisotropy strength (`0.0..=1.0`).
    pub anisotropy_strength: f32,
    /// Anisotropy tangent rotation angle in radians.
    pub anisotropy_rotation: f32,
    /// Subsurface scattering intensity (`0.0..=1.0`).
    pub subsurface_strength: f32,
    /// Linear RGB subsurface scatter tint.
    pub subsurface_color: [f32; 3],
    /// Characteristic subsurface scatter distance in world units.
    pub subsurface_extent: f32,
}

impl From<rndr_character::PbrExtensions> for PbrSurfaceHints {
    fn from(ext: rndr_character::PbrExtensions) -> Self {
        Self {
            clearcoat_factor: ext.clearcoat_factor,
            clearcoat_roughness: ext.clearcoat_roughness,
            sheen_color: ext.sheen_color,
            sheen_roughness: ext.sheen_roughness,
            anisotropy_strength: ext.anisotropy_strength,
            anisotropy_rotation: ext.anisotropy_rotation,
            subsurface_strength: ext.subsurface_strength,
            subsurface_color: ext.subsurface_color,
            subsurface_extent: ext.subsurface_extent,
        }
    }
}

impl From<PbrSurfaceHints> for rndr_character::PbrExtensions {
    fn from(hints: PbrSurfaceHints) -> Self {
        Self {
            clearcoat_factor: hints.clearcoat_factor,
            clearcoat_roughness: hints.clearcoat_roughness,
            sheen_color: hints.sheen_color,
            sheen_roughness: hints.sheen_roughness,
            anisotropy_strength: hints.anisotropy_strength,
            anisotropy_rotation: hints.anisotropy_rotation,
            subsurface_strength: hints.subsurface_strength,
            subsurface_color: hints.subsurface_color,
            subsurface_extent: hints.subsurface_extent,
        }
    }
}

/// Per-LOD streaming metadata and vertex-cache optimization telemetry inside a
/// [`StreamingAssetBundle`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StreamingLodEntry {
    /// Zero-based LOD index (`0` = finest detail).
    pub lod_index: usize,
    /// Maximum view distance at which this LOD level is selected.
    pub max_distance: f32,
    /// Triangle count at this LOD level.
    pub triangle_count: usize,
    /// Vertex count at this LOD level.
    pub vertex_count: usize,
    /// Estimated GPU vertex + index buffer footprint in bytes.
    pub estimated_bytes: usize,
    /// Average Cache Miss Ratio (32-entry LRU) before Forsyth optimization.
    pub acmr_before: f32,
    /// Average Cache Miss Ratio (32-entry LRU) after Forsyth optimization.
    pub acmr_after: f32,
}

/// Self-contained runtime streaming asset descriptor bundling bounds, automatic
/// physics collision proxies, per-LOD streaming telemetry, PBR surface hints,
/// and per-LOD `.glb` binary payloads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StreamingAssetBundle {
    /// Asset identifier copied from the compiled recipe.
    pub name: String,
    /// Local-space axis-aligned bounding box `[min, max]`.
    pub bounds: [Vec3; 2],
    /// Automatic physics collision proxies (convex hull + compound boxes).
    pub collision_proxy: CollisionProxy,
    /// Ordered per-LOD streaming entries from finest (`LOD0`) to coarsest.
    pub lods: Vec<StreamingLodEntry>,
    /// Extended PBR shading hints for runtime material setup.
    pub pbr_hints: PbrSurfaceHints,
    /// Optional binary glTF 2.0 (`.glb`) payload (finest LOD0 for backward compatibility).
    pub glb_bytes: Option<Vec<u8>>,
    /// Per-LOD binary glTF 2.0 (`.glb`) payloads ordered from finest (`LOD0`) to coarsest.
    #[serde(default)]
    pub lod_glbs: Vec<Vec<u8>>,
}

impl StreamingAssetBundle {
    /// Returns the binary glTF 2.0 (`.glb`) payload for `lod`, falling back to the
    /// coarsest available LOD when `lod` exceeds `lod_glbs.len()` or to [`Self::glb_bytes`]
    /// when `lod_glbs` is empty.
    pub fn glb_for_lod(&self, lod: usize) -> Option<&[u8]> {
        if !self.lod_glbs.is_empty() {
            let clamped = lod.min(self.lod_glbs.len() - 1);
            let bytes = &self.lod_glbs[clamped];
            if !bytes.is_empty() {
                return Some(bytes.as_slice());
            }
            if let Some(fallback) = self.lod_glbs.iter().rev().find(|b| !b.is_empty()) {
                return Some(fallback.as_slice());
            }
        }
        self.glb_bytes.as_deref().filter(|bytes| !bytes.is_empty())
    }

    /// Returns the encoded `.glb` payload byte length for `lod`, or `0` if unavailable.
    pub fn lod_payload_bytes(&self, lod: usize) -> usize {
        self.glb_for_lod(lod).map_or(0, <[u8]>::len)
    }
}

// =============================================================================
// Unit Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// Builds a subdivided `nx x ny` planar grid mesh.
    fn make_grid_mesh(nx: usize, ny: usize) -> (Vec<Vec3>, Vec<u32>) {
        let mut positions = Vec::with_capacity((nx + 1) * (ny + 1));
        for y in 0..=ny {
            for x in 0..=nx {
                positions.push(Vec3::new(x as f32, y as f32, 0.0));
            }
        }
        let mut indices = Vec::with_capacity(nx * ny * 6);
        let row = nx + 1;
        for y in 0..ny {
            for x in 0..nx {
                let i00 = (y * row + x) as u32;
                let i10 = i00 + 1;
                let i01 = ((y + 1) * row + x) as u32;
                let i11 = i01 + 1;
                indices.extend_from_slice(&[i00, i10, i11]);
                indices.extend_from_slice(&[i00, i11, i01]);
            }
        }
        (positions, indices)
    }

    /// Appends a subdivided axis-aligned box `[min_p, max_p]` to `(positions, indices)`.
    fn append_subdivided_box(
        min_p: Vec3,
        max_p: Vec3,
        subdivs: usize,
        positions: &mut Vec<Vec3>,
        indices: &mut Vec<u32>,
    ) {
        let n = subdivs.max(1);
        let faces: [(Vec3, Vec3, Vec3); 6] = [
            // +Z
            (
                Vec3::new(min_p.x, min_p.y, max_p.z),
                Vec3::new(max_p.x - min_p.x, 0.0, 0.0),
                Vec3::new(0.0, max_p.y - min_p.y, 0.0),
            ),
            // -Z
            (
                Vec3::new(max_p.x, min_p.y, min_p.z),
                Vec3::new(min_p.x - max_p.x, 0.0, 0.0),
                Vec3::new(0.0, max_p.y - min_p.y, 0.0),
            ),
            // +X
            (
                Vec3::new(max_p.x, min_p.y, max_p.z),
                Vec3::new(0.0, 0.0, min_p.z - max_p.z),
                Vec3::new(0.0, max_p.y - min_p.y, 0.0),
            ),
            // -X
            (
                Vec3::new(min_p.x, min_p.y, min_p.z),
                Vec3::new(0.0, 0.0, max_p.z - min_p.z),
                Vec3::new(0.0, max_p.y - min_p.y, 0.0),
            ),
            // +Y
            (
                Vec3::new(min_p.x, max_p.y, max_p.z),
                Vec3::new(max_p.x - min_p.x, 0.0, 0.0),
                Vec3::new(0.0, 0.0, min_p.z - max_p.z),
            ),
            // -Y
            (
                Vec3::new(min_p.x, min_p.y, min_p.z),
                Vec3::new(max_p.x - min_p.x, 0.0, 0.0),
                Vec3::new(0.0, 0.0, max_p.z - min_p.z),
            ),
        ];

        for (origin, du, dv) in faces {
            let base = positions.len() as u32;
            for iv in 0..=n {
                let tv = iv as f32 / n as f32;
                for iu in 0..=n {
                    let tu = iu as f32 / n as f32;
                    positions.push(origin + du * tu + dv * tv);
                }
            }
            let row = (n + 1) as u32;
            for iv in 0..n as u32 {
                for iu in 0..n as u32 {
                    let i00 = base + iv * row + iu;
                    let i10 = i00 + 1;
                    let i01 = base + (iv + 1) * row + iu;
                    let i11 = i01 + 1;
                    indices.extend_from_slice(&[i00, i10, i11]);
                    indices.extend_from_slice(&[i00, i11, i01]);
                }
            }
        }
    }

    #[test]
    fn optimize_vertex_cache_preserves_triangles_and_reduces_or_matches_acmr() {
        let (positions, ordered_indices) = make_grid_mesh(16, 16);
        let (tris, _) = ordered_indices.as_chunks::<3>();

        // Deterministically scramble triangle order with a coprime stride to trash cache locality.
        let n = tris.len();
        let stride = 97usize;
        assert_eq!(n % stride, n % 97); // 512 and 97 are coprime
        let mut scrambled = Vec::with_capacity(ordered_indices.len());
        for k in 0..n {
            let ti = (k * stride) % n;
            scrambled.extend_from_slice(&tris[ti]);
        }

        let acmr_before = compute_acmr(&scrambled, 32);
        let optimized = optimize_vertex_cache(&scrambled, positions.len());
        let acmr_after = compute_acmr(&optimized, 32);

        // Exact triangle count & determinism.
        assert_eq!(optimized.len(), scrambled.len());
        assert_eq!(
            optimized,
            optimize_vertex_cache(&scrambled, positions.len())
        );

        // Exact multiset of directed CCW triangles (exact indices and winding preserved).
        let mut before_counts: BTreeMap<[u32; 3], usize> = BTreeMap::new();
        for &t in scrambled.as_chunks::<3>().0 {
            *before_counts.entry(t).or_default() += 1;
        }
        let mut after_counts: BTreeMap<[u32; 3], usize> = BTreeMap::new();
        for &t in optimized.as_chunks::<3>().0 {
            *after_counts.entry(t).or_default() += 1;
        }
        assert_eq!(before_counts, after_counts);

        // Substantial ACMR improvement over scrambled ordering.
        assert!(
            acmr_after < acmr_before,
            "expected Forsyth ACMR improvement: before={acmr_before}, after={acmr_after}"
        );
        assert!(
            acmr_after < 1.0,
            "expected grid mesh ACMR < 1.0 after optimization, got {acmr_after}"
        );

        // Already row-ordered grid should also optimize to low ACMR (<= before).
        let ordered_before = compute_acmr(&ordered_indices, 32);
        let ordered_opt = optimize_vertex_cache(&ordered_indices, positions.len());
        let ordered_after = compute_acmr(&ordered_opt, 32);
        assert!(
            ordered_after <= ordered_before + 1e-4,
            "expected optimized grid ACMR ({ordered_after}) <= row-ordered ({ordered_before})"
        );
    }

    #[test]
    fn compute_acmr_handles_empty_and_known_cache_sequences() {
        assert_eq!(compute_acmr(&[], 32), 0.0);
        assert_eq!(compute_acmr(&[0, 1], 32), 0.0);
        // Single triangle with 3 distinct vertices -> 3 misses / 1 tri = 3.0.
        assert!((compute_acmr(&[0, 1, 2], 16) - 3.0).abs() < 1e-6);
        // Two triangles sharing an edge -> 4 misses / 2 tris = 2.0.
        assert!((compute_acmr(&[0, 1, 2, 2, 1, 3], 16) - 2.0).abs() < 1e-6);
        // Zero-capacity cache misses every reference -> 3.0.
        assert!((compute_acmr(&[0, 1, 2, 2, 1, 3], 0) - 3.0).abs() < 1e-6);
    }

    #[test]
    fn optimize_vertex_cache_handles_empty_degenerate_and_disconnected_meshes() {
        assert!(optimize_vertex_cache(&[], 0).is_empty());
        assert!(optimize_vertex_cache(&[0, 1], 2).is_empty());

        // Includes a degenerate triangle with repeated vertex index and a disconnected component.
        let tricky = vec![0, 0, 1, 10, 11, 12, 12, 11, 13, 2, 3, 4];
        let opt = optimize_vertex_cache(&tricky, 4); // intentionally smaller vertex_count
        assert_eq!(opt.len(), tricky.len());

        let mut expected: Vec<[u32; 3]> = tricky.as_chunks::<3>().0.to_vec();
        let mut actual: Vec<[u32; 3]> = opt.as_chunks::<3>().0.to_vec();
        expected.sort_unstable();
        actual.sort_unstable();
        assert_eq!(actual, expected);
    }

    #[test]
    fn convex_hull_proxy_respects_budget_and_encloses_extrema() {
        // Dense Fibonacci-like sphere plus asymmetric offset and exact axis extrema.
        let mut pts = Vec::new();
        let count = 400usize;
        let golden = std::f32::consts::PI * (3.0 - 5.0_f32.sqrt());
        for i in 0..count {
            let y = 1.0 - (i as f32 / (count - 1) as f32) * 2.0;
            let r = (1.0 - y * y).max(0.0).sqrt();
            let theta = golden * i as f32;
            pts.push(
                Vec3::new(theta.cos() * r * 1.5, y * 2.0, theta.sin() * r * 0.8)
                    + Vec3::new(0.25, -0.5, 0.1),
            );
        }
        // Add exact cardinal spikes.
        pts.push(Vec3::new(3.0, -0.5, 0.1));
        pts.push(Vec3::new(-2.5, -0.5, 0.1));
        pts.push(Vec3::new(0.25, 3.2, 0.1));
        pts.push(Vec3::new(0.25, -4.1, 0.1));
        pts.push(Vec3::new(0.25, -0.5, 2.4));
        pts.push(Vec3::new(0.25, -0.5, -2.2));

        let hull_24 = build_convex_hull_proxy(&pts, 24);
        assert!(hull_24.points.len() <= 24);
        assert!(hull_24.points.len() >= 6);
        assert_eq!(hull_24, build_convex_hull_proxy(&pts, 24));

        // Verify hull points attain the exact 6 axis extrema of the input point cloud.
        let full_bounds = compute_bounds(&pts).expect("non-empty points");
        assert_eq!(hull_24.bounds, full_bounds);
        let hull_pts_bounds = compute_bounds(&hull_24.points).expect("non-empty hull");
        assert!((hull_pts_bounds[0] - full_bounds[0]).length() < 1e-5);
        assert!((hull_pts_bounds[1] - full_bounds[1]).length() < 1e-5);

        let hull_48 = build_convex_hull_proxy(&pts, 48);
        assert!(hull_48.points.len() <= 48);
        assert!(hull_48.points.len() >= hull_24.points.len());
    }

    #[test]
    fn compound_box_proxy_decomposes_l_shaped_mesh_tighter_than_single_aabb() {
        let mut positions = Vec::new();
        let mut indices = Vec::new();
        // Vertical arm: [0..1, 0..4, 0..1] (volume = 4.0)
        append_subdivided_box(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 4.0, 1.0),
            3,
            &mut positions,
            &mut indices,
        );
        // Horizontal arm: [1..4, 0..1, 0..1] (volume = 3.0)
        append_subdivided_box(
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(4.0, 1.0, 1.0),
            3,
            &mut positions,
            &mut indices,
        );

        let bounds = compute_bounds(&positions).expect("non-empty L-shape");
        let aabb_size = bounds[1] - bounds[0];
        let single_aabb_volume = aabb_size.x * aabb_size.y * aabb_size.z; // 4 * 4 * 1 = 16.0

        let parts = build_compound_box_proxy(&positions, &indices, 8, 8);
        assert!(parts.len() > 1 && parts.len() <= 8);
        assert_eq!(parts, build_compound_box_proxy(&positions, &indices, 8, 8));

        let compound_volume: f32 = parts
            .iter()
            .map(|p| 8.0 * p.half_extents.x * p.half_extents.y * p.half_extents.z)
            .sum();

        assert!(
            compound_volume < single_aabb_volume * 0.75,
            "expected compound volume ({compound_volume}) < 75% of single AABB ({single_aabb_volume})"
        );

        // Every vertex of the L-shape must be enclosed by at least one compound box part.
        for &v in &positions {
            let covered = parts.iter().any(|part| {
                let d = (v - part.center).abs();
                d.x <= part.half_extents.x + 1e-4
                    && d.y <= part.half_extents.y + 1e-4
                    && d.z <= part.half_extents.z + 1e-4
            });
            assert!(covered, "vertex {v:?} not covered by any compound box part");
        }
    }

    #[test]
    fn collision_proxy_from_mesh_encloses_all_vertices_and_handles_empty() {
        let empty = CollisionProxy::from_mesh(&[], &[], &ProxyBuildConfig::default());
        assert_eq!(empty.bounds, [Vec3::ZERO, Vec3::ZERO]);
        assert_eq!(empty.bounding_extent, 0.0);
        assert!(empty.convex_hull.points.is_empty());
        assert!(empty.compound_boxes.is_empty());

        let mut positions = Vec::new();
        let mut indices = Vec::new();
        append_subdivided_box(
            Vec3::new(-1.0, 0.0, -0.5),
            Vec3::new(2.0, 3.0, 1.5),
            2,
            &mut positions,
            &mut indices,
        );

        let proxy = CollisionProxy::from_mesh(&positions, &indices, &ProxyBuildConfig::default());
        assert!(!proxy.convex_hull.points.is_empty());
        assert!(!proxy.compound_boxes.is_empty());
        for &p in &positions {
            assert!(
                p.distance(proxy.bounding_center) <= proxy.bounding_extent + 1e-5,
                "vertex {p:?} outside bounding sphere"
            );
        }
    }

    #[test]
    fn streaming_asset_bundle_round_trips_serde_json() {
        let mut positions = Vec::new();
        let mut indices = Vec::new();
        append_subdivided_box(
            Vec3::new(-0.5, 0.0, -0.5),
            Vec3::new(0.5, 1.5, 0.5),
            2,
            &mut positions,
            &mut indices,
        );
        let proxy = CollisionProxy::from_mesh(&positions, &indices, &ProxyBuildConfig::default());
        let acmr_before = compute_acmr(&indices, 32);
        let opt = optimize_vertex_cache(&indices, positions.len());
        let acmr_after = compute_acmr(&opt, 32);

        let bundle = StreamingAssetBundle {
            name: "armored_sentinel".to_string(),
            bounds: proxy.bounds,
            collision_proxy: proxy,
            lods: vec![
                StreamingLodEntry {
                    lod_index: 0,
                    max_distance: 12.0,
                    triangle_count: indices.len() / 3,
                    vertex_count: positions.len(),
                    estimated_bytes: positions.len() * 48 + indices.len() * 4,
                    acmr_before,
                    acmr_after,
                },
                StreamingLodEntry {
                    lod_index: 1,
                    max_distance: 40.0,
                    triangle_count: indices.len() / 6,
                    vertex_count: positions.len() / 2,
                    estimated_bytes: (positions.len() / 2) * 48 + (indices.len() / 2) * 4,
                    acmr_before: 1.4,
                    acmr_after: 0.9,
                },
            ],
            pbr_hints: PbrSurfaceHints {
                clearcoat_factor: 0.35,
                clearcoat_roughness: 0.12,
                sheen_color: [0.8, 0.75, 0.7],
                sheen_roughness: 0.4,
                anisotropy_strength: 0.5,
                anisotropy_rotation: 0.25,
                subsurface_strength: 0.2,
                subsurface_color: [0.9, 0.3, 0.2],
                subsurface_extent: 0.04,
            },
            glb_bytes: Some(b"glTF\x02\x00\x00\x00\x0c\x00\x00\x00".to_vec()),
            lod_glbs: vec![
                b"glTF\x02\x00\x00\x00\x0c\x00\x00\x00".to_vec(),
                b"glTF\x02\x00\x00\x00\x08\x00\x00\x00".to_vec(),
            ],
        };

        assert_eq!(bundle.glb_for_lod(0), Some(bundle.lod_glbs[0].as_slice()));
        assert_eq!(bundle.glb_for_lod(1), Some(bundle.lod_glbs[1].as_slice()));
        assert_eq!(bundle.glb_for_lod(5), Some(bundle.lod_glbs[1].as_slice()));
        assert_eq!(bundle.lod_payload_bytes(0), bundle.lod_glbs[0].len());
        assert_eq!(bundle.lod_payload_bytes(1), bundle.lod_glbs[1].len());

        let encoded =
            serde_json::to_string_pretty(&bundle).expect("serialize StreamingAssetBundle");
        let decoded: StreamingAssetBundle =
            serde_json::from_str(&encoded).expect("deserialize StreamingAssetBundle");
        assert_eq!(decoded, bundle);

        // Verify #[serde(default)] fallback to `glb_bytes` when `lod_glbs` is absent in JSON.
        let mut legacy_json: serde_json::Value =
            serde_json::from_str(&encoded).expect("parse JSON value");
        legacy_json
            .as_object_mut()
            .expect("object")
            .remove("lod_glbs");
        let legacy: StreamingAssetBundle =
            serde_json::from_value(legacy_json).expect("deserialize legacy bundle");
        assert!(legacy.lod_glbs.is_empty());
        assert_eq!(legacy.glb_for_lod(0), legacy.glb_bytes.as_deref());
        assert_eq!(
            legacy.lod_payload_bytes(2),
            legacy.glb_bytes.as_ref().unwrap().len()
        );
    }
}
