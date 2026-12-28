//! Catmull-Clark subdivision surfaces and 3D mesh sculpting brush engine with GLB export.

use std::collections::{HashMap, VecDeque};
use std::f32::consts::{PI, TAU};

use glam::Vec3;
use rndr_core::Color;
use serde_json::{json, Map, Value};

use crate::Look;

/// Maximum number of vertex-position snapshots retained in the undo/redo history.
const MAX_UNDO_HISTORY: usize = 32;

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

/// Editable polygon mesh supporting Catmull-Clark subdivision, 3D sculpting brushes,
/// bounded undo/redo history, ray picking, and binary glTF 2.0 (`.glb`) export.
#[derive(Clone, Debug)]
pub struct SculptMesh {
    vertices: Vec<SculptVertex>,
    faces: Vec<Vec<u32>>,
    undo_stack: VecDeque<Vec<Vec3>>,
    redo_stack: VecDeque<Vec<Vec3>>,
}

impl SculptMesh {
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
        let mut mesh = Self {
            vertices,
            faces,
            undo_stack: VecDeque::new(),
            redo_stack: VecDeque::new(),
        };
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

        let mut mesh = Self {
            vertices,
            faces,
            undo_stack: VecDeque::new(),
            redo_stack: VecDeque::new(),
        };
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

        let mut mesh = Self {
            vertices,
            faces,
            undo_stack: VecDeque::new(),
            redo_stack: VecDeque::new(),
        };
        mesh.recompute_normals();
        mesh
    }

    /// Returns a read-only slice of all mesh vertices.
    pub fn vertices(&self) -> &[SculptVertex] {
        &self.vertices
    }

    /// Returns a mutable slice of all mesh vertices (for example to paint vertex masks).
    pub fn vertices_mut(&mut self) -> &mut [SculptVertex] {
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
    /// crease rules. Clears undo/redo snapshots because topology changes.
    pub fn subdivide_catmull_clark(&mut self, levels: u32) {
        if levels == 0 || self.vertices.is_empty() || self.faces.is_empty() {
            return;
        }

        for _ in 0..levels {
            self.subdivide_catmull_clark_once();
        }

        self.recompute_normals();
        self.undo_stack.clear();
        self.redo_stack.clear();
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

    /// Captures a bounded vertex-position snapshot onto the undo stack and clears redo history.
    pub fn begin_stroke(&mut self) {
        let snapshot: Vec<Vec3> = self.vertices.iter().map(|v| v.position).collect();
        if self.undo_stack.len() >= MAX_UNDO_HISTORY {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(snapshot);
        self.redo_stack.clear();
    }

    /// Restores the previous vertex snapshot from the undo stack, returning `true` on success.
    pub fn undo(&mut self) -> bool {
        let Some(snapshot) = self.undo_stack.pop_back() else {
            return false;
        };
        if snapshot.len() != self.vertices.len() {
            return false;
        }
        let current: Vec<Vec3> = self.vertices.iter().map(|v| v.position).collect();
        if self.redo_stack.len() >= MAX_UNDO_HISTORY {
            self.redo_stack.pop_front();
        }
        self.redo_stack.push_back(current);
        for (v, pos) in self.vertices.iter_mut().zip(snapshot) {
            v.position = pos;
        }
        self.recompute_normals();
        true
    }

    /// Re-applies the most recently undone vertex snapshot, returning `true` on success.
    pub fn redo(&mut self) -> bool {
        let Some(snapshot) = self.redo_stack.pop_back() else {
            return false;
        };
        if snapshot.len() != self.vertices.len() {
            return false;
        }
        let current: Vec<Vec3> = self.vertices.iter().map(|v| v.position).collect();
        if self.undo_stack.len() >= MAX_UNDO_HISTORY {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(current);
        for (v, pos) in self.vertices.iter_mut().zip(snapshot) {
            v.position = pos;
        }
        self.recompute_normals();
        true
    }

    /// Returns `true` if at least one undo snapshot is available.
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Returns `true` if at least one redo snapshot is available.
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Applies a single 3D sculpting brush stamp at `center` with `surface_normal` and
    /// `drag_delta`, mirroring across `X = 0` when `brush.symmetry_x` is enabled.
    ///
    /// Respects each vertex's `mask` (`1.0` completely freezes the vertex), recomputes smooth
    /// vertex normals when any vertex moves, and returns the count of modified vertices.
    pub fn apply_brush(
        &mut self,
        center: Vec3,
        surface_normal: Vec3,
        drag_delta: Vec3,
        brush: &SculptBrush,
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

        let count = self.vertices.len();
        let orig_positions: Vec<Vec3> = self.vertices.iter().map(|v| v.position).collect();
        let orig_normals: Vec<Vec3> = self.vertices.iter().map(|v| v.normal).collect();

        // Precompute 1-ring relaxation targets once when using the Smooth brush.
        let smooth_targets = if brush.kind == SculptBrushKind::Smooth {
            Some(self.compute_laplacian_targets(&orig_positions))
        } else {
            None
        };

        let mut accum_disp = vec![Vec3::ZERO; count];
        let mut accum_alpha = vec![0.0f32; count];
        let mut accum_weight = vec![0.0f32; count];
        let mut max_weight = vec![0.0f32; count];
        let mut touched = vec![false; count];

        self.accumulate_stamp(
            center,
            surface_normal,
            drag_delta,
            brush,
            &orig_positions,
            &orig_normals,
            smooth_targets.as_deref(),
            &mut accum_disp,
            &mut accum_alpha,
            &mut accum_weight,
            &mut max_weight,
            &mut touched,
        );

        if brush.symmetry_x {
            let mirror = |v: Vec3| Vec3::new(-v.x, v.y, v.z);
            self.accumulate_stamp(
                mirror(center),
                mirror(surface_normal),
                mirror(drag_delta),
                brush,
                &orig_positions,
                &orig_normals,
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

        let mut modified = 0usize;
        for i in 0..count {
            if !touched[i] {
                continue;
            }
            let mut disp = accum_disp[i];
            // Normalise symmetric overlap so the centreline (w1 == w2) applies single-stamp strength.
            if brush.symmetry_x && accum_weight[i] > max_weight[i] && accum_weight[i] > 1e-7 {
                let scale = max_weight[i] / accum_weight[i];
                disp *= scale;
                accum_alpha[i] *= scale;
            }
            // Prevent overshoot in the overlap band for target-projection brushes.
            if is_blend_brush && accum_alpha[i] > 1.0 {
                disp /= accum_alpha[i];
            }
            if disp.is_finite() && disp.length_squared() > 0.0 {
                self.vertices[i].position += disp;
                modified += 1;
            }
        }

        if modified > 0 {
            self.recompute_normals();
        }
        modified
    }

    #[allow(clippy::too_many_arguments)]
    fn accumulate_stamp(
        &self,
        center: Vec3,
        surface_normal: Vec3,
        drag_delta: Vec3,
        brush: &SculptBrush,
        orig_positions: &[Vec3],
        orig_normals: &[Vec3],
        smooth_targets: Option<&[Vec3]>,
        accum_disp: &mut [Vec3],
        accum_alpha: &mut [f32],
        accum_weight: &mut [f32],
        max_weight: &mut [f32],
        touched: &mut [bool],
    ) {
        let extent = brush.extent;
        let extent_sq = extent * extent;
        let n = surface_normal.normalize_or(Vec3::Y);
        let sign = if brush.invert { -1.0 } else { 1.0 };
        let strength = brush.strength.max(0.0);
        let falloff_exp = brush.falloff.clamp(0.05, 8.0);

        for (i, vert) in self.vertices.iter().enumerate() {
            let pos = orig_positions[i];
            let dist_sq = pos.distance_squared(center);
            if dist_sq >= extent_sq {
                continue;
            }

            let unmasked = 1.0 - vert.mask.clamp(0.0, 1.0);
            if unmasked <= 1e-7 {
                continue;
            }

            let t = (dist_sq.sqrt() / extent).clamp(0.0, 1.0);
            let kernel = (1.0 - t * t).powi(2).powf(falloff_exp);
            let weight = kernel * unmasked;
            if weight <= 1e-7 {
                continue;
            }

            let (disp, alpha) = match brush.kind {
                SculptBrushKind::Draw => {
                    let delta = n * (sign * strength * extent * 0.25 * weight);
                    (delta, strength * weight)
                }
                SculptBrushKind::Clay => {
                    let plane_origin = center + n * (sign * extent * 0.25);
                    let to_plane = (plane_origin - pos).dot(n);
                    let a = (strength * weight).clamp(0.0, 1.0);
                    (n * (to_plane * a), a)
                }
                SculptBrushKind::Inflate => {
                    let vn = orig_normals[i].normalize_or(n);
                    let delta = vn * (sign * strength * extent * 0.25 * weight);
                    (delta, strength * weight)
                }
                SculptBrushKind::Smooth => {
                    let target = smooth_targets.map_or(pos, |targets| targets[i]);
                    let a = (strength * weight).clamp(0.0, 1.0);
                    ((target - pos) * (sign * a), a)
                }
                SculptBrushKind::Pinch => {
                    let to_center = center - pos;
                    let tangent = to_center - n * to_center.dot(n);
                    let a = (strength * weight).clamp(0.0, 1.0);
                    (tangent * (sign * a), a)
                }
                SculptBrushKind::Flatten => {
                    let to_plane = (center - pos).dot(n);
                    let a = (strength * weight).clamp(0.0, 1.0);
                    (n * (to_plane * a), a)
                }
                SculptBrushKind::Grab => {
                    let a = (strength * weight).clamp(0.0, 1.0);
                    (drag_delta * (sign * a), a)
                }
                SculptBrushKind::Crease => {
                    let to_center = center - pos;
                    let tangent = to_center - n * to_center.dot(n);
                    let pinch_a = (strength * weight * 0.5).clamp(0.0, 0.75);
                    let indent = -n * (sign * strength * extent * 0.25 * weight);
                    (tangent * pinch_a + indent, strength * weight)
                }
            };

            accum_disp[i] += disp;
            accum_alpha[i] += alpha;
            accum_weight[i] += weight;
            if weight > max_weight[i] {
                max_weight[i] = weight;
            }
            touched[i] = true;
        }
    }

    fn compute_laplacian_targets(&self, positions: &[Vec3]) -> Vec<Vec3> {
        let count = positions.len();
        let mut edge_counts: HashMap<(u32, u32), u32> = HashMap::new();
        for face in &self.faces {
            let k = face.len();
            if k < 3 {
                continue;
            }
            for i in 0..k {
                let a = face[i];
                let b = face[(i + 1) % k];
                if (a as usize) < count && (b as usize) < count {
                    *edge_counts.entry(edge_key(a, b)).or_insert(0) += 1;
                }
            }
        }

        let mut all_neighbors: Vec<Vec<usize>> = vec![Vec::new(); count];
        let mut boundary_neighbors: Vec<Vec<usize>> = vec![Vec::new(); count];
        for (&(a, b), &face_count) in &edge_counts {
            let ia = a as usize;
            let ib = b as usize;
            all_neighbors[ia].push(ib);
            all_neighbors[ib].push(ia);
            if face_count == 1 {
                boundary_neighbors[ia].push(ib);
                boundary_neighbors[ib].push(ia);
            }
        }

        let mut targets = Vec::with_capacity(count);
        for i in 0..count {
            let pos = positions[i];
            let b_nbs = &boundary_neighbors[i];
            if !b_nbs.is_empty() {
                if b_nbs.len() == 2 {
                    let d0 = (positions[b_nbs[0]] - pos).normalize_or_zero();
                    let d1 = (positions[b_nbs[1]] - pos).normalize_or_zero();
                    // Keep sharp boundary corners pinned; smooth collinear boundary edges.
                    if d0.dot(d1) < -0.5 {
                        targets.push((positions[b_nbs[0]] + positions[b_nbs[1]]) * 0.5);
                    } else {
                        targets.push(pos);
                    }
                } else {
                    targets.push(pos);
                }
            } else if !all_neighbors[i].is_empty() {
                let mut sum = Vec3::ZERO;
                for &nb in &all_neighbors[i] {
                    sum += positions[nb];
                }
                targets.push(sum / (all_neighbors[i].len() as f32));
            } else {
                targets.push(pos);
            }
        }
        targets
    }

    /// Casts a ray from `origin` along `direction` against every polygon face (fan-triangulated)
    /// using Möller-Trumbore intersection, returning the nearest positive hit with interpolated
    /// unit normal.
    pub fn ray_hit(&self, origin: Vec3, direction: Vec3) -> Option<SculptHit> {
        let dir = direction.normalize_or_zero();
        if dir == Vec3::ZERO || !origin.is_finite() || !dir.is_finite() {
            return None;
        }

        let count = self.vertices.len();
        let mut best_t = f32::INFINITY;
        let mut best_hit: Option<SculptHit> = None;
        const BARY_EPS: f32 = 1e-6;

        for (face_idx, face) in self.faces.iter().enumerate() {
            if face.len() < 3 {
                continue;
            }
            let i0 = face[0] as usize;
            if i0 >= count {
                continue;
            }
            let v0 = &self.vertices[i0];

            for k in 1..(face.len() - 1) {
                let i1 = face[k] as usize;
                let i2 = face[k + 1] as usize;
                if i1 >= count || i2 >= count {
                    continue;
                }
                let v1 = &self.vertices[i1];
                let v2 = &self.vertices[i2];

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
                if t > 1e-6 && t < best_t {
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
        }

        best_hit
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
}
