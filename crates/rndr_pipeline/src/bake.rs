//! Guided auto-retopology, conformal seam-aware UV unwrapping with rotated skyline
//! packing, MikkTSpace-style vertex tangent generation, and BVH-accelerated
//! high-to-low ray baking (with 2x2 RGSS supersampling, bent normals, and raw
//! signed metric displacement).
//!
//! This module bridges high-resolution sculpted or modeled geometry
//! ([`ExtractedMesh`], [`RenderTriMesh`]) into game-ready low-poly assets and
//! tangent-space / geometry texture maps compatible with
//! [`rndr_motion::MaterialGraph::bake_with_geometry`]:
//!
//! - [`auto_retopologize`]: feature-guided QEM decimation via
//!   [`rndr_motion::simplify_skinned_mesh`] with [`GuideCurve`] and
//!   [`DensityMask`] protection, followed by tangential Laplacian relaxation
//!   and exact closest-point BVH projection onto the high-poly surface.
//! - [`unwrap_and_pack_uvs`] / [`unwrap_and_pack_uvs_with_options`]: dihedral-,
//!   seam-, material-, and normal-spread-aware chart segmentation, local tangent-basis
//!   parameterization with iterative cotangent/MIPS conformal interior relaxation,
//!   uniform texel density, [`compute_uv_stretch`] distortion telemetry, and
//!   deterministic zero-overlap 90-degree-rotated skyline (or shelf) packing into `[0, 1]^2`.
//! - [`bake_high_to_low`] / [`bake_high_to_low_with_options`]: flat AABB triangle-BVH
//!   ray baker with optional 2x2 rotated-grid supersampling (RGSS) producing
//!   tangent-space normals, world normals/positions, bent normals, signed mean
//!   curvature, Fibonacci-hemisphere ambient occlusion, inward thickness, clamped
//!   height, raw signed metric displacement, material IDs, and UV seam gutter dilation,
//!   with direct [`BakedMeshMaps::to_geometry_masks`] conversion into
//!   [`rndr_motion::GeometryMasks`].
//! - [`compute_vertex_tangents`]: area-weighted MikkTSpace-style per-vertex tangent
//!   and bitangent handedness `[tx, ty, tz, w]` generator.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};
use std::f32::consts::TAU;
use std::sync::{Condvar, Mutex, OnceLock};

use glam::{DVec2, DVec3, Vec2, Vec3};
use rndr_motion::{
    simplify_skinned_mesh, GeometryMasks, MorphTargetDelta, SimplifyOptions, SkinnedMeshInput,
    SkinnedSimplifyOptions,
};
use serde::{Deserialize, Serialize};

use crate::poly_edit::RenderTriMesh;
use crate::sdf_sculpt::ExtractedMesh;

/// Golden angle in radians (`pi * (3 - sqrt(5))`) for deterministic Fibonacci hemisphere sampling.
const GOLDEN_ANGLE: f32 = 2.399_963_1;

/// Maximum angular half-cone from a UV chart's mean/seed normal (`75 deg`, i.e., `150 deg` full spread).
const MAX_CHART_HALF_SPREAD_DEG: f32 = 75.0;

/// Quantization multiplier used when welding coincident 3D vertex positions.
const WELD_QUANT_SCALE: f64 = 1e5;

/// Maximum leaf triangle count inside [`TriangleBvh`].
const BVH_LEAF_MAX_TRIS: usize = 4;

// ---------------------------------------------------------------------------
// 1. Triangle Mesh Input & Guided Auto-Retopology
// ---------------------------------------------------------------------------

/// Indexed triangle mesh representation used across retopology, UV unwrapping,
/// and high-to-low ray baking.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BakeTriMesh {
    /// Per-vertex 3D positions in mesh space.
    pub positions: Vec<Vec3>,
    /// Per-vertex unit shading normals.
    pub normals: Vec<Vec3>,
    /// Per-vertex UV texture coordinates.
    pub uvs: Vec<[f32; 2]>,
    /// Flattened counter-clockwise triangle vertex indices (`indices.len() % 3 == 0`).
    pub indices: Vec<u32>,
    /// Material slot identifier per triangle (`triangle_materials.len() == indices.len() / 3`).
    pub triangle_materials: Vec<u32>,
}

impl BakeTriMesh {
    /// Converts a sculpted [`ExtractedMesh`] into a [`BakeTriMesh`] with default UVs
    /// and material slot `0`.
    pub fn from_extracted(mesh: &ExtractedMesh) -> Self {
        let vert_count = mesh.positions.len();
        let tri_count = mesh.indices.len() / 3;
        let mut out = Self {
            positions: mesh.positions.clone(),
            normals: if mesh.normals.len() == vert_count {
                mesh.normals.clone()
            } else {
                vec![Vec3::Y; vert_count]
            },
            uvs: vec![[0.0, 0.0]; vert_count],
            indices: mesh.indices.clone(),
            triangle_materials: vec![0; tri_count],
        };
        if mesh.normals.len() != vert_count {
            out.recompute_smooth_normals();
        }
        out
    }

    /// Converts a triangulated [`RenderTriMesh`] into a [`BakeTriMesh`], preserving
    /// normals, UVs, and per-triangle material slots.
    pub fn from_render_tri_mesh(mesh: &RenderTriMesh) -> Self {
        let vert_count = mesh.positions.len();
        let tri_count = mesh.indices.len() / 3;
        let mut uvs = mesh.uvs.clone();
        uvs.resize(vert_count, [0.0, 0.0]);
        let mut triangle_materials = mesh.triangle_materials.clone();
        triangle_materials.resize(tri_count, 0);
        let mut out = Self {
            positions: mesh.positions.clone(),
            normals: if mesh.normals.len() == vert_count {
                mesh.normals.clone()
            } else {
                vec![Vec3::Y; vert_count]
            },
            uvs,
            indices: mesh.indices.clone(),
            triangle_materials,
        };
        if mesh.normals.len() != vert_count {
            out.recompute_smooth_normals();
        }
        out
    }

    /// Returns the number of triangles in this mesh.
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Returns the number of vertices in this mesh.
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    /// Recomputes area-weighted smooth unit vertex normals across coincident
    /// welded positions so UV/material seams do not introduce shading cracks.
    pub fn recompute_smooth_normals(&mut self) {
        self.normals = compute_welded_smooth_normals(&self.positions, &self.indices);
    }

    /// Validates that the mesh has at least one triangle and all indices are in bounds.
    fn validate(&self, label: &str) -> Result<(), String> {
        if self.positions.is_empty() || self.indices.len() < 3 {
            return Err(format!("{label} mesh has no triangles"));
        }
        let v_count = self.positions.len();
        for &idx in &self.indices {
            if idx as usize >= v_count {
                return Err(format!(
                    "{label} mesh contains out-of-bounds vertex index {idx} (vertex count {v_count})"
                ));
            }
        }
        Ok(())
    }
}

/// Feature guide curve protecting important anatomical or hard-surface edge loops
/// (such as eyes, jawline, shoulders, or chamfer lines) during auto-retopology.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GuideCurve {
    /// Human-readable curve identifier (e.g. `"eye_loop"` or `"chamfer_ridge"`).
    pub name: String,
    /// Ordered 3D polyline points tracing the feature to preserve.
    pub points: Vec<Vec3>,
    /// World-space influence distance around the polyline within which vertices are protected.
    pub influence_extent: f32,
    /// Preservation strength (`>= 0.0`); larger values retain more detail along the curve.
    pub weight: f32,
}

/// Spherical spatial density mask preserving higher triangle density in hero regions
/// (such as faces, hands, or intricate hard-surface panels).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DensityMask {
    /// World-space center of the protected density region.
    pub center: Vec3,
    /// World-space falloff extent from [`Self::center`].
    pub extent: f32,
    /// Relative target density multiplier (`> 1.0` keeps higher density inside the zone).
    pub density_multiplier: f32,
}

/// Configuration for guided automatic retopology via [`auto_retopologize`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RetopoConfig {
    /// Desired triangle count for the output low-poly mesh.
    pub target_triangle_count: usize,
    /// Feature guide curves that bias QEM decimation to keep loops near key contours.
    pub guide_curves: Vec<GuideCurve>,
    /// Spatial density masks that retain extra triangle budget in hero zones.
    pub density_masks: Vec<DensityMask>,
    /// Number of tangential Laplacian smoothing and BVH surface projection passes.
    pub relax_iterations: u32,
    /// Whether to preserve boundaries between distinct triangle material slots.
    pub preserve_material_boundaries: bool,
}

impl Default for RetopoConfig {
    fn default() -> Self {
        Self {
            target_triangle_count: 1000,
            guide_curves: Vec::new(),
            density_masks: Vec::new(),
            relax_iterations: 2,
            preserve_material_boundaries: true,
        }
    }
}

/// Output of [`auto_retopologize`] containing the simplified mesh and surface error metrics.
#[derive(Clone, Debug, PartialEq)]
pub struct RetopoResult {
    /// Low-poly triangle mesh relaxed and projected onto the high-poly surface.
    pub mesh: BakeTriMesh,
    /// Mean Euclidean distance from low-poly vertices and triangle centroids to the high-poly surface.
    pub mean_surface_deviation: f32,
    /// Maximum Euclidean distance from low-poly vertices and triangle centroids to the high-poly surface.
    pub max_surface_deviation: f32,
}

/// Automatically retopologizes a high-poly triangle mesh to `config.target_triangle_count`
/// using [`rndr_motion::simplify_skinned_mesh`] with synthetic morph-target importance
/// weighting for [`GuideCurve`] and [`DensityMask`] protection, followed by tangential
/// Laplacian relaxation and closest-point projection onto a high-poly triangle BVH.
pub fn auto_retopologize(
    high_poly: &BakeTriMesh,
    config: &RetopoConfig,
) -> Result<RetopoResult, String> {
    high_poly.validate("high-poly")?;
    if config.target_triangle_count == 0 {
        return Err("target_triangle_count must be greater than zero".to_string());
    }

    let bvh = TriangleBvh::build(high_poly);
    let vert_count = high_poly.positions.len();
    let tri_count = high_poly.triangle_count();

    let (bounds_min, bounds_max) = mesh_bounds(&high_poly.positions);
    let center = (bounds_min + bounds_max) * 0.5;
    let avg_edge = average_edge_length(&high_poly.positions, &high_poly.indices).max(1e-4);

    // Evaluate per-vertex importance from guide curves and density masks.
    let mut importance = vec![0.0_f32; vert_count];
    let mut any_importance = false;
    for (i, &p) in high_poly.positions.iter().enumerate() {
        let mut imp = 0.0_f32;
        for curve in &config.guide_curves {
            if curve.points.is_empty() || curve.influence_extent <= 0.0 || curve.weight <= 0.0 {
                continue;
            }
            let dist = point_to_polyline_distance(p, &curve.points);
            let t = (1.0 - dist / curve.influence_extent).clamp(0.0, 1.0);
            if t > 0.0 {
                imp += curve.weight * smoothstep01(t);
            }
        }
        for mask in &config.density_masks {
            if mask.extent <= 0.0 || mask.density_multiplier <= 1.0 {
                continue;
            }
            let dist = (p - mask.center).length();
            let t = (1.0 - dist / mask.extent).clamp(0.0, 1.0);
            if t > 0.0 {
                imp += (mask.density_multiplier - 1.0) * smoothstep01(t);
            }
        }
        if imp > 0.0 {
            importance[i] = imp;
            any_importance = true;
        }
    }

    // Encode importance into synthetic morph targets so `simplify_skinned_mesh`
    // penalizes edge collapses inside protected zones (`(w*p_u - w*p_v)^2 ~ w^2 * edge_len^2`)
    // and across zone boundaries (`(w_u - w_v)^2`).
    let mut morph_targets = Vec::new();
    if any_importance {
        let density_deltas: Vec<Vec3> = high_poly
            .positions
            .iter()
            .zip(importance.iter())
            .map(|(&p, &imp)| (p - center) * imp)
            .collect();
        let boundary_deltas: Vec<Vec3> = importance
            .iter()
            .map(|&imp| Vec3::new(imp * avg_edge * 0.5, 0.0, 0.0))
            .collect();
        morph_targets.push(MorphTargetDelta {
            name: "__retopo_density".to_string(),
            position_deltas: density_deltas,
            normal_deltas: vec![Vec3::ZERO; vert_count],
        });
        morph_targets.push(MorphTargetDelta {
            name: "__retopo_boundary".to_string(),
            position_deltas: boundary_deltas,
            normal_deltas: vec![Vec3::ZERO; vert_count],
        });
    }

    let normals = if high_poly.normals.len() == vert_count {
        high_poly.normals.clone()
    } else {
        compute_welded_smooth_normals(&high_poly.positions, &high_poly.indices)
    };
    let mut uvs = high_poly.uvs.clone();
    uvs.resize(vert_count, [0.0, 0.0]);
    let mut triangle_materials = high_poly.triangle_materials.clone();
    triangle_materials.resize(tri_count, 0);

    let input = SkinnedMeshInput {
        positions: high_poly.positions.clone(),
        normals,
        uvs,
        indices: high_poly.indices.clone(),
        skin: Vec::new(),
        triangle_materials,
        morph_targets,
    };

    let target_ratio = (config.target_triangle_count as f32 / tri_count as f32).clamp(0.0, 1.0);
    let options = SkinnedSimplifyOptions {
        base: SimplifyOptions {
            target_ratio,
            max_error: f64::INFINITY,
            boundary_weight: 100.0,
        },
        preserve_material_boundaries: config.preserve_material_boundaries,
        preserve_uv_seams: false,
        skin_weight_penalty: 0.0,
        morph_preservation_weight: if any_importance { 2.0 } else { 0.0 },
    };

    let simplified = simplify_skinned_mesh(&input, &options);
    if simplified.triangle_count() == 0 {
        return Err("simplification produced an empty mesh".to_string());
    }

    let mut mesh = BakeTriMesh {
        positions: simplified.positions,
        normals: simplified.normals,
        uvs: simplified.uvs,
        indices: simplified.indices,
        triangle_materials: simplified.triangle_materials,
    };

    if config.relax_iterations > 0 {
        tangential_relax_and_project(&mut mesh, &bvh, config);
    }

    mesh.recompute_smooth_normals();
    let (mean_surface_deviation, max_surface_deviation) = measure_surface_deviation(&mesh, &bvh);

    Ok(RetopoResult {
        mesh,
        mean_surface_deviation,
        max_surface_deviation,
    })
}

/// Applies tangential Laplacian smoothing followed by closest-point BVH surface
/// projection while preserving boundaries, material borders, guide curves, and
/// positive triangle orientation.
fn tangential_relax_and_project(mesh: &mut BakeTriMesh, bvh: &TriangleBvh, config: &RetopoConfig) {
    let v_count = mesh.positions.len();
    let (weld_id, weld_groups) = build_weld_groups(&mesh.positions);
    let group_count = weld_groups.len();

    // Build welded 1-ring adjacency, open boundary locks, and material boundary locks.
    let mut edge_tri_counts: HashMap<(usize, usize), usize> = HashMap::new();
    let mut group_neighbors: Vec<Vec<usize>> = vec![Vec::new(); group_count];
    let mut group_tris: Vec<Vec<usize>> = vec![Vec::new(); group_count];
    let mut group_mats: Vec<HashSet<u32>> = vec![HashSet::new(); group_count];

    for (ti, &[a, b, c]) in mesh.indices.as_chunks::<3>().0.iter().enumerate() {
        let wa = weld_id[a as usize];
        let wb = weld_id[b as usize];
        let wc = weld_id[c as usize];
        if wa == wb || wb == wc || wc == wa {
            continue;
        }
        let mat = mesh.triangle_materials.get(ti).copied().unwrap_or(0);
        for &w in &[wa, wb, wc] {
            group_tris[w].push(ti);
            group_mats[w].insert(mat);
        }
        for (u, v) in [(wa, wb), (wb, wc), (wc, wa)] {
            *edge_tri_counts.entry(edge_key_usize(u, v)).or_insert(0) += 1;
            group_neighbors[u].push(v);
            group_neighbors[v].push(u);
        }
    }

    for nbrs in &mut group_neighbors {
        nbrs.sort_unstable();
        nbrs.dedup();
    }

    let mut locked = vec![false; group_count];
    for (&(u, v), &count) in &edge_tri_counts {
        if count == 1 {
            locked[u] = true;
            locked[v] = true;
        }
    }
    if config.preserve_material_boundaries {
        for (w, mats) in group_mats.iter().enumerate() {
            if mats.len() > 1 {
                locked[w] = true;
            }
        }
    }

    // Dampen smoothing step near guide curves so protected feature loops stay anchored.
    let mut damp = vec![1.0_f32; group_count];
    for (w, members) in weld_groups.iter().enumerate() {
        let Some(&first_v) = members.first() else {
            continue;
        };
        let p = mesh.positions[first_v];
        let mut guide_imp = 0.0_f32;
        for curve in &config.guide_curves {
            if curve.points.is_empty() || curve.influence_extent <= 0.0 || curve.weight <= 0.0 {
                continue;
            }
            let dist = point_to_polyline_distance(p, &curve.points);
            let t = (1.0 - dist / curve.influence_extent).clamp(0.0, 1.0);
            guide_imp += curve.weight * smoothstep01(t);
        }
        damp[w] = 1.0 / (1.0 + guide_imp * 2.0);
    }

    let mut group_pos: Vec<Vec3> = weld_groups
        .iter()
        .map(|m| m.first().map_or(Vec3::ZERO, |&vi| mesh.positions[vi]))
        .collect();
    let mut next_pos = group_pos.clone();

    for _ in 0..config.relax_iterations {
        let smooth_normals = compute_welded_smooth_normals(&mesh.positions, &mesh.indices);
        for w in 0..group_count {
            if locked[w] || group_neighbors[w].is_empty() || weld_groups[w].is_empty() {
                next_pos[w] = group_pos[w];
                continue;
            }
            let p = group_pos[w];
            let n = smooth_normals[weld_groups[w][0]].normalize_or(Vec3::Y);
            let mut centroid = Vec3::ZERO;
            for &nb in &group_neighbors[w] {
                centroid += group_pos[nb];
            }
            centroid /= group_neighbors[w].len() as f32;

            let delta = centroid - p;
            let tangent_delta = delta - n * delta.dot(n);
            let relaxed = p + tangent_delta * (0.35 * damp[w]);
            let projected = bvh.closest_point(relaxed).map_or(relaxed, |hit| hit.point);

            if preserves_incident_orientation(
                &mesh.positions,
                &mesh.indices,
                &group_tris[w],
                w,
                &weld_id,
                projected,
            ) {
                next_pos[w] = projected;
            } else {
                next_pos[w] = bvh.closest_point(p).map_or(p, |hit| {
                    if preserves_incident_orientation(
                        &mesh.positions,
                        &mesh.indices,
                        &group_tris[w],
                        w,
                        &weld_id,
                        hit.point,
                    ) {
                        hit.point
                    } else {
                        p
                    }
                });
            }
        }

        group_pos.copy_from_slice(&next_pos);
        for vi in 0..v_count {
            mesh.positions[vi] = group_pos[weld_id[vi]];
        }
    }
}

/// Verifies that moving weld group `target_w` to `new_pos` does not flip or collapse
/// any incident triangle's normal.
fn preserves_incident_orientation(
    positions: &[Vec3],
    indices: &[u32],
    incident_tris: &[usize],
    target_w: usize,
    weld_id: &[usize],
    new_pos: Vec3,
) -> bool {
    for &ti in incident_tris {
        let base = ti * 3;
        let i0 = indices[base] as usize;
        let i1 = indices[base + 1] as usize;
        let i2 = indices[base + 2] as usize;
        let p0 = positions[i0];
        let p1 = positions[i1];
        let p2 = positions[i2];
        let old_cross = (p1 - p0).cross(p2 - p0);
        let old_len = old_cross.length();
        if old_len <= 1e-10 {
            continue;
        }
        let q0 = if weld_id[i0] == target_w { new_pos } else { p0 };
        let q1 = if weld_id[i1] == target_w { new_pos } else { p1 };
        let q2 = if weld_id[i2] == target_w { new_pos } else { p2 };
        let new_cross = (q1 - q0).cross(q2 - q0);
        let new_len = new_cross.length();
        if new_len <= 1e-10 {
            return false;
        }
        if (old_cross / old_len).dot(new_cross / new_len) < 0.25 {
            return false;
        }
    }
    true
}

/// Measures mean and maximum Euclidean distance from a low-poly mesh's vertices and
/// triangle centroids to the high-poly [`TriangleBvh`].
fn measure_surface_deviation(low_poly: &BakeTriMesh, bvh: &TriangleBvh) -> (f32, f32) {
    let mut sum = 0.0_f64;
    let mut max_d = 0.0_f32;
    let mut samples = 0usize;

    for &p in &low_poly.positions {
        if let Some(hit) = bvh.closest_point(p) {
            let d = hit.dist_sq.sqrt();
            sum += d as f64;
            max_d = max_d.max(d);
            samples += 1;
        }
    }
    for &[a, b, c] in low_poly.indices.as_chunks::<3>().0 {
        let centroid = (low_poly.positions[a as usize]
            + low_poly.positions[b as usize]
            + low_poly.positions[c as usize])
            / 3.0;
        if let Some(hit) = bvh.closest_point(centroid) {
            let d = hit.dist_sq.sqrt();
            sum += d as f64;
            max_d = max_d.max(d);
            samples += 1;
        }
    }

    if samples == 0 {
        (0.0, 0.0)
    } else {
        ((sum / samples as f64) as f32, max_d)
    }
}

// ---------------------------------------------------------------------------
// 2. Seam-Aware UV Unwrap & Deterministic Island Packing
// ---------------------------------------------------------------------------

/// Configuration for automatic seam-aware UV chart unwrapping and island packing.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct UvUnwrapConfig {
    /// Dihedral angle threshold in degrees above which adjacent faces split into separate charts.
    pub angle_threshold_deg: f32,
    /// Minimum texel gutter maintained between packed UV charts.
    pub gutter_px: u32,
    /// Reference texture atlas resolution in texels used to convert [`Self::gutter_px`] to UV space.
    pub atlas_size: u32,
    /// Whether triangles with different material slots are forced into separate UV charts.
    pub split_by_material: bool,
}

impl Default for UvUnwrapConfig {
    fn default() -> Self {
        Self {
            angle_threshold_deg: 66.0,
            gutter_px: 4,
            atlas_size: 512,
            split_by_material: true,
        }
    }
}

/// Island bin-packing strategy used by [`unwrap_and_pack_uvs_with_options`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UvPackingMode {
    /// Classic height-sorted horizontal shelf packer without 90-degree rotation.
    Shelf,
    /// Deterministic skyline contour packer testing both 0-degree and 90-degree
    /// chart orientations to minimize wasted atlas height.
    #[default]
    RotatedSkyline,
}

/// Extended UV unwrapping options pairing [`UvUnwrapConfig`] with iterative
/// conformal interior relaxation and island bin-packing mode selection.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct UvPackOptions {
    /// Base chart segmentation, gutter, atlas resolution, and material-split settings.
    pub base: UvUnwrapConfig,
    /// Number of iterative cotangent/MIPS conformal interior relaxation passes per chart.
    pub conformal_iterations: u32,
    /// Island packing algorithm used to place charts into `[0, 1]^2`.
    pub packing_mode: UvPackingMode,
}

impl Default for UvPackOptions {
    fn default() -> Self {
        Self {
            base: UvUnwrapConfig::default(),
            conformal_iterations: 6,
            packing_mode: UvPackingMode::RotatedSkyline,
        }
    }
}

/// Summary metadata for one packed UV island emitted by [`unwrap_and_pack_uvs`].
#[derive(Clone, Debug, PartialEq)]
pub struct UvChartInfo {
    /// Zero-based chart identifier.
    pub chart_id: usize,
    /// Number of triangles contained in this chart.
    pub triangle_count: usize,
    /// Lower-left `(u, v)` corner of the chart's packed bounding box in `[0, 1]^2`.
    pub uv_min: [f32; 2],
    /// Upper-right `(u, v)` corner of the chart's packed bounding box in `[0, 1]^2`.
    pub uv_max: [f32; 2],
    /// Material slot assigned to triangles in this chart.
    pub material_slot: u32,
}

/// Result of [`unwrap_and_pack_uvs`] and [`unwrap_and_pack_uvs_with_options`],
/// including the seam-split UV-mapped mesh, chart bounding metadata, overall
/// packing efficiency, and area-weighted RMS singular-value stretch.
#[derive(Clone, Debug, PartialEq)]
pub struct UvUnwrapResult {
    /// Output mesh with clean seam-split vertices and valid UVs strictly inside `[0, 1]^2`.
    pub mesh: BakeTriMesh,
    /// Metadata and packed bounding rectangles for every chart.
    pub charts: Vec<UvChartInfo>,
    /// Packing efficiency in `0.0..=1.0` (sum of packed 2D chart areas divided by `[0, 1]^2`).
    pub packing_efficiency: f32,
    /// Area-weighted RMS singular-value UV stretch (`>= 1.0`, `1.0` = isometric perfection).
    pub mean_stretch: f32,
}

/// Intermediate chart representation prior to final atlas placement.
struct ParameterizedChart {
    chart_id: usize,
    material_slot: u32,
    tris: Vec<usize>,
    /// Unique welded vertex IDs belonging to this chart, in deterministic order.
    weld_verts: Vec<usize>,
    /// Local UV coordinates normalized to `[0, width] x [0, height]` with uniform 3D texel density.
    local_uvs: Vec<[f32; 2]>,
    width: f32,
    height: f32,
    uv_area_unscaled: f32,
}

/// Final atlas placement for one chart in `[0, 1]^2`, including optional 90-degree rotation.
#[derive(Clone, Copy, Debug)]
struct ChartPlacement {
    origin_u: f32,
    origin_v: f32,
    rotated_90: bool,
}

/// Candidate entry for best-first chart flood-fill prioritization.
#[derive(Clone, Copy, Debug)]
struct ChartCandidate {
    alignment: f32,
    tri: usize,
}

impl PartialEq for ChartCandidate {
    fn eq(&self, other: &Self) -> bool {
        self.alignment.to_bits() == other.alignment.to_bits() && self.tri == other.tri
    }
}

impl Eq for ChartCandidate {}

impl PartialOrd for ChartCandidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ChartCandidate {
    fn cmp(&self, other: &Self) -> Ordering {
        self.alignment
            .total_cmp(&other.alignment)
            .then_with(|| other.tri.cmp(&self.tri))
    }
}

/// Segments `mesh` into seam-, material-, dihedral-, and normal-spread-bounded UV charts,
/// parameterizes each chart onto its local tangent basis with iterative conformal interior
/// relaxation and uniform texel density, and deterministically packs all charts into
/// `[0, 1]^2` using 90-degree-rotated skyline packing with zero overlapping bounding boxes.
pub fn unwrap_and_pack_uvs(
    mesh: &BakeTriMesh,
    explicit_seams: &[(u32, u32)],
    config: &UvUnwrapConfig,
) -> Result<UvUnwrapResult, String> {
    let options = UvPackOptions {
        base: *config,
        ..UvPackOptions::default()
    };
    unwrap_and_pack_uvs_with_options(mesh, explicit_seams, &options)
}

/// Segments `mesh` into UV charts, applies [`UvPackOptions::conformal_iterations`] passes
/// of orientation-preserving conformal interior relaxation per chart, and packs all charts
/// into `[0, 1]^2` using [`UvPackOptions::packing_mode`].
pub fn unwrap_and_pack_uvs_with_options(
    mesh: &BakeTriMesh,
    explicit_seams: &[(u32, u32)],
    options: &UvPackOptions,
) -> Result<UvUnwrapResult, String> {
    let config = &options.base;
    mesh.validate("unwrap input")?;
    if config.atlas_size == 0 {
        return Err("atlas_size must be greater than zero".to_string());
    }

    let tri_count = mesh.triangle_count();
    let vert_count = mesh.positions.len();
    let (weld_id, _) = build_weld_groups(&mesh.positions);

    let mut seam_raw_edges: HashSet<(u32, u32)> = HashSet::with_capacity(explicit_seams.len());
    let mut seam_welded_edges: HashSet<(usize, usize)> =
        HashSet::with_capacity(explicit_seams.len());
    for &(a, b) in explicit_seams {
        seam_raw_edges.insert((a.min(b), a.max(b)));
        if (a as usize) < vert_count && (b as usize) < vert_count {
            let wa = weld_id[a as usize];
            let wb = weld_id[b as usize];
            if wa != wb {
                seam_welded_edges.insert(edge_key_usize(wa, wb));
            }
        }
    }

    struct IncidentEdgeTri {
        tri: usize,
        raw_edge: (u32, u32),
    }

    let mut tri_normals = Vec::with_capacity(tri_count);
    let mut tri_areas = Vec::with_capacity(tri_count);
    let mut tri_mats = Vec::with_capacity(tri_count);
    let mut welded_edge_to_tris: BTreeMap<(usize, usize), Vec<IncidentEdgeTri>> = BTreeMap::new();

    for (ti, &[i0, i1, i2]) in mesh.indices.as_chunks::<3>().0.iter().enumerate() {
        let p0 = mesh.positions[i0 as usize];
        let p1 = mesh.positions[i1 as usize];
        let p2 = mesh.positions[i2 as usize];
        let cross = (p1 - p0).cross(p2 - p0);
        let len = cross.length();
        tri_areas.push(0.5 * len);
        tri_normals.push(if len > 1e-10 { cross / len } else { Vec3::Y });
        tri_mats.push(mesh.triangle_materials.get(ti).copied().unwrap_or(0));

        for (a, b) in [(i0, i1), (i1, i2), (i2, i0)] {
            let wa = weld_id[a as usize];
            let wb = weld_id[b as usize];
            if wa != wb {
                welded_edge_to_tris
                    .entry(edge_key_usize(wa, wb))
                    .or_default()
                    .push(IncidentEdgeTri {
                        tri: ti,
                        raw_edge: (a.min(b), a.max(b)),
                    });
            }
        }
    }

    // Build triangle adjacency across non-seam welded edges.
    let mut tri_adj: Vec<Vec<usize>> = vec![Vec::new(); tri_count];
    for (&w_edge, incident) in &welded_edge_to_tris {
        if seam_welded_edges.contains(&w_edge) {
            continue;
        }
        if incident
            .iter()
            .any(|inc| seam_raw_edges.contains(&inc.raw_edge))
        {
            continue;
        }
        if incident.len() == 2 {
            let t0 = incident[0].tri;
            let t1 = incident[1].tri;
            if t0 != t1 {
                tri_adj[t0].push(t1);
                tri_adj[t1].push(t0);
            }
        }
    }
    for nbrs in &mut tri_adj {
        nbrs.sort_unstable();
        nbrs.dedup();
    }

    let cos_dihedral = config
        .angle_threshold_deg
        .clamp(0.0, 180.0)
        .to_radians()
        .cos();
    let cos_spread = MAX_CHART_HALF_SPREAD_DEG.to_radians().cos();

    // Segment triangles into connected low-distortion charts.
    let mut visited = vec![false; tri_count];
    let mut chart_tri_lists: Vec<Vec<usize>> = Vec::new();
    for seed in 0..tri_count {
        if visited[seed] {
            continue;
        }
        visited[seed] = true;
        let seed_mat = tri_mats[seed];
        let seed_n = tri_normals[seed];
        let mut weighted_n = seed_n * tri_areas[seed].max(1e-6);
        let mut chart_tris = vec![seed];
        let mut frontier = BinaryHeap::new();

        for &nb in &tri_adj[seed] {
            if !visited[nb] {
                frontier.push(ChartCandidate {
                    alignment: tri_normals[nb].dot(seed_n),
                    tri: nb,
                });
            }
        }

        while let Some(cand) = frontier.pop() {
            let nb = cand.tri;
            if visited[nb] {
                continue;
            }
            if config.split_by_material && tri_mats[nb] != seed_mat {
                continue;
            }
            let nb_n = tri_normals[nb];
            let avg_n = weighted_n.normalize_or(seed_n);

            // Check dihedral angle against at least one already-admitted neighbor in this chart.
            let dihedral_ok = tri_adj[nb].iter().any(|&adj| {
                chart_tris.contains(&adj) && tri_normals[adj].dot(nb_n) >= cos_dihedral
            });
            if !dihedral_ok {
                continue;
            }
            // Enforce <= 150 deg cone spread so closed shells split cleanly without foldovers.
            if nb_n.dot(seed_n) < cos_spread || nb_n.dot(avg_n) < cos_spread {
                continue;
            }

            let candidate_avg = (weighted_n + nb_n * tri_areas[nb].max(1e-6)).normalize_or(seed_n);
            let all_positive = chart_tris
                .iter()
                .all(|&ct| tri_normals[ct].dot(candidate_avg) >= 0.15);
            if !all_positive || nb_n.dot(candidate_avg) < 0.15 {
                continue;
            }

            visited[nb] = true;
            weighted_n += nb_n * tri_areas[nb].max(1e-6);
            chart_tris.push(nb);

            let updated_avg = weighted_n.normalize_or(seed_n);
            for &next_nb in &tri_adj[nb] {
                if !visited[next_nb] {
                    frontier.push(ChartCandidate {
                        alignment: tri_normals[next_nb].dot(updated_avg),
                        tri: next_nb,
                    });
                }
            }
        }

        chart_tris.sort_unstable();
        chart_tri_lists.push(chart_tris);
    }

    // Parameterize each chart onto its tangent plane with conformal interior relaxation
    // and uniform 3D texel density.
    let mut charts: Vec<ParameterizedChart> = Vec::with_capacity(chart_tri_lists.len());
    for (chart_id, tris) in chart_tri_lists.into_iter().enumerate() {
        charts.push(parameterize_chart(
            chart_id,
            tris,
            mesh,
            &weld_id,
            &tri_normals,
            &tri_areas,
            &tri_mats,
            options.conformal_iterations,
        ));
    }

    // Deterministically pack all charts into [0, 1]^2 with gutter margins.
    let desired_gutter = (config.gutter_px as f32 / config.atlas_size as f32).clamp(0.0, 0.1);
    let (scale, placements) =
        pack_charts_deterministic(&charts, desired_gutter, options.packing_mode);

    // Emit seam-split output mesh and per-chart bounding rectangles.
    let mut out_positions = Vec::new();
    let mut out_normals = Vec::new();
    let mut out_uvs = Vec::new();
    let mut out_indices = Vec::with_capacity(mesh.indices.len());
    let mut out_materials = Vec::with_capacity(tri_count);
    let mut chart_infos = Vec::with_capacity(charts.len());
    let mut total_packed_uv_area = 0.0_f32;

    let input_has_normals = mesh.normals.len() == vert_count;

    for (chart_idx, chart) in charts.iter().enumerate() {
        let placement = placements[chart_idx];
        let mut vert_remap: HashMap<usize, u32> = HashMap::with_capacity(chart.weld_verts.len());
        let mut uv_min = [f32::INFINITY, f32::INFINITY];
        let mut uv_max = [f32::NEG_INFINITY, f32::NEG_INFINITY];

        // Emit chart vertices using the first encountered raw vertex per welded vertex for position/normal.
        let mut rep_raw_vert: HashMap<usize, usize> =
            HashMap::with_capacity(chart.weld_verts.len());
        for &ti in &chart.tris {
            let base = ti * 3;
            for k in 0..3 {
                let raw_v = mesh.indices[base + k] as usize;
                let w = weld_id[raw_v];
                rep_raw_vert.entry(w).or_insert(raw_v);
            }
        }

        for (local_i, &w) in chart.weld_verts.iter().enumerate() {
            let raw_v = rep_raw_vert[&w];
            let local = chart.local_uvs[local_i];
            let (u, v) = if placement.rotated_90 {
                // Orientation-preserving +90 deg rotation: (u', v') = (height - v, u).
                (
                    (placement.origin_u + (chart.height - local[1]) * scale).clamp(0.0, 1.0),
                    (placement.origin_v + local[0] * scale).clamp(0.0, 1.0),
                )
            } else {
                (
                    (placement.origin_u + local[0] * scale).clamp(0.0, 1.0),
                    (placement.origin_v + local[1] * scale).clamp(0.0, 1.0),
                )
            };
            uv_min[0] = uv_min[0].min(u);
            uv_min[1] = uv_min[1].min(v);
            uv_max[0] = uv_max[0].max(u);
            uv_max[1] = uv_max[1].max(v);

            let new_idx = out_positions.len() as u32;
            vert_remap.insert(w, new_idx);
            out_positions.push(mesh.positions[raw_v]);
            out_normals.push(if input_has_normals {
                mesh.normals[raw_v]
            } else {
                Vec3::Y
            });
            out_uvs.push([u, v]);
        }

        for &ti in &chart.tris {
            let base = ti * 3;
            let n0 = vert_remap[&weld_id[mesh.indices[base] as usize]];
            let n1 = vert_remap[&weld_id[mesh.indices[base + 1] as usize]];
            let n2 = vert_remap[&weld_id[mesh.indices[base + 2] as usize]];
            out_indices.push(n0);
            out_indices.push(n1);
            out_indices.push(n2);
            out_materials.push(tri_mats[ti]);

            let a = Vec2::from(out_uvs[n0 as usize]);
            let b = Vec2::from(out_uvs[n1 as usize]);
            let c = Vec2::from(out_uvs[n2 as usize]);
            total_packed_uv_area += 0.5 * ((b - a).perp_dot(c - a)).abs();
        }

        if !uv_min[0].is_finite() {
            uv_min = [placement.origin_u, placement.origin_v];
            uv_max = [placement.origin_u, placement.origin_v];
        }

        chart_infos.push(UvChartInfo {
            chart_id: chart.chart_id,
            triangle_count: chart.tris.len(),
            uv_min,
            uv_max,
            material_slot: chart.material_slot,
        });
    }

    let mut out_mesh = BakeTriMesh {
        positions: out_positions,
        normals: out_normals,
        uvs: out_uvs,
        indices: out_indices,
        triangle_materials: out_materials,
    };
    if !input_has_normals {
        out_mesh.recompute_smooth_normals();
    }

    let mean_stretch = compute_uv_stretch(&out_mesh);

    Ok(UvUnwrapResult {
        mesh: out_mesh,
        charts: chart_infos,
        packing_efficiency: total_packed_uv_area.clamp(0.0, 1.0),
        mean_stretch,
    })
}

/// Computes the scale-invariant, area-weighted root-mean-square singular-value UV
/// stretch metric (Sander et al. L2 stretch normalized by total 2D/3D area ratio).
///
/// The metric is always finite, deterministic, and `>= 1.0`, where `1.0` indicates
/// isometric perfection (zero angular distortion and uniform texel density across
/// all triangles). Returns `1.0` for empty or zero-area meshes.
pub fn compute_uv_stretch(mesh: &BakeTriMesh) -> f32 {
    if mesh.positions.is_empty() || mesh.uvs.len() < mesh.positions.len() || mesh.indices.len() < 3
    {
        return 1.0;
    }

    let mut total_area_3d = 0.0_f64;
    let mut total_area_2d = 0.0_f64;

    for &[i0, i1, i2] in mesh.indices.as_chunks::<3>().0 {
        let a = i0 as usize;
        let b = i1 as usize;
        let c = i2 as usize;
        if a >= mesh.positions.len() || b >= mesh.positions.len() || c >= mesh.positions.len() {
            continue;
        }
        let p0 = mesh.positions[a].as_dvec3();
        let p1 = mesh.positions[b].as_dvec3();
        let p2 = mesh.positions[c].as_dvec3();
        let area_3d = 0.5 * (p1 - p0).cross(p2 - p0).length();
        if area_3d <= 1e-14 || !area_3d.is_finite() {
            continue;
        }
        let uv0 = mesh.uvs[a];
        let uv1 = mesh.uvs[b];
        let uv2 = mesh.uvs[c];
        let du1 = (uv1[0] - uv0[0]) as f64;
        let dv1 = (uv1[1] - uv0[1]) as f64;
        let du2 = (uv2[0] - uv0[0]) as f64;
        let dv2 = (uv2[1] - uv0[1]) as f64;
        let area_2d = 0.5 * (du1 * dv2 - du2 * dv1).abs();
        total_area_3d += area_3d;
        if area_2d.is_finite() {
            total_area_2d += area_2d;
        }
    }

    if total_area_3d <= 1e-14 {
        return 1.0;
    }
    if total_area_2d <= 1e-14 {
        return 1000.0;
    }

    // Scale normalization factor S^2 = A_2d / A_3d makes the metric invariant to uniform
    // atlas scaling while preserving sensitivity to non-uniform texel density and shear.
    let area_ratio = total_area_2d / total_area_3d;
    const MAX_TRI_STRETCH_SQ: f64 = 1.0e6;
    let mut weighted_stretch_sq = 0.0_f64;

    for &[i0, i1, i2] in mesh.indices.as_chunks::<3>().0 {
        let a = i0 as usize;
        let b = i1 as usize;
        let c = i2 as usize;
        if a >= mesh.positions.len() || b >= mesh.positions.len() || c >= mesh.positions.len() {
            continue;
        }
        let p0 = mesh.positions[a].as_dvec3();
        let p1 = mesh.positions[b].as_dvec3();
        let p2 = mesh.positions[c].as_dvec3();
        let e1 = p1 - p0;
        let e2 = p2 - p0;
        let area_3d = 0.5 * e1.cross(e2).length();
        if area_3d <= 1e-14 || !area_3d.is_finite() {
            continue;
        }

        let uv0 = mesh.uvs[a];
        let uv1 = mesh.uvs[b];
        let uv2 = mesh.uvs[c];
        let du1 = (uv1[0] - uv0[0]) as f64;
        let dv1 = (uv1[1] - uv0[1]) as f64;
        let du2 = (uv2[0] - uv0[0]) as f64;
        let dv2 = (uv2[1] - uv0[1]) as f64;
        let det = du1 * dv2 - du2 * dv1;
        let denom = 2.0 * det * det;

        let tri_stretch_sq = if denom > 1e-24 && denom.is_finite() {
            let ss = e1 * dv2 - e2 * dv1;
            let st = e2 * du1 - e1 * du2;
            let raw = area_ratio * (ss.length_squared() + st.length_squared()) / denom;
            if raw.is_finite() {
                raw.clamp(0.0, MAX_TRI_STRETCH_SQ)
            } else {
                MAX_TRI_STRETCH_SQ
            }
        } else {
            MAX_TRI_STRETCH_SQ
        };

        weighted_stretch_sq += area_3d * tri_stretch_sq;
    }

    let rms = (weighted_stretch_sq / total_area_3d).sqrt();
    if rms.is_finite() {
        (rms as f32).max(1.0)
    } else {
        1.0
    }
}

/// Projects a single chart onto its area-weighted tangent frame, applies iterative
/// cotangent/MIPS conformal interior relaxation, aligns along its principal axis,
/// and scales to match 3D surface area for uniform texel density.
#[allow(clippy::too_many_arguments)]
fn parameterize_chart(
    chart_id: usize,
    tris: Vec<usize>,
    mesh: &BakeTriMesh,
    weld_id: &[usize],
    tri_normals: &[Vec3],
    tri_areas: &[f32],
    tri_mats: &[u32],
    conformal_iterations: u32,
) -> ParameterizedChart {
    let material_slot = tris.first().map_or(0, |&ti| tri_mats[ti]);
    let mut avg_n = Vec3::ZERO;
    let mut area_3d = 0.0_f32;
    let mut weld_verts = Vec::new();
    let mut weld_to_local: HashMap<usize, usize> = HashMap::new();
    let mut weld_pos: Vec<Vec3> = Vec::new();

    for &ti in &tris {
        let area = tri_areas[ti];
        area_3d += area;
        avg_n += tri_normals[ti] * area.max(1e-6);
        let base = ti * 3;
        for k in 0..3 {
            let raw_v = mesh.indices[base + k] as usize;
            let w = weld_id[raw_v];
            if let std::collections::hash_map::Entry::Vacant(e) = weld_to_local.entry(w) {
                let local_i = weld_verts.len();
                e.insert(local_i);
                weld_verts.push(w);
                weld_pos.push(mesh.positions[raw_v]);
            }
        }
    }

    let n_axis = avg_n.normalize_or(Vec3::Y);
    let (t_axis, b_axis) = orthonormal_basis(n_axis);

    let mut local_uvs: Vec<[f32; 2]> = weld_pos
        .iter()
        .map(|&p| [p.dot(t_axis), p.dot(b_axis)])
        .collect();

    // Iterative cotangent/MIPS conformal interior relaxation preserving triangle orientation.
    let local_tris: Vec<[usize; 3]> = tris
        .iter()
        .map(|&ti| {
            let base = ti * 3;
            [
                weld_to_local[&weld_id[mesh.indices[base] as usize]],
                weld_to_local[&weld_id[mesh.indices[base + 1] as usize]],
                weld_to_local[&weld_id[mesh.indices[base + 2] as usize]],
            ]
        })
        .collect();
    if conformal_iterations > 0 {
        relax_chart_conformal_uvs(&mut local_uvs, &weld_pos, &local_tris, conformal_iterations);
    }

    // Align chart along its principal 2D axis (orientation-preserving rotation) to pack tighter.
    align_chart_principal_axis(&mut local_uvs);

    // Normalize scale to preserve uniform texel density relative to 3D surface area.
    let mut area_2d = 0.0_f32;
    for &[a, b, c] in &local_tris {
        let pa = Vec2::from(local_uvs[a]);
        let pb = Vec2::from(local_uvs[b]);
        let pc = Vec2::from(local_uvs[c]);
        area_2d += 0.5 * ((pb - pa).perp_dot(pc - pa)).abs();
    }
    if area_2d > 1e-12 && area_3d > 1e-12 {
        let density_scale = (area_3d / area_2d).sqrt();
        for uv in &mut local_uvs {
            uv[0] *= density_scale;
            uv[1] *= density_scale;
        }
        area_2d *= density_scale * density_scale;
    }

    // Shift to [0, width] x [0, height]; rotate +90 deg if taller than wide so shelves pack tightly.
    let (mut min_uv, mut max_uv) = uv_bounds(&local_uvs);
    if (max_uv[1] - min_uv[1]) > (max_uv[0] - min_uv[0]) {
        for uv in &mut local_uvs {
            let (u, v) = (uv[0], uv[1]);
            uv[0] = -v;
            uv[1] = u;
        }
        (min_uv, max_uv) = uv_bounds(&local_uvs);
    }

    for uv in &mut local_uvs {
        uv[0] -= min_uv[0];
        uv[1] -= min_uv[1];
    }

    let width = (max_uv[0] - min_uv[0]).max(1e-5);
    let height = (max_uv[1] - min_uv[1]).max(1e-5);

    ParameterizedChart {
        chart_id,
        material_slot,
        tris,
        weld_verts,
        local_uvs,
        width,
        height,
        uv_area_unscaled: area_2d.max(width * height * 1e-4),
    }
}

/// Computes the cotangent of the 3D corner angle at `p_corner` formed by edges to `p_a` and `p_b`.
fn corner_cotangent_3d(p_corner: DVec3, p_a: DVec3, p_b: DVec3) -> f64 {
    let u = p_a - p_corner;
    let v = p_b - p_corner;
    let cross_len = u.cross(v).length();
    if cross_len > 1e-12 {
        (u.dot(v) / cross_len).clamp(-50.0, 50.0)
    } else {
        0.0
    }
}

/// Evaluates the 1-ring area-weighted combined MIPS conformal + normalized L2
/// stretch energy, analytical gradient, and diagonal Hessian preconditioner for
/// moving vertex `vi` to `cand_uv`.
///
/// Returns `None` if any incident triangle would flip orientation or collapse below
/// the foldover guard threshold.
#[allow(clippy::too_many_arguments)]
fn ring_mips_energy_and_grad(
    vi: usize,
    cand_uv: DVec2,
    uvs: &[[f32; 2]],
    tris: &[[usize; 3]],
    tri_area_3d: &[f64],
    tri_cots: &[[f64; 3]],
    incident: &[(usize, usize)],
    area_ratio: f64,
) -> Option<(f64, DVec2, f64)> {
    let mut energy = 0.0_f64;
    let mut grad = DVec2::ZERO;
    let mut hess_diag = 0.0_f64;

    for &(ti, slot) in incident {
        let tri = tris[ti];
        let cots = tri_cots[ti];
        let (v0, v1, v2, c0, c1, c2) = match slot {
            0 => (tri[0], tri[1], tri[2], cots[0], cots[1], cots[2]),
            1 => (tri[1], tri[2], tri[0], cots[1], cots[2], cots[0]),
            _ => (tri[2], tri[0], tri[1], cots[2], cots[0], cots[1]),
        };
        debug_assert_eq!(v0, vi);

        let orig0 = DVec2::new(uvs[v0][0] as f64, uvs[v0][1] as f64);
        let u1 = DVec2::new(uvs[v1][0] as f64, uvs[v1][1] as f64);
        let u2 = DVec2::new(uvs[v2][0] as f64, uvs[v2][1] as f64);

        let orig_d = (u1.x - orig0.x) * (u2.y - orig0.y) - (u1.y - orig0.y) * (u2.x - orig0.x);
        let new_d =
            (u1.x - cand_uv.x) * (u2.y - cand_uv.y) - (u1.y - cand_uv.y) * (u2.x - cand_uv.x);

        // Strict foldover guard: never flip or collapse any incident triangle's signed area.
        if orig_d > 1e-10 && new_d <= 1e-10 {
            return None;
        }
        if orig_d < -1e-10 && new_d >= -1e-10 {
            return None;
        }
        if new_d.abs() <= 1e-10 {
            continue;
        }

        let sign = if new_d > 0.0 { 1.0 } else { -1.0 };
        let d_pos = sign * new_d;

        // Exact Pinkall-Polthier / MIPS conformal energy (`N / D`) paired with
        // normalized Sander L2 singular-value stretch (`2 * area_ratio * A_3d * N / D^2`)
        // so relaxation reduces angular distortion without shrinking interior texel density.
        let e01_sq = (u1 - cand_uv).length_squared();
        let e12_sq = (u2 - u1).length_squared();
        let e20_sq = (cand_uv - u2).length_squared();
        let num = c2 * e01_sq + c0 * e12_sq + c1 * e20_sq;
        let d2 = d_pos * d_pos;
        let e_mips = num / d_pos;
        let l2_scale = 2.0 * area_ratio * tri_area_3d[ti].max(1e-12);
        let e_l2 = l2_scale * num / d2;
        let e_combined = 0.5 * e_mips + 0.5 * e_l2;
        if !e_combined.is_finite() {
            return None;
        }

        let grad_num = 2.0 * c2 * (cand_uv - u1) + 2.0 * c1 * (cand_uv - u2);
        let grad_d = DVec2::new(-(u2.y - u1.y), u2.x - u1.x) * sign;
        let grad_mips = (d_pos * grad_num - num * grad_d) / d2;
        let grad_l2 = l2_scale * (d_pos * grad_num - 2.0 * num * grad_d) / (d2 * d_pos);
        let grad_e = 0.5 * grad_mips + 0.5 * grad_l2;

        let w_tri = tri_area_3d[ti].max(1e-8);
        let cot_pair = (c1 + c2).max(1e-3);
        let h_mips = 2.0 * cot_pair / d_pos;
        let h_l2 = l2_scale * 2.0 * cot_pair / d2;
        energy += w_tri * e_combined;
        grad += grad_e * w_tri;
        hess_diag += w_tri * (0.5 * h_mips + 0.5 * h_l2);
    }

    Some((energy, grad, hess_diag))
}

/// Applies iterative weighted cotangent/MIPS conformal relaxation to interior chart
/// vertices while strictly guarding against negative-area foldovers.
fn relax_chart_conformal_uvs(
    uvs: &mut [[f32; 2]],
    positions: &[Vec3],
    tris: &[[usize; 3]],
    iterations: u32,
) {
    let n = uvs.len();
    if iterations == 0 || n < 4 || tris.len() < 2 {
        return;
    }

    let mut edge_counts: HashMap<(usize, usize), usize> = HashMap::new();
    let mut edge_cot_weights: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    let mut vert_tris: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];
    let mut tri_area_3d = Vec::with_capacity(tris.len());
    let mut tri_cots = Vec::with_capacity(tris.len());
    let mut total_area_3d = 0.0_f64;
    let mut total_area_2d = 0.0_f64;

    for (ti, &[a, b, c]) in tris.iter().enumerate() {
        vert_tris[a].push((ti, 0));
        vert_tris[b].push((ti, 1));
        vert_tris[c].push((ti, 2));

        let pa = positions[a].as_dvec3();
        let pb = positions[b].as_dvec3();
        let pc = positions[c].as_dvec3();
        let area = 0.5 * (pb - pa).cross(pc - pa).length();
        let cot_a = corner_cotangent_3d(pa, pb, pc);
        let cot_b = corner_cotangent_3d(pb, pc, pa);
        let cot_c = corner_cotangent_3d(pc, pa, pb);
        tri_area_3d.push(area);
        tri_cots.push([cot_a, cot_b, cot_c]);
        total_area_3d += area;

        let u0 = DVec2::new(uvs[a][0] as f64, uvs[a][1] as f64);
        let u1 = DVec2::new(uvs[b][0] as f64, uvs[b][1] as f64);
        let u2 = DVec2::new(uvs[c][0] as f64, uvs[c][1] as f64);
        total_area_2d +=
            0.5 * ((u1.x - u0.x) * (u2.y - u0.y) - (u1.y - u0.y) * (u2.x - u0.x)).abs();

        // Positive clamped cotangent weights for harmonic neighbor targets.
        for ((u, v), cot_opp) in [((b, c), cot_a), ((c, a), cot_b), ((a, b), cot_c)] {
            let key = edge_key_usize(u, v);
            *edge_counts.entry(key).or_insert(0) += 1;
            *edge_cot_weights.entry(key).or_insert(0.0) += cot_opp.max(0.05);
        }
    }

    let area_ratio = if total_area_3d > 1e-14 && total_area_2d > 1e-14 {
        total_area_2d / total_area_3d
    } else {
        1.0
    };

    let mut is_boundary = vec![false; n];
    for (&(u, v), &count) in &edge_counts {
        if count == 1 {
            is_boundary[u] = true;
            is_boundary[v] = true;
        }
    }

    let mut cot_neighbors: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n];
    for (&(u, v), &w) in &edge_cot_weights {
        cot_neighbors[u].push((v, w));
        cot_neighbors[v].push((u, w));
    }

    for _ in 0..iterations {
        for vi in 0..n {
            if is_boundary[vi] || cot_neighbors[vi].is_empty() || vert_tris[vi].is_empty() {
                continue;
            }
            let orig = DVec2::new(uvs[vi][0] as f64, uvs[vi][1] as f64);
            let Some((cur_energy, grad, hess_diag)) = ring_mips_energy_and_grad(
                vi,
                orig,
                uvs,
                tris,
                &tri_area_3d,
                &tri_cots,
                &vert_tris[vi],
                area_ratio,
            ) else {
                continue;
            };

            let mut best_uv = orig;
            let mut best_energy = cur_energy;

            // Candidate A: 3D cotangent-weighted harmonic step.
            let mut weighted_sum = DVec2::ZERO;
            let mut weight_total = 0.0_f64;
            for &(nb, w) in &cot_neighbors[vi] {
                weighted_sum += DVec2::new(uvs[nb][0] as f64, uvs[nb][1] as f64) * w;
                weight_total += w;
            }
            if weight_total > 1e-12 {
                let harmonic_target = weighted_sum / weight_total;
                for blend in [0.5_f64, 0.25] {
                    let cand = orig.lerp(harmonic_target, blend);
                    if let Some((e, _, _)) = ring_mips_energy_and_grad(
                        vi,
                        cand,
                        uvs,
                        tris,
                        &tri_area_3d,
                        &tri_cots,
                        &vert_tris[vi],
                        area_ratio,
                    ) {
                        if e < best_energy - 1e-12 {
                            best_energy = e;
                            best_uv = cand;
                        }
                    }
                }
            }

            // Candidate B: Diagonal-Hessian preconditioned conformal+stretch descent with line search.
            if hess_diag > 1e-12 && grad.length_squared() > 1e-20 {
                let step_vec = grad / hess_diag;
                for alpha in [0.5_f64, 0.25, 0.125, 0.0625] {
                    let cand = orig - step_vec * alpha;
                    if let Some((e, _, _)) = ring_mips_energy_and_grad(
                        vi,
                        cand,
                        uvs,
                        tris,
                        &tri_area_3d,
                        &tri_cots,
                        &vert_tris[vi],
                        area_ratio,
                    ) {
                        if e < best_energy - 1e-12 {
                            best_uv = cand;
                            break;
                        }
                    }
                }
            }

            uvs[vi] = [best_uv.x as f32, best_uv.y as f32];
        }
    }
}

/// Rotates a chart's 2D UV points around the origin using a 2x2 PCA principal axis
/// (pure rotation with determinant `+1`) to minimize axis-aligned bounding box waste.
fn align_chart_principal_axis(uvs: &mut [[f32; 2]]) {
    if uvs.len() < 3 {
        return;
    }
    let mut mean = Vec2::ZERO;
    for &uv in uvs.iter() {
        mean += Vec2::from(uv);
    }
    mean /= uvs.len() as f32;

    let mut cxx = 0.0_f64;
    let mut cxy = 0.0_f64;
    let mut cyy = 0.0_f64;
    for &uv in uvs.iter() {
        let dx = (uv[0] - mean.x) as f64;
        let dy = (uv[1] - mean.y) as f64;
        cxx += dx * dx;
        cxy += dx * dy;
        cyy += dy * dy;
    }
    if cxy.abs() < 1e-12 && (cxx - cyy).abs() < 1e-12 {
        return;
    }
    let theta = 0.5 * (2.0 * cxy).atan2(cxx - cyy);
    let cos_t = theta.cos() as f32;
    let sin_t = theta.sin() as f32;

    // Compare rotated bbox area against original bbox area; apply only if tighter.
    let (orig_min, orig_max) = uv_bounds(uvs);
    let orig_area = (orig_max[0] - orig_min[0]) * (orig_max[1] - orig_min[1]);

    let mut rot_min = [f32::INFINITY; 2];
    let mut rot_max = [f32::NEG_INFINITY; 2];
    for &uv in uvs.iter() {
        let ru = uv[0] * cos_t + uv[1] * sin_t;
        let rv = -uv[0] * sin_t + uv[1] * cos_t;
        rot_min[0] = rot_min[0].min(ru);
        rot_min[1] = rot_min[1].min(rv);
        rot_max[0] = rot_max[0].max(ru);
        rot_max[1] = rot_max[1].max(rv);
    }
    let rot_area = (rot_max[0] - rot_min[0]) * (rot_max[1] - rot_min[1]);
    if rot_area + 1e-7 < orig_area {
        for uv in uvs.iter_mut() {
            let (u, v) = (uv[0], uv[1]);
            uv[0] = u * cos_t + v * sin_t;
            uv[1] = -u * sin_t + v * cos_t;
        }
    }
}

/// Horizontal contour segment in the deterministic skyline bin packer.
#[derive(Clone, Copy, Debug)]
struct SkylineNode {
    x: f64,
    y: f64,
    width: f64,
}

/// Scoring rule used when selecting the best skyline contour placement.
#[derive(Clone, Copy, Debug)]
enum SkylineHeuristic {
    BottomLeft,
    MinWaste,
}

/// Precomputed deterministic chart sort orders shared across binary search steps.
struct PackOrders {
    by_height: Vec<usize>,
    by_max_side: Vec<usize>,
    by_area: Vec<usize>,
}

impl PackOrders {
    fn new(charts: &[ParameterizedChart]) -> Self {
        let mut by_height: Vec<usize> = (0..charts.len()).collect();
        by_height.sort_by(|&a, &b| {
            charts[b]
                .height
                .total_cmp(&charts[a].height)
                .then_with(|| charts[b].width.total_cmp(&charts[a].width))
                .then_with(|| charts[a].chart_id.cmp(&charts[b].chart_id))
        });

        let mut by_max_side: Vec<usize> = (0..charts.len()).collect();
        by_max_side.sort_by(|&a, &b| {
            let max_a = charts[a].width.max(charts[a].height);
            let max_b = charts[b].width.max(charts[b].height);
            let min_a = charts[a].width.min(charts[a].height);
            let min_b = charts[b].width.min(charts[b].height);
            max_b
                .total_cmp(&max_a)
                .then_with(|| min_b.total_cmp(&min_a))
                .then_with(|| charts[a].chart_id.cmp(&charts[b].chart_id))
        });

        let mut by_area: Vec<usize> = (0..charts.len()).collect();
        by_area.sort_by(|&a, &b| {
            let area_a = charts[a].width * charts[a].height;
            let area_b = charts[b].width * charts[b].height;
            area_b
                .total_cmp(&area_a)
                .then_with(|| {
                    charts[b]
                        .width
                        .max(charts[b].height)
                        .total_cmp(&charts[a].width.max(charts[a].height))
                })
                .then_with(|| charts[a].chart_id.cmp(&charts[b].chart_id))
        });

        Self {
            by_height,
            by_max_side,
            by_area,
        }
    }
}

/// Deterministically packs all parameterized charts into `[0, 1]^2` using either
/// `UvPackingMode::Shelf` or `UvPackingMode::RotatedSkyline`, paired with binary
/// search over uniform global texel density scale.
fn pack_charts_deterministic(
    charts: &[ParameterizedChart],
    desired_gutter: f32,
    mode: UvPackingMode,
) -> (f32, Vec<ChartPlacement>) {
    if charts.is_empty() {
        return (1.0, Vec::new());
    }

    let orders = PackOrders::new(charts);
    let total_rect_area: f32 = charts
        .iter()
        .map(|c| c.width * c.height + c.uv_area_unscaled * 0.0)
        .sum::<f32>()
        .max(1e-8);

    // If extremely many charts exceed atlas capacity at `desired_gutter`, gracefully
    // reduce effective gutter until packing succeeds.
    let mut gutter = desired_gutter;
    let mut best_scale = 0.0_f32;
    let mut best_placements = vec![
        ChartPlacement {
            origin_u: 0.0,
            origin_v: 0.0,
            rotated_90: false,
        };
        charts.len()
    ];

    for _attempt in 0..8 {
        let border = gutter * 0.5;
        let usable = (1.0 - 2.0 * border).max(1e-4);
        let mut hi = (usable / total_rect_area.sqrt()) * 1.5;
        let mut lo = 0.0_f32;

        // Ensure `hi` actually fails (upper bound).
        while try_pack_with_mode(charts, &orders, hi, gutter, border, mode).is_some() && hi < 1e6 {
            lo = hi;
            hi *= 2.0;
        }
        // Check whether a tiny positive scale fits with this gutter.
        let tiny = (usable / (charts.len() as f32 + 1.0)) * 1e-3;
        if lo == 0.0 {
            if let Some(p) = try_pack_with_mode(charts, &orders, tiny, gutter, border, mode) {
                lo = tiny;
                best_scale = tiny;
                best_placements = p;
            } else {
                gutter *= 0.5;
                continue;
            }
        }

        for _ in 0..28 {
            let mid = 0.5 * (lo + hi);
            if let Some(placements) = try_pack_with_mode(charts, &orders, mid, gutter, border, mode)
            {
                lo = mid;
                best_scale = mid;
                best_placements = placements;
            } else {
                hi = mid;
            }
        }
        break;
    }

    (best_scale, best_placements)
}

/// Dispatches a single fixed-scale packing feasibility attempt according to `mode`.
fn try_pack_with_mode(
    charts: &[ParameterizedChart],
    orders: &PackOrders,
    scale: f32,
    gutter: f32,
    border: f32,
    mode: UvPackingMode,
) -> Option<Vec<ChartPlacement>> {
    match mode {
        UvPackingMode::Shelf => try_shelf_pack(charts, &orders.by_height, scale, gutter, border),
        UvPackingMode::RotatedSkyline => {
            try_rotated_skyline_pack(charts, orders, scale, gutter, border)
        }
    }
}

/// Attempts a deterministic 90-degree-rotated skyline layout at uniform scale `scale`,
/// testing both 0-degree and 90-degree orientations per chart while guaranteeing exact
/// `gutter` separation and zero overlapping bounding boxes.
fn try_rotated_skyline_pack(
    charts: &[ParameterizedChart],
    orders: &PackOrders,
    scale: f32,
    gutter: f32,
    border: f32,
) -> Option<Vec<ChartPlacement>> {
    try_skyline_with_order(
        charts,
        &orders.by_max_side,
        scale,
        gutter,
        border,
        SkylineHeuristic::MinWaste,
    )
    .or_else(|| {
        try_skyline_with_order(
            charts,
            &orders.by_max_side,
            scale,
            gutter,
            border,
            SkylineHeuristic::BottomLeft,
        )
    })
    .or_else(|| {
        try_skyline_with_order(
            charts,
            &orders.by_area,
            scale,
            gutter,
            border,
            SkylineHeuristic::BottomLeft,
        )
    })
    .or_else(|| {
        try_skyline_with_order(
            charts,
            &orders.by_height,
            scale,
            gutter,
            border,
            SkylineHeuristic::BottomLeft,
        )
    })
    .or_else(|| try_shelf_pack(charts, &orders.by_height, scale, gutter, border))
}

/// Runs one deterministic skyline packing pass over `order` using `heuristic`.
fn try_skyline_with_order(
    charts: &[ParameterizedChart],
    order: &[usize],
    scale: f32,
    gutter: f32,
    border: f32,
    heuristic: SkylineHeuristic,
) -> Option<Vec<ChartPlacement>> {
    // Packing expanded (cw + gutter, ch + gutter) boxes inside [0, 1 - 2*border + gutter]^2
    // and shifting each origin by +border guarantees exact `border` outer margin and exact
    // `gutter` separation between every pair of placed charts.
    let border_d = border as f64;
    let gutter_d = gutter as f64;
    let bin_w = 1.0 - 2.0 * border_d + gutter_d;
    let bin_h = bin_w;
    if bin_w <= 1e-12 || 1.0 - 2.0 * border_d <= 1e-12 {
        return None;
    }

    let mut skyline = vec![SkylineNode {
        x: 0.0,
        y: 0.0,
        width: bin_w,
    }];
    let mut placements = vec![
        ChartPlacement {
            origin_u: 0.0,
            origin_v: 0.0,
            rotated_90: false,
        };
        charts.len()
    ];

    for &ci in order {
        let cw = charts[ci].width as f64 * scale as f64;
        let ch = charts[ci].height as f64 * scale as f64;
        let orientations = [
            (cw + gutter_d, ch + gutter_d, false),
            (ch + gutter_d, cw + gutter_d, true),
        ];

        struct BestFit {
            skyline_idx: usize,
            x: f64,
            y: f64,
            top_y: f64,
            waste: f64,
            ew: f64,
            eh: f64,
            rotated_90: bool,
        }

        let mut best: Option<BestFit> = None;

        for (ew, eh, rotated_90) in orientations {
            if ew > bin_w + 1e-12 || eh > bin_h + 1e-12 {
                continue;
            }
            for si in 0..skyline.len() {
                let Some((y, waste)) = skyline_fit_y(&skyline, si, ew, eh, bin_w, bin_h) else {
                    continue;
                };
                let x = skyline[si].x;
                let top_y = y + eh;
                let is_better = match &best {
                    None => true,
                    Some(cur) => match heuristic {
                        SkylineHeuristic::BottomLeft => top_y
                            .total_cmp(&cur.top_y)
                            .then_with(|| waste.total_cmp(&cur.waste))
                            .then_with(|| y.total_cmp(&cur.y))
                            .then_with(|| x.total_cmp(&cur.x))
                            .then_with(|| rotated_90.cmp(&cur.rotated_90))
                            .is_lt(),
                        SkylineHeuristic::MinWaste => waste
                            .total_cmp(&cur.waste)
                            .then_with(|| top_y.total_cmp(&cur.top_y))
                            .then_with(|| y.total_cmp(&cur.y))
                            .then_with(|| x.total_cmp(&cur.x))
                            .then_with(|| rotated_90.cmp(&cur.rotated_90))
                            .is_lt(),
                    },
                };
                if is_better {
                    best = Some(BestFit {
                        skyline_idx: si,
                        x,
                        y,
                        top_y,
                        waste,
                        ew,
                        eh,
                        rotated_90,
                    });
                }
            }
        }

        let chosen = best?;
        placements[ci] = ChartPlacement {
            origin_u: (chosen.x + border_d) as f32,
            origin_v: (chosen.y + border_d) as f32,
            rotated_90: chosen.rotated_90,
        };
        insert_skyline_rect(
            &mut skyline,
            chosen.skyline_idx,
            chosen.ew,
            chosen.y + chosen.eh,
        );
    }

    Some(placements)
}

/// Evaluates whether a `(rect_w, rect_h)` expanded box fits starting at `skyline[start_idx].x`,
/// returning `(base_y, wasted_area_under_rect)` if it fits within `(bin_w, bin_h)`.
fn skyline_fit_y(
    skyline: &[SkylineNode],
    start_idx: usize,
    rect_w: f64,
    rect_h: f64,
    bin_w: f64,
    bin_h: f64,
) -> Option<(f64, f64)> {
    let x = skyline[start_idx].x;
    let end_x = x + rect_w;
    if end_x > bin_w + 1e-12 {
        return None;
    }

    let mut max_y = 0.0_f64;
    let mut end_idx = start_idx;
    while end_idx < skyline.len() && skyline[end_idx].x < end_x - 1e-12 {
        max_y = max_y.max(skyline[end_idx].y);
        end_idx += 1;
    }
    if max_y + rect_h > bin_h + 1e-12 {
        return None;
    }

    let mut waste = 0.0_f64;
    for node in &skyline[start_idx..end_idx] {
        let seg_start = node.x.max(x);
        let seg_end = (node.x + node.width).min(end_x);
        let overlap = (seg_end - seg_start).max(0.0);
        waste += overlap * (max_y - node.y).max(0.0);
    }

    Some((max_y, waste))
}

/// Inserts a placed rectangle's upper contour into `skyline` and merges equal-height neighbors
/// without ever lowering existing skyline elevations.
fn insert_skyline_rect(
    skyline: &mut Vec<SkylineNode>,
    start_idx: usize,
    rect_w: f64,
    new_top: f64,
) {
    let new_x = skyline[start_idx].x;
    let new_end = new_x + rect_w;

    // Remove fully covered segments and trim any partially covered trailing segment.
    while start_idx < skyline.len() {
        let seg_end = skyline[start_idx].x + skyline[start_idx].width;
        if seg_end <= new_end + 1e-12 {
            skyline.remove(start_idx);
        } else {
            if skyline[start_idx].x < new_end {
                skyline[start_idx].x = new_end;
                skyline[start_idx].width = seg_end - new_end;
            }
            break;
        }
    }

    skyline.insert(
        start_idx,
        SkylineNode {
            x: new_x,
            y: new_top,
            width: rect_w,
        },
    );

    // Merge adjacent segments with matching height (taking max y so elevation never drops).
    let mut i = 0;
    while i + 1 < skyline.len() {
        if (skyline[i].y - skyline[i + 1].y).abs() <= 1e-11 {
            skyline[i].y = skyline[i].y.max(skyline[i + 1].y);
            let merged_end = skyline[i + 1].x + skyline[i + 1].width;
            skyline[i].width = merged_end - skyline[i].x;
            skyline.remove(i + 1);
        } else {
            i += 1;
        }
    }
}

/// Attempts a deterministic shelf layout at uniform scale `scale` with `gutter`
/// spacing and `border` outer margin.
fn try_shelf_pack(
    charts: &[ParameterizedChart],
    order: &[usize],
    scale: f32,
    gutter: f32,
    border: f32,
) -> Option<Vec<ChartPlacement>> {
    let limit = 1.0 - border;
    let usable = limit - border;
    if usable <= 0.0 {
        return None;
    }

    let mut placements = vec![
        ChartPlacement {
            origin_u: 0.0,
            origin_v: 0.0,
            rotated_90: false,
        };
        charts.len()
    ];
    let mut cursor_x = border;
    let mut cursor_y = border;
    let mut shelf_h = 0.0_f32;

    for &ci in order {
        let cw = charts[ci].width * scale;
        let ch = charts[ci].height * scale;
        if cw > usable + 1e-7 || ch > usable + 1e-7 {
            return None;
        }
        if cursor_x > border + 1e-7 && cursor_x + cw > limit + 1e-7 {
            cursor_y += shelf_h + gutter;
            cursor_x = border;
            shelf_h = 0.0;
        }
        if cursor_y + ch > limit + 1e-7 {
            return None;
        }
        placements[ci] = ChartPlacement {
            origin_u: cursor_x,
            origin_v: cursor_y,
            rotated_90: false,
        };
        cursor_x += cw + gutter;
        shelf_h = shelf_h.max(ch);
    }

    Some(placements)
}

// ---------------------------------------------------------------------------
// 3. BVH-Accelerated High-to-Low Ray Baker
// ---------------------------------------------------------------------------

/// Configuration controlling UV rasterization, cage raycasting, hemisphere AO,
/// inward thickness sampling, and gutter dilation in [`bake_high_to_low`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BakeConfig {
    /// Output texture width in texels.
    pub width: u32,
    /// Output texture height in texels.
    pub height: u32,
    /// Outward offset along the low-poly smooth normal where cage rays originate.
    pub cage_offset: f32,
    /// Maximum inward search depth along the negative low-poly normal past the low-poly surface.
    pub max_ray_distance: f32,
    /// Number of deterministic cosine-weighted Fibonacci hemisphere rays for ambient occlusion.
    pub ao_samples: u32,
    /// Maximum world-space ray length for ambient occlusion tests.
    pub ao_max_distance: f32,
    /// Number of deterministic inward hemisphere rays for local thickness estimation.
    pub thickness_samples: u32,
    /// Maximum world-space ray length for local thickness estimation.
    pub thickness_max_distance: f32,
    /// Number of 8-neighbor UV seam dilation passes applied to uncovered gutter texels.
    pub dilation_px: u32,
}

impl Default for BakeConfig {
    fn default() -> Self {
        Self {
            width: 256,
            height: 256,
            cage_offset: 0.05,
            max_ray_distance: 0.25,
            ao_samples: 16,
            ao_max_distance: 0.6,
            thickness_samples: 8,
            thickness_max_distance: 1.0,
            dilation_px: 4,
        }
    }
}

/// Default process-wide bake-memory pool. One 4096² cinematic bake peaked near
/// 4.1 GiB, so 6 GiB fits that bake with headroom and makes a second cinematic
/// bake wait instead of allocating another full atlas on the same machine.
pub const DEFAULT_BAKE_MEMORY_POOL_BYTES: u64 = 6 * 1024 * 1024 * 1024;

/// Compatibility alias for the process-wide default pool size.
pub const DEFAULT_BAKE_MEMORY_BUDGET: u64 = DEFAULT_BAKE_MEMORY_POOL_BYTES;

/// Environment variable that overrides [`DEFAULT_BAKE_MEMORY_POOL_BYTES`].
pub const BAKE_MEMORY_POOL_ENV: &str = "RNDR_BAKE_MEMORY_POOL_BYTES";

/// Bytes retained by one [`BakedMeshMaps`] texel: four `vec3`s, five `f32`
/// channels, a material id, and a coverage flag.
pub const BAKED_MAPS_BYTES_PER_TEXEL: u64 = 73;

/// Bytes retained by the [`rndr_motion::GeometryMasks`] derived from a bake.
pub const GEOMETRY_MASK_BYTES_PER_TEXEL: u64 = 36;

/// Extra bytes per texel for the compiled mask clone, PBR cook, detail-map
/// encode temporaries, and GLB packaging buffers measured on a 4096 bake.
pub const BAKE_COMPILE_BYTES_PER_TEXEL: u64 = 84;

struct BakeMemoryPool {
    capacity: u64,
    reserved: u64,
    waiters: u64,
}

fn default_bake_memory_pool_bytes() -> u64 {
    std::env::var(BAKE_MEMORY_POOL_ENV)
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|&bytes| bytes > 0)
        .unwrap_or(DEFAULT_BAKE_MEMORY_POOL_BYTES)
}

fn bake_memory_pool() -> &'static (Mutex<BakeMemoryPool>, Condvar) {
    static POOL: OnceLock<(Mutex<BakeMemoryPool>, Condvar)> = OnceLock::new();
    POOL.get_or_init(|| {
        (
            Mutex::new(BakeMemoryPool {
                capacity: default_bake_memory_pool_bytes(),
                reserved: 0,
                waiters: 0,
            }),
            Condvar::new(),
        )
    })
}

fn lock_bake_memory_pool(
    pool: &Mutex<BakeMemoryPool>,
) -> std::sync::MutexGuard<'_, BakeMemoryPool> {
    pool.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// RAII reservation against the process-wide bake-memory pool.
///
/// Dropping the guard releases the reserved bytes, including on error returns
/// and unwinding panics.
#[derive(Debug)]
pub struct BakeMemoryReservation {
    bytes: u64,
}

impl BakeMemoryReservation {
    /// Bytes held by this reservation.
    #[must_use]
    pub const fn bytes(&self) -> u64 {
        self.bytes
    }
}

impl Drop for BakeMemoryReservation {
    fn drop(&mut self) {
        let (lock, ready) = bake_memory_pool();
        let mut pool = lock_bake_memory_pool(lock);
        pool.reserved = pool.reserved.saturating_sub(self.bytes);
        ready.notify_all();
    }
}

/// Returns the process-wide bake-memory pool capacity in bytes.
#[must_use]
pub fn bake_memory_pool_bytes() -> u64 {
    let (lock, _) = bake_memory_pool();
    lock_bake_memory_pool(lock).capacity
}

/// Returns bytes currently reserved from the process-wide bake-memory pool.
#[must_use]
pub fn bake_memory_reserved_bytes() -> u64 {
    let (lock, _) = bake_memory_pool();
    lock_bake_memory_pool(lock).reserved
}

/// Returns how many bakes are waiting for pool capacity.
#[must_use]
pub fn bake_memory_pool_waiters() -> u64 {
    let (lock, _) = bake_memory_pool();
    lock_bake_memory_pool(lock).waiters
}

/// Sets the process-wide bake-memory pool capacity in bytes.
///
/// `0` restores [`DEFAULT_BAKE_MEMORY_POOL_BYTES`] or the environment override.
/// In-flight reservations stay valid; later bakes wait or refuse against the
/// new capacity.
pub fn set_bake_memory_pool_bytes(bytes: u64) {
    let capacity = if bytes == 0 {
        default_bake_memory_pool_bytes()
    } else {
        bytes
    };
    let (lock, ready) = bake_memory_pool();
    let mut pool = lock_bake_memory_pool(lock);
    pool.capacity = capacity;
    ready.notify_all();
}

/// Resolves a bake-memory budget. `0` selects the process-wide pool capacity.
#[must_use]
pub fn resolve_bake_memory_budget(budget_bytes: u64) -> u64 {
    if budget_bytes == 0 {
        bake_memory_pool_bytes()
    } else {
        budget_bytes
    }
}

/// Estimates peak bytes for one high-to-low bake, including retained maps,
/// parallel band scratch, derived and compiled geometry masks, encode temps,
/// and RGSS tile scratch.
#[must_use]
pub fn estimate_bake_memory_bytes(
    width: u32,
    height: u32,
    supersample: u32,
    tile_size: u32,
) -> u64 {
    let texels = u64::from(width).saturating_mul(u64::from(height));
    let maps = texels.saturating_mul(BAKED_MAPS_BYTES_PER_TEXEL);
    let band_scratch = if height >= 64 { maps } else { 0 };
    let masks = texels.saturating_mul(GEOMETRY_MASK_BYTES_PER_TEXEL);
    let compile = texels.saturating_mul(BAKE_COMPILE_BYTES_PER_TEXEL);
    let tile = u64::from(resolve_bake_tile_size(width, height, tile_size));
    let tile_texels = tile.saturating_mul(tile);
    let rgss = if supersample >= 2 {
        // Four `Vec3`s, five scalars, four material ids, and two counters.
        tile_texels.saturating_mul(96)
    } else {
        0
    };
    maps.saturating_add(band_scratch)
        .saturating_add(masks)
        .saturating_add(compile)
        .saturating_add(rgss)
}

/// Refuses a bake whose estimated peak exceeds the call budget or the pool.
pub fn check_bake_memory_budget(
    width: u32,
    height: u32,
    supersample: u32,
    tile_size: u32,
    budget_bytes: u64,
) -> Result<u64, String> {
    let needed = estimate_bake_memory_bytes(width, height, supersample, tile_size);
    let pool = bake_memory_pool_bytes();
    let call_budget = resolve_bake_memory_budget(budget_bytes);
    if needed > pool || needed > call_budget {
        let budget = pool.min(call_budget);
        return Err(format!(
            "bake memory budget exceeded: {width}x{height} bake needs {needed} bytes, budget is {budget} bytes"
        ));
    }
    Ok(needed)
}

/// Reserves `needed` bytes from the process-wide pool, waiting if other bakes
/// currently hold the capacity. A request larger than the pool or the optional
/// per-call budget is refused immediately.
pub fn reserve_bake_memory(
    needed: u64,
    budget_bytes: u64,
) -> Result<BakeMemoryReservation, String> {
    let pool_cap = bake_memory_pool_bytes();
    let call_budget = resolve_bake_memory_budget(budget_bytes);
    if needed > pool_cap || needed > call_budget {
        let budget = pool_cap.min(call_budget);
        return Err(format!(
            "bake memory budget exceeded: bake needs {needed} bytes, budget is {budget} bytes"
        ));
    }

    let (lock, ready) = bake_memory_pool();
    let mut pool = lock_bake_memory_pool(lock);
    pool.waiters = pool.waiters.saturating_add(1);
    loop {
        if needed > pool.capacity {
            pool.waiters = pool.waiters.saturating_sub(1);
            ready.notify_all();
            return Err(format!(
                "bake memory budget exceeded: bake needs {needed} bytes, budget is {} bytes",
                pool.capacity
            ));
        }
        if pool.reserved.saturating_add(needed) <= pool.capacity {
            pool.reserved = pool.reserved.saturating_add(needed);
            pool.waiters = pool.waiters.saturating_sub(1);
            return Ok(BakeMemoryReservation { bytes: needed });
        }
        pool = ready
            .wait(pool)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
    }
}

/// Extended quality options for [`bake_high_to_low_with_options`], pairing
/// [`BakeConfig`] with per-texel rotated-grid supersampling control.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BakeQualityOptions {
    /// Base bake resolution, cage ray distances, AO/thickness sample counts, and dilation.
    pub base: BakeConfig,
    /// Per-axis supersampling factor (`1` = 1x1 texel center, `2` = 2x2 rotated-grid RGSS 4spp).
    pub supersample: u32,
    /// UV tile edge in texels. `0` bakes the full atlas in one pass unless either
    /// dimension exceeds 1024, in which case the baker tiles at 512 to cap peak memory.
    #[serde(default)]
    pub tile_size: u32,
    /// Optional per-call cap in bytes. `0` uses the process-wide pool only.
    #[serde(default)]
    pub memory_budget_bytes: u64,
}

impl Default for BakeQualityOptions {
    fn default() -> Self {
        Self {
            base: BakeConfig::default(),
            supersample: 1,
            tile_size: 0,
            memory_budget_bytes: 0,
        }
    }
}

/// Resolves the UV tile edge used by [`bake_high_to_low_with_options`].
///
/// Returns a value covering the whole atlas when tiling is unnecessary, so
/// existing 1024-and-below bakes keep the original single-pass path.
pub fn resolve_bake_tile_size(width: u32, height: u32, tile_size: u32) -> u32 {
    let full = width.max(height).max(1);
    if tile_size > 0 {
        tile_size.max(1).min(full)
    } else if width > 1024 || height > 1024 {
        512.min(full)
    } else {
        full
    }
}

/// Collection of high-to-low baked surface maps in low-poly UV layout.
#[derive(Clone, Debug, PartialEq)]
pub struct BakedMeshMaps {
    /// Texture width in texels.
    pub width: u32,
    /// Texture height in texels.
    pub height: u32,
    /// Unit tangent-space normals per texel (`[0, 0, 1]` = flat match to low-poly surface).
    pub tangent_normal: Vec<[f32; 3]>,
    /// Unit world-space normals per texel sampled from the high-poly mesh.
    pub world_normal: Vec<[f32; 3]>,
    /// Average unoccluded world-space hemisphere direction per texel (unit vector;
    /// falls back to [`Self::world_normal`] when fully occluded or `ao_samples == 0`).
    pub bent_normal: Vec<[f32; 3]>,
    /// World-space 3D surface positions per texel sampled from the high-poly mesh.
    pub world_position: Vec<[f32; 3]>,
    /// Normalized signed curvature per texel in `[0, 1]` (`0.5` = flat, `> 0.5` = convex, `< 0.5` = concave).
    pub curvature: Vec<f32>,
    /// Ambient occlusion visibility per texel in `[0, 1]` (`1.0` = exposed, `0.0` = occluded).
    pub ambient_occlusion: Vec<f32>,
    /// Normalized local surface thickness per texel in `[0, 1]` (`0.0` = thin, `1.0` = thick).
    pub thickness: Vec<f32>,
    /// Signed height offset per texel mapped into `[0, 1]` (`0.5` = zero displacement).
    pub height_field: Vec<f32>,
    /// Raw signed world-space displacement along the low-poly surface normal in meters.
    pub displacement: Vec<f32>,
    /// High-poly material slot ID sampled per texel.
    pub material_id: Vec<u32>,
    /// Coverage mask marking texels rasterized inside a low-poly UV triangle before dilation.
    pub coverage_mask: Vec<bool>,
}

impl BakedMeshMaps {
    /// Converts these baked geometry channels directly into [`rndr_motion::GeometryMasks`]
    /// ready for [`rndr_motion::MaterialGraph::bake_with_geometry`].
    pub fn to_geometry_masks(&self) -> GeometryMasks {
        GeometryMasks {
            width: self.width,
            height: self.height,
            curvature: self.curvature.clone(),
            ambient_occlusion: self.ambient_occlusion.clone(),
            world_position: self.world_position.clone(),
            world_normal: self.world_normal.clone(),
            thickness: self.thickness.clone(),
            cavity: Vec::new(),
        }
    }

    /// Encodes [`Self::tangent_normal`] into RGBA8 bytes via `n * 0.5 + 0.5` with alpha `255`.
    pub fn tangent_normal_rgba8(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.tangent_normal.len() * 4);
        for &n in &self.tangent_normal {
            let v = Vec3::from(n).normalize_or(Vec3::Z);
            out.push(quantize_unit(v.x * 0.5 + 0.5));
            out.push(quantize_unit(v.y * 0.5 + 0.5));
            out.push(quantize_unit(v.z * 0.5 + 0.5));
            out.push(255);
        }
        out
    }

    /// Encodes [`Self::bent_normal`] into RGBA8 bytes via `n * 0.5 + 0.5` with alpha `255`.
    pub fn bent_normal_rgba8(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.bent_normal.len() * 4);
        for &n in &self.bent_normal {
            let v = Vec3::from(n).normalize_or(Vec3::Y);
            out.push(quantize_unit(v.x * 0.5 + 0.5));
            out.push(quantize_unit(v.y * 0.5 + 0.5));
            out.push(quantize_unit(v.z * 0.5 + 0.5));
            out.push(255);
        }
        out
    }

    /// Encodes [`Self::displacement`] into RGBA8 grayscale bytes mapped symmetrically from
    /// `[-max_abs_meters, +max_abs_meters]` to `[0, 255]` (`0.0 m` -> `128`) with alpha `255`.
    pub fn displacement_rgba8(&self, max_abs_meters: f32) -> Vec<u8> {
        let range = if max_abs_meters.is_finite() && max_abs_meters > 0.0 {
            max_abs_meters
        } else {
            1e-4
        };
        let mut out = Vec::with_capacity(self.displacement.len() * 4);
        for &d in &self.displacement {
            let norm = if d.is_finite() {
                (0.5 + 0.5 * (d / range)).clamp(0.0, 1.0)
            } else {
                0.5
            };
            let g = quantize_unit(norm);
            out.push(g);
            out.push(g);
            out.push(g);
            out.push(255);
        }
        out
    }

    /// Encodes any `[0, 1]` scalar channel into RGBA8 grayscale bytes with alpha `255`.
    pub fn grayscale_rgba8(channel: &[f32]) -> Vec<u8> {
        let mut out = Vec::with_capacity(channel.len() * 4);
        for &v in channel {
            let g = quantize_unit(v);
            out.push(g);
            out.push(g);
            out.push(g);
            out.push(255);
        }
        out
    }

    /// Per-texel cavity mask derived from [`Self::curvature`]: `0` = open/`flat-or-convex`,
    /// `1` = deep concave recess. Matches `(0.5 - curvature) * 2` clamped to `[0, 1]`.
    pub fn cavity_channel(&self) -> Vec<f32> {
        self.curvature
            .iter()
            .map(|&c| {
                if c.is_finite() {
                    ((0.5 - c) * 2.0).clamp(0.0, 1.0)
                } else {
                    0.0
                }
            })
            .collect()
    }

    /// Peak absolute signed displacement in meters, ignoring non-finite samples.
    pub fn max_abs_displacement(&self) -> f32 {
        self.displacement
            .iter()
            .copied()
            .filter(|d| d.is_finite())
            .map(f32::abs)
            .fold(0.0_f32, f32::max)
            .max(1e-4)
    }
}

/// Precomputed high-poly state queried during per-texel ray baking.
struct HighPolyBakeContext<'a> {
    mesh: &'a BakeTriMesh,
    bvh: TriangleBvh,
    vertex_normals: Vec<Vec3>,
    vertex_curvature: Vec<f32>,
}

/// Per-triangle low-poly geometry and tangent frame for UV rasterization.
struct LowPolyTriangleFrame {
    p: [Vec3; 3],
    n: [Vec3; 3],
    cage_n: [Vec3; 3],
    uv: [[f32; 2]; 3],
    tri_n: Vec3,
    tri_t: Vec3,
    tri_b: Vec3,
}

/// Evaluated values for a single ray-baked texel sub-sample.
struct TexelSample {
    tangent_normal: Vec3,
    world_normal: Vec3,
    bent_normal: Vec3,
    world_position: Vec3,
    curvature: f32,
    ambient_occlusion: f32,
    thickness: f32,
    height_field: f32,
    displacement: f32,
    material_id: u32,
}

/// Per-texel accumulator used during 2x2 rotated-grid supersampling (RGSS 4spp).
#[derive(Clone, Copy)]
struct TexelAccumulator {
    tangent_normal: Vec3,
    world_normal: Vec3,
    bent_normal: Vec3,
    world_position: Vec3,
    curvature: f32,
    ambient_occlusion: f32,
    thickness: f32,
    height_field: f32,
    displacement: f32,
    material_ids: [u32; 4],
    sample_mask: u8,
    sample_count: u8,
}

impl Default for TexelAccumulator {
    fn default() -> Self {
        Self {
            tangent_normal: Vec3::ZERO,
            world_normal: Vec3::ZERO,
            bent_normal: Vec3::ZERO,
            world_position: Vec3::ZERO,
            curvature: 0.0,
            ambient_occlusion: 0.0,
            thickness: 0.0,
            height_field: 0.0,
            displacement: 0.0,
            material_ids: [0; 4],
            sample_mask: 0,
            sample_count: 0,
        }
    }
}

impl TexelAccumulator {
    fn add(&mut self, slot: usize, sample: TexelSample) {
        self.tangent_normal += sample.tangent_normal;
        self.world_normal += sample.world_normal;
        self.bent_normal += sample.bent_normal;
        self.world_position += sample.world_position;
        self.curvature += sample.curvature;
        self.ambient_occlusion += sample.ambient_occlusion;
        self.thickness += sample.thickness;
        self.height_field += sample.height_field;
        self.displacement += sample.displacement;
        if (self.sample_count as usize) < self.material_ids.len() {
            self.material_ids[self.sample_count as usize] = sample.material_id;
        }
        self.sample_mask |= 1u8 << slot;
        self.sample_count += 1;
    }

    /// Selects the deterministic majority material ID among accumulated sub-samples
    /// (breaking ties in favor of the first recorded sub-sample).
    fn majority_material_id(&self) -> u32 {
        let count = (self.sample_count as usize).min(self.material_ids.len());
        if count == 0 {
            return 0;
        }
        let mut best_id = self.material_ids[0];
        let mut best_votes = 0usize;
        for i in 0..count {
            let cand = self.material_ids[i];
            let votes = self.material_ids[..count]
                .iter()
                .filter(|&&m| m == cand)
                .count();
            if votes > best_votes {
                best_votes = votes;
                best_id = cand;
            }
        }
        best_id
    }
}

/// Canonical 2x2 rotated-grid supersampling (RGSS) 4-rook sub-texel offsets in `(-0.5, 0.5)^2`.
const RGSS_2X2_OFFSETS: [[f32; 2]; 4] = [
    [-0.125, -0.375],
    [0.375, -0.125],
    [-0.375, 0.125],
    [0.125, 0.375],
];

/// Bakes tangent-space normals, world normals/positions, bent normals, curvature,
/// ambient occlusion, thickness, clamped height, raw signed metric displacement,
/// and material IDs from `high_poly` onto `low_poly`'s UV layout using a flat AABB
/// triangle BVH and UV seam gutter dilation (1x1 center sampling).
pub fn bake_high_to_low(
    high_poly: &BakeTriMesh,
    low_poly: &BakeTriMesh,
    config: &BakeConfig,
) -> Result<BakedMeshMaps, String> {
    let options = BakeQualityOptions {
        base: *config,
        supersample: 1,
        tile_size: 0,
        memory_budget_bytes: 0,
    };
    bake_high_to_low_with_options(high_poly, low_poly, &options)
}

/// Bakes high-to-low maps, tiling the UV atlas when [`BakeQualityOptions::tile_size`]
/// or the atlas dimensions require it. Tiled and untiled results match for the same inputs.
fn bake_uses_tiles(options: &BakeQualityOptions) -> bool {
    let tile = resolve_bake_tile_size(options.base.width, options.base.height, options.tile_size);
    tile < options.base.width || tile < options.base.height
}

/// Bakes high-to-low surface maps with configurable supersampling via [`BakeQualityOptions`].
///
/// `options.supersample == 1` evaluates one sample at each texel center; `options.supersample >= 2`
/// evaluates 4 rotated-grid RGSS sub-samples per texel (`2x2`), averaging positions/scalars and
/// renormalizing tangent, world, and bent normals to unit length.
pub fn bake_high_to_low_with_options(
    high_poly: &BakeTriMesh,
    low_poly: &BakeTriMesh,
    options: &BakeQualityOptions,
) -> Result<BakedMeshMaps, String> {
    let config = &options.base;
    if options.supersample == 0 {
        return Err("supersample must be greater than zero".to_string());
    }
    high_poly.validate("high-poly")?;
    low_poly.validate("low-poly")?;

    let width = config.width as usize;
    let height = config.height as usize;
    let Some(total) = width.checked_mul(height) else {
        return Err("bake dimensions overflow buffer size".to_string());
    };
    if total == 0 {
        return Err("bake width and height must be greater than zero".to_string());
    }
    if low_poly.uvs.len() < low_poly.positions.len() {
        return Err("low-poly mesh is missing per-vertex UV coordinates".to_string());
    }
    let needed = check_bake_memory_budget(
        config.width,
        config.height,
        options.supersample,
        options.tile_size,
        options.memory_budget_bytes,
    )?;
    let _reservation = reserve_bake_memory(needed, options.memory_budget_bytes)?;

    let high_vertex_normals = if high_poly.normals.len() == high_poly.positions.len() {
        high_poly
            .normals
            .iter()
            .map(|&n| n.normalize_or(Vec3::Y))
            .collect()
    } else {
        compute_welded_smooth_normals(&high_poly.positions, &high_poly.indices)
    };
    let high_vertex_curvature = compute_high_poly_vertex_curvature(high_poly);
    let high_bvh = TriangleBvh::build(high_poly);

    let high_ctx = HighPolyBakeContext {
        mesh: high_poly,
        bvh: high_bvh,
        vertex_normals: high_vertex_normals,
        vertex_curvature: high_vertex_curvature,
    };

    let low_smooth_cage_normals =
        compute_welded_smooth_normals(&low_poly.positions, &low_poly.indices);
    let low_shading_normals = if low_poly.normals.len() == low_poly.positions.len() {
        low_poly
            .normals
            .iter()
            .map(|&n| n.normalize_or(Vec3::Y))
            .collect()
    } else {
        low_smooth_cage_normals.clone()
    };

    let mut maps = BakedMeshMaps {
        width: config.width,
        height: config.height,
        tangent_normal: vec![[0.0, 0.0, 1.0]; total],
        world_normal: vec![[0.0, 1.0, 0.0]; total],
        bent_normal: vec![[0.0, 1.0, 0.0]; total],
        world_position: vec![[0.0, 0.0, 0.0]; total],
        curvature: vec![0.5; total],
        ambient_occlusion: vec![1.0; total],
        thickness: vec![1.0; total],
        height_field: vec![0.5; total],
        displacement: vec![0.0; total],
        material_id: vec![0; total],
        coverage_mask: vec![false; total],
    };

    let use_rgss = options.supersample >= 2;
    let inv_w = 1.0 / width as f32;
    let inv_h = 1.0 / height as f32;
    let tile = resolve_bake_tile_size(config.width, config.height, options.tile_size) as usize;
    let tiled = bake_uses_tiles(options);
    let workers = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .clamp(1, 8);
    let band_count = if height >= 64 { workers.min(height) } else { 1 };

    let bake_band = |y_start: usize, y_end: usize, maps: &mut BakedMeshMaps| {
        let row_origin = if maps.height as usize == height {
            0
        } else {
            y_start
        };
        let mut tile_y0 = y_start;
        while tile_y0 < y_end {
            let tile_y1 = if tiled {
                (tile_y0 + tile).min(y_end)
            } else {
                y_end
            };
            let mut tile_x0 = 0usize;
            while tile_x0 < width {
                let tile_x1 = if tiled {
                    (tile_x0 + tile).min(width)
                } else {
                    width
                };
                let tile_w = tile_x1 - tile_x0;
                let tile_h = tile_y1 - tile_y0;
                let mut accumulators = if use_rgss {
                    vec![TexelAccumulator::default(); tile_w * tile_h]
                } else {
                    Vec::new()
                };

                for &[i0, i1, i2] in low_poly.indices.as_chunks::<3>().0 {
                    let idx = [i0 as usize, i1 as usize, i2 as usize];
                    let p = [
                        low_poly.positions[idx[0]],
                        low_poly.positions[idx[1]],
                        low_poly.positions[idx[2]],
                    ];
                    let n = [
                        low_shading_normals[idx[0]],
                        low_shading_normals[idx[1]],
                        low_shading_normals[idx[2]],
                    ];
                    let cage_n = [
                        low_smooth_cage_normals[idx[0]],
                        low_smooth_cage_normals[idx[1]],
                        low_smooth_cage_normals[idx[2]],
                    ];
                    let uv = [
                        low_poly.uvs[idx[0]],
                        low_poly.uvs[idx[1]],
                        low_poly.uvs[idx[2]],
                    ];

                    let tri_n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or(n[0]);
                    let (tri_t, tri_b) = compute_triangle_tangent_frame(p, uv, tri_n);
                    let frame = LowPolyTriangleFrame {
                        p,
                        n,
                        cage_n,
                        uv,
                        tri_n,
                        tri_t,
                        tri_b,
                    };

                    let uv_min_x = uv[0][0].min(uv[1][0]).min(uv[2][0]);
                    let uv_max_x = uv[0][0].max(uv[1][0]).max(uv[2][0]);
                    let uv_min_y = uv[0][1].min(uv[1][1]).min(uv[2][1]);
                    let uv_max_y = uv[0][1].max(uv[1][1]).max(uv[2][1]);

                    let min_x = ((uv_min_x * width as f32).floor() as isize)
                        .clamp(0, (width - 1) as isize) as usize;
                    let max_x = ((uv_max_x * width as f32).ceil() as isize)
                        .clamp(0, (width - 1) as isize) as usize;
                    let min_y = ((uv_min_y * height as f32).floor() as isize)
                        .clamp(0, (height - 1) as isize) as usize;
                    let max_y = ((uv_max_y * height as f32).ceil() as isize)
                        .clamp(0, (height - 1) as isize) as usize;
                    if max_x < tile_x0 || min_x >= tile_x1 || max_y < tile_y0 || min_y >= tile_y1 {
                        continue;
                    }
                    let min_x = min_x.max(tile_x0);
                    let max_x = max_x.min(tile_x1 - 1);
                    let min_y = min_y.max(tile_y0);
                    let max_y = max_y.min(tile_y1 - 1);

                    if use_rgss {
                        for y in min_y..=max_y {
                            for x in min_x..=max_x {
                                let local_idx = (y - tile_y0) * tile_w + (x - tile_x0);
                                let acc = &mut accumulators[local_idx];
                                if acc.sample_mask == 0b1111 {
                                    continue;
                                }
                                for (si, &[ox, oy]) in RGSS_2X2_OFFSETS.iter().enumerate() {
                                    if (acc.sample_mask & (1u8 << si)) != 0 {
                                        continue;
                                    }
                                    let u_coord = (x as f32 + 0.5 + ox) * inv_w;
                                    let v_coord = (y as f32 + 0.5 + oy) * inv_h;
                                    let Some(bary) = uv_barycentric([u_coord, v_coord], frame.uv)
                                    else {
                                        continue;
                                    };
                                    let jitter_x = (x as u32).wrapping_mul(2) + (si as u32 & 1);
                                    let jitter_y =
                                        (y as u32).wrapping_mul(2) + ((si as u32 >> 1) & 1);
                                    let phi_jitter = hash_texel(jitter_x, jitter_y) * TAU;
                                    if let Some(sample) = evaluate_texel_sample(
                                        &high_ctx, &frame, bary, phi_jitter, config,
                                    ) {
                                        acc.add(si, sample);
                                    }
                                }
                            }
                        }
                    } else {
                        for y in min_y..=max_y {
                            let v_coord = (y as f32 + 0.5) * inv_h;
                            for x in min_x..=max_x {
                                let u_coord = (x as f32 + 0.5) * inv_w;
                                let Some(bary) = uv_barycentric([u_coord, v_coord], frame.uv)
                                else {
                                    continue;
                                };
                                let texel_idx = (y - row_origin) * width + x;
                                let phi_jitter = hash_texel(x as u32, y as u32) * TAU;
                                if let Some(sample) = evaluate_texel_sample(
                                    &high_ctx, &frame, bary, phi_jitter, config,
                                ) {
                                    write_bake_sample(maps, texel_idx, sample);
                                }
                            }
                        }
                    }
                }

                if use_rgss {
                    for (local_idx, acc) in accumulators.iter().enumerate() {
                        if acc.sample_count == 0 {
                            continue;
                        }
                        let x = tile_x0 + (local_idx % tile_w);
                        let y = tile_y0 + (local_idx / tile_w);
                        let texel_idx = (y - row_origin) * width + x;
                        resolve_rgss_texel(maps, texel_idx, acc);
                    }
                }

                if tiled {
                    tile_x0 = tile_x1;
                } else {
                    break;
                }
            }
            if tiled {
                tile_y0 = tile_y1;
            } else {
                break;
            }
        }
    };

    if band_count == 1 {
        bake_band(0, height, &mut maps);
    } else {
        let band_h = height.div_ceil(band_count);
        let mut bands: Vec<(usize, usize, BakedMeshMaps)> = (0..band_count)
            .map(|band| {
                let y0 = band * band_h;
                let y1 = (y0 + band_h).min(height);
                (y0, y1, empty_bake_maps(config.width, (y1 - y0) as u32))
            })
            .filter(|(y0, y1, _)| y0 < y1)
            .collect();
        std::thread::scope(|scope| {
            for (y0, y1, band_maps) in &mut bands {
                let bake_band = &bake_band;
                scope.spawn(move || bake_band(*y0, *y1, band_maps));
            }
        });
        for (y0, y1, band_maps) in bands {
            copy_bake_rows(&band_maps, &mut maps, y0, y1, width);
        }
    }

    if config.dilation_px > 0 {
        dilate_uv_gutters(&mut maps, config.dilation_px);
    }

    Ok(maps)
}

fn empty_bake_maps(width: u32, height: u32) -> BakedMeshMaps {
    let total = width as usize * height as usize;
    BakedMeshMaps {
        width,
        height,
        tangent_normal: vec![[0.0, 0.0, 1.0]; total],
        world_normal: vec![[0.0, 1.0, 0.0]; total],
        bent_normal: vec![[0.0, 1.0, 0.0]; total],
        world_position: vec![[0.0, 0.0, 0.0]; total],
        curvature: vec![0.5; total],
        ambient_occlusion: vec![1.0; total],
        thickness: vec![1.0; total],
        height_field: vec![0.5; total],
        displacement: vec![0.0; total],
        material_id: vec![0; total],
        coverage_mask: vec![false; total],
    }
}

fn write_bake_sample(maps: &mut BakedMeshMaps, texel_idx: usize, sample: TexelSample) {
    maps.tangent_normal[texel_idx] = [
        sample.tangent_normal.x,
        sample.tangent_normal.y,
        sample.tangent_normal.z,
    ];
    maps.world_normal[texel_idx] = [
        sample.world_normal.x,
        sample.world_normal.y,
        sample.world_normal.z,
    ];
    maps.bent_normal[texel_idx] = [
        sample.bent_normal.x,
        sample.bent_normal.y,
        sample.bent_normal.z,
    ];
    maps.world_position[texel_idx] = [
        sample.world_position.x,
        sample.world_position.y,
        sample.world_position.z,
    ];
    maps.curvature[texel_idx] = sample.curvature;
    maps.ambient_occlusion[texel_idx] = sample.ambient_occlusion;
    maps.thickness[texel_idx] = sample.thickness;
    maps.height_field[texel_idx] = sample.height_field;
    maps.displacement[texel_idx] = sample.displacement;
    maps.material_id[texel_idx] = sample.material_id;
    maps.coverage_mask[texel_idx] = true;
}

fn resolve_rgss_texel(maps: &mut BakedMeshMaps, texel_idx: usize, acc: &TexelAccumulator) {
    let inv = 1.0 / acc.sample_count as f32;
    let tn = acc.tangent_normal.normalize_or(Vec3::Z);
    let wn = acc.world_normal.normalize_or(Vec3::Y);
    let bn = acc.bent_normal.normalize_or(wn);
    let wp = acc.world_position * inv;
    maps.tangent_normal[texel_idx] = [tn.x, tn.y, tn.z];
    maps.world_normal[texel_idx] = [wn.x, wn.y, wn.z];
    maps.bent_normal[texel_idx] = [bn.x, bn.y, bn.z];
    maps.world_position[texel_idx] = [wp.x, wp.y, wp.z];
    maps.curvature[texel_idx] = (acc.curvature * inv).clamp(0.0, 1.0);
    maps.ambient_occlusion[texel_idx] = (acc.ambient_occlusion * inv).clamp(0.0, 1.0);
    maps.thickness[texel_idx] = (acc.thickness * inv).clamp(0.0, 1.0);
    maps.height_field[texel_idx] = (acc.height_field * inv).clamp(0.0, 1.0);
    maps.displacement[texel_idx] = acc.displacement * inv;
    maps.material_id[texel_idx] = acc.majority_material_id();
    maps.coverage_mask[texel_idx] = true;
}

fn copy_bake_rows(
    src: &BakedMeshMaps,
    dst: &mut BakedMeshMaps,
    y0: usize,
    y1: usize,
    width: usize,
) {
    for y in y0..y1 {
        let src_row = (y - y0) * width;
        let dst_row = y * width;
        let src_end = src_row + width;
        let dst_end = dst_row + width;
        dst.tangent_normal[dst_row..dst_end].copy_from_slice(&src.tangent_normal[src_row..src_end]);
        dst.world_normal[dst_row..dst_end].copy_from_slice(&src.world_normal[src_row..src_end]);
        dst.bent_normal[dst_row..dst_end].copy_from_slice(&src.bent_normal[src_row..src_end]);
        dst.world_position[dst_row..dst_end].copy_from_slice(&src.world_position[src_row..src_end]);
        dst.curvature[dst_row..dst_end].copy_from_slice(&src.curvature[src_row..src_end]);
        dst.ambient_occlusion[dst_row..dst_end]
            .copy_from_slice(&src.ambient_occlusion[src_row..src_end]);
        dst.thickness[dst_row..dst_end].copy_from_slice(&src.thickness[src_row..src_end]);
        dst.height_field[dst_row..dst_end].copy_from_slice(&src.height_field[src_row..src_end]);
        dst.displacement[dst_row..dst_end].copy_from_slice(&src.displacement[src_row..src_end]);
        dst.material_id[dst_row..dst_end].copy_from_slice(&src.material_id[src_row..src_end]);
        dst.coverage_mask[dst_row..dst_end].copy_from_slice(&src.coverage_mask[src_row..src_end]);
    }
}

/// Evaluates cage hit, tangent/world/bent normals, curvature, height, signed displacement,
/// AO, and thickness for one texel sample point.
fn evaluate_texel_sample(
    high: &HighPolyBakeContext<'_>,
    frame: &LowPolyTriangleFrame,
    bary: [f32; 3],
    phi_jitter: f32,
    config: &BakeConfig,
) -> Option<TexelSample> {
    let p_low = frame.p[0] * bary[0] + frame.p[1] * bary[1] + frame.p[2] * bary[2];
    let n_low = (frame.n[0] * bary[0] + frame.n[1] * bary[1] + frame.n[2] * bary[2])
        .normalize_or(frame.tri_n);
    let cage_n =
        (frame.cage_n[0] * bary[0] + frame.cage_n[1] * bary[1] + frame.cage_n[2] * bary[2])
            .normalize_or(n_low);

    let cage_offset = config.cage_offset.max(0.0);
    let max_inward = config.max_ray_distance.max(0.0);
    let ray_origin = p_low + cage_n * cage_offset;
    let ray_dir = -cage_n;
    let max_t = cage_offset + max_inward;

    // Prefer front-facing cage hits so thin slabs never skip their outer face;
    // fall back to double-sided cage hit and finally exact closest-point projection.
    let (hit_tri, hit_bary, signed_offset) = if let Some(hit) = high
        .bvh
        .ray_cast(ray_origin, ray_dir, 0.0, max_t, false, None)
    {
        (hit.tri_index, hit.bary, cage_offset - hit.t)
    } else if let Some(hit) = high
        .bvh
        .ray_cast(ray_origin, ray_dir, 0.0, max_t, true, None)
    {
        (hit.tri_index, hit.bary, cage_offset - hit.t)
    } else {
        let closest = high.bvh.closest_point(p_low)?;
        (
            closest.tri_index,
            closest.bary,
            (closest.point - p_low).dot(cage_n),
        )
    };

    let base = hit_tri * 3;
    let hi0 = high.mesh.indices[base] as usize;
    let hi1 = high.mesh.indices[base + 1] as usize;
    let hi2 = high.mesh.indices[base + 2] as usize;

    let hp0 = high.mesh.positions[hi0];
    let hp1 = high.mesh.positions[hi1];
    let hp2 = high.mesh.positions[hi2];
    let p_high = hp0 * hit_bary[0] + hp1 * hit_bary[1] + hp2 * hit_bary[2];

    let high_tri_n = (hp1 - hp0).cross(hp2 - hp0).normalize_or(n_low);
    let n_high = (high.vertex_normals[hi0] * hit_bary[0]
        + high.vertex_normals[hi1] * hit_bary[1]
        + high.vertex_normals[hi2] * hit_bary[2])
        .normalize_or(high_tri_n);

    let curv = (high.vertex_curvature[hi0] * hit_bary[0]
        + high.vertex_curvature[hi1] * hit_bary[1]
        + high.vertex_curvature[hi2] * hit_bary[2])
        .clamp(0.0, 1.0);
    let mat_id = high
        .mesh
        .triangle_materials
        .get(hit_tri)
        .copied()
        .unwrap_or(0);

    // Gram-Schmidt orthogonalized MikkTSpace-style low-poly tangent basis.
    let t_ortho = (frame.tri_t - n_low * n_low.dot(frame.tri_t)).normalize_or_zero();
    let t_axis = if t_ortho.length_squared() > 1e-10 {
        t_ortho
    } else {
        orthonormal_basis(n_low).0
    };
    let b_raw = n_low.cross(t_axis);
    let b_axis = if b_raw.dot(frame.tri_b) < 0.0 {
        -b_raw
    } else {
        b_raw
    }
    .normalize_or(orthonormal_basis(n_low).1);

    let tangent_n =
        Vec3::new(n_high.dot(t_axis), n_high.dot(b_axis), n_high.dot(n_low)).normalize_or(Vec3::Z);

    // Map signed offset smoothly into [0, 1] with 0.5 = zero displacement.
    let height_half_range = cage_offset.max(max_inward * 0.5).max(1e-4);
    let height_val = (0.5 + 0.5 * (signed_offset / height_half_range)).clamp(0.0, 1.0);

    let geom_out_n = if high_tri_n.dot(n_high) >= 0.0 {
        high_tri_n
    } else {
        -high_tri_n
    };

    let (ao, bent_n) = sample_ambient_occlusion_and_bent_normal(
        &high.bvh,
        p_high,
        n_high,
        geom_out_n,
        hit_tri,
        config.ao_samples,
        config.ao_max_distance,
        phi_jitter,
    );
    let thickness = sample_thickness(
        &high.bvh,
        p_high,
        n_high,
        geom_out_n,
        hit_tri,
        config.thickness_samples,
        config.thickness_max_distance,
        phi_jitter,
    );

    Some(TexelSample {
        tangent_normal: tangent_n,
        world_normal: n_high,
        bent_normal: bent_n,
        world_position: p_high,
        curvature: curv,
        ambient_occlusion: ao,
        thickness,
        height_field: height_val,
        displacement: signed_offset,
        material_id: mat_id,
    })
}

/// Evaluates deterministic cosine-weighted Fibonacci hemisphere ambient occlusion
/// together with the average unoccluded world-space bent normal direction.
#[allow(clippy::too_many_arguments)]
fn sample_ambient_occlusion_and_bent_normal(
    bvh: &TriangleBvh,
    p_high: Vec3,
    n_high: Vec3,
    geom_out_n: Vec3,
    hit_tri: usize,
    samples: u32,
    max_distance: f32,
    phi_jitter: f32,
) -> (f32, Vec3) {
    let fallback_n = n_high.normalize_or(Vec3::Y);
    if samples == 0 || max_distance <= 0.0 {
        return (1.0, fallback_n);
    }
    let (u_axis, v_axis) = orthonormal_basis(geom_out_n);
    let bias = (max_distance * 1e-3).max(1e-4);
    let origin = p_high + geom_out_n * bias;

    let mut occlusion = 0.0_f32;
    let mut unoccluded_sum = Vec3::ZERO;
    let inv_n = 1.0 / samples as f32;
    for s in 0..samples {
        let r2 = (s as f32 + 0.5) * inv_n;
        let r = r2.sqrt();
        let theta = s as f32 * GOLDEN_ANGLE + phi_jitter;
        let lx = r * theta.cos();
        let ly = r * theta.sin();
        let lz = (1.0 - r2).max(0.0).sqrt().max(0.02);
        let dir = (u_axis * lx + v_axis * ly + geom_out_n * lz).normalize_or(geom_out_n);

        if bvh
            .ray_cast(origin, dir, bias * 0.25, max_distance, true, Some(hit_tri))
            .is_some()
        {
            occlusion += 1.0;
        } else {
            unoccluded_sum += dir;
        }
    }

    let ao = (1.0 - occlusion * inv_n).clamp(0.0, 1.0);
    let bent_normal = if unoccluded_sum.length_squared() > 1e-10 {
        unoccluded_sum.normalize()
    } else {
        fallback_n
    };
    (ao, bent_normal)
}

/// Evaluates deterministic inward inverted-hemisphere thickness in `[0, 1]`.
#[allow(clippy::too_many_arguments)]
fn sample_thickness(
    bvh: &TriangleBvh,
    p_high: Vec3,
    n_high: Vec3,
    geom_out_n: Vec3,
    hit_tri: usize,
    samples: u32,
    max_distance: f32,
    phi_jitter: f32,
) -> f32 {
    if samples == 0 || max_distance <= 0.0 {
        return 1.0;
    }
    let inv_n = -n_high;
    let geom_in_n = -geom_out_n;
    let (u_axis, v_axis) = orthonormal_basis(inv_n);
    let bias = (max_distance * 1e-3).max(1e-4);
    let origin = p_high + geom_in_n * bias;

    let mut total_norm_dist = 0.0_f32;
    let inv_samples = 1.0 / samples as f32;
    for s in 0..samples {
        let r2 = (s as f32 + 0.5) * inv_samples;
        let r = r2.sqrt();
        let theta = s as f32 * GOLDEN_ANGLE + phi_jitter + 1.0;
        let lx = r * theta.cos();
        let ly = r * theta.sin();
        let lz = (1.0 - r2).max(0.0).sqrt();
        let mut dir = (u_axis * lx + v_axis * ly + inv_n * lz).normalize_or(geom_in_n);

        let plane_dot = dir.dot(geom_in_n);
        if plane_dot <= 0.02 {
            dir = (dir + geom_in_n * (0.04 - plane_dot)).normalize_or(geom_in_n);
        }

        if let Some(hit) = bvh.ray_cast(origin, dir, bias * 0.25, max_distance, true, Some(hit_tri))
        {
            total_norm_dist += (hit.t / max_distance).clamp(0.0, 1.0);
        } else {
            total_norm_dist += 1.0;
        }
    }

    (total_norm_dist * inv_samples).clamp(0.0, 1.0)
}

/// Computes per-vertex normalized signed curvature in `[0, 1]` (`0.5` = flat,
/// `> 0.5` = convex ridge/chamfer, `< 0.5` = concave crease) using welded edge
/// dihedral angles.
fn compute_high_poly_vertex_curvature(mesh: &BakeTriMesh) -> Vec<f32> {
    let v_count = mesh.positions.len();
    let (weld_id, weld_groups) = build_weld_groups(&mesh.positions);
    let group_count = weld_groups.len();

    let mut tri_normals = Vec::with_capacity(mesh.triangle_count());
    let mut tri_centroids = Vec::with_capacity(mesh.triangle_count());
    let mut edge_tris: HashMap<(usize, usize), Vec<usize>> = HashMap::new();

    for (ti, &[i0, i1, i2]) in mesh.indices.as_chunks::<3>().0.iter().enumerate() {
        let p0 = mesh.positions[i0 as usize];
        let p1 = mesh.positions[i1 as usize];
        let p2 = mesh.positions[i2 as usize];
        let n = (p1 - p0).cross(p2 - p0).normalize_or_zero();
        tri_normals.push(n);
        tri_centroids.push((p0 + p1 + p2) / 3.0);

        let wa = weld_id[i0 as usize];
        let wb = weld_id[i1 as usize];
        let wc = weld_id[i2 as usize];
        for (u, v) in [(wa, wb), (wb, wc), (wc, wa)] {
            if u != v {
                edge_tris.entry(edge_key_usize(u, v)).or_default().push(ti);
            }
        }
    }

    let group_pos: Vec<Vec3> = weld_groups
        .iter()
        .map(|m| m.first().map_or(Vec3::ZERO, |&vi| mesh.positions[vi]))
        .collect();

    let mut signed_sum = vec![0.0_f64; group_count];
    let mut weight_sum = vec![0.0_f64; group_count];

    for (&(wa, wb), incident) in &edge_tris {
        if incident.len() != 2 {
            continue;
        }
        let n0 = tri_normals[incident[0]];
        let n1 = tri_normals[incident[1]];
        if n0.length_squared() < 1e-10 || n1.length_squared() < 1e-10 {
            continue;
        }
        let edge_len = (group_pos[wb] - group_pos[wa]).length() as f64;
        if edge_len <= 1e-10 {
            continue;
        }
        let cos_angle = n0.dot(n1).clamp(-1.0, 1.0) as f64;
        let angle = cos_angle.acos();
        let c0 = tri_centroids[incident[0]];
        let c1 = tri_centroids[incident[1]];
        let sign = if (n1 - n0).dot(c1 - c0) >= 0.0 {
            1.0_f64
        } else {
            -1.0_f64
        };
        let contribution = sign * angle * edge_len;
        signed_sum[wa] += contribution;
        weight_sum[wa] += edge_len;
        signed_sum[wb] += contribution;
        weight_sum[wb] += edge_len;
    }

    let mut out = vec![0.5_f32; v_count];
    for (vi, &w) in weld_id.iter().enumerate() {
        if weight_sum[w] > 1e-10 {
            let mean_angle = signed_sum[w] / weight_sum[w];
            let mapped = 0.5 + 0.5 * (mean_angle * 2.2).tanh();
            out[vi] = (mapped as f32).clamp(0.0, 1.0);
        }
    }
    out
}

/// Rasterizes UV-space [`GeometryMasks`] from a mesh when a high-to-low bake is
/// unavailable.
///
/// Curvature comes from welded dihedral angles. Ambient occlusion is a cheap
/// cavity/sky heuristic. Thickness stays `1.0` because inward ray thickness
/// needs the full bake. The returned masks leave [`GeometryMasks::cavity`] empty
/// so [`rndr_motion::MatNode::CavityMask`] derives cavity from AO and curvature.
/// Overlay a baked curvature, occlusion, cavity, or thickness map afterwards
/// with [`GeometryMasks::overlay_curvature`] and the matching helpers.
pub fn geometry_masks_from_mesh(
    mesh: &BakeTriMesh,
    width: u32,
    height: u32,
    dilation_px: u32,
) -> GeometryMasks {
    let w = width as usize;
    let h = height as usize;
    let total = w.saturating_mul(h);
    if total == 0 || mesh.positions.is_empty() || mesh.indices.len() < 3 {
        return GeometryMasks::flat(width, height);
    }

    let vert_curv = compute_high_poly_vertex_curvature(mesh);
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for p in &mesh.positions {
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    let y_span = (max_y - min_y).max(0.25);
    let vert_ao: Vec<f32> = mesh
        .positions
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let n = mesh.normals.get(i).copied().unwrap_or(Vec3::Y);
            let curv = vert_curv.get(i).copied().unwrap_or(0.5);
            let height_frac = ((p.y - min_y) / y_span).clamp(0.0, 1.0);
            let concavity = (0.5 - curv).max(0.0) * 2.0;
            let sky = (n.y * 0.5 + 0.5).clamp(0.0, 1.0);
            (0.38 + 0.34 * height_frac + 0.28 * sky - 0.42 * concavity).clamp(0.08, 1.0)
        })
        .collect();

    let mut world_pos = vec![[0.0_f32; 3]; total];
    let mut world_norm = vec![[0.0_f32, 1.0, 0.0]; total];
    let mut curvature = vec![0.5_f32; total];
    let mut ao = vec![1.0_f32; total];
    let mut covered = vec![false; total];
    let wf = w as f32;
    let hf = h as f32;
    let v_count = mesh.positions.len();

    for &[i0, i1, i2] in mesh.indices.as_chunks::<3>().0 {
        let a = i0 as usize;
        let b = i1 as usize;
        let c = i2 as usize;
        if a >= v_count || b >= v_count || c >= v_count {
            continue;
        }
        let uv0 = mesh.uvs.get(a).copied().unwrap_or([0.0, 0.0]);
        let uv1 = mesh.uvs.get(b).copied().unwrap_or([0.0, 0.0]);
        let uv2 = mesh.uvs.get(c).copied().unwrap_or([0.0, 0.0]);
        let x0 = uv0[0] * wf;
        let y0 = uv0[1] * hf;
        let x1 = uv1[0] * wf;
        let y1 = uv1[1] * hf;
        let x2 = uv2[0] * wf;
        let y2 = uv2[1] * hf;
        let area = (x1 - x0) * (y2 - y0) - (y1 - y0) * (x2 - x0);
        if area.abs() < 1e-6 {
            continue;
        }
        let inv_area = 1.0 / area;
        let min_x = (x0.min(x1).min(x2).floor() as isize).clamp(0, w as isize - 1) as usize;
        let max_x = (x0.max(x1).max(x2).ceil() as isize).clamp(0, w as isize - 1) as usize;
        let min_y_px = (y0.min(y1).min(y2).floor() as isize).clamp(0, h as isize - 1) as usize;
        let max_y_px = (y0.max(y1).max(y2).ceil() as isize).clamp(0, h as isize - 1) as usize;
        let pa = mesh.positions[a];
        let pb = mesh.positions[b];
        let pc = mesh.positions[c];
        let na = mesh.normals.get(a).copied().unwrap_or(Vec3::Y);
        let nb = mesh.normals.get(b).copied().unwrap_or(Vec3::Y);
        let nc = mesh.normals.get(c).copied().unwrap_or(Vec3::Y);
        let ca = vert_curv.get(a).copied().unwrap_or(0.5);
        let cb = vert_curv.get(b).copied().unwrap_or(0.5);
        let cc = vert_curv.get(c).copied().unwrap_or(0.5);
        let aoa = vert_ao.get(a).copied().unwrap_or(1.0);
        let aob = vert_ao.get(b).copied().unwrap_or(1.0);
        let aoc = vert_ao.get(c).copied().unwrap_or(1.0);

        for py in min_y_px..=max_y_px {
            let cy = py as f32 + 0.5;
            let row = py * w;
            for px in min_x..=max_x {
                let cx = px as f32 + 0.5;
                let w0 = ((x1 - cx) * (y2 - cy) - (y1 - cy) * (x2 - cx)) * inv_area;
                let w1 = ((x2 - cx) * (y0 - cy) - (y2 - cy) * (x0 - cx)) * inv_area;
                let w2 = 1.0 - w0 - w1;
                if w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4 {
                    let idx = row + px;
                    let p = pa * w0 + pb * w1 + pc * w2;
                    let n = (na * w0 + nb * w1 + nc * w2).normalize_or(Vec3::Y);
                    world_pos[idx] = p.to_array();
                    world_norm[idx] = n.to_array();
                    curvature[idx] = (ca * w0 + cb * w1 + cc * w2).clamp(0.0, 1.0);
                    ao[idx] = (aoa * w0 + aob * w1 + aoc * w2).clamp(0.0, 1.0);
                    covered[idx] = true;
                }
            }
        }
    }

    for _ in 0..dilation_px {
        let mut next_cov = covered.clone();
        let mut next_pos = world_pos.clone();
        let mut next_norm = world_norm.clone();
        let mut next_curv = curvature.clone();
        let mut next_ao = ao.clone();
        let mut changed = false;
        for y in 0..h {
            let row = y * w;
            for x in 0..w {
                let idx = row + x;
                if covered[idx] {
                    continue;
                }
                let mut sum_p = Vec3::ZERO;
                let mut sum_n = Vec3::ZERO;
                let mut sum_c = 0.0_f32;
                let mut sum_a = 0.0_f32;
                let mut cnt = 0.0_f32;
                let y0 = y.saturating_sub(1);
                let y1 = (y + 1).min(h - 1);
                let x0 = x.saturating_sub(1);
                let x1 = (x + 1).min(w - 1);
                for ny in y0..=y1 {
                    let nrow = ny * w;
                    for nx in x0..=x1 {
                        let nidx = nrow + nx;
                        if covered[nidx] {
                            sum_p += Vec3::from(world_pos[nidx]);
                            sum_n += Vec3::from(world_norm[nidx]);
                            sum_c += curvature[nidx];
                            sum_a += ao[nidx];
                            cnt += 1.0;
                        }
                    }
                }
                if cnt > 0.0 {
                    let inv = 1.0 / cnt;
                    next_pos[idx] = (sum_p * inv).to_array();
                    next_norm[idx] = sum_n.normalize_or(Vec3::Y).to_array();
                    next_curv[idx] = (sum_c * inv).clamp(0.0, 1.0);
                    next_ao[idx] = (sum_a * inv).clamp(0.0, 1.0);
                    next_cov[idx] = true;
                    changed = true;
                }
            }
        }
        covered = next_cov;
        world_pos = next_pos;
        world_norm = next_norm;
        curvature = next_curv;
        ao = next_ao;
        if !changed {
            break;
        }
    }

    GeometryMasks {
        width,
        height,
        curvature,
        ambient_occlusion: ao,
        world_position: world_pos,
        world_normal: world_norm,
        thickness: vec![1.0; total],
        cavity: Vec::new(),
    }
}

/// Expands covered texels outward into uncovered UV gutters using `passes`
/// synchronized 8-neighbor dilation iterations while preserving `coverage_mask`.
fn dilate_uv_gutters(maps: &mut BakedMeshMaps, passes: u32) {
    let w = maps.width as usize;
    let h = maps.height as usize;
    if w == 0 || h == 0 || passes == 0 {
        return;
    }

    let mut filled = maps.coverage_mask.clone();
    // Cardinal neighbors first so material ID prefers nearest orthogonal texel.
    const OFFSETS: [(isize, isize); 8] = [
        (1, 0),
        (-1, 0),
        (0, 1),
        (0, -1),
        (1, 1),
        (-1, 1),
        (1, -1),
        (-1, -1),
    ];

    struct DilatedTexel {
        idx: usize,
        tangent_normal: [f32; 3],
        world_normal: [f32; 3],
        bent_normal: [f32; 3],
        world_position: [f32; 3],
        curvature: f32,
        ambient_occlusion: f32,
        thickness: f32,
        height_field: f32,
        displacement: f32,
        material_id: u32,
    }

    for _ in 0..passes {
        let mut next_filled = filled.clone();
        let mut updates: Vec<DilatedTexel> = Vec::new();

        for y in 0..h {
            for x in 0..w {
                let idx = y * w + x;
                if filled[idx] {
                    continue;
                }
                let mut tn = Vec3::ZERO;
                let mut wn = Vec3::ZERO;
                let mut bn = Vec3::ZERO;
                let mut wp = Vec3::ZERO;
                let mut curv = 0.0_f32;
                let mut ao = 0.0_f32;
                let mut thick = 0.0_f32;
                let mut h_val = 0.0_f32;
                let mut disp = 0.0_f32;
                let mut mat = 0_u32;
                let mut count = 0_u32;

                for (dx, dy) in OFFSETS {
                    let nx = x as isize + dx;
                    let ny = y as isize + dy;
                    if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                        continue;
                    }
                    let n_idx = ny as usize * w + nx as usize;
                    if !filled[n_idx] {
                        continue;
                    }
                    if count == 0 {
                        mat = maps.material_id[n_idx];
                    }
                    tn += Vec3::from(maps.tangent_normal[n_idx]);
                    wn += Vec3::from(maps.world_normal[n_idx]);
                    bn += Vec3::from(maps.bent_normal[n_idx]);
                    wp += Vec3::from(maps.world_position[n_idx]);
                    curv += maps.curvature[n_idx];
                    ao += maps.ambient_occlusion[n_idx];
                    thick += maps.thickness[n_idx];
                    h_val += maps.height_field[n_idx];
                    disp += maps.displacement[n_idx];
                    count += 1;
                }

                if count > 0 {
                    let inv = 1.0 / count as f32;
                    let tn_u = tn.normalize_or(Vec3::Z);
                    let wn_u = wn.normalize_or(Vec3::Y);
                    let bn_u = bn.normalize_or(wn_u);
                    let wp_a = wp * inv;
                    updates.push(DilatedTexel {
                        idx,
                        tangent_normal: [tn_u.x, tn_u.y, tn_u.z],
                        world_normal: [wn_u.x, wn_u.y, wn_u.z],
                        bent_normal: [bn_u.x, bn_u.y, bn_u.z],
                        world_position: [wp_a.x, wp_a.y, wp_a.z],
                        curvature: curv * inv,
                        ambient_occlusion: ao * inv,
                        thickness: thick * inv,
                        height_field: h_val * inv,
                        displacement: disp * inv,
                        material_id: mat,
                    });
                    next_filled[idx] = true;
                }
            }
        }

        if updates.is_empty() {
            break;
        }
        for u in updates {
            maps.tangent_normal[u.idx] = u.tangent_normal;
            maps.world_normal[u.idx] = u.world_normal;
            maps.bent_normal[u.idx] = u.bent_normal;
            maps.world_position[u.idx] = u.world_position;
            maps.curvature[u.idx] = u.curvature;
            maps.ambient_occlusion[u.idx] = u.ambient_occlusion;
            maps.thickness[u.idx] = u.thickness;
            maps.height_field[u.idx] = u.height_field;
            maps.displacement[u.idx] = u.displacement;
            maps.material_id[u.idx] = u.material_id;
        }
        filled = next_filled;
    }
}

// ---------------------------------------------------------------------------
// 4. Flat AABB Triangle BVH (Raycasting & Closest-Point Queries)
// ---------------------------------------------------------------------------

/// Axis-aligned bounding box used inside [`TriangleBvh`].
#[derive(Clone, Copy, Debug)]
struct Aabb {
    min: Vec3,
    max: Vec3,
}

impl Aabb {
    fn empty() -> Self {
        Self {
            min: Vec3::splat(f32::INFINITY),
            max: Vec3::splat(f32::NEG_INFINITY),
        }
    }

    fn from_triangle(v: [Vec3; 3]) -> Self {
        Self {
            min: v[0].min(v[1]).min(v[2]),
            max: v[0].max(v[1]).max(v[2]),
        }
    }

    fn union(self, other: Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    fn expand_point(&mut self, p: Vec3) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }

    fn longest_axis(&self) -> usize {
        let ext = self.max - self.min;
        if ext.x >= ext.y && ext.x >= ext.z {
            0
        } else if ext.y >= ext.z {
            1
        } else {
            2
        }
    }

    fn distance_squared_to_point(&self, p: Vec3) -> f32 {
        let clamped = p.clamp(self.min, self.max);
        (p - clamped).length_squared()
    }

    fn intersect_ray(&self, origin: Vec3, inv_dir: Vec3, t_min: f32, t_max: f32) -> Option<f32> {
        let t0 = (self.min - origin) * inv_dir;
        let t1 = (self.max - origin) * inv_dir;
        let t_small = t0.min(t1);
        let t_big = t0.max(t1);
        let enter = t_min.max(t_small.x).max(t_small.y).max(t_small.z);
        let exit = t_max.min(t_big.x).min(t_big.y).min(t_big.z);
        (enter <= exit).then_some(enter)
    }
}

/// Flat node inside [`TriangleBvh`].
#[derive(Clone, Copy, Debug)]
struct BvhNode {
    bounds: Aabb,
    left: u32,
    right: u32,
    first_tri: u32,
    tri_count: u32,
}

/// Triangle primitive cached for fast BVH queries.
#[derive(Clone, Copy, Debug)]
struct BvhTri {
    verts: [Vec3; 3],
    orig_index: usize,
    centroid: Vec3,
    bounds: Aabb,
}

/// Result of a ray-triangle intersection against [`TriangleBvh`].
#[derive(Clone, Copy, Debug)]
struct RayHit {
    t: f32,
    tri_index: usize,
    bary: [f32; 3],
}

/// Result of a closest-point query against [`TriangleBvh`].
#[derive(Clone, Copy, Debug)]
struct ClosestHit {
    point: Vec3,
    dist_sq: f32,
    tri_index: usize,
    bary: [f32; 3],
}

/// Compact flat-array AABB BVH supporting zero-allocation raycasts and exact closest-point queries.
struct TriangleBvh {
    nodes: Vec<BvhNode>,
    tris: Vec<BvhTri>,
}

impl TriangleBvh {
    fn build(mesh: &BakeTriMesh) -> Self {
        let mut tris = Vec::with_capacity(mesh.triangle_count());
        for (ti, &[i0, i1, i2]) in mesh.indices.as_chunks::<3>().0.iter().enumerate() {
            let verts = [
                mesh.positions[i0 as usize],
                mesh.positions[i1 as usize],
                mesh.positions[i2 as usize],
            ];
            let bounds = Aabb::from_triangle(verts);
            let centroid = (verts[0] + verts[1] + verts[2]) / 3.0;
            tris.push(BvhTri {
                verts,
                orig_index: ti,
                centroid,
                bounds,
            });
        }
        if tris.is_empty() {
            return Self {
                nodes: Vec::new(),
                tris,
            };
        }
        let mut nodes = Vec::with_capacity(tris.len() * 2);
        let tri_len = tris.len();
        build_bvh_node(&mut nodes, &mut tris, 0, tri_len);
        Self { nodes, tris }
    }

    fn ray_cast(
        &self,
        origin: Vec3,
        dir: Vec3,
        t_min: f32,
        t_max: f32,
        double_sided: bool,
        ignore_tri: Option<usize>,
    ) -> Option<RayHit> {
        if self.nodes.is_empty() || t_max < t_min {
            return None;
        }
        let inv_dir = Vec3::new(
            if dir.x.abs() > 1e-12 {
                1.0 / dir.x
            } else {
                1e12_f32.copysign(dir.x)
            },
            if dir.y.abs() > 1e-12 {
                1.0 / dir.y
            } else {
                1e12_f32.copysign(dir.y)
            },
            if dir.z.abs() > 1e-12 {
                1.0 / dir.z
            } else {
                1e12_f32.copysign(dir.z)
            },
        );

        let mut best_t = t_max;
        let mut best_hit: Option<RayHit> = None;
        let mut stack = [0_u32; 64];
        let mut sp = 0usize;
        if self.nodes[0]
            .bounds
            .intersect_ray(origin, inv_dir, t_min, best_t)
            .is_some()
        {
            stack[sp] = 0;
            sp += 1;
        }

        while sp > 0 {
            sp -= 1;
            let node = self.nodes[stack[sp] as usize];
            if node.tri_count > 0 {
                let start = node.first_tri as usize;
                let end = start + node.tri_count as usize;
                for tri in &self.tris[start..end] {
                    if ignore_tri == Some(tri.orig_index) {
                        continue;
                    }
                    if let Some((t, bary)) =
                        intersect_ray_triangle(origin, dir, tri.verts, t_min, best_t, double_sided)
                    {
                        best_t = t;
                        best_hit = Some(RayHit {
                            t,
                            tri_index: tri.orig_index,
                            bary,
                        });
                    }
                }
            } else {
                let hit_l = self.nodes[node.left as usize]
                    .bounds
                    .intersect_ray(origin, inv_dir, t_min, best_t);
                let hit_r = self.nodes[node.right as usize]
                    .bounds
                    .intersect_ray(origin, inv_dir, t_min, best_t);
                match (hit_l, hit_r) {
                    (Some(tl), Some(tr)) => {
                        // Push farther child first so nearer child pops first.
                        if tl <= tr {
                            stack[sp] = node.right;
                            stack[sp + 1] = node.left;
                        } else {
                            stack[sp] = node.left;
                            stack[sp + 1] = node.right;
                        }
                        sp += 2;
                    }
                    (Some(_), None) => {
                        stack[sp] = node.left;
                        sp += 1;
                    }
                    (None, Some(_)) => {
                        stack[sp] = node.right;
                        sp += 1;
                    }
                    (None, None) => {}
                }
            }
        }

        best_hit
    }

    fn closest_point(&self, query: Vec3) -> Option<ClosestHit> {
        if self.nodes.is_empty() {
            return None;
        }
        let mut best_dist_sq = f32::INFINITY;
        let mut best_hit: Option<ClosestHit> = None;
        let mut stack = [0_u32; 64];
        let mut sp = 1usize;
        stack[0] = 0;

        while sp > 0 {
            sp -= 1;
            let node = self.nodes[stack[sp] as usize];
            if node.bounds.distance_squared_to_point(query) >= best_dist_sq {
                continue;
            }
            if node.tri_count > 0 {
                let start = node.first_tri as usize;
                let end = start + node.tri_count as usize;
                for tri in &self.tris[start..end] {
                    let (pt, bary, d2) = closest_point_on_triangle(query, tri.verts);
                    if d2 < best_dist_sq {
                        best_dist_sq = d2;
                        best_hit = Some(ClosestHit {
                            point: pt,
                            dist_sq: d2,
                            tri_index: tri.orig_index,
                            bary,
                        });
                    }
                }
            } else {
                let dl = self.nodes[node.left as usize]
                    .bounds
                    .distance_squared_to_point(query);
                let dr = self.nodes[node.right as usize]
                    .bounds
                    .distance_squared_to_point(query);
                if dl <= dr {
                    if dr < best_dist_sq {
                        stack[sp] = node.right;
                        sp += 1;
                    }
                    if dl < best_dist_sq {
                        stack[sp] = node.left;
                        sp += 1;
                    }
                } else {
                    if dl < best_dist_sq {
                        stack[sp] = node.left;
                        sp += 1;
                    }
                    if dr < best_dist_sq {
                        stack[sp] = node.right;
                        sp += 1;
                    }
                }
            }
        }

        best_hit
    }
}

/// Recursively builds a flat median-split BVH node over `tris[start..end]`.
fn build_bvh_node(nodes: &mut Vec<BvhNode>, tris: &mut [BvhTri], start: usize, end: usize) -> u32 {
    let mut bounds = Aabb::empty();
    let mut centroid_bounds = Aabb::empty();
    for tri in &tris[start..end] {
        bounds = bounds.union(tri.bounds);
        centroid_bounds.expand_point(tri.centroid);
    }

    let count = end - start;
    let node_idx = nodes.len() as u32;
    if count <= BVH_LEAF_MAX_TRIS {
        nodes.push(BvhNode {
            bounds,
            left: 0,
            right: 0,
            first_tri: start as u32,
            tri_count: count as u32,
        });
        return node_idx;
    }

    let axis = centroid_bounds.longest_axis();
    let mid = start + count / 2;
    let slice = &mut tris[start..end];
    slice.select_nth_unstable_by(mid - start, |a, b| {
        a.centroid[axis]
            .total_cmp(&b.centroid[axis])
            .then_with(|| a.orig_index.cmp(&b.orig_index))
    });

    nodes.push(BvhNode {
        bounds,
        left: 0,
        right: 0,
        first_tri: 0,
        tri_count: 0,
    });
    let left = build_bvh_node(nodes, tris, start, mid);
    let right = build_bvh_node(nodes, tris, mid, end);
    nodes[node_idx as usize].left = left;
    nodes[node_idx as usize].right = right;
    node_idx
}

/// Möller–Trumbore ray-triangle intersection returning `(t, [w0, w1, w2])`.
fn intersect_ray_triangle(
    origin: Vec3,
    dir: Vec3,
    verts: [Vec3; 3],
    t_min: f32,
    t_max: f32,
    double_sided: bool,
) -> Option<(f32, [f32; 3])> {
    let e1 = verts[1] - verts[0];
    let e2 = verts[2] - verts[0];
    let pvec = dir.cross(e2);
    let det = e1.dot(pvec);

    if double_sided {
        if det.abs() < 1e-10 {
            return None;
        }
    } else if det < 1e-10 {
        return None;
    }

    let inv_det = 1.0 / det;
    let tvec = origin - verts[0];
    let u = tvec.dot(pvec) * inv_det;
    if !(-1e-6..=1.0 + 1e-6).contains(&u) {
        return None;
    }
    let qvec = tvec.cross(e1);
    let v = dir.dot(qvec) * inv_det;
    if v < -1e-6 || u + v > 1.0 + 1e-6 {
        return None;
    }
    let t = e2.dot(qvec) * inv_det;
    if t < t_min || t > t_max {
        return None;
    }

    let u_c = u.clamp(0.0, 1.0);
    let v_c = v.clamp(0.0, 1.0 - u_c);
    let w_c = (1.0 - u_c - v_c).max(0.0);
    Some((t, [w_c, u_c, v_c]))
}

/// Exact closest point on triangle `(a, b, c)` returning `(point, bary, dist_sq)`.
fn closest_point_on_triangle(p: Vec3, verts: [Vec3; 3]) -> (Vec3, [f32; 3], f32) {
    let a = verts[0];
    let b = verts[1];
    let c = verts[2];
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;

    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, [1.0, 0.0, 0.0], (p - a).length_squared());
    }

    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return (b, [0.0, 1.0, 0.0], (p - b).length_squared());
    }

    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        let pt = a + ab * v;
        return (pt, [1.0 - v, v, 0.0], (p - pt).length_squared());
    }

    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return (c, [0.0, 0.0, 1.0], (p - c).length_squared());
    }

    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        let pt = a + ac * w;
        return (pt, [1.0 - w, 0.0, w], (p - pt).length_squared());
    }

    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        let pt = b + (c - b) * w;
        return (pt, [0.0, 1.0 - w, w], (p - pt).length_squared());
    }

    let denom = 1.0 / (va + vb + vc).max(1e-20);
    let v = vb * denom;
    let w = vc * denom;
    let u = (1.0 - v - w).max(0.0);
    let pt = a + ab * v + ac * w;
    (pt, [u, v, w], (p - pt).length_squared())
}

// ---------------------------------------------------------------------------
// 5. Shared Geometric & Utility Helpers
// ---------------------------------------------------------------------------

/// Welds coincident 3D positions into deterministic equivalence groups.
fn build_weld_groups(positions: &[Vec3]) -> (Vec<usize>, Vec<Vec<usize>>) {
    let mut key_to_group: HashMap<(i64, i64, i64), usize> = HashMap::with_capacity(positions.len());
    let mut weld_id = vec![0usize; positions.len()];
    let mut groups: Vec<Vec<usize>> = Vec::new();

    for (i, &p) in positions.iter().enumerate() {
        let key = (
            (p.x as f64 * WELD_QUANT_SCALE).round() as i64,
            (p.y as f64 * WELD_QUANT_SCALE).round() as i64,
            (p.z as f64 * WELD_QUANT_SCALE).round() as i64,
        );
        let gid = *key_to_group.entry(key).or_insert_with(|| {
            let id = groups.len();
            groups.push(Vec::new());
            id
        });
        weld_id[i] = gid;
        groups[gid].push(i);
    }

    (weld_id, groups)
}

/// Computes area-weighted smooth unit vertex normals averaged across coincident positions.
fn compute_welded_smooth_normals(positions: &[Vec3], indices: &[u32]) -> Vec<Vec3> {
    let (weld_id, weld_groups) = build_weld_groups(positions);
    let mut accum = vec![DVec3::ZERO; weld_groups.len()];

    for &[i0, i1, i2] in indices.as_chunks::<3>().0 {
        let a = i0 as usize;
        let b = i1 as usize;
        let c = i2 as usize;
        if a >= positions.len() || b >= positions.len() || c >= positions.len() {
            continue;
        }
        let p0 = positions[a].as_dvec3();
        let p1 = positions[b].as_dvec3();
        let p2 = positions[c].as_dvec3();
        let cross = (p1 - p0).cross(p2 - p0);
        accum[weld_id[a]] += cross;
        accum[weld_id[b]] += cross;
        accum[weld_id[c]] += cross;
    }

    let group_normals: Vec<Vec3> = accum
        .iter()
        .map(|&n| {
            let len = n.length();
            if len > 1e-12 {
                (n / len).as_vec3()
            } else {
                Vec3::Y
            }
        })
        .collect();

    weld_id.iter().map(|&gid| group_normals[gid]).collect()
}

/// Computes MikkTSpace-style per-triangle tangent and bitangent vectors from positions and UVs.
fn compute_triangle_tangent_frame(p: [Vec3; 3], uv: [[f32; 2]; 3], tri_n: Vec3) -> (Vec3, Vec3) {
    let e1 = p[1] - p[0];
    let e2 = p[2] - p[0];
    let du1 = uv[1][0] - uv[0][0];
    let dv1 = uv[1][1] - uv[0][1];
    let du2 = uv[2][0] - uv[0][0];
    let dv2 = uv[2][1] - uv[0][1];
    let det = du1 * dv2 - du2 * dv1;
    if det.abs() > 1e-12 {
        let inv_det = 1.0 / det;
        let t = (e1 * dv2 - e2 * dv1) * inv_det;
        let b = (e2 * du1 - e1 * du2) * inv_det;
        if t.length_squared() > 1e-12 && b.length_squared() > 1e-12 {
            return (t.normalize(), b.normalize());
        }
    }
    orthonormal_basis(tri_n)
}

/// Computes MikkTSpace-style area-weighted per-vertex tangents `[tx, ty, tz, w]`
/// with Gram-Schmidt orthogonalization against `normals` and bitangent handedness
/// `w` in `{-1.0, +1.0}` (`B = w * (N x T)`).
///
/// Vertices with degenerate or missing UV gradients receive a deterministic unit
/// orthonormal fallback tangent with `w = 1.0`.
pub fn compute_vertex_tangents(
    positions: &[Vec3],
    normals: &[Vec3],
    uvs: &[[f32; 2]],
    indices: &[u32],
) -> Vec<[f32; 4]> {
    let vert_count = positions.len();
    if vert_count == 0 {
        return Vec::new();
    }

    let mut tan_accum = vec![DVec3::ZERO; vert_count];
    let mut bitan_accum = vec![DVec3::ZERO; vert_count];

    for &[i0, i1, i2] in indices.as_chunks::<3>().0 {
        let a = i0 as usize;
        let b = i1 as usize;
        let c = i2 as usize;
        if a >= vert_count
            || b >= vert_count
            || c >= vert_count
            || a >= uvs.len()
            || b >= uvs.len()
            || c >= uvs.len()
        {
            continue;
        }

        let p0 = positions[a].as_dvec3();
        let p1 = positions[b].as_dvec3();
        let p2 = positions[c].as_dvec3();
        let e1 = p1 - p0;
        let e2 = p2 - p0;
        let area_2x = e1.cross(e2).length();
        if area_2x <= 1e-12 || !area_2x.is_finite() {
            continue;
        }

        let du1 = (uvs[b][0] - uvs[a][0]) as f64;
        let dv1 = (uvs[b][1] - uvs[a][1]) as f64;
        let du2 = (uvs[c][0] - uvs[a][0]) as f64;
        let dv2 = (uvs[c][1] - uvs[a][1]) as f64;
        let det = du1 * dv2 - du2 * dv1;
        if det.abs() <= 1e-12 || !det.is_finite() {
            continue;
        }

        let inv_det = 1.0 / det;
        let t_raw = (e1 * dv2 - e2 * dv1) * inv_det;
        let b_raw = (e2 * du1 - e1 * du2) * inv_det;
        let t_len = t_raw.length();
        let b_len = b_raw.length();
        if t_len <= 1e-12 || b_len <= 1e-12 {
            continue;
        }

        let t_weighted = (t_raw / t_len) * area_2x;
        let b_weighted = (b_raw / b_len) * area_2x;
        for v in [a, b, c] {
            tan_accum[v] += t_weighted;
            bitan_accum[v] += b_weighted;
        }
    }

    let mut out = Vec::with_capacity(vert_count);
    for vi in 0..vert_count {
        let n = normals
            .get(vi)
            .copied()
            .unwrap_or(Vec3::Y)
            .normalize_or(Vec3::Y);
        let t_acc = tan_accum[vi].as_vec3();
        let b_acc = bitan_accum[vi].as_vec3();

        let t_ortho = t_acc - n * n.dot(t_acc);
        if t_ortho.length_squared() > 1e-10 {
            let t = t_ortho.normalize();
            let w = if b_acc.length_squared() > 1e-10 && n.cross(t).dot(b_acc) < 0.0 {
                -1.0
            } else {
                1.0
            };
            out.push([t.x, t.y, t.z, w]);
        } else {
            let (fallback_t, _) = orthonormal_basis(n);
            out.push([fallback_t.x, fallback_t.y, fallback_t.z, 1.0]);
        }
    }
    out
}

/// Computes barycentric coordinates of 2D point `pt` inside triangle `tri_uv`,
/// returning `Some([w0, w1, w2])` when inside (with tiny shared-edge tolerance).
fn uv_barycentric(pt: [f32; 2], tri_uv: [[f32; 2]; 3]) -> Option<[f32; 3]> {
    let a = Vec2::from(tri_uv[0]);
    let b = Vec2::from(tri_uv[1]);
    let c = Vec2::from(tri_uv[2]);
    let p = Vec2::from(pt);

    let v0 = b - a;
    let v1 = c - a;
    let v2 = p - a;
    let denom = v0.perp_dot(v1);
    if denom.abs() < 1e-12 {
        return None;
    }
    let inv_denom = 1.0 / denom;
    let w1 = v2.perp_dot(v1) * inv_denom;
    let w2 = v0.perp_dot(v2) * inv_denom;
    let w0 = 1.0 - w1 - w2;

    if w0 >= -1e-5 && w1 >= -1e-5 && w2 >= -1e-5 {
        let c0 = w0.max(0.0);
        let c1 = w1.max(0.0);
        let c2 = w2.max(0.0);
        let sum = (c0 + c1 + c2).max(1e-12);
        Some([c0 / sum, c1 / sum, c2 / sum])
    } else {
        None
    }
}

/// Constructs a deterministic right-handed orthonormal tangent basis `(t, b)` around unit normal `n`.
fn orthonormal_basis(n: Vec3) -> (Vec3, Vec3) {
    let helper = if n.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
    let t = helper.cross(n).normalize_or(Vec3::X);
    let b = n.cross(t).normalize_or(Vec3::Z);
    (t, b)
}

/// Returns the minimum Euclidean distance from `point` to a 3D polyline.
fn point_to_polyline_distance(point: Vec3, polyline: &[Vec3]) -> f32 {
    if polyline.len() == 1 {
        return (point - polyline[0]).length();
    }
    let mut best_sq = f32::INFINITY;
    for pair in polyline.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let ab = b - a;
        let len_sq = ab.length_squared();
        let t = if len_sq > 1e-12 {
            ((point - a).dot(ab) / len_sq).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let proj = a + ab * t;
        best_sq = best_sq.min((point - proj).length_squared());
    }
    best_sq.sqrt()
}

/// Smooth Hermite interpolation over `[0, 1]`.
fn smoothstep01(t: f32) -> f32 {
    let c = t.clamp(0.0, 1.0);
    c * c * (3.0 - 2.0 * c)
}

/// Canonical undirected edge key.
fn edge_key_usize(a: usize, b: usize) -> (usize, usize) {
    if a <= b {
        (a, b)
    } else {
        (b, a)
    }
}

/// Computes `[min, max]` 3D bounds of a vertex slice.
fn mesh_bounds(positions: &[Vec3]) -> (Vec3, Vec3) {
    let mut min_p = Vec3::splat(f32::INFINITY);
    let mut max_p = Vec3::splat(f32::NEG_INFINITY);
    for &p in positions {
        min_p = min_p.min(p);
        max_p = max_p.max(p);
    }
    (min_p, max_p)
}

/// Computes `[min, max]` 2D bounds of a UV slice.
fn uv_bounds(uvs: &[[f32; 2]]) -> ([f32; 2], [f32; 2]) {
    let mut min_uv = [f32::INFINITY; 2];
    let mut max_uv = [f32::NEG_INFINITY; 2];
    for &uv in uvs {
        min_uv[0] = min_uv[0].min(uv[0]);
        min_uv[1] = min_uv[1].min(uv[1]);
        max_uv[0] = max_uv[0].max(uv[0]);
        max_uv[1] = max_uv[1].max(uv[1]);
    }
    (min_uv, max_uv)
}

/// Computes mean triangle edge length of a mesh.
fn average_edge_length(positions: &[Vec3], indices: &[u32]) -> f32 {
    let mut sum = 0.0_f64;
    let mut count = 0usize;
    for &[a, b, c] in indices.as_chunks::<3>().0 {
        let pa = positions[a as usize];
        let pb = positions[b as usize];
        let pc = positions[c as usize];
        sum += (pb - pa).length() as f64;
        sum += (pc - pb).length() as f64;
        sum += (pa - pc).length() as f64;
        count += 3;
    }
    if count == 0 {
        1.0
    } else {
        (sum / count as f64) as f32
    }
}

/// Deterministic per-texel hash in `[0, 1)` for jittering Fibonacci hemisphere azimuths.
fn hash_texel(x: u32, y: u32) -> f32 {
    let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7FEB_352D);
    h ^= h >> 15;
    (h & 0x00FF_FFFF) as f32 / 16_777_216.0
}

/// Quantizes a `[0, 1]` scalar to `0..=255`.
fn quantize_unit(v: f32) -> u8 {
    let clean = if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    };
    (clean * 255.0).round() as u8
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::poly_edit::{FaceId, HalfEdgeMesh, Modifier, ModifierStack};
    use crate::sdf_sculpt::{
        extract_surface_mesh, SdfBoolOp, SdfField, SdfPrimitive, SparseSdfGrid,
    };
    use rndr_core::Color;
    use rndr_motion::MaterialGraph;

    /// Builds a subdivided planar grid in the XZ plane facing `+Y` with optional Y displacement.
    fn make_grid_mesh(
        nx: usize,
        nz: usize,
        size: f32,
        height_fn: impl Fn(f32, f32) -> f32,
    ) -> BakeTriMesh {
        let mut positions = Vec::with_capacity((nx + 1) * (nz + 1));
        let mut uvs = Vec::with_capacity((nx + 1) * (nz + 1));
        for iz in 0..=nz {
            let v = iz as f32 / nz as f32;
            let z = (v - 0.5) * size;
            for ix in 0..=nx {
                let u = ix as f32 / nx as f32;
                let x = (u - 0.5) * size;
                let y = height_fn(x, z);
                positions.push(Vec3::new(x, y, z));
                uvs.push([0.05 + 0.9 * u, 0.05 + 0.9 * v]);
            }
        }
        let mut indices = Vec::with_capacity(nx * nz * 6);
        for iz in 0..nz {
            for ix in 0..nx {
                let a = (iz * (nx + 1) + ix) as u32;
                let b = a + 1;
                let c = ((iz + 1) * (nx + 1) + ix) as u32;
                let d = c + 1;
                // Counter-clockwise when viewed from +Y: (a, c, b) and (b, c, d).
                indices.extend_from_slice(&[a, c, b, b, c, d]);
            }
        }
        let tri_count = indices.len() / 3;
        let mut mesh = BakeTriMesh {
            positions,
            normals: Vec::new(),
            uvs,
            indices,
            triangle_materials: vec![0; tri_count],
        };
        mesh.recompute_smooth_normals();
        mesh
    }

    /// Builds an open L-shaped concave bracket (floor on `y = 0, x in [0, 1]` and vertical
    /// wall on `x = 0, y in [0, 1]`, extruded along `z in [-0.5, 0.5]`) with clean `[0, 1]^2` UVs.
    fn make_concave_l_mesh(subdiv: usize) -> BakeTriMesh {
        // Parameter s in [0, 2]: s in [0, 1] goes down the wall (x=0, y=1-s),
        // s in [1, 2] goes out along the floor (x=s-1, y=0).
        let cols = subdiv * 2;
        let rows = subdiv;
        let mut positions = Vec::with_capacity((cols + 1) * (rows + 1));
        let mut uvs = Vec::with_capacity((cols + 1) * (rows + 1));
        for iz in 0..=rows {
            let v = iz as f32 / rows as f32;
            let z = (v - 0.5) * 1.0;
            for ix in 0..=cols {
                let u = ix as f32 / cols as f32;
                let (x, y) = if ix <= subdiv {
                    let t = ix as f32 / subdiv as f32;
                    (0.0, 1.0 - t)
                } else {
                    let t = (ix - subdiv) as f32 / subdiv as f32;
                    (t, 0.0)
                };
                positions.push(Vec3::new(x, y, z));
                uvs.push([0.05 + 0.9 * u, 0.05 + 0.9 * v]);
            }
        }
        let mut indices = Vec::with_capacity(cols * rows * 6);
        for iz in 0..rows {
            for ix in 0..cols {
                let a = (iz * (cols + 1) + ix) as u32;
                let b = a + 1;
                let c = ((iz + 1) * (cols + 1) + ix) as u32;
                let d = c + 1;
                // Outward normals point +X on wall and +Y on floor (facing into the L interior).
                indices.extend_from_slice(&[a, c, b, b, c, d]);
            }
        }
        let tri_count = indices.len() / 3;
        let mut mesh = BakeTriMesh {
            positions,
            normals: Vec::new(),
            uvs,
            indices,
            triangle_materials: vec![0; tri_count],
        };
        mesh.recompute_smooth_normals();
        mesh
    }

    #[test]
    fn auto_retopologize_reduces_sdf_mesh_and_preserves_guided_density() {
        // Build a high-poly SDF sphere/creature blob.
        let mut field = SdfField::new();
        field.push(
            SdfBoolOp::Union,
            SdfPrimitive::Sphere {
                center: Vec3::ZERO,
                extent: 1.0,
            },
        );
        let grid = SparseSdfGrid::sample_from_field(&field, 0.14, 2.5);
        let extracted = extract_surface_mesh(&grid, Some(&field));
        let high_poly = BakeTriMesh::from_extracted(&extracted);
        assert!(
            high_poly.triangle_count() > 600,
            "expected high-poly SDF mesh, got {} tris",
            high_poly.triangle_count()
        );

        // Place a guide curve + density mask on the +X hemisphere ("face" hero zone).
        let guide_curve = GuideCurve {
            name: "face_loop".to_string(),
            points: vec![
                Vec3::new(0.95, 0.3, -0.2),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.95, -0.3, 0.2),
            ],
            influence_extent: 0.45,
            weight: 4.0,
        };
        let density_mask = DensityMask {
            center: Vec3::new(1.0, 0.0, 0.0),
            extent: 0.55,
            density_multiplier: 3.5,
        };

        let target_tris = high_poly.triangle_count() / 4;
        let config = RetopoConfig {
            target_triangle_count: target_tris,
            guide_curves: vec![guide_curve],
            density_masks: vec![density_mask],
            relax_iterations: 2,
            preserve_material_boundaries: true,
        };

        let result = auto_retopologize(&high_poly, &config).expect("auto_retopologize succeeded");
        assert!(
            result.mesh.triangle_count() <= target_tris + 12,
            "expected <= ~{} tris, got {}",
            target_tris,
            result.mesh.triangle_count()
        );
        assert!(
            result.mesh.triangle_count() >= target_tris / 2,
            "simplified too aggressively: {} vs target {}",
            result.mesh.triangle_count(),
            target_tris
        );
        assert!(
            result.mean_surface_deviation < 0.06,
            "mean surface deviation too high: {}",
            result.mean_surface_deviation
        );
        assert!(
            result.max_surface_deviation < 0.18,
            "max surface deviation too high: {}",
            result.max_surface_deviation
        );

        // Count vertices near the protected +X hero zone vs the opposite -X unprotected zone.
        let pos_x_verts = result
            .mesh
            .positions
            .iter()
            .filter(|p| (**p - Vec3::X).length() < 0.55)
            .count();
        let neg_x_verts = result
            .mesh
            .positions
            .iter()
            .filter(|p| (**p - Vec3::NEG_X).length() < 0.55)
            .count();
        assert!(
            pos_x_verts > neg_x_verts,
            "expected guided +X zone ({pos_x_verts} verts) to retain more density than unprotected -X zone ({neg_x_verts} verts)"
        );
    }

    #[test]
    fn unwrap_and_pack_uvs_handles_box_cylinder_sphere_materials_and_explicit_seams() {
        // 1. Multi-material box.
        let box_render = HalfEdgeMesh::box_mesh(Vec3::new(0.6, 0.4, 0.5)).to_render_triangles(30.0);
        let mut box_mesh = BakeTriMesh::from_render_tri_mesh(&box_render);
        for (ti, mat) in box_mesh.triangle_materials.iter_mut().enumerate() {
            *mat = (ti / 2) as u32 % 3;
        }
        let cfg = UvUnwrapConfig::default();
        let box_uv = unwrap_and_pack_uvs(&box_mesh, &[], &cfg).expect("box unwrap");
        assert_eq!(
            box_uv.charts.len(),
            6,
            "box should split into 6 planar charts"
        );
        assert!(box_uv.packing_efficiency > 0.35 && box_uv.packing_efficiency <= 1.0);
        assert_valid_non_overlapping_atlas(&box_uv);

        // 2. Closed cylinder.
        let cyl_render = HalfEdgeMesh::cylinder_mesh(0.5, 1.2, 16).to_render_triangles(45.0);
        let cyl_mesh = BakeTriMesh::from_render_tri_mesh(&cyl_render);
        let cyl_uv = unwrap_and_pack_uvs(&cyl_mesh, &[], &cfg).expect("cylinder unwrap");
        assert!(
            cyl_uv.charts.len() >= 4,
            "cylinder should split caps + curved barrel into >= 4 charts, got {}",
            cyl_uv.charts.len()
        );
        assert!(cyl_uv.packing_efficiency > 0.25 && cyl_uv.packing_efficiency <= 1.0);
        assert_valid_non_overlapping_atlas(&cyl_uv);

        // 3. SDF sphere.
        let mut sphere_field = SdfField::new();
        sphere_field.push(
            SdfBoolOp::Union,
            SdfPrimitive::Sphere {
                center: Vec3::ZERO,
                extent: 1.0,
            },
        );
        let grid = SparseSdfGrid::sample_from_field(&sphere_field, 0.22, 2.5);
        let sphere_mesh =
            BakeTriMesh::from_extracted(&extract_surface_mesh(&grid, Some(&sphere_field)));
        let sphere_uv = unwrap_and_pack_uvs(&sphere_mesh, &[], &cfg).expect("sphere unwrap");
        assert!(
            sphere_uv.charts.len() >= 4,
            "closed sphere should split into multiple low-distortion shells, got {}",
            sphere_uv.charts.len()
        );
        assert!(sphere_uv.packing_efficiency > 0.2 && sphere_uv.packing_efficiency <= 1.0);
        assert_valid_non_overlapping_atlas(&sphere_uv);

        // 4. Explicit seam cutting a flat planar grid into two separate charts.
        let grid_mesh = make_grid_mesh(4, 4, 1.0, |_, _| 0.0);
        let no_seam = unwrap_and_pack_uvs(&grid_mesh, &[], &cfg).expect("flat grid unwrap");
        assert_eq!(
            no_seam.charts.len(),
            1,
            "flat grid without seams should be 1 chart"
        );

        // Seam along column ix = 2 from iz = 0..=4.
        let mut seam_edges = Vec::new();
        for iz in 0..4u32 {
            let a = iz * 5 + 2;
            let b = (iz + 1) * 5 + 2;
            seam_edges.push((a, b));
        }
        let with_seam =
            unwrap_and_pack_uvs(&grid_mesh, &seam_edges, &cfg).expect("seamed grid unwrap");
        assert_eq!(
            with_seam.charts.len(),
            2,
            "explicit seam across grid center should split into 2 charts"
        );
        assert_valid_non_overlapping_atlas(&with_seam);
    }

    fn assert_valid_non_overlapping_atlas(result: &UvUnwrapResult) {
        assert!(!result.charts.is_empty());
        for uv in &result.mesh.uvs {
            assert!(
                uv[0] >= -1e-6 && uv[0] <= 1.0 + 1e-6 && uv[1] >= -1e-6 && uv[1] <= 1.0 + 1e-6,
                "UV out of [0, 1]^2: {uv:?}"
            );
        }
        for (i, a) in result.charts.iter().enumerate() {
            assert!(a.uv_min[0] >= 0.0 && a.uv_min[1] >= 0.0);
            assert!(a.uv_max[0] <= 1.0 && a.uv_max[1] <= 1.0);
            assert!(a.uv_max[0] >= a.uv_min[0] && a.uv_max[1] >= a.uv_min[1]);
            for b in &result.charts[i + 1..] {
                let separated_x =
                    a.uv_max[0] <= b.uv_min[0] + 1e-6 || b.uv_max[0] <= a.uv_min[0] + 1e-6;
                let separated_y =
                    a.uv_max[1] <= b.uv_min[1] + 1e-6 || b.uv_max[1] <= a.uv_min[1] + 1e-6;
                assert!(
                    separated_x || separated_y,
                    "overlapping chart boxes: chart {} ({:?}..{:?}) vs chart {} ({:?}..{:?})",
                    a.chart_id,
                    a.uv_min,
                    a.uv_max,
                    b.chart_id,
                    b.uv_min,
                    b.uv_max
                );
            }
        }
    }

    #[test]
    fn bake_high_to_low_captures_bumpy_normals_height_and_dilation() {
        let low_poly = make_grid_mesh(2, 2, 1.0, |_, _| 0.0);
        // High-poly grid with a smooth central bump rising to y = +0.08.
        let high_poly = make_grid_mesh(24, 24, 1.0, |x, z| {
            let r2 = (x * x + z * z) / (0.28 * 0.28);
            0.08 * (-r2).exp()
        });

        let config = BakeConfig {
            width: 48,
            height: 48,
            cage_offset: 0.10,
            max_ray_distance: 0.20,
            ao_samples: 8,
            ao_max_distance: 0.4,
            thickness_samples: 4,
            thickness_max_distance: 0.5,
            dilation_px: 3,
        };

        let baked = bake_high_to_low(&high_poly, &low_poly, &config).expect("bake succeeded");
        let w = config.width as usize;
        let h = config.height as usize;

        // Center texel sits on the peak of the bump -> height well above 0.5.
        let center_idx = (h / 2) * w + (w / 2);
        assert!(
            baked.coverage_mask[center_idx],
            "center texel should be covered"
        );
        assert!(
            baked.height_field[center_idx] > 0.70,
            "bump peak height should be > 0.70, got {}",
            baked.height_field[center_idx]
        );

        // Corner of UV patch (flat region) -> height near 0.5.
        let corner_idx = 5 * w + 5;
        assert!(baked.coverage_mask[corner_idx]);
        assert!(
            (baked.height_field[corner_idx] - 0.5).abs() < 0.08,
            "flat corner height should be near 0.5, got {}",
            baked.height_field[corner_idx]
        );

        // Verify non-flat tangent normals on the bump slopes.
        let max_xy_tilt = baked
            .tangent_normal
            .iter()
            .zip(baked.coverage_mask.iter())
            .filter(|(_, &cov)| cov)
            .map(|(n, _)| (n[0] * n[0] + n[1] * n[1]).sqrt())
            .fold(0.0_f32, f32::max);
        assert!(
            max_xy_tilt > 0.18,
            "expected noticeable tangent-space normal tilt on bump slope, got {max_xy_tilt}"
        );

        // Verify gutter dilation bled valid positions/heights into uncovered border pixels just outside UV [0.05..0.95].
        let gutter_idx = w + (w / 2); // y=1 is outside [0.05*48 = 2.4] so uncovered before dilation!
        assert!(
            !baked.coverage_mask[gutter_idx],
            "border gutter texel must stay false in coverage_mask"
        );
        assert!(
            baked.world_position[gutter_idx][2].abs() > 0.1,
            "dilation should bleed nearby world_position into gutter texel, got {:?}",
            baked.world_position[gutter_idx]
        );

        // Verify RGBA8 encoders produce expected byte lengths.
        assert_eq!(baked.tangent_normal_rgba8().len(), w * h * 4);
        assert_eq!(
            BakedMeshMaps::grayscale_rgba8(&baked.height_field).len(),
            w * h * 4
        );
    }

    #[test]
    fn bake_high_to_low_distinguishes_convex_chamfer_concave_crevice_and_slab_thickness() {
        // 1. Convex chamfered box: bevel modifier creates 45-degree convex chamfers.
        let mut stack = ModifierStack::new(HalfEdgeMesh::box_mesh(Vec3::splat(0.5)));
        stack.push(Modifier::Bevel {
            width: 0.12,
            only_weighted: false,
        });
        let chamfer_he = stack.evaluate().expect("bevel modifier");
        let chamfer_tri = BakeTriMesh::from_render_tri_mesh(&chamfer_he.to_render_triangles(30.0));
        let chamfer_uv = unwrap_and_pack_uvs(&chamfer_tri, &[], &UvUnwrapConfig::default())
            .expect("chamfer unwrap");

        let bake_cfg = BakeConfig {
            width: 48,
            height: 48,
            cage_offset: 0.05,
            max_ray_distance: 0.25,
            ao_samples: 16,
            ao_max_distance: 0.6,
            thickness_samples: 8,
            thickness_max_distance: 1.0,
            dilation_px: 2,
        };
        let chamfer_baked =
            bake_high_to_low(&chamfer_uv.mesh, &chamfer_uv.mesh, &bake_cfg).expect("chamfer bake");

        let max_convex_curv = chamfer_baked
            .curvature
            .iter()
            .zip(chamfer_baked.coverage_mask.iter())
            .filter(|(_, &cov)| cov)
            .map(|(&c, _)| c)
            .fold(0.0_f32, f32::max);
        assert!(
            max_convex_curv > 0.55,
            "convex chamfer should produce curvature > 0.55, got {max_convex_curv}"
        );

        // 2. Concave L-shaped crevice: inner corner should have curvature < 0.45 and AO < 0.75.
        let l_mesh = make_concave_l_mesh(8);
        let l_baked = bake_high_to_low(&l_mesh, &l_mesh, &bake_cfg).expect("L-crevice bake");
        let w = bake_cfg.width as usize;
        let h = bake_cfg.height as usize;
        // Crease runs down the vertical centerline u = 0.5 (x = w / 2).
        let crease_idx = (h / 2) * w + (w / 2);
        assert!(l_baked.coverage_mask[crease_idx]);
        assert!(
            l_baked.curvature[crease_idx] < 0.45,
            "concave L-crevice curvature should be < 0.45, got {}",
            l_baked.curvature[crease_idx]
        );
        assert!(
            l_baked.ambient_occlusion[crease_idx] < 0.75,
            "concave L-crevice AO should be < 0.75, got {}",
            l_baked.ambient_occlusion[crease_idx]
        );

        // 3. Thin slab vs thick slab thickness test.
        let thin_slab = BakeTriMesh::from_render_tri_mesh(
            &HalfEdgeMesh::box_mesh(Vec3::new(0.6, 0.05, 0.6)).to_render_triangles(30.0),
        );
        let thick_slab = BakeTriMesh::from_render_tri_mesh(
            &HalfEdgeMesh::box_mesh(Vec3::new(0.6, 0.40, 0.6)).to_render_triangles(30.0),
        );
        let thin_uv =
            unwrap_and_pack_uvs(&thin_slab, &[], &UvUnwrapConfig::default()).expect("thin unwrap");
        let thick_uv = unwrap_and_pack_uvs(&thick_slab, &[], &UvUnwrapConfig::default())
            .expect("thick unwrap");

        let thin_baked =
            bake_high_to_low(&thin_uv.mesh, &thin_uv.mesh, &bake_cfg).expect("thin bake");
        let thick_baked =
            bake_high_to_low(&thick_uv.mesh, &thick_uv.mesh, &bake_cfg).expect("thick bake");

        let mean_thickness = |maps: &BakedMeshMaps| -> f32 {
            let mut sum = 0.0_f32;
            let mut n = 0usize;
            for (i, &cov) in maps.coverage_mask.iter().enumerate() {
                // Sample broad top/bottom faces where world normal is primarily vertical.
                if cov && maps.world_normal[i][1].abs() > 0.8 {
                    sum += maps.thickness[i];
                    n += 1;
                }
            }
            sum / n.max(1) as f32
        };
        let thickness_thin = mean_thickness(&thin_baked);
        let thickness_thick = mean_thickness(&thick_baked);
        assert!(
            thickness_thin < thickness_thick - 0.25,
            "expected thin slab thickness ({thickness_thin}) < thick slab thickness ({thickness_thick})"
        );
    }

    #[test]
    fn baked_maps_plug_directly_into_material_graph_painted_worn_metal() {
        let mut stack = ModifierStack::new(HalfEdgeMesh::box_mesh(Vec3::splat(0.5)));
        stack.push(Modifier::Bevel {
            width: 0.10,
            only_weighted: false,
        });
        let mut chamfer_he = stack.evaluate().expect("bevel");
        // Inset the 6 original flat box faces so interior flat face vertices have 0 dihedral
        // curvature (~0.5) while the beveled borders retain strong convex curvature (> 0.62).
        for f in 0..6u32 {
            chamfer_he
                .inset_faces(&[FaceId(f)], 0.35, 0.0)
                .expect("inset flat face");
        }
        let tri = BakeTriMesh::from_render_tri_mesh(&chamfer_he.to_render_triangles(30.0));
        let uv_res = unwrap_and_pack_uvs(&tri, &[], &UvUnwrapConfig::default()).expect("unwrap");

        let bake_cfg = BakeConfig {
            width: 32,
            height: 32,
            ao_samples: 8,
            thickness_samples: 4,
            dilation_px: 2,
            ..BakeConfig::default()
        };
        let baked = bake_high_to_low(&uv_res.mesh, &uv_res.mesh, &bake_cfg).expect("bake");
        let masks = baked.to_geometry_masks();
        assert_eq!(masks.width, 32);
        assert_eq!(masks.height, 32);
        assert_eq!(masks.curvature.len(), 32 * 32);

        let graph = MaterialGraph::painted_worn_metal(
            Color::rgb(0.18, 0.36, 0.58),
            Color::rgb(0.78, 0.80, 0.83),
            Color::rgb(0.12, 0.10, 0.08),
        );
        let pbr = graph
            .bake_with_geometry(32, 32, &masks)
            .expect("MaterialGraph::bake_with_geometry succeeded");
        assert_eq!(pbr.width, 32);
        assert_eq!(pbr.height, 32);
        assert_eq!(pbr.albedo_rgba8.len(), 32 * 32 * 4);
        assert_eq!(pbr.metallic_roughness_rgba8.len(), 32 * 32 * 4);
        assert_eq!(pbr.height_field.len(), 32 * 32);

        // Verify bare-metal wear shows higher metallic on convex chamfers than flat faces.
        // glTF metallic-roughness layout is `[255, rough_u8, metal_u8, 255]`.
        let mut chamfer_met = 0.0_f32;
        let mut chamfer_n = 0usize;
        let mut flat_met = 0.0_f32;
        let mut flat_n = 0usize;
        for i in 0..(32 * 32) {
            if !baked.coverage_mask[i] {
                continue;
            }
            let met = pbr.metallic_roughness_rgba8[i * 4 + 2] as f32 / 255.0;
            if baked.curvature[i] > 0.62 {
                chamfer_met += met;
                chamfer_n += 1;
            } else if (baked.curvature[i] - 0.5).abs() < 0.03 {
                flat_met += met;
                flat_n += 1;
            }
        }
        assert!(chamfer_n > 0 && flat_n > 0);
        assert!(
            (chamfer_met / chamfer_n as f32) > (flat_met / flat_n as f32),
            "expected higher metallic on worn chamfers than flat painted faces"
        );
    }

    #[test]
    fn full_pipeline_sdf_retopo_uv_bake_is_deterministic_and_validates_inputs() {
        // Error validation checks.
        let empty = BakeTriMesh::default();
        assert!(auto_retopologize(&empty, &RetopoConfig::default()).is_err());
        assert!(unwrap_and_pack_uvs(&empty, &[], &UvUnwrapConfig::default()).is_err());
        assert!(bake_high_to_low(&empty, &empty, &BakeConfig::default()).is_err());

        // End-to-end: smooth-unioned organic SDF creature torso + head -> retopo -> UV -> bake.
        let mut field = SdfField::new();
        field.push(
            SdfBoolOp::Union,
            SdfPrimitive::Sphere {
                center: Vec3::ZERO,
                extent: 0.8,
            },
        );
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.25 },
            SdfPrimitive::Sphere {
                center: Vec3::new(0.0, 0.75, 0.1),
                extent: 0.45,
            },
        );
        let grid = SparseSdfGrid::sample_from_field(&field, 0.16, 2.5);
        let high_poly = BakeTriMesh::from_extracted(&extract_surface_mesh(&grid, Some(&field)));

        let retopo_cfg = RetopoConfig {
            target_triangle_count: (high_poly.triangle_count() / 3).max(40),
            relax_iterations: 2,
            ..RetopoConfig::default()
        };
        let retopo_a = auto_retopologize(&high_poly, &retopo_cfg).expect("retopo a");
        let retopo_b = auto_retopologize(&high_poly, &retopo_cfg).expect("retopo b");
        assert_eq!(
            retopo_a, retopo_b,
            "auto_retopologize must be deterministic"
        );

        let uv_cfg = UvUnwrapConfig::default();
        let uv_a = unwrap_and_pack_uvs(&retopo_a.mesh, &[], &uv_cfg).expect("uv a");
        let uv_b = unwrap_and_pack_uvs(&retopo_b.mesh, &[], &uv_cfg).expect("uv b");
        assert_eq!(uv_a, uv_b, "unwrap_and_pack_uvs must be deterministic");
        assert_valid_non_overlapping_atlas(&uv_a);

        let bake_cfg = BakeConfig {
            width: 32,
            height: 32,
            cage_offset: 0.12,
            max_ray_distance: 0.30,
            ao_samples: 8,
            ao_max_distance: 0.5,
            thickness_samples: 6,
            thickness_max_distance: 1.2,
            dilation_px: 2,
        };
        let baked_a = bake_high_to_low(&high_poly, &uv_a.mesh, &bake_cfg).expect("bake a");
        let baked_b = bake_high_to_low(&high_poly, &uv_b.mesh, &bake_cfg).expect("bake b");
        assert_eq!(baked_a, baked_b, "bake_high_to_low must be deterministic");
        assert!(
            baked_a.coverage_mask.iter().filter(|&&c| c).count() > 200,
            "expected substantial UV coverage on retopologized creature"
        );
    }

    #[test]
    fn rotated_skyline_packing_beats_or_matches_shelf_with_zero_overlap() {
        // Construct 3 disconnected rectangular panels with distinct material slots so each
        // becomes its own chart: two 0.70x0.45 panels and one 0.90x0.28 strip.
        // Shelf packing forces all 3 horizontal (3 rows -> height 1.18), whereas
        // 90-degree-rotated skyline stands the 0.90x0.28 strip vertically alongside the two
        // stacked 0.70x0.45 panels (0.98x0.90), yielding strictly higher packing efficiency.
        let panel_dims = [(0.70_f32, 0.45_f32), (0.70, 0.45), (0.90, 0.28)];
        let mut positions = Vec::new();
        let mut indices = Vec::new();
        let mut triangle_materials = Vec::new();
        for (slot, &(w, h)) in panel_dims.iter().enumerate() {
            let x_off = slot as f32 * 2.0;
            let base = positions.len() as u32;
            positions.push(Vec3::new(x_off, 0.0, 0.0));
            positions.push(Vec3::new(x_off + w, 0.0, 0.0));
            positions.push(Vec3::new(x_off + w, 0.0, h));
            positions.push(Vec3::new(x_off, 0.0, h));
            // CCW viewed from +Y.
            indices.extend_from_slice(&[base, base + 3, base + 1, base + 1, base + 3, base + 2]);
            triangle_materials.push(slot as u32);
            triangle_materials.push(slot as u32);
        }
        let mut panels_mesh = BakeTriMesh {
            positions,
            normals: Vec::new(),
            uvs: vec![[0.0, 0.0]; 12],
            indices,
            triangle_materials,
        };
        panels_mesh.recompute_smooth_normals();

        let base_cfg = UvUnwrapConfig {
            angle_threshold_deg: 66.0,
            gutter_px: 4,
            atlas_size: 512,
            split_by_material: true,
        };
        let shelf = unwrap_and_pack_uvs_with_options(
            &panels_mesh,
            &[],
            &UvPackOptions {
                base: base_cfg,
                conformal_iterations: 0,
                packing_mode: UvPackingMode::Shelf,
            },
        )
        .expect("shelf pack");
        let skyline = unwrap_and_pack_uvs_with_options(
            &panels_mesh,
            &[],
            &UvPackOptions {
                base: base_cfg,
                conformal_iterations: 0,
                packing_mode: UvPackingMode::RotatedSkyline,
            },
        )
        .expect("rotated skyline pack");

        assert_eq!(skyline.charts.len(), 3);
        assert_valid_non_overlapping_atlas(&shelf);
        assert_valid_non_overlapping_atlas(&skyline);
        assert!(
            skyline.packing_efficiency > shelf.packing_efficiency + 0.15,
            "expected rotated skyline ({:.4}) to strictly beat shelf ({:.4}) on mixed-aspect panels",
            skyline.packing_efficiency,
            shelf.packing_efficiency
        );

        // Verify exact gutter separation between every pair of packed charts.
        let min_gutter = base_cfg.gutter_px as f32 / base_cfg.atlas_size as f32;
        for (i, a) in skyline.charts.iter().enumerate() {
            for b in &skyline.charts[i + 1..] {
                let sep_x = (b.uv_min[0] - a.uv_max[0]).max(a.uv_min[0] - b.uv_max[0]);
                let sep_y = (b.uv_min[1] - a.uv_max[1]).max(a.uv_min[1] - b.uv_max[1]);
                assert!(
                    sep_x.max(sep_y) >= min_gutter - 1e-4,
                    "expected gutter separation >= {min_gutter}, got sep_x={sep_x}, sep_y={sep_y}"
                );
            }
        }

        // Also verify skyline beats or matches shelf on a beveled box and closed cylinder.
        let mut stack = ModifierStack::new(HalfEdgeMesh::box_mesh(Vec3::new(0.7, 0.35, 0.5)));
        stack.push(Modifier::Bevel {
            width: 0.08,
            only_weighted: false,
        });
        let bevel_mesh = BakeTriMesh::from_render_tri_mesh(
            &stack.evaluate().expect("bevel").to_render_triangles(30.0),
        );
        let cyl_mesh = BakeTriMesh::from_render_tri_mesh(
            &HalfEdgeMesh::cylinder_mesh(0.45, 1.4, 16).to_render_triangles(45.0),
        );
        for mesh in [&bevel_mesh, &cyl_mesh] {
            let s = unwrap_and_pack_uvs_with_options(
                mesh,
                &[],
                &UvPackOptions {
                    base: base_cfg,
                    conformal_iterations: 6,
                    packing_mode: UvPackingMode::Shelf,
                },
            )
            .expect("shelf");
            let r = unwrap_and_pack_uvs_with_options(
                mesh,
                &[],
                &UvPackOptions {
                    base: base_cfg,
                    conformal_iterations: 6,
                    packing_mode: UvPackingMode::RotatedSkyline,
                },
            )
            .expect("skyline");
            assert_valid_non_overlapping_atlas(&r);
            assert!(
                r.packing_efficiency + 1e-5 >= s.packing_efficiency,
                "rotated skyline ({:.4}) should beat or match shelf ({:.4})",
                r.packing_efficiency,
                s.packing_efficiency
            );
        }
    }

    #[test]
    fn conformal_uv_relaxation_preserves_valid_orientation_and_finite_stretch() {
        // 1. Flat planar grid should achieve isometric perfection (stretch == 1.0).
        let flat_grid = make_grid_mesh(4, 4, 1.0, |_, _| 0.0);
        let flat_uv =
            unwrap_and_pack_uvs(&flat_grid, &[], &UvUnwrapConfig::default()).expect("flat unwrap");
        assert!(flat_uv.mean_stretch.is_finite());
        assert!(
            (flat_uv.mean_stretch - 1.0).abs() < 1e-4,
            "flat grid should have isometric stretch ~1.0, got {}",
            flat_uv.mean_stretch
        );
        assert!(
            (flat_uv.mean_stretch - compute_uv_stretch(&flat_uv.mesh)).abs() < 1e-6,
            "UvUnwrapResult.mean_stretch must match compute_uv_stretch"
        );

        // 2. Curved dome patch (single chart with interior vertices): compare 0 vs 12 conformal passes.
        let dome_mesh = make_grid_mesh(8, 8, 1.2, |x, z| {
            let r2 = (x * x + z * z) / (0.42 * 0.42);
            0.46 * (-r2).exp()
        });
        let base_cfg = UvUnwrapConfig {
            angle_threshold_deg: 80.0,
            gutter_px: 4,
            atlas_size: 512,
            split_by_material: true,
        };
        let unrelaxed = unwrap_and_pack_uvs_with_options(
            &dome_mesh,
            &[],
            &UvPackOptions {
                base: base_cfg,
                conformal_iterations: 0,
                packing_mode: UvPackingMode::RotatedSkyline,
            },
        )
        .expect("unrelaxed dome");
        let relaxed = unwrap_and_pack_uvs_with_options(
            &dome_mesh,
            &[],
            &UvPackOptions {
                base: base_cfg,
                conformal_iterations: 12,
                packing_mode: UvPackingMode::RotatedSkyline,
            },
        )
        .expect("relaxed dome");

        assert_eq!(
            relaxed.charts.len(),
            1,
            "dome should unwrap as a single chart"
        );
        assert_valid_non_overlapping_atlas(&relaxed);
        assert!(
            relaxed.mean_stretch.is_finite() && relaxed.mean_stretch >= 1.0,
            "mean_stretch must be finite and >= 1.0, got {}",
            relaxed.mean_stretch
        );
        assert!(
            relaxed.mean_stretch <= unrelaxed.mean_stretch + 1e-5,
            "conformal relaxation should not worsen stretch: relaxed {} vs unrelaxed {}",
            relaxed.mean_stretch,
            unrelaxed.mean_stretch
        );

        // Verify zero UV triangle foldovers (every triangle retains positive signed 2D area).
        for &[a, b, c] in relaxed.mesh.indices.as_chunks::<3>().0 {
            let ua = Vec2::from(relaxed.mesh.uvs[a as usize]);
            let ub = Vec2::from(relaxed.mesh.uvs[b as usize]);
            let uc = Vec2::from(relaxed.mesh.uvs[c as usize]);
            let signed_2x = (ub - ua).perp_dot(uc - ua);
            assert!(
                signed_2x > 1e-9,
                "foldover detected after conformal relaxation: signed_2x = {signed_2x}"
            );
        }

        // Verify angular distortion (area-weighted MIPS energy) strictly decreases on the curved dome.
        let mean_mips = |mesh: &BakeTriMesh| -> f64 {
            let mut sum = 0.0_f64;
            let mut area_sum = 0.0_f64;
            for &[a, b, c] in mesh.indices.as_chunks::<3>().0 {
                let p0 = mesh.positions[a as usize].as_dvec3();
                let p1 = mesh.positions[b as usize].as_dvec3();
                let p2 = mesh.positions[c as usize].as_dvec3();
                let area_3d = 0.5 * (p1 - p0).cross(p2 - p0).length();
                let c0 = corner_cotangent_3d(p0, p1, p2);
                let c1 = corner_cotangent_3d(p1, p2, p0);
                let c2 = corner_cotangent_3d(p2, p0, p1);
                let u0 = DVec2::new(
                    mesh.uvs[a as usize][0] as f64,
                    mesh.uvs[a as usize][1] as f64,
                );
                let u1 = DVec2::new(
                    mesh.uvs[b as usize][0] as f64,
                    mesh.uvs[b as usize][1] as f64,
                );
                let u2 = DVec2::new(
                    mesh.uvs[c as usize][0] as f64,
                    mesh.uvs[c as usize][1] as f64,
                );
                let d = ((u1.x - u0.x) * (u2.y - u0.y) - (u1.y - u0.y) * (u2.x - u0.x)).abs();
                let num = c2 * (u1 - u0).length_squared()
                    + c0 * (u2 - u1).length_squared()
                    + c1 * (u0 - u2).length_squared();
                sum += area_3d * (num / d);
                area_sum += area_3d;
            }
            sum / area_sum
        };
        let mips_before = mean_mips(&unrelaxed.mesh);
        let mips_after = mean_mips(&relaxed.mesh);
        assert!(
            mips_after < mips_before - 1e-4,
            "conformal relaxation should strictly reduce angular MIPS distortion: before={mips_before:.6}, after={mips_after:.6}"
        );
    }

    #[test]
    fn supersampled_2x2_bake_smooths_sharp_feature_edges_and_is_deterministic() {
        let low_poly = make_grid_mesh(2, 2, 1.0, |_, _| 0.0);
        // Sharp diagonal step edge across the plane to trigger sub-texel aliasing in 1x1 vs 2x2 RGSS.
        let high_poly = make_grid_mesh(
            64,
            64,
            1.0,
            |x, z| {
                if x + 0.37 * z > 0.0 {
                    0.05
                } else {
                    0.0
                }
            },
        );

        let base = BakeConfig {
            width: 32,
            height: 32,
            cage_offset: 0.08,
            max_ray_distance: 0.08,
            ao_samples: 8,
            ao_max_distance: 0.4,
            thickness_samples: 0,
            thickness_max_distance: 0.5,
            dilation_px: 2,
        };

        // Zero supersampling must return an error.
        assert!(bake_high_to_low_with_options(
            &high_poly,
            &low_poly,
            &BakeQualityOptions {
                base,
                supersample: 0,
                tile_size: 0,
                memory_budget_bytes: 0,
            },
        )
        .is_err());

        let bake_1x1 = bake_high_to_low(&high_poly, &low_poly, &base).expect("1x1 bake");
        let opts_2x2 = BakeQualityOptions {
            base,
            supersample: 2,
            tile_size: 0,
            memory_budget_bytes: 0,
        };
        let bake_2x2_a =
            bake_high_to_low_with_options(&high_poly, &low_poly, &opts_2x2).expect("2x2 bake a");
        let bake_2x2_b =
            bake_high_to_low_with_options(&high_poly, &low_poly, &opts_2x2).expect("2x2 bake b");

        assert_eq!(
            bake_2x2_a, bake_2x2_b,
            "2x2 RGSS supersampled bake must be bit-for-bit deterministic"
        );

        // Verify unit-length normal renormalization across all covered texels.
        for (i, &cov) in bake_2x2_a.coverage_mask.iter().enumerate() {
            if !cov {
                continue;
            }
            for (label, n) in [
                ("tangent_normal", bake_2x2_a.tangent_normal[i]),
                ("world_normal", bake_2x2_a.world_normal[i]),
                ("bent_normal", bake_2x2_a.bent_normal[i]),
            ] {
                let len = Vec3::from(n).length();
                assert!(
                    (len - 1.0).abs() < 1e-4,
                    "{label} at texel {i} is not unit length: {len}"
                );
            }
        }

        // Count intermediate anti-aliased edge texels (displacement strictly between 0.006 and 0.044).
        let intermediate_count = |maps: &BakedMeshMaps| -> usize {
            maps.displacement
                .iter()
                .zip(maps.coverage_mask.iter())
                .filter(|(&d, &cov)| cov && d > 0.006 && d < 0.044)
                .count()
        };
        let aa_1x1 = intermediate_count(&bake_1x1);
        let aa_2x2 = intermediate_count(&bake_2x2_a);
        assert!(
            aa_2x2 > aa_1x1,
            "expected 2x2 RGSS ({aa_2x2} transition texels) to produce smoother anti-aliased edges than 1x1 ({aa_1x1})"
        );
    }

    #[test]
    fn bent_normal_tilts_away_from_occluding_wall_in_concave_corner() {
        // Concave L-bracket: floor at y=0 (x in [0, 1], normal +Y) meets vertical wall at x=0 (y in [0, 1]).
        let l_mesh = make_concave_l_mesh(10);
        let cfg = BakeConfig {
            width: 48,
            height: 24,
            cage_offset: 0.04,
            max_ray_distance: 0.15,
            ao_samples: 32,
            ao_max_distance: 0.8,
            thickness_samples: 0,
            thickness_max_distance: 1.0,
            dilation_px: 2,
        };
        let baked = bake_high_to_low(&l_mesh, &l_mesh, &cfg).expect("L-bracket bake");

        let mut near_wall_x_sum = 0.0_f32;
        let mut near_wall_count = 0usize;
        let mut far_floor_x_sum = 0.0_f32;
        let mut far_floor_count = 0usize;

        for (i, &cov) in baked.coverage_mask.iter().enumerate() {
            if !cov {
                continue;
            }
            let bn = Vec3::from(baked.bent_normal[i]);
            assert!(
                (bn.length() - 1.0).abs() < 1e-4,
                "bent_normal must be unit length, got {}",
                bn.length()
            );
            let pos = baked.world_position[i];
            let wn = baked.world_normal[i];
            // Floor texels have y ~ 0 and world normal pointing +Y.
            if pos[1].abs() < 0.02 && wn[1] > 0.95 {
                if pos[0] > 0.05 && pos[0] < 0.22 {
                    near_wall_x_sum += bn.x;
                    near_wall_count += 1;
                } else if pos[0] > 0.75 {
                    far_floor_x_sum += bn.x;
                    far_floor_count += 1;
                }
            }
        }
        assert!(
            near_wall_count > 5 && far_floor_count > 5,
            "expected floor samples near ({near_wall_count}) and far ({far_floor_count}) from wall"
        );
        let near_wall_x = near_wall_x_sum / near_wall_count as f32;
        let far_floor_x = far_floor_x_sum / far_floor_count as f32;
        assert!(
            near_wall_x > 0.18,
            "bent normal on floor near x=0 wall should tilt strongly +X away from wall, got {near_wall_x}"
        );
        assert!(
            near_wall_x > far_floor_x + 0.10,
            "bent normal near wall ({near_wall_x}) should tilt more than exposed far floor ({far_floor_x})"
        );

        // Verify ao_samples == 0 falls back cleanly to world_normal.
        let no_ao_cfg = BakeConfig {
            ao_samples: 0,
            ..cfg
        };
        let no_ao = bake_high_to_low(&l_mesh, &l_mesh, &no_ao_cfg).expect("no-AO bake");
        for (i, &cov) in no_ao.coverage_mask.iter().enumerate() {
            if cov {
                let diff =
                    (Vec3::from(no_ao.bent_normal[i]) - Vec3::from(no_ao.world_normal[i])).length();
                assert!(
                    diff < 1e-5,
                    "when ao_samples == 0, bent_normal must fall back to world_normal (diff {diff})"
                );
            }
        }

        // Verify RGBA8 encoder length and alpha channel.
        let bn_rgba = baked.bent_normal_rgba8();
        assert_eq!(bn_rgba.len(), (cfg.width * cfg.height * 4) as usize);
        assert!(bn_rgba.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
    }

    #[test]
    fn signed_displacement_matches_exact_metric_offset_and_encodes_rgba8() {
        let low_poly = make_grid_mesh(2, 2, 1.0, |_, _| 0.0);
        // Left half recessed to -0.03 m, right half raised to +0.04 m.
        let high_poly = make_grid_mesh(40, 8, 1.0, |x, _| {
            if x < -0.05 {
                -0.03
            } else if x > 0.05 {
                0.04
            } else {
                0.0
            }
        });

        let cfg = BakeConfig {
            width: 48,
            height: 24,
            cage_offset: 0.08,
            max_ray_distance: 0.08,
            ao_samples: 0,
            ao_max_distance: 0.4,
            thickness_samples: 0,
            thickness_max_distance: 0.5,
            dilation_px: 3,
        };
        let baked = bake_high_to_low(&high_poly, &low_poly, &cfg).expect("displacement bake");
        let w = cfg.width as usize;
        let h = cfg.height as usize;

        // Left plateau (u ~ 0.22 -> x ~ -0.31) and right plateau (u ~ 0.78 -> x ~ +0.31).
        let left_idx = (h / 2) * w + 10;
        let right_idx = (h / 2) * w + 38;
        assert!(baked.coverage_mask[left_idx] && baked.coverage_mask[right_idx]);
        assert!(
            (baked.displacement[left_idx] - (-0.03)).abs() < 1e-4,
            "expected exact -0.03 m displacement on recessed half, got {}",
            baked.displacement[left_idx]
        );
        assert!(
            (baked.displacement[right_idx] - 0.04).abs() < 1e-4,
            "expected exact +0.04 m displacement on raised half, got {}",
            baked.displacement[right_idx]
        );

        // Verify symmetric RGBA8 displacement encoding with max_abs_meters = 0.08 m.
        let disp_rgba = baked.displacement_rgba8(0.08);
        assert_eq!(disp_rgba.len(), w * h * 4);
        let left_u8 = disp_rgba[left_idx * 4];
        let right_u8 = disp_rgba[right_idx * 4];
        // -0.03 / 0.08 -> 0.5 - 0.1875 = 0.3125 -> 80; +0.04 / 0.08 -> 0.75 -> 191.
        assert!(
            (left_u8 as i32 - 80).abs() <= 1,
            "expected left displacement byte ~80, got {left_u8}"
        );
        assert!(
            (right_u8 as i32 - 191).abs() <= 1,
            "expected right displacement byte ~191, got {right_u8}"
        );
        assert_eq!(disp_rgba[right_idx * 4 + 3], 255);

        // Verify gutter dilation bled +0.04 m displacement into uncovered border above right plateau.
        // UV v starts at 0.05 (y = 1.2), so row y = 0 is uncovered before dilation.
        let gutter_right_idx = 38;
        assert!(!baked.coverage_mask[gutter_right_idx]);
        assert!(
            (baked.displacement[gutter_right_idx] - 0.04).abs() < 1e-3,
            "expected gutter dilation to bleed +0.04 m displacement, got {}",
            baked.displacement[gutter_right_idx]
        );
    }

    #[test]
    fn compute_vertex_tangents_orthogonal_unit_and_detects_mirrored_handedness() {
        // Curved wavy surface so vertex normals vary non-trivially across vertices.
        let mesh = make_grid_mesh(6, 6, 1.0, |x, z| 0.14 * (x * 3.5).sin() * (z * 3.5).cos());
        let tangents_std =
            compute_vertex_tangents(&mesh.positions, &mesh.normals, &mesh.uvs, &mesh.indices);
        assert_eq!(tangents_std.len(), mesh.positions.len());

        // Mirror U coordinates (u -> 1.0 - u) to invert tangent-space handedness.
        let mirrored_uvs: Vec<[f32; 2]> = mesh.uvs.iter().map(|&[u, v]| [1.0 - u, v]).collect();
        let tangents_mir =
            compute_vertex_tangents(&mesh.positions, &mesh.normals, &mirrored_uvs, &mesh.indices);
        assert_eq!(tangents_mir.len(), mesh.positions.len());

        for i in 0..mesh.positions.len() {
            let n = mesh.normals[i].normalize();
            let t_std = Vec3::new(tangents_std[i][0], tangents_std[i][1], tangents_std[i][2]);
            let w_std = tangents_std[i][3];
            let t_mir = Vec3::new(tangents_mir[i][0], tangents_mir[i][1], tangents_mir[i][2]);
            let w_mir = tangents_mir[i][3];

            assert!(
                (t_std.length() - 1.0).abs() < 1e-5,
                "standard tangent {i} not unit length: {}",
                t_std.length()
            );
            assert!(
                t_std.dot(n).abs() < 1e-5,
                "standard tangent {i} not orthogonal to normal: dot = {}",
                t_std.dot(n)
            );
            assert!(
                w_std == 1.0 || w_std == -1.0,
                "handedness must be +/-1.0, got {w_std}"
            );

            assert!(
                (t_mir.length() - 1.0).abs() < 1e-5,
                "mirrored tangent {i} not unit length: {}",
                t_mir.length()
            );
            assert!(
                t_mir.dot(n).abs() < 1e-5,
                "mirrored tangent {i} not orthogonal to normal: dot = {}",
                t_mir.dot(n)
            );
            assert_eq!(
                w_mir, -w_std,
                "mirroring UVs must flip tangent handedness at vertex {i}"
            );
        }

        // Degenerate zero UVs must cleanly emit finite unit orthonormal fallbacks with w = 1.0.
        let zero_uvs = vec![[0.0_f32, 0.0_f32]; mesh.positions.len()];
        let tangents_deg =
            compute_vertex_tangents(&mesh.positions, &mesh.normals, &zero_uvs, &mesh.indices);
        assert_eq!(tangents_deg.len(), mesh.positions.len());
        for (i, &t) in tangents_deg.iter().enumerate() {
            let tv = Vec3::new(t[0], t[1], t[2]);
            assert!(tv.is_finite());
            assert!((tv.length() - 1.0).abs() < 1e-5);
            assert!(tv.dot(mesh.normals[i].normalize()).abs() < 1e-5);
            assert_eq!(t[3], 1.0);
        }

        // Empty input returns empty output.
        assert!(compute_vertex_tangents(&[], &[], &[], &[]).is_empty());
    }

    #[test]
    fn tiled_bake_matches_untiled_and_exports_cavity() {
        let high = make_grid_mesh(8, 8, 1.0, |x, z| 0.04 * (x * 6.0).sin() * (z * 6.0).cos());
        let low = make_grid_mesh(4, 4, 1.0, |_x, _z| 0.0);
        let base = BakeConfig {
            width: 32,
            height: 32,
            ao_samples: 4,
            thickness_samples: 2,
            dilation_px: 1,
            ..BakeConfig::default()
        };
        let untiled = bake_high_to_low_with_options(
            &high,
            &low,
            &BakeQualityOptions {
                base,
                supersample: 2,
                tile_size: 0,
                memory_budget_bytes: 0,
            },
        )
        .expect("untiled bake");
        let tiled = bake_high_to_low_with_options(
            &high,
            &low,
            &BakeQualityOptions {
                base,
                supersample: 2,
                tile_size: 8,
                memory_budget_bytes: 0,
            },
        )
        .expect("tiled bake");
        assert_eq!(untiled.displacement, tiled.displacement);
        assert_eq!(untiled.curvature, tiled.curvature);
        assert_eq!(untiled.ambient_occlusion, tiled.ambient_occlusion);
        assert_eq!(untiled.height_field, tiled.height_field);
        let cavity = tiled.cavity_channel();
        assert_eq!(cavity.len(), 32 * 32);
        assert!(cavity.iter().all(|c| (0.0..=1.0).contains(c)));
        assert_eq!(resolve_bake_tile_size(32, 32, 0), 32);
        assert_eq!(resolve_bake_tile_size(4096, 4096, 0), 512);
        assert_eq!(resolve_bake_tile_size(4096, 4096, 256), 256);
    }

    #[test]
    fn geometry_masks_from_mesh_reads_curvature_and_accepts_baked_overlays() {
        let mesh = make_grid_mesh(8, 8, 1.0, |x, z| {
            let r2 = (x * x + z * z) / (0.22 * 0.22);
            0.12 * (-r2).exp()
        });
        let mut masks = geometry_masks_from_mesh(&mesh, 32, 32, 2);
        assert_eq!(masks.curvature.len(), 32 * 32);
        assert!(
            masks.curvature.iter().any(|c| (*c - 0.5).abs() > 0.02),
            "bumpy mesh fallback should not stay flat"
        );
        assert!(masks.cavity.is_empty());

        let cavity = vec![0.8_f32; 32 * 32];
        masks
            .overlay_cavity(&cavity)
            .expect("baked cavity overlay should match mask size");
        assert_eq!(masks.cavity.len(), 32 * 32);
        assert!(masks.overlay_cavity(&[0.1, 0.2]).is_err());
    }
}
