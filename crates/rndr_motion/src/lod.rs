//! Quadric Error Metric (QEM) mesh simplification, auto-LOD chains, and frustum culling.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, HashMap};

use glam::{DVec3, Mat4, Vec3, Vec4};
use rndr_core::Color;
use serde_json::{json, Map, Value};

use crate::{Look, Scene3d, SculptMesh};

/// glTF 2.0 binary container constants.
const GLB_MAGIC: u32 = 0x4654_6C67; // "glTF"
const GLB_VERSION: u32 = 2;
const CHUNK_JSON: u32 = 0x4E4F_534A; // "JSON"
const CHUNK_BIN: u32 = 0x004E_4942; // "BIN\0"

/// glTF 2.0 accessor / bufferView / primitive mode constants.
const TARGET_ARRAY_BUFFER: u32 = 34962;
const TARGET_ELEMENT_ARRAY_BUFFER: u32 = 34963;
const COMPONENT_UNSIGNED_INT: u32 = 5125;
const COMPONENT_FLOAT: u32 = 5126;
const MODE_TRIANGLES: u32 = 4;

/// Determinant threshold below which a 3×3 quadric system is treated as singular.
const QUADRIC_DET_EPSILON: f64 = 1e-10;

/// Symmetric 4×4 fundamental error quadric (Garland–Heckbert QEM).
///
/// Stores the 10 unique upper-triangular entries of a symmetric 4×4 matrix `Q`
/// representing the squared-distance quadratic form `vᵀ Q v` for homogeneous
/// points `v = [x, y, z, 1]ᵀ`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Quadric {
    /// Entry `(0, 0)`.
    pub a00: f64,
    /// Entry `(0, 1)` and `(1, 0)`.
    pub a01: f64,
    /// Entry `(0, 2)` and `(2, 0)`.
    pub a02: f64,
    /// Entry `(0, 3)` and `(3, 0)`.
    pub a03: f64,
    /// Entry `(1, 1)`.
    pub a11: f64,
    /// Entry `(1, 2)` and `(2, 1)`.
    pub a12: f64,
    /// Entry `(1, 3)` and `(3, 1)`.
    pub a13: f64,
    /// Entry `(2, 2)`.
    pub a22: f64,
    /// Entry `(2, 3)` and `(3, 2)`.
    pub a23: f64,
    /// Entry `(3, 3)`.
    pub a33: f64,
}

impl Quadric {
    /// Returns the all-zero error quadric.
    pub const fn zero() -> Self {
        Self {
            a00: 0.0,
            a01: 0.0,
            a02: 0.0,
            a03: 0.0,
            a11: 0.0,
            a12: 0.0,
            a13: 0.0,
            a22: 0.0,
            a23: 0.0,
            a33: 0.0,
        }
    }

    /// Builds the fundamental quadric `p pᵀ` for plane `a·x + b·y + c·z + d = 0`.
    ///
    /// When `(a, b, c)` is a unit normal, [`Self::evaluate`] returns the exact
    /// squared perpendicular distance from a point to the plane.
    pub fn from_plane(a: f64, b: f64, c: f64, d: f64) -> Self {
        Self {
            a00: a * a,
            a01: a * b,
            a02: a * c,
            a03: a * d,
            a11: b * b,
            a12: b * c,
            a13: b * d,
            a22: c * c,
            a23: c * d,
            a33: d * d,
        }
    }

    /// Returns the sum of `self` and `other`.
    pub fn add(&self, other: Self) -> Self {
        Self {
            a00: self.a00 + other.a00,
            a01: self.a01 + other.a01,
            a02: self.a02 + other.a02,
            a03: self.a03 + other.a03,
            a11: self.a11 + other.a11,
            a12: self.a12 + other.a12,
            a13: self.a13 + other.a13,
            a22: self.a22 + other.a22,
            a23: self.a23 + other.a23,
            a33: self.a33 + other.a33,
        }
    }

    /// Scales every entry of the quadric by `weight`.
    pub fn scale(&self, weight: f64) -> Self {
        Self {
            a00: self.a00 * weight,
            a01: self.a01 * weight,
            a02: self.a02 * weight,
            a03: self.a03 * weight,
            a11: self.a11 * weight,
            a12: self.a12 * weight,
            a13: self.a13 * weight,
            a22: self.a22 * weight,
            a23: self.a23 * weight,
            a33: self.a33 * weight,
        }
    }

    /// Evaluates the quadric error `vᵀ Q v` at 3D point `v` (clamped at `0.0` against
    /// floating-point cancellation below zero).
    pub fn evaluate(&self, v: Vec3) -> f64 {
        let x = v.x as f64;
        let y = v.y as f64;
        let z = v.z as f64;
        let err = self.a00 * x * x
            + 2.0 * self.a01 * x * y
            + 2.0 * self.a02 * x * z
            + 2.0 * self.a03 * x
            + self.a11 * y * y
            + 2.0 * self.a12 * y * z
            + 2.0 * self.a13 * y
            + self.a22 * z * z
            + 2.0 * self.a23 * z
            + self.a33;
        err.max(0.0)
    }

    /// Solves the 3×3 stationary system `A v = -b` via symmetric cofactors / Cramer's rule
    /// when `|det(A)| > 1e-10`. Returns `None` if the system is singular or non-finite.
    pub fn optimal_point(&self) -> Option<Vec3> {
        let c00 = self.a11 * self.a22 - self.a12 * self.a12;
        let c01 = self.a12 * self.a02 - self.a01 * self.a22;
        let c02 = self.a01 * self.a12 - self.a11 * self.a02;
        let c11 = self.a00 * self.a22 - self.a02 * self.a02;
        let c12 = self.a01 * self.a02 - self.a00 * self.a12;
        let c22 = self.a00 * self.a11 - self.a01 * self.a01;

        let det = self.a00 * c00 + self.a01 * c01 + self.a02 * c02;
        if det.abs() <= QUADRIC_DET_EPSILON || !det.is_finite() {
            return None;
        }

        let inv_det = -1.0 / det;
        let x = (c00 * self.a03 + c01 * self.a13 + c02 * self.a23) * inv_det;
        let y = (c01 * self.a03 + c11 * self.a13 + c12 * self.a23) * inv_det;
        let z = (c02 * self.a03 + c12 * self.a13 + c22 * self.a23) * inv_det;

        let p = Vec3::new(x as f32, y as f32, z as f32);
        p.is_finite().then_some(p)
    }
}

impl std::ops::Add for Quadric {
    type Output = Self;

    fn add(self, rhs: Self) -> Self::Output {
        Quadric::add(&self, rhs)
    }
}

impl std::ops::AddAssign for Quadric {
    fn add_assign(&mut self, rhs: Self) {
        *self = Quadric::add(self, rhs);
    }
}

/// Compact indexed triangle mesh produced by QEM simplification.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SimplifiedMesh {
    /// Vertex 3D positions.
    pub positions: Vec<[f32; 3]>,
    /// Unit area-weighted smooth vertex normals.
    pub normals: Vec<[f32; 3]>,
    /// Interpolated texture coordinates per vertex.
    pub uvs: Vec<[f32; 2]>,
    /// Triangle vertex indices (three consecutive indices per triangle).
    pub indices: Vec<u32>,
}

impl SimplifiedMesh {
    /// Number of triangles in this mesh.
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Number of vertices in this mesh.
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    /// Serializes this mesh into a 4-byte-aligned binary glTF 2.0 (`.glb`) buffer with
    /// `POSITION`, `NORMAL`, `TEXCOORD_0`, triangle indices, and a PBR `metallicRoughness`
    /// material compatible with [`crate::Model::read`].
    pub fn to_glb(&self, name: &str, color: Color, look: Look) -> Vec<u8> {
        let vert_count = self.positions.len();
        let index_count = (self.indices.len() / 3) * 3;
        if vert_count == 0 || index_count < 3 {
            return Vec::new();
        }

        let mut min_p = [f32::INFINITY; 3];
        let mut max_p = [f32::NEG_INFINITY; 3];
        for p in &self.positions {
            for axis in 0..3 {
                let v = canon_f32(p[axis]);
                if v < min_p[axis] {
                    min_p[axis] = v;
                }
                if v > max_p[axis] {
                    max_p[axis] = v;
                }
            }
        }
        let min_clean = [
            canon_f32(min_p[0]),
            canon_f32(min_p[1]),
            canon_f32(min_p[2]),
        ];
        let max_clean = [
            canon_f32(max_p[0]),
            canon_f32(max_p[1]),
            canon_f32(max_p[2]),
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
        for p in &self.positions {
            for &c in p {
                bin.extend_from_slice(&canon_f32(c).to_le_bytes());
            }
        }
        for i in 0..vert_count {
            let n = self.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]);
            for c in n {
                bin.extend_from_slice(&canon_f32(c).to_le_bytes());
            }
        }
        for i in 0..vert_count {
            let t = self.uvs.get(i).copied().unwrap_or([0.0, 0.0]);
            for c in t {
                bin.extend_from_slice(&canon_f32(c).to_le_bytes());
            }
        }
        for &idx in &self.indices[..index_count] {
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

/// Parameters controlling QEM iterative edge-collapse simplification.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SimplifyOptions {
    /// Fraction of input triangles to retain, clamped to `0.0..=1.0`.
    pub target_ratio: f32,
    /// Maximum allowed quadric error for a single collapse; collapses exceeding
    /// this threshold stop simplification early.
    pub max_error: f64,
    /// Penalty multiplier for orthogonal planes added along open boundary edges
    /// to preserve silhouettes and borders.
    pub boundary_weight: f64,
}

impl Default for SimplifyOptions {
    fn default() -> Self {
        Self {
            target_ratio: 0.5,
            max_error: f64::INFINITY,
            boundary_weight: 100.0,
        }
    }
}

/// Internal vertex state during QEM decimation.
struct QemVertex {
    pos: Vec3,
    uv: [f32; 2],
    quadric: Quadric,
    alive: bool,
    is_boundary: bool,
    tris: Vec<usize>,
}

/// Equivalence class of vertices sharing the same welded 3D position (e.g. across UV/normal seams).
struct WeldGroup {
    members: Vec<usize>,
    version: u32,
    alive: bool,
}

/// Directed 1-to-1 matching of active mesh edges between two weld groups.
struct MatchedWeldEdge {
    dst_w: usize,
    src_w: usize,
    pairs: Vec<(usize, usize)>,
    locked_pos: Option<Vec3>,
}

/// Internal triangle state during QEM decimation.
struct QemTriangle {
    v: [usize; 3],
    normal: Vec3,
    alive: bool,
}

/// Min-heap candidate for collapsing welded edge `(dst_w, src_w)` by merging `src_w` into `dst_w`.
#[derive(Clone, Copy, Debug)]
struct CollapseCandidate {
    cost: f64,
    dst_w: usize,
    src_w: usize,
    dst_version: u32,
    src_version: u32,
    target_pos: Vec3,
    target_t: f32,
}

impl PartialEq for CollapseCandidate {
    fn eq(&self, other: &Self) -> bool {
        self.cost.to_bits() == other.cost.to_bits()
            && self.dst_w == other.dst_w
            && self.src_w == other.src_w
            && self.dst_version == other.dst_version
            && self.src_version == other.src_version
    }
}

impl Eq for CollapseCandidate {}

impl PartialOrd for CollapseCandidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for CollapseCandidate {
    fn cmp(&self, other: &Self) -> Ordering {
        // Reversed ordering so BinaryHeap behaves as a min-heap on `cost`,
        // with deterministic tie-breaking on weld-group indices and versions.
        other
            .cost
            .total_cmp(&self.cost)
            .then_with(|| other.dst_w.cmp(&self.dst_w))
            .then_with(|| other.src_w.cmp(&self.src_w))
            .then_with(|| other.dst_version.cmp(&self.dst_version))
            .then_with(|| other.src_version.cmp(&self.src_version))
    }
}

/// Simplifies an indexed triangle mesh using Garland–Heckbert Quadric Error Metrics (QEM).
///
/// Builds per-vertex plane quadrics plus orthogonal boundary-plane penalties along true
/// geometric open borders (while welding coincident UV/normal seam vertices so paired seam
/// edges collapse synchronously without tearing cracks), greedily collapses minimum-error
/// edges using optimal placement while rejecting normal flips and non-manifold/degenerate
/// collapses, interpolates UVs, compacts active geometry, and recomputes area-weighted
/// smooth vertex normals.
pub fn simplify_mesh(
    positions: &[[f32; 3]],
    uvs: &[[f32; 2]],
    indices: &[u32],
    options: SimplifyOptions,
) -> SimplifiedMesh {
    let vert_count = positions.len();
    if vert_count == 0 || indices.len() < 3 {
        return SimplifiedMesh::default();
    }

    let mut verts: Vec<QemVertex> = (0..vert_count)
        .map(|i| QemVertex {
            pos: Vec3::from(positions[i]),
            uv: uvs.get(i).copied().unwrap_or([0.0, 0.0]),
            quadric: Quadric::zero(),
            alive: true,
            is_boundary: false,
            tris: Vec::new(),
        })
        .collect();

    let mut tris: Vec<QemTriangle> = Vec::with_capacity(indices.len() / 3);
    let mut edge_tris: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();

    for &[c0, c1, c2] in indices.as_chunks::<3>().0 {
        let i0 = c0 as usize;
        let i1 = c1 as usize;
        let i2 = c2 as usize;
        if i0 >= vert_count || i1 >= vert_count || i2 >= vert_count {
            continue;
        }
        if i0 == i1 || i1 == i2 || i2 == i0 {
            continue;
        }

        let p0 = DVec3::new(
            verts[i0].pos.x as f64,
            verts[i0].pos.y as f64,
            verts[i0].pos.z as f64,
        );
        let p1 = DVec3::new(
            verts[i1].pos.x as f64,
            verts[i1].pos.y as f64,
            verts[i1].pos.z as f64,
        );
        let p2 = DVec3::new(
            verts[i2].pos.x as f64,
            verts[i2].pos.y as f64,
            verts[i2].pos.z as f64,
        );

        let cross = (p1 - p0).cross(p2 - p0);
        let len = cross.length();
        let unit_n = if len > 1e-12 {
            let n = cross / len;
            let d = -n.dot(p0);
            let q = Quadric::from_plane(n.x, n.y, n.z, d);
            verts[i0].quadric += q;
            verts[i1].quadric += q;
            verts[i2].quadric += q;
            Vec3::new(n.x as f32, n.y as f32, n.z as f32)
        } else {
            Vec3::ZERO
        };

        let ti = tris.len();
        tris.push(QemTriangle {
            v: [i0, i1, i2],
            normal: unit_n,
            alive: true,
        });
        verts[i0].tris.push(ti);
        verts[i1].tris.push(ti);
        verts[i2].tris.push(ti);

        for (a, b) in [(i0, i1), (i1, i2), (i2, i0)] {
            edge_tris.entry(edge_key(a, b)).or_default().push(ti);
        }
    }

    let initial_tris = tris.len();
    if initial_tris == 0 {
        return SimplifiedMesh::default();
    }

    for v in &mut verts {
        if v.tris.is_empty() {
            v.alive = false;
        }
    }

    // Group coincident vertices (e.g. duplicated along UV or normal seams) by position.
    let (weld_id, mut weld_groups) = build_weld_groups(positions);
    for group in &mut weld_groups {
        group.members.retain(|&vi| verts[vi].alive);
        group.alive = !group.members.is_empty();
    }
    let has_seams = weld_groups.iter().any(|g| g.members.len() > 1);

    let mut welded_edge_tris: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for tri in &tris {
        let [i0, i1, i2] = tri.v;
        for (a, b) in [(i0, i1), (i1, i2), (i2, i0)] {
            let wa = weld_id[a];
            let wb = weld_id[b];
            if wa != wb {
                *welded_edge_tris.entry(edge_key(wa, wb)).or_insert(0) += 1;
            }
        }
    }

    // Add strong orthogonal boundary-plane quadrics only on true geometric open border edges
    // (edges that remain open even after welding coincident seam vertices).
    let boundary_weight = options.boundary_weight.max(0.0);
    for (&(u, v), incident) in &edge_tris {
        if incident.len() == 1 {
            let wu = weld_id[u];
            let wv = weld_id[v];
            let welded_count = if wu != wv {
                welded_edge_tris
                    .get(&edge_key(wu, wv))
                    .copied()
                    .unwrap_or(1)
            } else {
                2
            };
            if welded_count == 1 {
                for &vu in &weld_groups[wu].members {
                    verts[vu].is_boundary = true;
                }
                for &vv in &weld_groups[wv].members {
                    verts[vv].is_boundary = true;
                }
                if boundary_weight > 0.0 {
                    add_orthogonal_edge_quadric(
                        &mut verts,
                        u,
                        v,
                        tris[incident[0]].normal,
                        boundary_weight,
                    );
                }
            }
        }
    }

    let ratio = options.target_ratio.clamp(0.0, 1.0);
    let target_tris = if ratio >= 1.0 {
        initial_tris
    } else {
        ((initial_tris as f32) * ratio).round().max(1.0) as usize
    };
    let max_error = options.max_error;

    let mut alive_tris = initial_tris;

    if alive_tris > target_tris && max_error >= 0.0 {
        let mut heap = BinaryHeap::with_capacity(welded_edge_tris.len());
        for &(wa, wb) in welded_edge_tris.keys() {
            if let Some(cand) =
                evaluate_weld_collapse(&verts, &tris, &weld_id, &weld_groups, wa, wb)
            {
                heap.push(cand);
            }
        }

        let mut neighbors_buf: Vec<usize> = Vec::new();
        while alive_tris > target_tris {
            let Some(cand) = heap.pop() else {
                break;
            };
            if cand.cost > max_error {
                break;
            }
            let dst_w = cand.dst_w;
            let src_w = cand.src_w;
            if !weld_groups[dst_w].alive
                || !weld_groups[src_w].alive
                || weld_groups[dst_w].version != cand.dst_version
                || weld_groups[src_w].version != cand.src_version
            {
                continue;
            }
            let Some(matched) =
                match_weld_edge(&verts, &tris, &weld_id, &weld_groups, dst_w, src_w)
            else {
                continue;
            };
            if matched.dst_w != dst_w || matched.src_w != src_w {
                continue;
            }
            if !can_collapse_weld(
                &verts,
                &tris,
                &weld_id,
                &weld_groups,
                &matched,
                cand.target_pos,
                has_seams,
            ) {
                continue;
            }

            // Commit synchronized collapse: merge every matched pair (v -> u) to the exact same position.
            let src_boundary = weld_groups[src_w]
                .members
                .iter()
                .any(|&v| verts[v].is_boundary);

            for &(u, v) in &matched.pairs {
                let q_combined = verts[u].quadric.add(verts[v].quadric);
                let uv0 = verts[u].uv;
                let uv1 = verts[v].uv;
                let target_uv = [
                    uv0[0] + (uv1[0] - uv0[0]) * cand.target_t,
                    uv0[1] + (uv1[1] - uv0[1]) * cand.target_t,
                ];
                let v_tris = std::mem::take(&mut verts[v].tris);

                verts[u].pos = cand.target_pos;
                verts[u].uv = target_uv;
                verts[u].quadric = q_combined;
                verts[v].alive = false;

                for ti in v_tris {
                    if !tris[ti].alive {
                        continue;
                    }
                    if tris[ti].v.contains(&u) {
                        tris[ti].alive = false;
                        alive_tris -= 1;
                    } else {
                        for slot in &mut tris[ti].v {
                            if *slot == v {
                                *slot = u;
                            }
                        }
                        verts[u].tris.push(ti);
                    }
                }

                verts[u].tris.retain(|&ti| tris[ti].alive);
                verts[u].tris.sort_unstable();
                verts[u].tris.dedup();
            }

            if src_boundary {
                for &u in &weld_groups[dst_w].members {
                    verts[u].is_boundary = true;
                }
            }
            weld_groups[dst_w].version = weld_groups[dst_w].version.wrapping_add(1);
            weld_groups[src_w].members.clear();
            weld_groups[src_w].alive = false;
            weld_groups[src_w].version = weld_groups[src_w].version.wrapping_add(1);

            // Refresh normals for surviving triangles incident to dst_w and re-evaluate neighbor edges.
            neighbors_buf.clear();
            for &u in &weld_groups[dst_w].members {
                for &ti in &verts[u].tris {
                    if !tris[ti].alive {
                        continue;
                    }
                    let [a, b, c] = tris[ti].v;
                    let pa = verts[a].pos;
                    let pb = verts[b].pos;
                    let pc = verts[c].pos;
                    tris[ti].normal = (pb - pa).cross(pc - pa).normalize_or_zero();
                    for &nv in &[a, b, c] {
                        let nw = weld_id[nv];
                        if nw != dst_w && weld_groups[nw].alive {
                            neighbors_buf.push(nw);
                        }
                    }
                }
            }
            neighbors_buf.sort_unstable();
            neighbors_buf.dedup();

            for &nb_w in &neighbors_buf {
                let (wa, wb) = edge_key(dst_w, nb_w);
                if let Some(next_cand) =
                    evaluate_weld_collapse(&verts, &tris, &weld_id, &weld_groups, wa, wb)
                {
                    heap.push(next_cand);
                }
            }
        }
    }

    compact_mesh(&verts, &tris)
}

/// Groups vertices within a small spatial tolerance into deterministic position-welded equivalence classes.
fn build_weld_groups(positions: &[[f32; 3]]) -> (Vec<usize>, Vec<WeldGroup>) {
    let n = positions.len();
    if n == 0 {
        return (Vec::new(), Vec::new());
    }

    let extent = compute_bounding_extent(positions);
    let eps = (extent * 1e-5).clamp(1e-7, 1e-4);
    let eps_sq = eps * eps;
    let inv_eps = 1.0_f64 / (eps as f64);

    let mut parent: Vec<usize> = (0..n).collect();

    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }

    fn union(parent: &mut [usize], a: usize, b: usize) {
        let ra = find(parent, a);
        let rb = find(parent, b);
        if ra < rb {
            parent[rb] = ra;
        } else if rb < ra {
            parent[ra] = rb;
        }
    }

    let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::with_capacity(n);
    for (i, &raw_p) in positions.iter().enumerate() {
        let p = Vec3::from(raw_p);
        if !p.is_finite() {
            continue;
        }
        let cx = ((p.x as f64) * inv_eps).floor().clamp(-4e18, 4e18) as i64;
        let cy = ((p.y as f64) * inv_eps).floor().clamp(-4e18, 4e18) as i64;
        let cz = ((p.z as f64) * inv_eps).floor().clamp(-4e18, 4e18) as i64;

        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(bucket) = grid.get(&(cx + dx, cy + dy, cz + dz)) {
                        for &j in bucket {
                            let pj = Vec3::from(positions[j]);
                            if (p - pj).length_squared() <= eps_sq {
                                union(&mut parent, i, j);
                            }
                        }
                    }
                }
            }
        }
        grid.entry((cx, cy, cz)).or_default().push(i);
    }

    let mut weld_id = vec![0usize; n];
    let mut group_map: BTreeMap<usize, usize> = BTreeMap::new();
    let mut weld_groups: Vec<WeldGroup> = Vec::new();
    for (i, wid) in weld_id.iter_mut().enumerate() {
        let root = find(&mut parent, i);
        let gid = *group_map.entry(root).or_insert_with(|| {
            let id = weld_groups.len();
            weld_groups.push(WeldGroup {
                members: Vec::new(),
                version: 0,
                alive: true,
            });
            id
        });
        *wid = gid;
        weld_groups[gid].members.push(i);
    }

    (weld_id, weld_groups)
}

/// Matches active mesh edges between weld groups `w0` and `w1` into a strict 1-to-1 bijection
/// covering all members of the source group so synchronized collapses never tear open a seam.
fn match_weld_edge(
    verts: &[QemVertex],
    tris: &[QemTriangle],
    weld_id: &[usize],
    weld_groups: &[WeldGroup],
    w0: usize,
    w1: usize,
) -> Option<MatchedWeldEdge> {
    if w0 == w1 || !weld_groups[w0].alive || !weld_groups[w1].alive {
        return None;
    }
    let m0 = &weld_groups[w0].members;
    let m1 = &weld_groups[w1].members;
    if m0.is_empty() || m1.is_empty() {
        return None;
    }

    let mut pairs: Vec<(usize, usize)> = Vec::with_capacity(m0.len().min(m1.len()));
    for &u in m0 {
        if !verts[u].alive {
            continue;
        }
        for &ti in &verts[u].tris {
            if !tris[ti].alive {
                continue;
            }
            for &v in &tris[ti].v {
                if v != u && weld_id[v] == w1 && verts[v].alive {
                    pairs.push((u, v));
                }
            }
        }
    }
    if pairs.is_empty() {
        return None;
    }
    pairs.sort_unstable();
    pairs.dedup();

    // Enforce a strict disjoint matching: no vertex in w0 or w1 may pair more than once.
    for win in pairs.windows(2) {
        if win[0].0 == win[1].0 {
            return None;
        }
    }
    for (i, &(_, v_i)) in pairs.iter().enumerate() {
        if pairs[i + 1..].iter().any(|&(_, v_j)| v_j == v_i) {
            return None;
        }
    }

    let n0 = m0.len();
    let n1 = m1.len();
    let matched = pairs.len();

    if matched == n0 && matched == n1 {
        Some(MatchedWeldEdge {
            dst_w: w0,
            src_w: w1,
            pairs,
            locked_pos: None,
        })
    } else if matched == n1 && matched < n0 {
        Some(MatchedWeldEdge {
            dst_w: w0,
            src_w: w1,
            pairs,
            locked_pos: Some(verts[m0[0]].pos),
        })
    } else if matched == n0 && matched < n1 {
        let swapped: Vec<(usize, usize)> = pairs.into_iter().map(|(u, v)| (v, u)).collect();
        Some(MatchedWeldEdge {
            dst_w: w1,
            src_w: w0,
            pairs: swapped,
            locked_pos: Some(verts[m1[0]].pos),
        })
    } else {
        None
    }
}

/// Adds an orthogonal boundary/seam penalty plane quadric along edge `(u, v)`
/// perpendicular to incident triangle normal `tri_normal`.
fn add_orthogonal_edge_quadric(
    verts: &mut [QemVertex],
    u: usize,
    v: usize,
    tri_normal: Vec3,
    weight: f64,
) {
    if weight <= 0.0 || tri_normal.length_squared() <= 0.5 {
        return;
    }
    let pu = DVec3::new(
        verts[u].pos.x as f64,
        verts[u].pos.y as f64,
        verts[u].pos.z as f64,
    );
    let pv = DVec3::new(
        verts[v].pos.x as f64,
        verts[v].pos.y as f64,
        verts[v].pos.z as f64,
    );
    let tn64 = DVec3::new(
        tri_normal.x as f64,
        tri_normal.y as f64,
        tri_normal.z as f64,
    );
    let edge_dir = pv - pu;
    let bn_raw = edge_dir.cross(tn64);
    let bn_len = bn_raw.length();
    if bn_len > 1e-12 {
        let bn = bn_raw / bn_len;
        let bd = -bn.dot(pu);
        let bq = Quadric::from_plane(bn.x, bn.y, bn.z, bd).scale(weight);
        verts[u].quadric += bq;
        verts[v].quadric += bq;
    }
}

/// Solves for the minimum-error placement, edge interpolation parameter `t`, and geometric
/// quadric error along edge `(p0, p1)` using Garland–Heckbert QEM.
fn solve_weld_placement(
    q: &Quadric,
    p0: Vec3,
    p1: Vec3,
    dst_boundary: bool,
    src_boundary: bool,
    locked_pos: Option<Vec3>,
) -> (Vec3, f32, f64) {
    if let Some(fixed_pos) = locked_pos {
        return (fixed_pos, 0.0_f32, q.evaluate(fixed_pos));
    }

    let mid = (p0 + p1) * 0.5;
    let edge = p1 - p0;
    let edge_len_sq = edge.length_squared();
    let edge_len = edge_len_sq.sqrt();

    let e0 = q.evaluate(p0);
    let e1 = q.evaluate(p1);
    let em = q.evaluate(mid);

    // Fallback best among endpoints and midpoint (prefer boundary endpoint on ties).
    let (mut best_pos, mut best_t, mut best_cost) = if dst_boundary && !src_boundary {
        (p0, 0.0_f32, e0)
    } else if src_boundary && !dst_boundary {
        (p1, 1.0_f32, e1)
    } else {
        (mid, 0.5_f32, em)
    };

    for (cand_p, cand_t, cand_e) in [(p0, 0.0_f32, e0), (p1, 1.0_f32, e1), (mid, 0.5_f32, em)] {
        if cand_e + 1e-12 < best_cost {
            best_pos = cand_p;
            best_t = cand_t;
            best_cost = cand_e;
        }
    }

    // Prefer exact 3×3 stationary solution when well-conditioned and locally bounded.
    if let Some(opt) = q.optimal_point() {
        let max_offset = (edge_len * 4.0).max(1e-3);
        if (opt - mid).length() <= max_offset {
            let e_opt = q.evaluate(opt);
            if e_opt.is_finite() && e_opt <= best_cost + 1e-12 {
                best_pos = opt;
                best_cost = e_opt;
                best_t = if edge_len_sq > 1e-12 {
                    ((opt - p0).dot(edge) / edge_len_sq).clamp(0.0, 1.0)
                } else {
                    0.5
                };
            }
        }
    }

    (best_pos, best_t, best_cost)
}

/// Evaluates optimal shared target placement, UV interpolation weight, and QEM cost for
/// collapsing welded edge `(w0, w1)`.
fn evaluate_weld_collapse(
    verts: &[QemVertex],
    tris: &[QemTriangle],
    weld_id: &[usize],
    weld_groups: &[WeldGroup],
    w0: usize,
    w1: usize,
) -> Option<CollapseCandidate> {
    let matched = match_weld_edge(verts, tris, weld_id, weld_groups, w0, w1)?;
    let dst_w = matched.dst_w;
    let src_w = matched.src_w;

    let mut q = Quadric::zero();
    for &u in &weld_groups[dst_w].members {
        q += verts[u].quadric;
    }
    for &v in &weld_groups[src_w].members {
        q += verts[v].quadric;
    }

    let p0 = verts[weld_groups[dst_w].members[0]].pos;
    let p1 = verts[weld_groups[src_w].members[0]].pos;
    let dst_boundary = verts[weld_groups[dst_w].members[0]].is_boundary;
    let src_boundary = verts[weld_groups[src_w].members[0]].is_boundary;

    let (best_pos, best_t, best_cost) =
        solve_weld_placement(&q, p0, p1, dst_boundary, src_boundary, matched.locked_pos);

    if !best_cost.is_finite() || !best_pos.is_finite() {
        return None;
    }

    Some(CollapseCandidate {
        cost: best_cost,
        dst_w,
        src_w,
        dst_version: weld_groups[dst_w].version,
        src_version: weld_groups[src_w].version,
        target_pos: best_pos,
        target_t: best_t,
    })
}

/// Checks per-shell manifoldness/normals for every matched pair and (when seams are present)
/// verifies the welded link condition and welded surviving-triangle uniqueness across `dst_w` and `src_w`.
fn can_collapse_weld(
    verts: &[QemVertex],
    tris: &[QemTriangle],
    weld_id: &[usize],
    weld_groups: &[WeldGroup],
    matched: &MatchedWeldEdge,
    target_pos: Vec3,
    has_seams: bool,
) -> bool {
    let dst_w = matched.dst_w;
    let src_w = matched.src_w;

    for &(u, v) in &matched.pairs {
        if !can_collapse(verts, tris, u, v, target_pos) {
            return false;
        }
    }

    if !has_seams {
        return true;
    }

    let mut wn0: Vec<usize> = Vec::new();
    let mut w_shared_third: Vec<usize> = Vec::new();
    let mut w_shared_count = 0usize;

    for &u in &weld_groups[dst_w].members {
        for &ti in &verts[u].tris {
            if !tris[ti].alive {
                continue;
            }
            let wt = [
                weld_id[tris[ti].v[0]],
                weld_id[tris[ti].v[1]],
                weld_id[tris[ti].v[2]],
            ];
            if wt[0] == wt[1] || wt[1] == wt[2] || wt[2] == wt[0] {
                return false;
            }
            if wt.contains(&src_w) {
                w_shared_count += 1;
                for &w in &wt {
                    if w != dst_w && w != src_w {
                        w_shared_third.push(w);
                    }
                }
            } else {
                for &w in &wt {
                    if w != dst_w {
                        wn0.push(w);
                    }
                }
            }
        }
    }

    if w_shared_count == 0 || w_shared_count > 2 {
        return false;
    }

    let dst_boundary = verts[weld_groups[dst_w].members[0]].is_boundary;
    let src_boundary = verts[weld_groups[src_w].members[0]].is_boundary;
    if dst_boundary && src_boundary && w_shared_count != 1 {
        return false;
    }

    let mut wn1: Vec<usize> = Vec::new();
    for &v in &weld_groups[src_w].members {
        for &ti in &verts[v].tris {
            if !tris[ti].alive {
                continue;
            }
            let wt = [
                weld_id[tris[ti].v[0]],
                weld_id[tris[ti].v[1]],
                weld_id[tris[ti].v[2]],
            ];
            if !wt.contains(&dst_w) {
                for &w in &wt {
                    if w != src_w {
                        wn1.push(w);
                    }
                }
            }
        }
    }

    wn0.extend_from_slice(&w_shared_third);
    wn1.extend_from_slice(&w_shared_third);
    wn0.sort_unstable();
    wn0.dedup();
    wn1.sort_unstable();
    wn1.dedup();
    w_shared_third.sort_unstable();
    w_shared_third.dedup();

    let mut w_common_count = 0usize;
    for &nb in &wn0 {
        if wn1.binary_search(&nb).is_ok() {
            if w_shared_third.binary_search(&nb).is_err() {
                return false;
            }
            w_common_count += 1;
        }
    }
    if w_common_count != w_shared_third.len() {
        return false;
    }

    // Verify no surviving triangle becomes degenerate or duplicates another surviving
    // triangle in the welded mesh (e.g. collapsing a 4-triangle tetrahedron across a seam).
    let mut seen_tris: Vec<usize> = Vec::new();
    for &u in &weld_groups[dst_w].members {
        seen_tris.extend_from_slice(&verts[u].tris);
    }
    for &v in &weld_groups[src_w].members {
        seen_tris.extend_from_slice(&verts[v].tris);
    }
    seen_tris.sort_unstable();
    seen_tris.dedup();

    let mut w_surviving_keys: Vec<[usize; 3]> = Vec::with_capacity(seen_tris.len());
    for ti in seen_tris {
        if !tris[ti].alive {
            continue;
        }
        let wt = [
            weld_id[tris[ti].v[0]],
            weld_id[tris[ti].v[1]],
            weld_id[tris[ti].v[2]],
        ];
        if wt.contains(&dst_w) && wt.contains(&src_w) {
            continue;
        }
        let mut mapped = wt;
        for slot in &mut mapped {
            if *slot == src_w {
                *slot = dst_w;
            }
        }
        if mapped[0] == mapped[1] || mapped[1] == mapped[2] || mapped[2] == mapped[0] {
            return false;
        }
        mapped.sort_unstable();
        w_surviving_keys.push(mapped);
    }

    w_surviving_keys.sort_unstable();
    for pair in w_surviving_keys.windows(2) {
        if pair[0] == pair[1] {
            return false;
        }
    }

    true
}

/// Checks manifold link condition, non-degeneracy, and normal-flip preservation before collapsing
/// edge `(v0, v1)` to `target_pos`.
fn can_collapse(
    verts: &[QemVertex],
    tris: &[QemTriangle],
    v0: usize,
    v1: usize,
    target_pos: Vec3,
) -> bool {
    // Gather 1-ring neighbors of v0 and v1 and triangles shared by both.
    let mut n0: Vec<usize> = Vec::new();
    let mut shared_third: Vec<usize> = Vec::new();
    let mut shared_count = 0usize;

    for &ti in &verts[v0].tris {
        if !tris[ti].alive {
            continue;
        }
        let tri = tris[ti].v;
        if tri.contains(&v1) {
            shared_count += 1;
            for &v in &tri {
                if v != v0 && v != v1 {
                    shared_third.push(v);
                }
            }
        } else {
            for &v in &tri {
                if v != v0 {
                    n0.push(v);
                }
            }
        }
    }

    // Must be an actual mesh edge shared by 1 (boundary) or 2 (interior) triangles.
    if shared_count == 0 || shared_count > 2 {
        return false;
    }

    // Reject pinching an interior chord between two distinct boundary vertices.
    if verts[v0].is_boundary && verts[v1].is_boundary && shared_count != 1 {
        return false;
    }

    let mut n1: Vec<usize> = Vec::new();
    for &ti in &verts[v1].tris {
        if !tris[ti].alive {
            continue;
        }
        let tri = tris[ti].v;
        if !tri.contains(&v0) {
            for &v in &tri {
                if v != v1 {
                    n1.push(v);
                }
            }
        }
    }

    n0.extend_from_slice(&shared_third);
    n1.extend_from_slice(&shared_third);
    n0.sort_unstable();
    n0.dedup();
    n1.sort_unstable();
    n1.dedup();
    shared_third.sort_unstable();
    shared_third.dedup();

    // Link condition: common 1-ring vertices of v0 and v1 must equal exactly the
    // third vertices of the triangles incident to edge (v0, v1).
    let mut common_count = 0usize;
    for &nb in &n0 {
        if n1.binary_search(&nb).is_ok() {
            if shared_third.binary_search(&nb).is_err() {
                return false;
            }
            common_count += 1;
        }
    }
    if common_count != shared_third.len() {
        return false;
    }

    // Verify no surviving triangle flips its normal, becomes degenerate, or duplicates
    // another surviving triangle (e.g. collapsing a 4-triangle tetrahedron to a fin).
    let mut surviving_keys: Vec<[usize; 3]> =
        Vec::with_capacity(verts[v0].tris.len() + verts[v1].tris.len());

    for &ti in verts[v0].tris.iter().chain(verts[v1].tris.iter()) {
        if !tris[ti].alive {
            continue;
        }
        let tri = tris[ti].v;
        if tri.contains(&v0) && tri.contains(&v1) {
            continue;
        }

        let mut mapped = tri;
        for slot in &mut mapped {
            if *slot == v1 {
                *slot = v0;
            }
        }
        if mapped[0] == mapped[1] || mapped[1] == mapped[2] || mapped[2] == mapped[0] {
            return false;
        }

        let mut sorted_key = mapped;
        sorted_key.sort_unstable();
        surviving_keys.push(sorted_key);

        let pa = if tri[0] == v0 || tri[0] == v1 {
            target_pos
        } else {
            verts[tri[0]].pos
        };
        let pb = if tri[1] == v0 || tri[1] == v1 {
            target_pos
        } else {
            verts[tri[1]].pos
        };
        let pc = if tri[2] == v0 || tri[2] == v1 {
            target_pos
        } else {
            verts[tri[2]].pos
        };

        let new_cross = (pb - pa).cross(pc - pa);
        let new_len_sq = new_cross.length_squared();
        if !new_len_sq.is_finite() || new_len_sq < 1e-18 {
            return false;
        }

        let old_n = tris[ti].normal;
        if old_n.length_squared() > 0.5 {
            let new_n = new_cross / new_len_sq.sqrt();
            if old_n.dot(new_n) < 0.0 {
                return false;
            }
        }
    }

    surviving_keys.sort_unstable();
    for pair in surviving_keys.windows(2) {
        if pair[0] == pair[1] {
            return false;
        }
    }

    true
}

/// Compacts surviving vertices and triangles and recomputes area-weighted smooth normals.
fn compact_mesh(verts: &[QemVertex], tris: &[QemTriangle]) -> SimplifiedMesh {
    let mut remap = vec![u32::MAX; verts.len()];
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();

    // Mark referenced alive vertices so unreferenced vertices are dropped cleanly.
    for tri in tris {
        if !tri.alive {
            continue;
        }
        for &vi in &tri.v {
            remap[vi] = 0;
        }
    }

    for (old_idx, slot) in remap.iter_mut().enumerate() {
        if *slot == 0 && verts[old_idx].alive {
            let new_idx = positions.len() as u32;
            *slot = new_idx;
            let p = verts[old_idx].pos;
            let uv = verts[old_idx].uv;
            positions.push([canon_f32(p.x), canon_f32(p.y), canon_f32(p.z)]);
            uvs.push([canon_f32(uv[0]), canon_f32(uv[1])]);
        } else {
            *slot = u32::MAX;
        }
    }

    let mut normal_accum = vec![Vec3::ZERO; positions.len()];

    for tri in tris {
        if !tri.alive {
            continue;
        }
        let a = remap[tri.v[0]];
        let b = remap[tri.v[1]];
        let c = remap[tri.v[2]];
        if a == u32::MAX || b == u32::MAX || c == u32::MAX || a == b || b == c || c == a {
            continue;
        }
        indices.push(a);
        indices.push(b);
        indices.push(c);

        let pa = Vec3::from(positions[a as usize]);
        let pb = Vec3::from(positions[b as usize]);
        let pc = Vec3::from(positions[c as usize]);
        // Unnormalized cross product has magnitude `2 * triangle_area`.
        let weighted_n = (pb - pa).cross(pc - pa);
        normal_accum[a as usize] += weighted_n;
        normal_accum[b as usize] += weighted_n;
        normal_accum[c as usize] += weighted_n;
    }

    let normals: Vec<[f32; 3]> = normal_accum
        .into_iter()
        .map(|n| {
            let u = n.normalize_or(Vec3::Y);
            [canon_f32(u.x), canon_f32(u.y), canon_f32(u.z)]
        })
        .collect();

    SimplifiedMesh {
        positions,
        normals,
        uvs,
        indices,
    }
}

/// A single level of detail in a [`LodChain`].
#[derive(Clone, Debug, PartialEq)]
pub struct LodLevel {
    /// Simplified triangle mesh for this level of detail.
    pub mesh: SimplifiedMesh,
    /// Minimum projected screen-height fraction (`0.0..=1.0`) at which this level is chosen.
    pub screen_threshold: f32,
}

/// Multi-resolution LOD hierarchy with automatic screen-space level selection.
#[derive(Clone, Debug, PartialEq)]
pub struct LodChain {
    /// Ordered levels from finest (`levels[0]`) to coarsest (`levels[n - 1]`).
    pub levels: Vec<LodLevel>,
    /// Bounding sphere half-width (distance from bounding center to farthest vertex).
    pub bounding_extent: f32,
}

impl LodChain {
    /// Generates an ordered LOD chain (`LOD0..LODN`) with monotonically decreasing
    /// triangle counts and computed [`Self::bounding_extent`].
    pub fn generate(
        positions: &[[f32; 3]],
        uvs: &[[f32; 2]],
        indices: &[u32],
        ratios: &[f32],
    ) -> Self {
        let bounding_extent = compute_bounding_extent(positions);
        let mut sorted_ratios: Vec<f32> = if ratios.is_empty() {
            vec![1.0]
        } else {
            ratios.iter().copied().map(|r| r.clamp(0.0, 1.0)).collect()
        };
        sorted_ratios.sort_by(|a, b| b.total_cmp(a));

        let input_tris = indices.len() / 3;
        let level_count = sorted_ratios.len();
        let mut levels = Vec::with_capacity(level_count);
        let mut prev_tris: Option<usize> = None;
        let mut prev_thresh = 1.0_f32;

        for (idx, &ratio) in sorted_ratios.iter().enumerate() {
            let effective_ratio = if let Some(prev) = prev_tris {
                if input_tris > 0 && prev > 1 {
                    let max_allowed = ((prev - 1) as f32) / (input_tris as f32);
                    ratio.min(max_allowed)
                } else {
                    ratio
                }
            } else {
                ratio
            };

            let mesh = simplify_mesh(
                positions,
                uvs,
                indices,
                SimplifyOptions {
                    target_ratio: effective_ratio,
                    ..SimplifyOptions::default()
                },
            );
            prev_tris = Some(mesh.triangle_count());

            let screen_threshold = if idx + 1 == level_count {
                0.0
            } else {
                let candidate = (ratio * 0.5).clamp(0.01, 0.95);
                let clamped = if idx == 0 {
                    candidate
                } else {
                    candidate.min(prev_thresh * 0.5)
                };
                prev_thresh = clamped;
                clamped
            };

            levels.push(LodLevel {
                mesh,
                screen_threshold,
            });
        }

        Self {
            levels,
            bounding_extent,
        }
    }

    /// Triangulates a [`SculptMesh`] via [`SculptMesh::to_triangles`] and builds a [`LodChain`].
    pub fn from_sculpt_mesh(mesh: &SculptMesh, ratios: &[f32]) -> Self {
        let (positions, _normals, uvs, indices) = mesh.to_triangles();
        Self::generate(&positions, &uvs, &indices, ratios)
    }

    /// Selects the index into [`Self::levels`] for an object at `distance` viewed with
    /// vertical field of view `fov_y` (radians) and `viewport_height` (pixels).
    ///
    /// Projects [`Self::bounding_extent`] to a screen-height fraction and applies a
    /// relative `hysteresis` band (`threshold * (1.0 ± h)`, with `h` clamped to `0.0..=0.9`)
    /// around level thresholds when `current_lod` is `Some` to prevent LOD popping while
    /// ensuring distant objects always drop to the coarsest level.
    pub fn select_for_distance(
        &self,
        distance: f32,
        fov_y: f32,
        viewport_height: f32,
        current_lod: Option<usize>,
        hysteresis: f32,
    ) -> usize {
        if self.levels.is_empty() {
            return 0;
        }
        let last = self.levels.len() - 1;
        let half_tan = (fov_y * 0.5).tan().abs().max(1e-6);
        let safe_dist = distance.max(1e-6);
        let safe_vh = viewport_height.max(1.0);
        let projected_px = (self.bounding_extent / (safe_dist * half_tan)) * safe_vh;
        let screen_fraction = projected_px / safe_vh;

        let raw = self
            .levels
            .iter()
            .position(|lvl| screen_fraction >= lvl.screen_threshold)
            .unwrap_or(last);

        let Some(cur_raw) = current_lod else {
            return raw;
        };
        let cur = cur_raw.min(last);
        let h = if hysteresis.is_nan() {
            0.0
        } else {
            hysteresis.clamp(0.0, 0.9)
        };
        if raw == cur || h == 0.0 {
            return raw;
        }

        if raw < cur {
            // Moving closer (finer LOD): require exceeding the threshold by `*(1 + h)`.
            let enter_scale = 1.0 + h;
            for (i, lvl) in self.levels.iter().enumerate().take(cur) {
                if screen_fraction >= lvl.screen_threshold * enter_scale {
                    return i;
                }
            }
            cur
        } else {
            // Moving farther (coarser LOD): require dropping below current threshold by `*(1 - h)`.
            let exit_scale = 1.0 - h;
            if screen_fraction >= self.levels[cur].screen_threshold * exit_scale {
                return cur;
            }
            for (i, lvl) in self.levels.iter().enumerate().take(last).skip(cur + 1) {
                if screen_fraction >= lvl.screen_threshold * exit_scale {
                    return i;
                }
            }
            last
        }
    }
}

/// Up to four skeleton joint influences and normalized weights for a skinned vertex.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkinInfluence {
    /// Skeleton joint indices influencing this vertex.
    pub joints: [u16; 4],
    /// Normalized blend weights corresponding to [`Self::joints`].
    pub weights: [f32; 4],
}

impl Default for SkinInfluence {
    fn default() -> Self {
        Self {
            joints: [0; 4],
            weights: [1.0, 0.0, 0.0, 0.0],
        }
    }
}

impl SkinInfluence {
    /// Constructs a normalized [`SkinInfluence`], clamping negative and non-finite weights to `0.0`
    /// and renormalizing the remaining weights to sum to `1.0`.
    ///
    /// Falls back to `[1.0, 0.0, 0.0, 0.0]` when the clamped weight sum is zero.
    pub fn normalized(joints: [u16; 4], weights: [f32; 4]) -> Self {
        let mut clean = [0.0_f64; 4];
        let mut sum = 0.0_f64;
        for i in 0..4 {
            let w = weights[i];
            if w.is_finite() && w > 0.0 {
                clean[i] = w as f64;
                sum += clean[i];
            }
        }
        if sum <= 0.0 || !sum.is_finite() {
            return Self {
                joints,
                weights: [1.0, 0.0, 0.0, 0.0],
            };
        }
        let inv_sum = 1.0 / sum;
        Self {
            joints,
            weights: [
                canon_f32((clean[0] * inv_sum) as f32),
                canon_f32((clean[1] * inv_sum) as f32),
                canon_f32((clean[2] * inv_sum) as f32),
                canon_f32((clean[3] * inv_sum) as f32),
            ],
        }
    }

    /// Blends two vertex skinning influences at interpolation factor `t` (`0.0` = `a`, `1.0` = `b`).
    ///
    /// Merges up to 8 unique `(joint, weighted_share)` entries from `a` (scaled by `1 - t`) and
    /// `b` (scaled by `t`), retains the top 4 strongest influences sorted descending, and
    /// renormalizes so the returned weights sum to `1.0`.
    pub fn blend(a: Self, b: Self, t: f32) -> Self {
        let t_clamped = if t.is_nan() { 0.5 } else { t.clamp(0.0, 1.0) };
        let wa = (1.0 - t_clamped) as f64;
        let wb = t_clamped as f64;

        let na = Self::normalized(a.joints, a.weights);
        let nb = Self::normalized(b.joints, b.weights);

        let mut entries = [(0u16, 0.0_f64); 8];
        let mut len = 0usize;

        let mut add_entry = |joint: u16, weight: f64| {
            if weight <= 0.0 || !weight.is_finite() {
                return;
            }
            for entry in &mut entries[..len] {
                if entry.0 == joint {
                    entry.1 += weight;
                    return;
                }
            }
            if len < entries.len() {
                entries[len] = (joint, weight);
                len += 1;
            }
        };

        for i in 0..4 {
            add_entry(na.joints[i], (na.weights[i] as f64) * wa);
        }
        for i in 0..4 {
            add_entry(nb.joints[i], (nb.weights[i] as f64) * wb);
        }

        if len == 0 {
            return Self {
                joints: [na.joints[0], 0, 0, 0],
                weights: [1.0, 0.0, 0.0, 0.0],
            };
        }

        entries[..len].sort_by(|x, y| y.1.total_cmp(&x.1).then_with(|| x.0.cmp(&y.0)));

        let keep = len.min(4);
        let mut top_joints = [0u16; 4];
        let mut top_weights_f64 = [0.0_f64; 4];
        let mut sum = 0.0_f64;
        for i in 0..keep {
            top_joints[i] = entries[i].0;
            top_weights_f64[i] = entries[i].1;
            sum += entries[i].1;
        }

        if sum <= 0.0 || !sum.is_finite() {
            return Self {
                joints: [top_joints[0], 0, 0, 0],
                weights: [1.0, 0.0, 0.0, 0.0],
            };
        }

        let inv_sum = 1.0 / sum;
        Self {
            joints: top_joints,
            weights: [
                canon_f32((top_weights_f64[0] * inv_sum) as f32),
                canon_f32((top_weights_f64[1] * inv_sum) as f32),
                canon_f32((top_weights_f64[2] * inv_sum) as f32),
                canon_f32((top_weights_f64[3] * inv_sum) as f32),
            ],
        }
    }
}

/// Per-vertex morph target displacement deltas parallel to a mesh's vertex list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MorphTargetDelta {
    /// Human-readable morph target name (e.g. `"Smile"`, `"CorrectiveElbow"`).
    pub name: String,
    /// Per-vertex position displacement vectors parallel to mesh vertices.
    pub position_deltas: Vec<Vec3>,
    /// Per-vertex normal displacement vectors parallel to mesh vertices.
    pub normal_deltas: Vec<Vec3>,
}

impl MorphTargetDelta {
    /// Creates a zero-initialized morph target for `vertex_count` vertices.
    pub fn new(name: impl Into<String>, vertex_count: usize) -> Self {
        Self {
            name: name.into(),
            position_deltas: vec![Vec3::ZERO; vertex_count],
            normal_deltas: vec![Vec3::ZERO; vertex_count],
        }
    }

    /// Number of vertices represented by this morph target's position deltas.
    pub fn vertex_count(&self) -> usize {
        self.position_deltas.len()
    }
}

/// Input mesh payload for skin-, morph-, UV-seam-, and multi-material-aware QEM simplification.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkinnedMeshInput {
    /// Vertex 3D positions.
    pub positions: Vec<Vec3>,
    /// Optional per-vertex normals (empty or parallel to [`Self::positions`]).
    pub normals: Vec<Vec3>,
    /// Per-vertex texture coordinates.
    pub uvs: Vec<[f32; 2]>,
    /// Triangle vertex indices (three consecutive indices per triangle).
    pub indices: Vec<u32>,
    /// Per-vertex skinning influences (empty for rigid multi-material meshes, or parallel to [`Self::positions`]).
    pub skin: Vec<SkinInfluence>,
    /// Per-triangle material slot IDs (empty treats every triangle as slot `0`, or length `indices.len() / 3`).
    pub triangle_materials: Vec<u32>,
    /// Zero or more morph target displacement shapes.
    pub morph_targets: Vec<MorphTargetDelta>,
}

/// Parameters controlling skin-, morph-, UV-seam-, and material-aware QEM simplification.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkinnedSimplifyOptions {
    /// Base Garland–Heckbert QEM options (`target_ratio`, `max_error`, `boundary_weight`).
    pub base: SimplifyOptions,
    /// Prevents collapsing across material boundaries and locks material borders against bleeding.
    pub preserve_material_boundaries: bool,
    /// Adds orthogonal seam-plane quadrics and discontinuity penalties across UV seams.
    pub preserve_uv_seams: bool,
    /// Penalty multiplier for collapsing across sharp skin-weight transitions (e.g. joint hinges).
    pub skin_weight_penalty: f64,
    /// Penalty multiplier proportional to morph-target delta divergence across an edge.
    pub morph_preservation_weight: f64,
}

impl Default for SkinnedSimplifyOptions {
    fn default() -> Self {
        Self {
            base: SimplifyOptions::default(),
            preserve_material_boundaries: true,
            preserve_uv_seams: true,
            skin_weight_penalty: 2.5,
            morph_preservation_weight: 1.5,
        }
    }
}

/// Contiguous triangle index range belonging to a single material slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaterialPrimitiveRange {
    /// Material slot identifier for this contiguous triangle batch.
    pub material_slot: u32,
    /// Starting offset into [`SkinnedSimplifiedMesh::indices`].
    pub first_index: u32,
    /// Number of triangle indices belonging to this slot (always a multiple of 3).
    pub index_count: u32,
}

/// Compact simplified mesh preserving normalized skin weights, morph targets, and contiguous material batches.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkinnedSimplifiedMesh {
    /// Simplified vertex 3D positions.
    pub positions: Vec<Vec3>,
    /// Re-normalized interpolated vertex normals.
    pub normals: Vec<Vec3>,
    /// Interpolated texture coordinates per vertex.
    pub uvs: Vec<[f32; 2]>,
    /// Triangle indices grouped contiguously by material slot.
    pub indices: Vec<u32>,
    /// Normalized per-vertex skinning influences (empty when input had no skinning).
    pub skin: Vec<SkinInfluence>,
    /// Per-triangle material slot IDs parallel to `indices.len() / 3`.
    pub triangle_materials: Vec<u32>,
    /// Contiguous index ranges per material slot for primitive batching.
    pub material_ranges: Vec<MaterialPrimitiveRange>,
    /// Simplified morph target displacement deltas parallel to [`Self::positions`].
    pub morph_targets: Vec<MorphTargetDelta>,
    /// Maximum edge-collapse error incurred during simplification.
    pub error: f64,
}

impl SkinnedSimplifiedMesh {
    /// Number of triangles in this mesh.
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Number of vertices in this mesh.
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }
}

/// Sidecar skinned, morph, and material attributes synchronized with [`QemVertex`] / [`QemTriangle`].
struct SkinnedQemState {
    normals: Vec<Vec3>,
    skin: Vec<SkinInfluence>,
    tri_materials: Vec<u32>,
    morph_pos_deltas: Vec<Vec<Vec3>>,
    morph_norm_deltas: Vec<Vec<Vec3>>,
    mat_tri_counts: HashMap<u32, usize>,
    options: SkinnedSimplifyOptions,
}

/// Simplifies a skinned, morph-targeted, and/or multi-material mesh using the Garland–Heckbert
/// QEM [`Quadric`] simplifier while preserving skin weights, morph target displacements, UV
/// seams, and material boundaries.
///
/// Output triangles are grouped contiguously by `material_slot` with exact
/// [`MaterialPrimitiveRange`] spans suitable for batched rendering.
pub fn simplify_skinned_mesh(
    input: &SkinnedMeshInput,
    options: &SkinnedSimplifyOptions,
) -> SkinnedSimplifiedMesh {
    let empty_result = || SkinnedSimplifiedMesh {
        morph_targets: input
            .morph_targets
            .iter()
            .map(|mt| MorphTargetDelta {
                name: mt.name.clone(),
                position_deltas: Vec::new(),
                normal_deltas: Vec::new(),
            })
            .collect(),
        ..SkinnedSimplifiedMesh::default()
    };

    let vert_count = input.positions.len();
    if vert_count == 0 || input.indices.len() < 3 {
        return empty_result();
    }

    let mut verts: Vec<QemVertex> = (0..vert_count)
        .map(|i| QemVertex {
            pos: input.positions[i],
            uv: input.uvs.get(i).copied().unwrap_or([0.0, 0.0]),
            quadric: Quadric::zero(),
            alive: true,
            is_boundary: false,
            tris: Vec::new(),
        })
        .collect();

    let mut tris: Vec<QemTriangle> = Vec::with_capacity(input.indices.len() / 3);
    let mut tri_materials: Vec<u32> = Vec::with_capacity(input.indices.len() / 3);
    let mut mat_tri_counts: HashMap<u32, usize> = HashMap::new();
    let mut edge_tris: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    let mut fallback_normal_accum = vec![Vec3::ZERO; vert_count];

    for (raw_ti, &[c0, c1, c2]) in input.indices.as_chunks::<3>().0.iter().enumerate() {
        let i0 = c0 as usize;
        let i1 = c1 as usize;
        let i2 = c2 as usize;
        if i0 >= vert_count || i1 >= vert_count || i2 >= vert_count {
            continue;
        }
        if i0 == i1 || i1 == i2 || i2 == i0 {
            continue;
        }

        let p0 = DVec3::new(
            verts[i0].pos.x as f64,
            verts[i0].pos.y as f64,
            verts[i0].pos.z as f64,
        );
        let p1 = DVec3::new(
            verts[i1].pos.x as f64,
            verts[i1].pos.y as f64,
            verts[i1].pos.z as f64,
        );
        let p2 = DVec3::new(
            verts[i2].pos.x as f64,
            verts[i2].pos.y as f64,
            verts[i2].pos.z as f64,
        );

        let cross = (p1 - p0).cross(p2 - p0);
        let len = cross.length();
        let unit_n = if len > 1e-12 {
            let n = cross / len;
            let d = -n.dot(p0);
            let q = Quadric::from_plane(n.x, n.y, n.z, d);
            verts[i0].quadric += q;
            verts[i1].quadric += q;
            verts[i2].quadric += q;
            let weighted = Vec3::new(cross.x as f32, cross.y as f32, cross.z as f32);
            fallback_normal_accum[i0] += weighted;
            fallback_normal_accum[i1] += weighted;
            fallback_normal_accum[i2] += weighted;
            Vec3::new(n.x as f32, n.y as f32, n.z as f32)
        } else {
            Vec3::ZERO
        };

        let mat_slot = input.triangle_materials.get(raw_ti).copied().unwrap_or(0);
        let ti = tris.len();
        tris.push(QemTriangle {
            v: [i0, i1, i2],
            normal: unit_n,
            alive: true,
        });
        tri_materials.push(mat_slot);
        *mat_tri_counts.entry(mat_slot).or_insert(0) += 1;

        verts[i0].tris.push(ti);
        verts[i1].tris.push(ti);
        verts[i2].tris.push(ti);

        for (a, b) in [(i0, i1), (i1, i2), (i2, i0)] {
            edge_tris.entry(edge_key(a, b)).or_default().push(ti);
        }
    }

    let initial_tris = tris.len();
    if initial_tris == 0 {
        return empty_result();
    }

    for v in &mut verts {
        if v.tris.is_empty() {
            v.alive = false;
        }
    }

    let normals: Vec<Vec3> = (0..vert_count)
        .map(|i| {
            input
                .normals
                .get(i)
                .copied()
                .filter(|n| n.is_finite() && n.length_squared() > 1e-12)
                .map(Vec3::normalize)
                .unwrap_or_else(|| fallback_normal_accum[i].normalize_or(Vec3::Y))
        })
        .collect();

    let has_skin = !input.skin.is_empty();
    let skin: Vec<SkinInfluence> = if has_skin {
        (0..vert_count)
            .map(|i| {
                let raw = input.skin.get(i).copied().unwrap_or_default();
                SkinInfluence::normalized(raw.joints, raw.weights)
            })
            .collect()
    } else {
        Vec::new()
    };

    let morph_pos_deltas: Vec<Vec<Vec3>> = input
        .morph_targets
        .iter()
        .map(|mt| {
            (0..vert_count)
                .map(|i| {
                    let d = mt.position_deltas.get(i).copied().unwrap_or(Vec3::ZERO);
                    if d.is_finite() {
                        d
                    } else {
                        Vec3::ZERO
                    }
                })
                .collect()
        })
        .collect();
    let morph_norm_deltas: Vec<Vec<Vec3>> = input
        .morph_targets
        .iter()
        .map(|mt| {
            (0..vert_count)
                .map(|i| {
                    let d = mt.normal_deltas.get(i).copied().unwrap_or(Vec3::ZERO);
                    if d.is_finite() {
                        d
                    } else {
                        Vec3::ZERO
                    }
                })
                .collect()
        })
        .collect();

    let pos_arrays: Vec<[f32; 3]> = input.positions.iter().map(|p| [p.x, p.y, p.z]).collect();
    let (weld_id, mut weld_groups) = build_weld_groups(&pos_arrays);
    for group in &mut weld_groups {
        group.members.retain(|&vi| verts[vi].alive);
        group.alive = !group.members.is_empty();
    }
    let has_seams = weld_groups.iter().any(|g| g.members.len() > 1);

    let mut welded_edge_tris: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for (ti, tri) in tris.iter().enumerate() {
        let [i0, i1, i2] = tri.v;
        for (a, b) in [(i0, i1), (i1, i2), (i2, i0)] {
            let wa = weld_id[a];
            let wb = weld_id[b];
            if wa != wb {
                welded_edge_tris
                    .entry(edge_key(wa, wb))
                    .or_default()
                    .push(ti);
            }
        }
    }

    let boundary_weight = options.base.boundary_weight.max(0.0);
    let mat_seam_weight = boundary_weight.max(100.0);
    let uv_seam_weight = boundary_weight.max(25.0);

    // Add orthogonal plane quadrics for geometric open borders, UV seams, and material boundaries.
    for (&(u, v), incident) in &edge_tris {
        let wu = weld_id[u];
        let wv = weld_id[v];
        let welded_incident = if wu != wv {
            welded_edge_tris.get(&edge_key(wu, wv))
        } else {
            None
        };
        let welded_count = welded_incident.map_or(2, Vec::len);

        if incident.len() == 1 && welded_count == 1 {
            for &vu in &weld_groups[wu].members {
                verts[vu].is_boundary = true;
            }
            for &vv in &weld_groups[wv].members {
                verts[vv].is_boundary = true;
            }
            if boundary_weight > 0.0 {
                add_orthogonal_edge_quadric(
                    &mut verts,
                    u,
                    v,
                    tris[incident[0]].normal,
                    boundary_weight,
                );
            }
            continue;
        }

        if options.preserve_material_boundaries {
            let is_mat_boundary = welded_incident.is_some_and(|w_tris| {
                w_tris.first().is_some_and(|&first| {
                    w_tris
                        .iter()
                        .any(|&t| tri_materials[t] != tri_materials[first])
                })
            });
            if is_mat_boundary {
                for &ti in incident {
                    add_orthogonal_edge_quadric(&mut verts, u, v, tris[ti].normal, mat_seam_weight);
                }
            }
        }

        if options.preserve_uv_seams && incident.len() == 1 && welded_count >= 2 {
            let uv_split = weld_group_has_uv_split(&verts, &weld_groups[wu])
                || weld_group_has_uv_split(&verts, &weld_groups[wv]);
            if uv_split {
                add_orthogonal_edge_quadric(
                    &mut verts,
                    u,
                    v,
                    tris[incident[0]].normal,
                    uv_seam_weight,
                );
            }
        }
    }

    let mut state = SkinnedQemState {
        normals,
        skin,
        tri_materials,
        morph_pos_deltas,
        morph_norm_deltas,
        mat_tri_counts,
        options: *options,
    };

    let ratio = if options.base.target_ratio.is_nan() {
        1.0
    } else {
        options.base.target_ratio.clamp(0.0, 1.0)
    };
    let target_tris = if ratio >= 1.0 {
        initial_tris
    } else {
        ((initial_tris as f32) * ratio).round().max(1.0) as usize
    };
    let max_error = options.base.max_error;

    let mut alive_tris = initial_tris;
    let mut max_collapse_error = 0.0_f64;

    if alive_tris > target_tris && max_error >= 0.0 {
        let mut heap = BinaryHeap::with_capacity(welded_edge_tris.len());
        for &(wa, wb) in welded_edge_tris.keys() {
            if let Some(cand) = evaluate_skinned_weld_collapse(
                &verts,
                &tris,
                &weld_id,
                &weld_groups,
                &state,
                wa,
                wb,
            ) {
                heap.push(cand);
            }
        }

        let mut neighbors_buf: Vec<usize> = Vec::new();
        while alive_tris > target_tris {
            let Some(cand) = heap.pop() else {
                break;
            };
            if cand.cost > max_error {
                break;
            }
            let dst_w = cand.dst_w;
            let src_w = cand.src_w;
            if !weld_groups[dst_w].alive
                || !weld_groups[src_w].alive
                || weld_groups[dst_w].version != cand.dst_version
                || weld_groups[src_w].version != cand.src_version
            {
                continue;
            }
            let Some(matched) = match_skinned_weld_edge(
                &verts,
                &tris,
                &weld_id,
                &weld_groups,
                &state,
                dst_w,
                src_w,
            ) else {
                continue;
            };
            if matched.dst_w != dst_w || matched.src_w != src_w {
                continue;
            }
            if !can_collapse_weld(
                &verts,
                &tris,
                &weld_id,
                &weld_groups,
                &matched,
                cand.target_pos,
                has_seams,
            ) {
                continue;
            }
            if state.options.preserve_material_boundaries
                && would_empty_any_material_slot(&verts, &tris, &matched, &state)
            {
                continue;
            }

            max_collapse_error = max_collapse_error.max(cand.cost);

            let src_boundary = weld_groups[src_w]
                .members
                .iter()
                .any(|&v| verts[v].is_boundary);

            for &(u, v) in &matched.pairs {
                let q_combined = verts[u].quadric.add(verts[v].quadric);
                let uv0 = verts[u].uv;
                let uv1 = verts[v].uv;
                let t = cand.target_t;
                let target_uv = [
                    uv0[0] + (uv1[0] - uv0[0]) * t,
                    uv0[1] + (uv1[1] - uv0[1]) * t,
                ];

                let n0 = state.normals[u];
                let n1 = state.normals[v];
                let n_blend = n0.lerp(n1, t);
                state.normals[u] = if n_blend.length_squared() > 1e-12 {
                    n_blend.normalize()
                } else {
                    n0.normalize_or(Vec3::Y)
                };

                if !state.skin.is_empty() {
                    state.skin[u] = SkinInfluence::blend(state.skin[u], state.skin[v], t);
                }

                for m in 0..state.morph_pos_deltas.len() {
                    let dp = state.morph_pos_deltas[m][u].lerp(state.morph_pos_deltas[m][v], t);
                    let dn = state.morph_norm_deltas[m][u].lerp(state.morph_norm_deltas[m][v], t);
                    state.morph_pos_deltas[m][u] = dp;
                    state.morph_norm_deltas[m][u] = dn;
                }

                let v_tris = std::mem::take(&mut verts[v].tris);

                verts[u].pos = cand.target_pos;
                verts[u].uv = target_uv;
                verts[u].quadric = q_combined;
                verts[v].alive = false;

                for ti in v_tris {
                    if !tris[ti].alive {
                        continue;
                    }
                    if tris[ti].v.contains(&u) {
                        tris[ti].alive = false;
                        alive_tris -= 1;
                        let mat = state.tri_materials[ti];
                        if let Some(count) = state.mat_tri_counts.get_mut(&mat) {
                            *count = count.saturating_sub(1);
                        }
                    } else {
                        for slot in &mut tris[ti].v {
                            if *slot == v {
                                *slot = u;
                            }
                        }
                        verts[u].tris.push(ti);
                    }
                }

                verts[u].tris.retain(|&ti| tris[ti].alive);
                verts[u].tris.sort_unstable();
                verts[u].tris.dedup();
            }

            if src_boundary {
                for &u in &weld_groups[dst_w].members {
                    verts[u].is_boundary = true;
                }
            }
            weld_groups[dst_w].version = weld_groups[dst_w].version.wrapping_add(1);
            weld_groups[src_w].members.clear();
            weld_groups[src_w].alive = false;
            weld_groups[src_w].version = weld_groups[src_w].version.wrapping_add(1);

            neighbors_buf.clear();
            for &u in &weld_groups[dst_w].members {
                for &ti in &verts[u].tris {
                    if !tris[ti].alive {
                        continue;
                    }
                    let [a, b, c] = tris[ti].v;
                    let pa = verts[a].pos;
                    let pb = verts[b].pos;
                    let pc = verts[c].pos;
                    tris[ti].normal = (pb - pa).cross(pc - pa).normalize_or_zero();
                    for &nv in &[a, b, c] {
                        let nw = weld_id[nv];
                        if nw != dst_w && weld_groups[nw].alive {
                            neighbors_buf.push(nw);
                        }
                    }
                }
            }
            neighbors_buf.sort_unstable();
            neighbors_buf.dedup();

            for &nb_w in &neighbors_buf {
                let (wa, wb) = edge_key(dst_w, nb_w);
                if let Some(next_cand) = evaluate_skinned_weld_collapse(
                    &verts,
                    &tris,
                    &weld_id,
                    &weld_groups,
                    &state,
                    wa,
                    wb,
                ) {
                    heap.push(next_cand);
                }
            }
        }
    }

    compact_skinned_mesh(
        &verts,
        &tris,
        &state,
        &input.morph_targets,
        max_collapse_error,
    )
}

/// A single level of detail in a [`SkinnedLodChain`].
#[derive(Clone, Debug, PartialEq)]
pub struct SkinnedLodLevel {
    /// Simplified skinned/multi-material mesh for this LOD level.
    pub mesh: SkinnedSimplifiedMesh,
    /// Maximum camera distance at which this LOD level is selected.
    pub max_distance: f32,
    /// Target triangle retention ratio (`0.0..=1.0`) for this level.
    pub ratio: f32,
}

/// Multi-resolution skinned & multi-material LOD hierarchy with distance-based level selection.
#[derive(Clone, Debug, PartialEq)]
pub struct SkinnedLodChain {
    levels: Vec<SkinnedLodLevel>,
}

impl SkinnedLodChain {
    /// Generates an ordered [`SkinnedLodChain`] (`LOD0..LODN`) from finest to coarsest,
    /// preserving skinning, morph targets, UV seams, and material boundaries across all levels.
    pub fn generate(
        input: &SkinnedMeshInput,
        ratios: &[f32],
        distances: &[f32],
        options: &SkinnedSimplifyOptions,
    ) -> Self {
        let mut specs: Vec<(f32, f32)> = if ratios.is_empty() {
            let dist = distances.first().copied().unwrap_or(f32::INFINITY);
            vec![(1.0, sanitize_lod_distance(dist, f32::INFINITY))]
        } else {
            let count = ratios.len();
            let mut prev_dist = 0.0_f32;
            ratios
                .iter()
                .enumerate()
                .map(|(i, &raw_ratio)| {
                    let ratio = if raw_ratio.is_nan() {
                        1.0
                    } else {
                        raw_ratio.clamp(0.0, 1.0)
                    };
                    let fallback = if i + 1 == count {
                        f32::INFINITY
                    } else {
                        (prev_dist + 10.0).max(10.0 * (i + 1) as f32)
                    };
                    let dist = distances
                        .get(i)
                        .copied()
                        .map(|d| sanitize_lod_distance(d, fallback))
                        .unwrap_or(fallback);
                    if dist.is_finite() {
                        prev_dist = dist;
                    }
                    (ratio, dist)
                })
                .collect()
        };

        // Order from finest ratio (LOD0) to coarsest ratio (LODN).
        specs.sort_by(|a, b| b.0.total_cmp(&a.0));

        let input_tris = input.indices.len() / 3;
        let mut levels = Vec::with_capacity(specs.len());
        let mut prev_tris: Option<usize> = None;

        for (ratio, max_distance) in specs {
            let effective_ratio = if let Some(prev) = prev_tris {
                if input_tris > 0 && prev > 1 {
                    let max_allowed = ((prev - 1) as f32) / (input_tris as f32);
                    ratio.min(max_allowed)
                } else {
                    ratio
                }
            } else {
                ratio
            };

            let mut level_opts = *options;
            level_opts.base.target_ratio = effective_ratio;

            let mesh = simplify_skinned_mesh(input, &level_opts);
            prev_tris = Some(mesh.triangle_count());

            levels.push(SkinnedLodLevel {
                mesh,
                max_distance,
                ratio,
            });
        }

        Self { levels }
    }

    /// Returns all LOD levels ordered from finest (`levels()[0]`) to coarsest.
    pub fn levels(&self) -> &[SkinnedLodLevel] {
        &self.levels
    }

    /// Selects the index of the appropriate LOD level for view `distance`.
    pub fn select_index(&self, distance: f32) -> usize {
        if self.levels.is_empty() || distance.is_nan() {
            return 0;
        }
        let d = distance.max(0.0);
        self.levels
            .iter()
            .position(|lvl| d <= lvl.max_distance)
            .unwrap_or(self.levels.len() - 1)
    }

    /// Selects the simplified mesh appropriate for view `distance`.
    pub fn select(&self, distance: f32) -> &SkinnedSimplifiedMesh {
        let idx = self.select_index(distance);
        &self.levels[idx].mesh
    }
}

fn sanitize_lod_distance(distance: f32, fallback: f32) -> f32 {
    if distance.is_nan() {
        fallback
    } else if distance < 0.0 {
        0.0
    } else {
        distance
    }
}

/// Returns `true` if coincident vertices in `group` carry distinct UV coordinates.
fn weld_group_has_uv_split(verts: &[QemVertex], group: &WeldGroup) -> bool {
    let Some(&first) = group.members.first() else {
        return false;
    };
    let uv0 = verts[first].uv;
    group.members[1..].iter().any(|&vi| {
        let du = verts[vi].uv[0] - uv0[0];
        let dv = verts[vi].uv[1] - uv0[1];
        du * du + dv * dv > 1e-8
    })
}

/// Collects sorted unique material slot IDs of all alive triangles incident to vertex `v`.
fn vertex_material_slots(
    vert: &QemVertex,
    tris: &[QemTriangle],
    tri_materials: &[u32],
) -> Vec<u32> {
    let mut mats = Vec::new();
    for &ti in &vert.tris {
        if tris[ti].alive {
            mats.push(tri_materials[ti]);
        }
    }
    mats.sort_unstable();
    mats.dedup();
    mats
}

/// Collects sorted unique material slot IDs of all alive triangles incident to a weld group.
fn weld_material_slots(
    verts: &[QemVertex],
    tris: &[QemTriangle],
    group: &WeldGroup,
    tri_materials: &[u32],
) -> Vec<u32> {
    let mut mats = Vec::new();
    for &vi in &group.members {
        if !verts[vi].alive {
            continue;
        }
        for &ti in &verts[vi].tris {
            if tris[ti].alive {
                mats.push(tri_materials[ti]);
            }
        }
    }
    mats.sort_unstable();
    mats.dedup();
    mats
}

/// Collects sorted unique material slot IDs of alive triangles shared by welded edge `(dst_group, src_w)`.
fn weld_edge_material_slots(
    verts: &[QemVertex],
    tris: &[QemTriangle],
    weld_id: &[usize],
    dst_group: &WeldGroup,
    src_w: usize,
    tri_materials: &[u32],
) -> Vec<u32> {
    let mut mats = Vec::new();
    for &u in &dst_group.members {
        if !verts[u].alive {
            continue;
        }
        for &ti in &verts[u].tris {
            if !tris[ti].alive {
                continue;
            }
            if tris[ti].v.iter().any(|&vi| weld_id[vi] == src_w) {
                mats.push(tri_materials[ti]);
            }
        }
    }
    mats.sort_unstable();
    mats.dedup();
    mats
}

/// Returns `true` if sorted slice `sub` is a subset of sorted slice `sup`.
fn is_sorted_subset(sub: &[u32], sup: &[u32]) -> bool {
    sub.iter().all(|m| sup.binary_search(m).is_ok())
}

/// Matches a welded edge for skinned/multi-material collapse, enforcing material-boundary
/// locking and directional constraints when `preserve_material_boundaries` is enabled.
fn match_skinned_weld_edge(
    verts: &[QemVertex],
    tris: &[QemTriangle],
    weld_id: &[usize],
    weld_groups: &[WeldGroup],
    state: &SkinnedQemState,
    w0: usize,
    w1: usize,
) -> Option<MatchedWeldEdge> {
    let mut matched = match_weld_edge(verts, tris, weld_id, weld_groups, w0, w1)?;
    if !state.options.preserve_material_boundaries {
        return Some(matched);
    }

    let dst_mats = weld_material_slots(
        verts,
        tris,
        &weld_groups[matched.dst_w],
        &state.tri_materials,
    );
    let src_mats = weld_material_slots(
        verts,
        tris,
        &weld_groups[matched.src_w],
        &state.tri_materials,
    );
    if dst_mats.is_empty() || src_mats.is_empty() {
        return None;
    }

    if dst_mats == src_mats {
        if dst_mats.len() >= 3 {
            return None;
        }
        if dst_mats.len() == 2 {
            let edge_mats = weld_edge_material_slots(
                verts,
                tris,
                weld_id,
                &weld_groups[matched.dst_w],
                matched.src_w,
                &state.tri_materials,
            );
            if edge_mats != dst_mats {
                return None;
            }
        }
    } else if is_sorted_subset(&src_mats, &dst_mats) {
        let src_boundary = weld_groups[matched.src_w]
            .members
            .iter()
            .any(|&v| verts[v].is_boundary);
        let dst_boundary = weld_groups[matched.dst_w]
            .members
            .iter()
            .any(|&v| verts[v].is_boundary);
        if src_boundary && !dst_boundary {
            return None;
        }
        matched.locked_pos = Some(verts[weld_groups[matched.dst_w].members[0]].pos);
    } else if is_sorted_subset(&dst_mats, &src_mats) {
        if matched.locked_pos.is_some() {
            return None;
        }
        let src_boundary = weld_groups[matched.dst_w]
            .members
            .iter()
            .any(|&v| verts[v].is_boundary);
        let dst_boundary = weld_groups[matched.src_w]
            .members
            .iter()
            .any(|&v| verts[v].is_boundary);
        if src_boundary && !dst_boundary {
            return None;
        }
        std::mem::swap(&mut matched.dst_w, &mut matched.src_w);
        for pair in &mut matched.pairs {
            std::mem::swap(&mut pair.0, &mut pair.1);
        }
        matched.locked_pos = Some(verts[weld_groups[matched.dst_w].members[0]].pos);
    } else {
        return None;
    }

    // Ensure no individual vertex pair merges a vertex into a destination lacking its material slot.
    for &(u, v) in &matched.pairs {
        let u_mats = vertex_material_slots(&verts[u], tris, &state.tri_materials);
        let v_mats = vertex_material_slots(&verts[v], tris, &state.tri_materials);
        if !is_sorted_subset(&v_mats, &u_mats) {
            return None;
        }
    }

    Some(matched)
}

/// Returns `true` if collapsing `matched` would remove the final surviving triangle of any material slot.
fn would_empty_any_material_slot(
    verts: &[QemVertex],
    tris: &[QemTriangle],
    matched: &MatchedWeldEdge,
    state: &SkinnedQemState,
) -> bool {
    let mut killed_tris: Vec<usize> = Vec::new();
    for &(u, v) in &matched.pairs {
        for &ti in &verts[v].tris {
            if tris[ti].alive && tris[ti].v.contains(&u) {
                killed_tris.push(ti);
            }
        }
    }
    killed_tris.sort_unstable();
    killed_tris.dedup();

    let mut killed_by_mat: Vec<(u32, usize)> = Vec::new();
    for ti in killed_tris {
        let mat = state.tri_materials[ti];
        if let Some(entry) = killed_by_mat.iter_mut().find(|(m, _)| *m == mat) {
            entry.1 += 1;
        } else {
            killed_by_mat.push((mat, 1));
        }
    }

    for (mat, killed) in killed_by_mat {
        let alive = state.mat_tri_counts.get(&mat).copied().unwrap_or(0);
        if alive <= killed {
            return true;
        }
    }
    false
}

/// Computes the order-independent squared L2 distance between two [`SkinInfluence`] weight vectors.
fn skin_influence_distance_sq(a: SkinInfluence, b: SkinInfluence) -> f64 {
    let mut entries = [(0u16, 0.0_f64); 8];
    let mut len = 0usize;

    let mut accum = |joint: u16, delta: f64| {
        if delta == 0.0 || !delta.is_finite() {
            return;
        }
        for entry in &mut entries[..len] {
            if entry.0 == joint {
                entry.1 += delta;
                return;
            }
        }
        if len < entries.len() {
            entries[len] = (joint, delta);
            len += 1;
        }
    };

    for i in 0..4 {
        accum(a.joints[i], a.weights[i] as f64);
    }
    for i in 0..4 {
        accum(b.joints[i], -(b.weights[i] as f64));
    }

    entries[..len].iter().map(|&(_, d)| d * d).sum()
}

/// Evaluates optimal shared placement and attribute-weighted QEM collapse cost for welded edge `(w0, w1)`.
fn evaluate_skinned_weld_collapse(
    verts: &[QemVertex],
    tris: &[QemTriangle],
    weld_id: &[usize],
    weld_groups: &[WeldGroup],
    state: &SkinnedQemState,
    w0: usize,
    w1: usize,
) -> Option<CollapseCandidate> {
    let matched = match_skinned_weld_edge(verts, tris, weld_id, weld_groups, state, w0, w1)?;
    let dst_w = matched.dst_w;
    let src_w = matched.src_w;

    let mut q = Quadric::zero();
    for &u in &weld_groups[dst_w].members {
        q += verts[u].quadric;
    }
    for &v in &weld_groups[src_w].members {
        q += verts[v].quadric;
    }

    let p0 = verts[weld_groups[dst_w].members[0]].pos;
    let p1 = verts[weld_groups[src_w].members[0]].pos;
    let dst_boundary = verts[weld_groups[dst_w].members[0]].is_boundary;
    let src_boundary = verts[weld_groups[src_w].members[0]].is_boundary;

    let (best_pos, best_t, geom_cost) =
        solve_weld_placement(&q, p0, p1, dst_boundary, src_boundary, matched.locked_pos);

    if !geom_cost.is_finite() || !best_pos.is_finite() {
        return None;
    }

    let edge_len_sq = ((p1 - p0).length_squared() as f64).max(1e-6);
    let pair_norm = (matched.pairs.len().max(1)) as f64;
    let mut attr_penalty = 0.0_f64;

    let skin_weight = state.options.skin_weight_penalty.max(0.0);
    if !state.skin.is_empty() && skin_weight > 0.0 {
        let mut skin_sum = 0.0_f64;
        for &(u, v) in &matched.pairs {
            skin_sum += skin_influence_distance_sq(state.skin[u], state.skin[v]);
        }
        attr_penalty += skin_weight * (skin_sum / pair_norm) * edge_len_sq;
    }

    let morph_weight = state.options.morph_preservation_weight.max(0.0);
    if !state.morph_pos_deltas.is_empty() && morph_weight > 0.0 {
        let mut morph_sum = 0.0_f64;
        for &(u, v) in &matched.pairs {
            for m in 0..state.morph_pos_deltas.len() {
                let dp = (state.morph_pos_deltas[m][u] - state.morph_pos_deltas[m][v])
                    .length_squared() as f64;
                let dn = (state.morph_norm_deltas[m][u] - state.morph_norm_deltas[m][v])
                    .length_squared() as f64;
                morph_sum += dp + 0.25 * dn * edge_len_sq;
            }
        }
        attr_penalty += morph_weight * (morph_sum / pair_norm);
    }

    if state.options.preserve_uv_seams {
        let mut uv_sum = 0.0_f64;
        for &(u, v) in &matched.pairs {
            let du = (verts[u].uv[0] - verts[v].uv[0]) as f64;
            let dv = (verts[u].uv[1] - verts[v].uv[1]) as f64;
            let duv_sq = du * du + dv * dv;
            let scale = if duv_sq > 0.04 { 4.0 } else { 0.1 };
            uv_sum += duv_sq * scale * edge_len_sq;
        }
        attr_penalty += uv_sum / pair_norm;
    }

    let total_cost = geom_cost + attr_penalty;
    if !total_cost.is_finite() {
        return None;
    }

    Some(CollapseCandidate {
        cost: total_cost,
        dst_w,
        src_w,
        dst_version: weld_groups[dst_w].version,
        src_version: weld_groups[src_w].version,
        target_pos: best_pos,
        target_t: best_t,
    })
}

/// Compacts surviving vertices and triangles, groups triangles contiguously by material slot,
/// and packs normalized skin weights, morph target deltas, and [`MaterialPrimitiveRange`] spans.
fn compact_skinned_mesh(
    verts: &[QemVertex],
    tris: &[QemTriangle],
    state: &SkinnedQemState,
    input_morphs: &[MorphTargetDelta],
    error: f64,
) -> SkinnedSimplifiedMesh {
    let mut remap = vec![u32::MAX; verts.len()];
    for tri in tris {
        if !tri.alive {
            continue;
        }
        for &vi in &tri.v {
            remap[vi] = 0;
        }
    }

    let mut positions: Vec<Vec3> = Vec::new();
    let mut normals: Vec<Vec3> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut skin: Vec<SkinInfluence> = Vec::new();
    let mut morph_targets: Vec<MorphTargetDelta> = input_morphs
        .iter()
        .map(|mt| MorphTargetDelta {
            name: mt.name.clone(),
            position_deltas: Vec::new(),
            normal_deltas: Vec::new(),
        })
        .collect();

    let has_skin = !state.skin.is_empty();

    for (old_idx, slot) in remap.iter_mut().enumerate() {
        if *slot == 0 && verts[old_idx].alive {
            let new_idx = positions.len() as u32;
            *slot = new_idx;
            let p = verts[old_idx].pos;
            positions.push(Vec3::new(canon_f32(p.x), canon_f32(p.y), canon_f32(p.z)));
            let n = state.normals[old_idx].normalize_or(Vec3::Y);
            normals.push(Vec3::new(canon_f32(n.x), canon_f32(n.y), canon_f32(n.z)));
            let uv = verts[old_idx].uv;
            uvs.push([canon_f32(uv[0]), canon_f32(uv[1])]);
            if has_skin {
                let s = state.skin[old_idx];
                skin.push(SkinInfluence::normalized(s.joints, s.weights));
            }
            for (m, mt) in morph_targets.iter_mut().enumerate() {
                let dp = state.morph_pos_deltas[m][old_idx];
                let dn = state.morph_norm_deltas[m][old_idx];
                mt.position_deltas.push(Vec3::new(
                    canon_f32(dp.x),
                    canon_f32(dp.y),
                    canon_f32(dp.z),
                ));
                mt.normal_deltas
                    .push(Vec3::new(canon_f32(dn.x), canon_f32(dn.y), canon_f32(dn.z)));
            }
        } else {
            *slot = u32::MAX;
        }
    }

    // Group surviving non-degenerate triangles cleanly by ascending material_slot.
    let mut tris_by_material: BTreeMap<u32, Vec<[u32; 3]>> = BTreeMap::new();
    for (ti, tri) in tris.iter().enumerate() {
        if !tri.alive {
            continue;
        }
        let a = remap[tri.v[0]];
        let b = remap[tri.v[1]];
        let c = remap[tri.v[2]];
        if a == u32::MAX || b == u32::MAX || c == u32::MAX || a == b || b == c || c == a {
            continue;
        }
        let mat_slot = state.tri_materials[ti];
        tris_by_material
            .entry(mat_slot)
            .or_default()
            .push([a, b, c]);
    }

    let total_tris: usize = tris_by_material.values().map(Vec::len).sum();
    let mut indices: Vec<u32> = Vec::with_capacity(total_tris * 3);
    let mut triangle_materials: Vec<u32> = Vec::with_capacity(total_tris);
    let mut material_ranges: Vec<MaterialPrimitiveRange> =
        Vec::with_capacity(tris_by_material.len());

    for (material_slot, slot_tris) in tris_by_material {
        if slot_tris.is_empty() {
            continue;
        }
        let first_index = indices.len() as u32;
        for [a, b, c] in slot_tris {
            indices.push(a);
            indices.push(b);
            indices.push(c);
            triangle_materials.push(material_slot);
        }
        let index_count = (indices.len() as u32) - first_index;
        material_ranges.push(MaterialPrimitiveRange {
            material_slot,
            first_index,
            index_count,
        });
    }

    SkinnedSimplifiedMesh {
        positions,
        normals,
        uvs,
        indices,
        skin,
        triangle_materials,
        material_ranges,
        morph_targets,
        error,
    }
}

/// World-space bounding sphere defined by center and half-width (`extent`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoundingSphere {
    /// World-space sphere center.
    pub center: Vec3,
    /// Distance from [`Self::center`] to the sphere surface.
    pub extent: f32,
}

/// World-space axis-aligned bounding box defined by minimum and maximum corners.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoundingBox {
    /// Minimum X, Y, Z corner coordinates.
    pub min: Vec3,
    /// Maximum X, Y, Z corner coordinates.
    pub max: Vec3,
}

/// Six-plane camera view frustum extracted via the Gribb–Hartmann method.
///
/// Planes are stored in `(left, right, bottom, top, near, far)` order as
/// normalized `(nx, ny, nz, d)` vectors with inward-pointing unit normals.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frustum {
    planes: [Vec4; 6],
}

impl Frustum {
    /// Extracts normalized inward-pointing frustum planes from a world-to-clip
    /// view-projection matrix using wgpu / Vulkan `[0, 1]` clip-Z conventions.
    pub fn from_view_projection(vp: Mat4) -> Self {
        let r0 = vp.row(0);
        let r1 = vp.row(1);
        let r2 = vp.row(2);
        let r3 = vp.row(3);

        let left = normalize_plane(r3 + r0);
        let right = normalize_plane(r3 - r0);
        let bottom = normalize_plane(r3 + r1);
        let top = normalize_plane(r3 - r1);
        let near = normalize_plane(r2);
        let far = normalize_plane(r3 - r2);

        Self {
            planes: [left, right, bottom, top, near, far],
        }
    }

    /// Returns the six normalized inward-pointing frustum planes in
    /// `(left, right, bottom, top, near, far)` order.
    pub fn planes(&self) -> &[Vec4; 6] {
        &self.planes
    }

    /// Returns `true` if world-space point `p` lies inside or on the boundary of the frustum.
    pub fn contains_point(&self, p: Vec3) -> bool {
        self.planes
            .iter()
            .all(|plane| plane.truncate().dot(p) + plane.w >= 0.0)
    }

    /// Returns `true` if `sphere` intersects or lies inside the frustum.
    pub fn intersects_sphere(&self, sphere: BoundingSphere) -> bool {
        let extent = sphere.extent.max(0.0);
        self.planes
            .iter()
            .all(|plane| plane.truncate().dot(sphere.center) + plane.w >= -extent)
    }

    /// Returns `true` if axis-aligned `bbox` intersects or lies inside the frustum
    /// using the positive-vertex (p-vertex) plane test.
    pub fn intersects_box(&self, bbox: BoundingBox) -> bool {
        let lo = bbox.min.min(bbox.max);
        let hi = bbox.min.max(bbox.max);

        for plane in &self.planes {
            let n = plane.truncate();
            let px = if n.x >= 0.0 { hi.x } else { lo.x };
            let py = if n.y >= 0.0 { hi.y } else { lo.y };
            let pz = if n.z >= 0.0 { hi.z } else { lo.z };
            if n.x * px + n.y * py + n.z * pz + plane.w < 0.0 {
                return false;
            }
        }
        true
    }

    /// Returns indices of [`Scene3d::cubes`] whose world-space bounding spheres
    /// intersect the scene camera's view frustum for viewport aspect ratio `aspect`.
    pub fn cull_scene_cubes(scene: &Scene3d, aspect: f32) -> Vec<usize> {
        let safe_aspect = if aspect.is_finite() && aspect > 0.0 {
            aspect
        } else {
            1.0
        };
        let frustum = Self::from_view_projection(scene.camera.view_projection(safe_aspect));
        scene
            .cubes
            .iter()
            .enumerate()
            .filter_map(|(idx, cube)| {
                let sphere = BoundingSphere {
                    center: cube.position,
                    extent: 0.5 * cube.scale.length(),
                };
                frustum.intersects_sphere(sphere).then_some(idx)
            })
            .collect()
    }
}

fn edge_key(a: usize, b: usize) -> (usize, usize) {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}

fn normalize_plane(p: Vec4) -> Vec4 {
    let len = p.truncate().length();
    if len > 1e-12 {
        p / len
    } else {
        Vec4::ZERO
    }
}

fn compute_bounding_extent(positions: &[[f32; 3]]) -> f32 {
    if positions.is_empty() {
        return 0.0;
    }
    let mut min_v = Vec3::splat(f32::INFINITY);
    let mut max_v = Vec3::splat(f32::NEG_INFINITY);
    for &p in positions {
        let v = Vec3::from(p);
        min_v = min_v.min(v);
        max_v = max_v.max(v);
    }
    let center = (min_v + max_v) * 0.5;
    let mut max_dist_sq = 0.0_f32;
    for &p in positions {
        let d2 = (Vec3::from(p) - center).length_squared();
        if d2 > max_dist_sq {
            max_dist_sq = d2;
        }
    }
    max_dist_sq.sqrt()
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
    use super::*;
    use crate::{Cube, Model, OrbitCamera};

    #[test]
    fn quadric_from_plane_evaluates_zero_on_plane_and_squared_distance_off_plane() {
        // Plane y = 2.0  =>  0*x + 1*y + 0*z - 2 = 0.
        let q = Quadric::from_plane(0.0, 1.0, 0.0, -2.0);
        assert!(q.evaluate(Vec3::new(3.5, 2.0, -7.25)) < 1e-12);

        let d = 3.25_f32;
        let err_above = q.evaluate(Vec3::new(-1.0, 2.0 + d, 4.0));
        let err_below = q.evaluate(Vec3::new(5.0, 2.0 - d, -2.0));
        let expected = (d as f64) * (d as f64);
        assert!((err_above - expected).abs() < 1e-9);
        assert!((err_below - expected).abs() < 1e-9);

        // Tilted unit plane passing through origin with normal (3/5, 4/5, 0).
        let n = Vec3::new(0.6, 0.8, 0.0);
        let qt = Quadric::from_plane(n.x as f64, n.y as f64, n.z as f64, 0.0);
        assert!(qt.evaluate(Vec3::new(-0.8, 0.6, 10.0)) < 1e-12);
        let dist = 2.5_f32;
        let err_tilted = qt.evaluate(n * dist);
        assert!((err_tilted - (dist as f64).powi(2)).abs() < 1e-6);

        // Intersection of three orthogonal planes solves to exact corner point.
        let corner = Quadric::from_plane(1.0, 0.0, 0.0, -1.5)
            .add(Quadric::from_plane(0.0, 1.0, 0.0, 2.0))
            .add(Quadric::from_plane(0.0, 0.0, 1.0, -4.25));
        let opt = corner
            .optimal_point()
            .expect("three orthogonal planes have unique minimum");
        assert!((opt - Vec3::new(1.5, -2.0, 4.25)).length() < 1e-5);
        assert!(corner.evaluate(opt) < 1e-10);

        // Single plane is singular => optimal_point returns None.
        assert!(q.optimal_point().is_none());
    }

    #[test]
    fn qem_simplification_reduces_subdivided_cube_and_round_trips_glb() {
        let sculpt = SculptMesh::subdivided_cube(2.0, 2);
        let (positions, _normals, uvs, indices) = sculpt.to_triangles();
        let orig_tris = indices.len() / 3;
        assert_eq!(orig_tris, 192);
        let (orig_min, orig_max) = sculpt.bounding_box();

        for (ratio, max_allowed_tris) in [(0.5_f32, 100usize), (0.25_f32, 56usize)] {
            let simplified = simplify_mesh(
                &positions,
                &uvs,
                &indices,
                SimplifyOptions {
                    target_ratio: ratio,
                    ..SimplifyOptions::default()
                },
            );

            assert!(
                simplified.triangle_count() <= max_allowed_tris
                    && simplified.triangle_count() >= 12,
                "ratio {ratio} produced unexpected triangle count {}",
                simplified.triangle_count()
            );
            assert!(simplified.triangle_count() < orig_tris);
            assert_eq!(simplified.positions.len(), simplified.normals.len());
            assert_eq!(simplified.positions.len(), simplified.uvs.len());

            let mut simp_min = Vec3::splat(f32::INFINITY);
            let mut simp_max = Vec3::splat(f32::NEG_INFINITY);
            for p in &simplified.positions {
                let v = Vec3::from(*p);
                assert!(v.is_finite(), "non-finite simplified position {p:?}");
                simp_min = simp_min.min(v);
                simp_max = simp_max.max(v);
            }
            for n in &simplified.normals {
                let v = Vec3::from(*n);
                assert!(v.is_finite(), "non-finite simplified normal {n:?}");
                assert!(
                    (v.length() - 1.0).abs() < 1e-4,
                    "expected unit normal, got length {} ({n:?})",
                    v.length()
                );
            }
            for &idx in &simplified.indices {
                assert!((idx as usize) < simplified.vertex_count());
            }

            // Bounding box should remain close to the original subdivided cube.
            let tol = 0.25;
            assert!(
                (simp_min - orig_min).abs().max_element() < tol
                    && (simp_max - orig_max).abs().max_element() < tol,
                "ratio {ratio} bbox drifted: orig=({orig_min:?}, {orig_max:?}) simp=({simp_min:?}, {simp_max:?})"
            );

            // Round-trip through GLB export and Model::read.
            let glb = simplified.to_glb(
                "SimplifiedCube",
                Color {
                    r: 0.65,
                    g: 0.55,
                    b: 0.45,
                    a: 1.0,
                },
                Look::default(),
            );
            assert!(glb.starts_with(b"glTF"));
            assert_eq!(glb.len() % 4, 0);

            let model = Model::read(glb).expect("Model::read must parse simplified GLB");
            let expected_size = simp_max - simp_min;
            assert!(
                (model.size() - expected_size).abs().max_element() < 1e-4,
                "GLB model size {:?} did not match simplified bounds {:?}",
                model.size(),
                expected_size
            );
        }
    }

    #[test]
    fn qem_boundary_penalty_preserves_open_plane_outline() {
        let plane = SculptMesh::plane(4.0, 4);
        let (positions, _normals, uvs, indices) = plane.to_triangles();
        let simplified = simplify_mesh(
            &positions,
            &uvs,
            &indices,
            SimplifyOptions {
                target_ratio: 0.5,
                boundary_weight: 100.0,
                ..SimplifyOptions::default()
            },
        );
        assert!(simplified.triangle_count() < indices.len() / 3);
        let mut min_p = Vec3::splat(f32::INFINITY);
        let mut max_p = Vec3::splat(f32::NEG_INFINITY);
        for p in &simplified.positions {
            let v = Vec3::from(*p);
            min_p = min_p.min(v);
            max_p = max_p.max(v);
        }
        assert!((min_p.x - (-2.0)).abs() < 1e-3);
        assert!((max_p.x - 2.0).abs() < 1e-3);
        assert!((min_p.z - (-2.0)).abs() < 1e-3);
        assert!((max_p.z - 2.0).abs() < 1e-3);
    }

    #[test]
    fn lod_chain_from_sculpt_mesh_decreases_triangles_and_respects_hysteresis() {
        let sculpt = SculptMesh::subdivided_cube(2.0, 2);
        let chain = LodChain::from_sculpt_mesh(&sculpt, &[1.0, 0.5, 0.25]);

        assert_eq!(chain.levels.len(), 3);
        assert!(chain.bounding_extent > 0.5);

        let t0 = chain.levels[0].mesh.triangle_count();
        let t1 = chain.levels[1].mesh.triangle_count();
        let t2 = chain.levels[2].mesh.triangle_count();
        assert!(
            t0 > t1 && t1 > t2,
            "expected strictly decreasing triangles: {t0}, {t1}, {t2}"
        );

        let fov_y = 0.7_f32;
        let vh = 720.0_f32;
        let half_tan = (fov_y * 0.5).tan();

        // Close up => LOD 0; far away => coarsest LOD 2.
        assert_eq!(chain.select_for_distance(2.0, fov_y, vh, None, 0.05), 0);
        assert_eq!(chain.select_for_distance(50.0, fov_y, vh, None, 0.05), 2);

        // Compute distance right at the LOD0/LOD1 boundary threshold.
        let t_boundary = chain.levels[0].screen_threshold;
        let h = 0.05_f32;

        // Distance producing screen_fraction slightly below threshold (inside hysteresis band).
        let sf_below = t_boundary - 0.02;
        let dist_below = chain.bounding_extent / (sf_below * half_tan);
        // Without current_lod -> picks LOD 1; with current_lod = Some(0) -> stays at LOD 0.
        assert_eq!(chain.select_for_distance(dist_below, fov_y, vh, None, h), 1);
        assert_eq!(
            chain.select_for_distance(dist_below, fov_y, vh, Some(0), h),
            0
        );

        // Distance producing screen_fraction well below threshold - hysteresis -> drops to LOD 1.
        let sf_far_below = t_boundary - h - 0.02;
        let dist_far_below = chain.bounding_extent / (sf_far_below * half_tan);
        assert_eq!(
            chain.select_for_distance(dist_far_below, fov_y, vh, Some(0), h),
            1
        );

        // Distance producing screen_fraction slightly above threshold -> stays at LOD 1 when coming from LOD 1.
        let sf_above = t_boundary + 0.02;
        let dist_above = chain.bounding_extent / (sf_above * half_tan);
        assert_eq!(chain.select_for_distance(dist_above, fov_y, vh, None, h), 0);
        assert_eq!(
            chain.select_for_distance(dist_above, fov_y, vh, Some(1), h),
            1
        );

        // Distance producing screen_fraction well above threshold + hysteresis -> promotes to LOD 0.
        let sf_far_above = t_boundary + h + 0.02;
        let dist_far_above = chain.bounding_extent / (sf_far_above * half_tan);
        assert_eq!(
            chain.select_for_distance(dist_far_above, fov_y, vh, Some(1), h),
            0
        );
    }

    #[test]
    fn frustum_accepts_visible_and_rejects_outside_geometry() {
        let camera = OrbitCamera {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            distance: 5.0,
            fov_y: 0.8,
            fit: 0.0,
            ortho_height: None,
        };
        let frustum = Frustum::from_view_projection(camera.view_projection(16.0 / 9.0));

        // Target is directly in front of the camera (eye at +5Z looking at 0).
        assert!(frustum.contains_point(camera.target));
        assert!(frustum.intersects_sphere(BoundingSphere {
            center: camera.target,
            extent: 0.5,
        }));
        assert!(frustum.intersects_box(BoundingBox {
            min: Vec3::splat(-0.5),
            max: Vec3::splat(0.5),
        }));

        // Behind camera (+Z beyond eye = 5.0).
        let behind = Vec3::new(0.0, 0.0, 10.0);
        assert!(!frustum.contains_point(behind));
        assert!(!frustum.intersects_sphere(BoundingSphere {
            center: behind,
            extent: 1.0,
        }));
        assert!(!frustum.intersects_box(BoundingBox {
            min: behind - Vec3::splat(0.5),
            max: behind + Vec3::splat(0.5),
        }));

        // Beyond far plane (camera far = 200.0, eye at +5Z => far plane at z = -195).
        let beyond_far = Vec3::new(0.0, 0.0, -300.0);
        assert!(!frustum.contains_point(beyond_far));
        assert!(!frustum.intersects_sphere(BoundingSphere {
            center: beyond_far,
            extent: 5.0,
        }));
        assert!(!frustum.intersects_box(BoundingBox {
            min: beyond_far - Vec3::ONE,
            max: beyond_far + Vec3::ONE,
        }));

        // Far off to left, right, bottom, and top.
        for outside in [
            Vec3::new(-50.0, 0.0, 0.0),
            Vec3::new(50.0, 0.0, 0.0),
            Vec3::new(0.0, -50.0, 0.0),
            Vec3::new(0.0, 50.0, 0.0),
        ] {
            assert!(
                !frustum.contains_point(outside),
                "should reject {outside:?}"
            );
            assert!(
                !frustum.intersects_sphere(BoundingSphere {
                    center: outside,
                    extent: 1.0,
                }),
                "should reject sphere at {outside:?}"
            );
            assert!(
                !frustum.intersects_box(BoundingBox {
                    min: outside - Vec3::ONE,
                    max: outside + Vec3::ONE,
                }),
                "should reject box at {outside:?}"
            );
        }
    }

    #[test]
    fn frustum_cull_scene_cubes_keeps_visible_and_culls_behind_camera() {
        let mut scene = Scene3d {
            camera: OrbitCamera {
                target: Vec3::ZERO,
                yaw: 0.0,
                pitch: 0.0,
                distance: 6.0,
                fov_y: 0.75,
                fit: 0.0,
                ortho_height: None,
            },
            ..Scene3d::default()
        };

        // Cube 0: directly at target (visible).
        scene.cubes.push(Cube {
            position: Vec3::ZERO,
            scale: Vec3::ONE,
            ..Cube::default()
        });
        // Cube 1: behind camera at +12Z (culled).
        scene.cubes.push(Cube {
            position: Vec3::new(0.0, 0.0, 12.0),
            scale: Vec3::ONE,
            ..Cube::default()
        });
        // Cube 2: slightly offset in front of camera (visible).
        scene.cubes.push(Cube {
            position: Vec3::new(1.0, 0.5, -4.0),
            scale: Vec3::splat(1.5),
            ..Cube::default()
        });
        // Cube 3: far off to the right (culled).
        scene.cubes.push(Cube {
            position: Vec3::new(100.0, 0.0, 0.0),
            scale: Vec3::ONE,
            ..Cube::default()
        });

        let visible = Frustum::cull_scene_cubes(&scene, 16.0 / 9.0);
        assert_eq!(visible, vec![0, 2]);
    }

    #[test]
    fn lod_hysteresis_does_not_get_stuck_at_middle_level_for_low_thresholds() {
        let sculpt = SculptMesh::subdivided_cube(2.0, 2);
        let (positions, _normals, uvs, indices) = sculpt.to_triangles();
        let chain = LodChain::generate(&positions, &uvs, &indices, &[1.0, 0.1, 0.01]);
        assert_eq!(chain.levels.len(), 3);
        assert!(chain.levels[1].screen_threshold <= 0.05 + 1e-6);

        let fov_y = 0.7_f32;
        let vh = 720.0_f32;
        let h = 0.05_f32;

        // At extreme distance, must drop from middle LOD 1 to coarsest LOD 2
        // even when hysteresis >= middle screen_threshold.
        assert_eq!(
            chain.select_for_distance(1e6, fov_y, vh, Some(1), h),
            2,
            "object at distance 1e6 must drop to coarsest LOD 2 instead of sticking at LOD 1"
        );

        // Also verify at the 0.01 threshold floor with a large hysteresis factor.
        let low_chain = LodChain::generate(&positions, &uvs, &indices, &[1.0, 0.02, 0.005]);
        assert_eq!(low_chain.levels[1].screen_threshold, 0.01);
        assert_eq!(
            low_chain.select_for_distance(1e6, fov_y, vh, Some(1), 0.5),
            2
        );
    }

    #[test]
    fn qem_simplification_preserves_watertight_seam_on_split_sphere() {
        fn count_welded_open_edges(positions: &[[f32; 3]], indices: &[u32]) -> usize {
            let mut key_to_id: BTreeMap<(i64, i64, i64), usize> = BTreeMap::new();
            let mut weld_ids: Vec<usize> = Vec::with_capacity(positions.len());
            for p in positions {
                let key = (
                    (p[0] as f64 * 1e5).round() as i64,
                    (p[1] as f64 * 1e5).round() as i64,
                    (p[2] as f64 * 1e5).round() as i64,
                );
                let next_id = key_to_id.len();
                let id = *key_to_id.entry(key).or_insert(next_id);
                weld_ids.push(id);
            }
            let mut edge_counts: BTreeMap<(usize, usize), usize> = BTreeMap::new();
            for tri in indices.as_chunks::<3>().0 {
                let a = weld_ids[tri[0] as usize];
                let b = weld_ids[tri[1] as usize];
                let c = weld_ids[tri[2] as usize];
                for (u, v) in [(a, b), (b, c), (c, a)] {
                    *edge_counts.entry(edge_key(u, v)).or_insert(0) += 1;
                }
            }
            edge_counts.values().filter(|&&c| c != 2).count()
        }

        // Build a unit sphere from two separate hemispheres with duplicated equator seam vertices
        // and distinct UV charts (32 longitude x 9 latitude rings/hemisphere = 1088 triangles).
        let lon_segs: usize = 32;
        let lat_rings: usize = 9;
        let mut positions: Vec<[f32; 3]> = Vec::new();
        let mut uvs: Vec<[f32; 2]> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();

        // North hemisphere (phi in [0, +PI/2]).
        let north_base = positions.len() as u32;
        for r in 0..lat_rings {
            let v = (r as f32) / (lat_rings as f32);
            let phi = v * std::f32::consts::FRAC_PI_2;
            let y = phi.sin();
            let rad = phi.cos();
            for s in 0..lon_segs {
                let u = (s as f32) / (lon_segs as f32);
                let theta = u * std::f32::consts::TAU;
                positions.push([rad * theta.cos(), y, rad * theta.sin()]);
                uvs.push([u, 0.5 + 0.5 * v]);
            }
        }
        let north_pole = positions.len() as u32;
        positions.push([0.0, 1.0, 0.0]);
        uvs.push([0.5, 1.0]);

        for r in 0..(lat_rings - 1) {
            for s in 0..lon_segs {
                let s_next = (s + 1) % lon_segs;
                let v00 = north_base + (r * lon_segs + s) as u32;
                let v01 = north_base + (r * lon_segs + s_next) as u32;
                let v10 = north_base + ((r + 1) * lon_segs + s) as u32;
                let v11 = north_base + ((r + 1) * lon_segs + s_next) as u32;
                indices.extend_from_slice(&[v00, v10, v11, v00, v11, v01]);
            }
        }
        let north_top_ring = north_base + ((lat_rings - 1) * lon_segs) as u32;
        for s in 0..lon_segs {
            let s_next = (s + 1) % lon_segs;
            let v0 = north_top_ring + s as u32;
            let v1 = north_top_ring + s_next as u32;
            indices.extend_from_slice(&[v0, north_pole, v1]);
        }

        // South hemisphere (phi in [-PI/2, 0]) with duplicated equator vertices and distinct UVs.
        let south_base = positions.len() as u32;
        for r in 0..lat_rings {
            let v = (r as f32) / (lat_rings as f32);
            let phi = -v * std::f32::consts::FRAC_PI_2;
            let y = phi.sin();
            let rad = phi.cos();
            for s in 0..lon_segs {
                let u = (s as f32) / (lon_segs as f32);
                let theta = u * std::f32::consts::TAU;
                positions.push([rad * theta.cos(), y, rad * theta.sin()]);
                uvs.push([u, 0.4 - 0.4 * v]);
            }
        }
        let south_pole = positions.len() as u32;
        positions.push([0.0, -1.0, 0.0]);
        uvs.push([0.5, 0.0]);

        for r in 0..(lat_rings - 1) {
            for s in 0..lon_segs {
                let s_next = (s + 1) % lon_segs;
                let hi0 = south_base + (r * lon_segs + s) as u32;
                let hi1 = south_base + (r * lon_segs + s_next) as u32;
                let lo0 = south_base + ((r + 1) * lon_segs + s) as u32;
                let lo1 = south_base + ((r + 1) * lon_segs + s_next) as u32;
                indices.extend_from_slice(&[lo0, hi0, hi1, lo0, hi1, lo1]);
            }
        }
        let south_bot_ring = south_base + ((lat_rings - 1) * lon_segs) as u32;
        for s in 0..lon_segs {
            let s_next = (s + 1) % lon_segs;
            let v0 = south_bot_ring + s as u32;
            let v1 = south_bot_ring + s_next as u32;
            indices.extend_from_slice(&[south_pole, v0, v1]);
        }

        let orig_tris = indices.len() / 3;
        assert_eq!(orig_tris, 1088);
        assert_eq!(
            count_welded_open_edges(&positions, &indices),
            0,
            "input split-seam sphere must be watertight once welded by position"
        );

        let simplified = simplify_mesh(
            &positions,
            &uvs,
            &indices,
            SimplifyOptions {
                target_ratio: 0.1,
                ..SimplifyOptions::default()
            },
        );

        let target_tris = ((orig_tris as f32) * 0.1).round() as usize;
        assert!(
            simplified.triangle_count() <= target_tris + 20 && simplified.triangle_count() >= 40,
            "expected substantial simplification near target {target_tris}, got {}",
            simplified.triangle_count()
        );
        assert_eq!(
            count_welded_open_edges(&simplified.positions, &simplified.indices),
            0,
            "simplifying a closed mesh with UV/position seams must leave 0 welded open edges"
        );
    }

    fn build_grid_skinned_input(cols: usize, rows: usize) -> SkinnedMeshInput {
        let mut positions = Vec::with_capacity((cols + 1) * (rows + 1));
        let mut normals = Vec::with_capacity((cols + 1) * (rows + 1));
        let mut uvs = Vec::with_capacity((cols + 1) * (rows + 1));
        for r in 0..=rows {
            let v = (r as f32) / (rows as f32);
            let z = (v - 0.5) * 4.0;
            for c in 0..=cols {
                let u = (c as f32) / (cols as f32);
                let x = (u - 0.5) * 4.0;
                positions.push(Vec3::new(x, 0.0, z));
                normals.push(Vec3::Y);
                uvs.push([u, v]);
            }
        }
        let stride = cols + 1;
        let mut indices = Vec::with_capacity(cols * rows * 6);
        let mut triangle_materials = Vec::with_capacity(cols * rows * 2);
        for r in 0..rows {
            for c in 0..cols {
                let v00 = (r * stride + c) as u32;
                let v10 = (r * stride + c + 1) as u32;
                let v01 = ((r + 1) * stride + c) as u32;
                let v11 = ((r + 1) * stride + c + 1) as u32;
                let slot = if c < cols / 2 { 0 } else { 1 };
                indices.extend_from_slice(&[v00, v01, v11, v00, v11, v10]);
                triangle_materials.push(slot);
                triangle_materials.push(slot);
            }
        }
        SkinnedMeshInput {
            positions,
            normals,
            uvs,
            indices,
            skin: Vec::new(),
            triangle_materials,
            morph_targets: Vec::new(),
        }
    }

    fn build_skinned_limb_tube(rings: usize, segs: usize) -> SkinnedMeshInput {
        let mut positions = Vec::with_capacity((rings + 1) * segs);
        let mut normals = Vec::with_capacity((rings + 1) * segs);
        let mut uvs = Vec::with_capacity((rings + 1) * segs);
        let mut skin = Vec::with_capacity((rings + 1) * segs);

        for r in 0..=rings {
            let v = (r as f32) / (rings as f32);
            let y = v * 2.0;
            // Smooth limb weights: upper arm (joint 0) -> elbow (joint 1) -> forearm (joint 2).
            let inf = if v <= 0.5 {
                let t = v * 2.0;
                SkinInfluence::normalized([0, 1, 0, 0], [1.0 - t, t, 0.0, 0.0])
            } else {
                let t = (v - 0.5) * 2.0;
                SkinInfluence::normalized([1, 2, 0, 0], [1.0 - t, t, 0.0, 0.0])
            };
            let limb_r = 0.25 + 0.03 * (v * std::f32::consts::PI).sin();
            for s in 0..segs {
                let u = (s as f32) / (segs as f32);
                let theta = u * std::f32::consts::TAU;
                let nx = theta.cos();
                let nz = theta.sin();
                positions.push(Vec3::new(limb_r * nx, y, limb_r * nz));
                normals.push(Vec3::new(nx, 0.0, nz));
                uvs.push([u, v]);
                skin.push(inf);
            }
        }

        let mut indices = Vec::with_capacity(rings * segs * 6);
        let mut triangle_materials = Vec::with_capacity(rings * segs * 2);
        for r in 0..rings {
            let slot = if r < rings / 2 { 0 } else { 1 };
            for s in 0..segs {
                let s_next = (s + 1) % segs;
                let v00 = (r * segs + s) as u32;
                let v01 = (r * segs + s_next) as u32;
                let v10 = ((r + 1) * segs + s) as u32;
                let v11 = ((r + 1) * segs + s_next) as u32;
                indices.extend_from_slice(&[v00, v10, v11, v00, v11, v01]);
                triangle_materials.push(slot);
                triangle_materials.push(slot);
            }
        }

        SkinnedMeshInput {
            positions,
            normals,
            uvs,
            indices,
            skin,
            triangle_materials,
            morph_targets: Vec::new(),
        }
    }

    #[test]
    fn skin_influence_normalized_and_blend_merge_top_four() {
        // Normalization clamps negative/NaN/inf and falls back cleanly on zero sum.
        let cleaned = SkinInfluence::normalized([2, 5, 7, 9], [-0.5, f32::NAN, 3.0, 1.0]);
        assert!((cleaned.weights.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        assert_eq!(cleaned.weights[0], 0.0);
        assert_eq!(cleaned.weights[1], 0.0);
        assert!((cleaned.weights[2] - 0.75).abs() < 1e-5);
        assert!((cleaned.weights[3] - 0.25).abs() < 1e-5);

        let fallback =
            SkinInfluence::normalized([4, 1, 2, 3], [0.0, -1.0, f32::INFINITY, f32::NAN]);
        assert_eq!(fallback.weights, [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(fallback.joints[0], 4);

        // Overlapping joints merge shares and keep top-4 sorted descending.
        let a = SkinInfluence::normalized([0, 1, 2, 3], [0.4, 0.3, 0.2, 0.1]);
        let b = SkinInfluence::normalized([2, 3, 4, 5], [0.5, 0.25, 0.15, 0.1]);
        let blended = SkinInfluence::blend(a, b, 0.5);
        // Raw shares: j2=0.35, j0=0.20, j3=0.175, j1=0.15, j4=0.075, j5=0.05 -> top4=[2,0,3,1], sum=0.875.
        assert_eq!(blended.joints, [2, 0, 3, 1]);
        let sum: f32 = blended.weights.iter().sum();
        assert!(
            (sum - 1.0).abs() < 1e-5,
            "expected weight sum 1.0, got {sum}"
        );
        for win in blended.weights.windows(2) {
            assert!(
                win[0] >= win[1],
                "weights must be sorted descending: {:?}",
                blended.weights
            );
        }
        assert!((blended.weights[0] - (0.35 / 0.875)).abs() < 1e-5);
        assert!((blended.weights[1] - (0.20 / 0.875)).abs() < 1e-5);

        // Completely disjoint 8 joints -> retains top-4 strongest and renormalizes to 1.0.
        let c = SkinInfluence::normalized([0, 1, 2, 3], [0.5, 0.25, 0.15, 0.10]);
        let d = SkinInfluence::normalized([4, 5, 6, 7], [0.45, 0.30, 0.15, 0.10]);
        let disjoint = SkinInfluence::blend(c, d, 0.5);
        assert_eq!(disjoint.joints, [0, 4, 5, 1]);
        let d_sum: f32 = disjoint.weights.iter().sum();
        assert!(
            (d_sum - 1.0).abs() < 1e-5,
            "expected disjoint sum 1.0, got {d_sum}"
        );

        // Extremes t = 0 and t = 1 preserve respective influences.
        let at_a = SkinInfluence::blend(c, d, 0.0);
        assert_eq!(at_a.joints, [0, 1, 2, 3]);
        assert!((at_a.weights.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        let at_b = SkinInfluence::blend(c, d, 1.0);
        assert_eq!(at_b.joints, [4, 5, 6, 7]);
        assert!((at_b.weights.iter().sum::<f32>() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn simplify_skinned_mesh_preserves_normalized_skin_and_limb_transitions() {
        let mut input = build_skinned_limb_tube(12, 12);
        // Single material slot for pure skin-preservation focus.
        input.triangle_materials.clear();
        let orig_tris = input.indices.len() / 3;
        assert_eq!(orig_tris, 288);

        let simplified = simplify_skinned_mesh(
            &input,
            &SkinnedSimplifyOptions {
                base: SimplifyOptions {
                    target_ratio: 0.45,
                    ..SimplifyOptions::default()
                },
                ..SkinnedSimplifyOptions::default()
            },
        );

        assert!(
            simplified.triangle_count() < orig_tris && simplified.triangle_count() <= 145,
            "expected substantial simplification from {orig_tris}, got {}",
            simplified.triangle_count()
        );
        assert_eq!(simplified.skin.len(), simplified.vertex_count());
        assert_eq!(simplified.normals.len(), simplified.vertex_count());
        assert_eq!(simplified.uvs.len(), simplified.vertex_count());

        let mut saw_upper_joint = false;
        let mut saw_elbow_joint = false;
        let mut saw_forearm_joint = false;

        for (i, inf) in simplified.skin.iter().enumerate() {
            let sum: f32 = inf.weights.iter().sum();
            assert!(
                (sum - 1.0).abs() < 1e-5,
                "vertex {i} skin weights not normalized: {inf:?} (sum={sum})"
            );
            for slot in 0..4 {
                assert!(inf.weights[slot].is_finite() && inf.weights[slot] >= 0.0);
                if inf.weights[slot] > 0.0 {
                    assert!(
                        inf.joints[slot] <= 2,
                        "unexpected joint id {} at vertex {i}",
                        inf.joints[slot]
                    );
                }
            }
            let y = simplified.positions[i].y;
            let weight_for = |joint: u16| -> f32 {
                (0..4)
                    .filter(|&k| inf.joints[k] == joint)
                    .map(|k| inf.weights[k])
                    .sum()
            };
            if y < 0.25 {
                assert!(
                    weight_for(0) > 0.6,
                    "upper limb vertex y={y} lost joint 0 dominance: {inf:?}"
                );
                saw_upper_joint = true;
            } else if (0.65..=1.35).contains(&y) {
                assert!(
                    weight_for(1) > 0.5,
                    "elbow vertex y={y} lost joint 1 dominance: {inf:?}"
                );
                saw_elbow_joint = true;
            } else if y > 1.75 {
                assert!(
                    weight_for(2) > 0.6,
                    "forearm vertex y={y} lost joint 2 dominance: {inf:?}"
                );
                saw_forearm_joint = true;
            }
        }
        assert!(saw_upper_joint && saw_elbow_joint && saw_forearm_joint);

        for n in &simplified.normals {
            assert!(n.is_finite() && (n.length() - 1.0).abs() < 1e-4);
        }
        for &idx in &simplified.indices {
            assert!((idx as usize) < simplified.vertex_count());
        }
    }

    #[test]
    fn simplify_skinned_mesh_preserves_material_boundaries_and_contiguous_ranges() {
        let input = build_grid_skinned_input(8, 8);
        let orig_tris = input.indices.len() / 3;
        assert_eq!(orig_tris, 128);

        let simplified = simplify_skinned_mesh(
            &input,
            &SkinnedSimplifyOptions {
                base: SimplifyOptions {
                    target_ratio: 0.45,
                    ..SimplifyOptions::default()
                },
                preserve_material_boundaries: true,
                ..SkinnedSimplifyOptions::default()
            },
        );

        assert!(
            simplified.triangle_count() < orig_tris,
            "expected triangle reduction from {orig_tris}, got {}",
            simplified.triangle_count()
        );
        assert_eq!(simplified.material_ranges.len(), 2);
        assert_eq!(simplified.material_ranges[0].material_slot, 0);
        assert_eq!(simplified.material_ranges[1].material_slot, 1);

        // Verify contiguous non-overlapping material_ranges covering all indices.
        let mut expected_first = 0u32;
        for range in &simplified.material_ranges {
            assert_eq!(range.first_index, expected_first);
            assert!(range.index_count > 0 && range.index_count % 3 == 0);
            let start_tri = (range.first_index / 3) as usize;
            let end_tri = ((range.first_index + range.index_count) / 3) as usize;
            for ti in start_tri..end_tri {
                assert_eq!(simplified.triangle_materials[ti], range.material_slot);
                let i0 = simplified.indices[ti * 3] as usize;
                let i1 = simplified.indices[ti * 3 + 1] as usize;
                let i2 = simplified.indices[ti * 3 + 2] as usize;
                for vi in [i0, i1, i2] {
                    let x = simplified.positions[vi].x;
                    if range.material_slot == 0 {
                        assert!(
                            x <= 1e-3,
                            "slot 0 triangle bled across material boundary x=0 to x={x}"
                        );
                    } else {
                        assert!(
                            x >= -1e-3,
                            "slot 1 triangle bled across material boundary x=0 to x={x}"
                        );
                    }
                }
            }
            expected_first += range.index_count;
        }
        assert_eq!(expected_first as usize, simplified.indices.len());
        assert_eq!(
            simplified.triangle_materials.len(),
            simplified.triangle_count()
        );
    }

    #[test]
    fn simplify_skinned_mesh_preserves_morph_targets_and_active_peaks() {
        let mut input = build_grid_skinned_input(8, 8);
        input.triangle_materials.clear();
        let vert_count = input.positions.len();

        let mut smile = MorphTargetDelta::new("Smile", vert_count);
        let mut elbow = MorphTargetDelta::new("CorrectiveElbow", vert_count);

        let smile_center = Vec3::new(1.0, 0.0, 0.5);
        let elbow_center = Vec3::new(-1.0, 0.0, -0.5);
        let mut orig_smile_peak = 0.0_f32;
        let mut orig_elbow_peak = 0.0_f32;

        for (i, &p) in input.positions.iter().enumerate() {
            let d_smile = (p - smile_center).length();
            if d_smile < 0.85 {
                let falloff = (1.0 - d_smile / 0.85).powi(2);
                let delta = Vec3::new(0.08, 0.16, 0.04) * falloff;
                smile.position_deltas[i] = delta;
                smile.normal_deltas[i] = Vec3::new(0.0, 0.1, 0.2) * falloff;
                orig_smile_peak = orig_smile_peak.max(delta.length());
            }
            let d_elbow = (p - elbow_center).length();
            if d_elbow < 0.85 {
                let falloff = (1.0 - d_elbow / 0.85).powi(2);
                let delta = Vec3::new(0.0, 0.14, -0.06) * falloff;
                elbow.position_deltas[i] = delta;
                elbow.normal_deltas[i] = Vec3::new(0.15, 0.0, -0.1) * falloff;
                orig_elbow_peak = orig_elbow_peak.max(delta.length());
            }
        }
        assert!(orig_smile_peak > 0.1 && orig_elbow_peak > 0.1);
        input.morph_targets = vec![smile, elbow];

        let simplified = simplify_skinned_mesh(
            &input,
            &SkinnedSimplifyOptions {
                base: SimplifyOptions {
                    target_ratio: 0.5,
                    ..SimplifyOptions::default()
                },
                morph_preservation_weight: 1.5,
                ..SkinnedSimplifyOptions::default()
            },
        );

        assert!(simplified.triangle_count() < input.indices.len() / 3);
        assert_eq!(simplified.morph_targets.len(), 2);
        assert_eq!(simplified.morph_targets[0].name, "Smile");
        assert_eq!(simplified.morph_targets[1].name, "CorrectiveElbow");

        for mt in &simplified.morph_targets {
            assert_eq!(mt.vertex_count(), simplified.vertex_count());
            assert_eq!(mt.position_deltas.len(), simplified.vertex_count());
            assert_eq!(mt.normal_deltas.len(), simplified.vertex_count());
            for d in &mt.position_deltas {
                assert!(d.is_finite());
            }
            for d in &mt.normal_deltas {
                assert!(d.is_finite());
            }
        }

        let simp_smile_peak = simplified.morph_targets[0]
            .position_deltas
            .iter()
            .map(|d| d.length())
            .fold(0.0_f32, f32::max);
        let simp_elbow_peak = simplified.morph_targets[1]
            .position_deltas
            .iter()
            .map(|d| d.length())
            .fold(0.0_f32, f32::max);

        assert!(
            simp_smile_peak >= orig_smile_peak * 0.85,
            "Smile peak attenuated too much: orig={orig_smile_peak}, simp={simp_smile_peak}"
        );
        assert!(
            simp_elbow_peak >= orig_elbow_peak * 0.85,
            "CorrectiveElbow peak attenuated too much: orig={orig_elbow_peak}, simp={simp_elbow_peak}"
        );
    }

    #[test]
    fn skinned_lod_chain_generates_monotonic_lods_and_selects_by_distance() {
        let mut input = build_skinned_limb_tube(12, 12);
        let vert_count = input.positions.len();
        let mut morph = MorphTargetDelta::new("FlexBicep", vert_count);
        for (i, &p) in input.positions.iter().enumerate() {
            if (p.y - 0.5).abs() < 0.35 {
                morph.position_deltas[i] = Vec3::new(p.x, 0.0, p.z).normalize_or_zero() * 0.05;
            }
        }
        input.morph_targets.push(morph);

        let chain = SkinnedLodChain::generate(
            &input,
            &[1.0, 0.5, 0.25],
            &[10.0, 30.0, f32::INFINITY],
            &SkinnedSimplifyOptions::default(),
        );

        assert_eq!(chain.levels().len(), 3);
        let t0 = chain.levels()[0].mesh.triangle_count();
        let t1 = chain.levels()[1].mesh.triangle_count();
        let t2 = chain.levels()[2].mesh.triangle_count();
        assert!(
            t0 > t1 && t1 > t2 && t2 > 0,
            "expected strictly decreasing triangle counts across LOD0/LOD1/LOD2: {t0}, {t1}, {t2}"
        );

        for (lvl_idx, lvl) in chain.levels().iter().enumerate() {
            let mesh = &lvl.mesh;
            assert_eq!(mesh.skin.len(), mesh.vertex_count());
            assert_eq!(mesh.normals.len(), mesh.vertex_count());
            assert_eq!(mesh.uvs.len(), mesh.vertex_count());
            assert_eq!(mesh.morph_targets.len(), 1);
            assert_eq!(
                mesh.morph_targets[0].position_deltas.len(),
                mesh.vertex_count()
            );
            assert_eq!(
                mesh.material_ranges.len(),
                2,
                "LOD{lvl_idx} lost a material slot"
            );
            for &idx in &mesh.indices {
                assert!(
                    (idx as usize) < mesh.vertex_count(),
                    "LOD{lvl_idx} has out-of-bounds index {idx} >= {}",
                    mesh.vertex_count()
                );
            }
            for s in &mesh.skin {
                assert!((s.weights.iter().sum::<f32>() - 1.0).abs() < 1e-5);
            }
        }

        // Distance selection checks.
        assert_eq!(chain.select_index(0.0), 0);
        assert_eq!(chain.select_index(10.0), 0);
        assert_eq!(chain.select_index(10.1), 1);
        assert_eq!(chain.select_index(30.0), 1);
        assert_eq!(chain.select_index(30.5), 2);
        assert_eq!(chain.select_index(500.0), 2);
        assert_eq!(chain.select(5.0), &chain.levels()[0].mesh);
        assert_eq!(chain.select(20.0), &chain.levels()[1].mesh);
        assert_eq!(chain.select(100.0), &chain.levels()[2].mesh);
    }

    #[test]
    fn simplify_skinned_mesh_preserves_split_uv_and_material_seams_and_handles_edge_cases() {
        // Empty input returns clean empty output preserving morph names.
        let empty = SkinnedMeshInput {
            morph_targets: vec![MorphTargetDelta::new("Smile", 0)],
            ..SkinnedMeshInput::default()
        };
        let empty_out = simplify_skinned_mesh(&empty, &SkinnedSimplifyOptions::default());
        assert_eq!(empty_out.triangle_count(), 0);
        assert_eq!(empty_out.vertex_count(), 0);
        assert!(empty_out.material_ranges.is_empty());
        assert_eq!(empty_out.morph_targets.len(), 1);
        assert_eq!(empty_out.morph_targets[0].name, "Smile");

        // Build two separate 4x6 grids meeting along x = 0 with duplicated seam vertices,
        // disjoint UV charts ([0, 0.4] vs [0.6, 1.0]), and distinct material slots (0 vs 1).
        let cols = 4usize;
        let rows = 6usize;
        let mut positions = Vec::new();
        let mut normals = Vec::new();
        let mut uvs = Vec::new();
        let mut indices = Vec::new();
        let mut triangle_materials = Vec::new();

        for (x_start, x_end, u_start, u_end, mat_slot) in [
            (-2.0_f32, 0.0_f32, 0.0_f32, 0.4_f32, 0u32),
            (0.0_f32, 2.0_f32, 0.6_f32, 1.0_f32, 1u32),
        ] {
            let base = positions.len() as u32;
            for r in 0..=rows {
                let v = (r as f32) / (rows as f32);
                let z = (v - 0.5) * 4.0;
                for c in 0..=cols {
                    let frac = (c as f32) / (cols as f32);
                    let x = x_start + (x_end - x_start) * frac;
                    let u = u_start + (u_end - u_start) * frac;
                    positions.push(Vec3::new(x, 0.0, z));
                    normals.push(Vec3::Y);
                    uvs.push([u, v]);
                }
            }
            let stride = cols + 1;
            for r in 0..rows {
                for c in 0..cols {
                    let v00 = base + (r * stride + c) as u32;
                    let v10 = base + (r * stride + c + 1) as u32;
                    let v01 = base + ((r + 1) * stride + c) as u32;
                    let v11 = base + ((r + 1) * stride + c + 1) as u32;
                    indices.extend_from_slice(&[v00, v01, v11, v00, v11, v10]);
                    triangle_materials.push(mat_slot);
                    triangle_materials.push(mat_slot);
                }
            }
        }

        let input = SkinnedMeshInput {
            positions,
            normals,
            uvs,
            indices,
            skin: Vec::new(),
            triangle_materials,
            morph_targets: Vec::new(),
        };

        let simplified = simplify_skinned_mesh(
            &input,
            &SkinnedSimplifyOptions {
                base: SimplifyOptions {
                    target_ratio: 0.45,
                    ..SimplifyOptions::default()
                },
                preserve_material_boundaries: true,
                preserve_uv_seams: true,
                ..SkinnedSimplifyOptions::default()
            },
        );

        assert!(simplified.triangle_count() < input.indices.len() / 3);
        assert!(simplified.skin.is_empty());
        assert_eq!(simplified.material_ranges.len(), 2);

        // Verify UV charts stayed completely separated per material slot (no UV seam bleeding).
        for range in &simplified.material_ranges {
            let start = range.first_index as usize;
            let end = start + range.index_count as usize;
            for &idx in &simplified.indices[start..end] {
                let u = simplified.uvs[idx as usize][0];
                if range.material_slot == 0 {
                    assert!(u <= 0.401, "slot 0 UV bled into slot 1 chart: u={u}");
                } else {
                    assert!(u >= 0.599, "slot 1 UV bled into slot 0 chart: u={u}");
                }
            }
        }
    }
}
