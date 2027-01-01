//! Production half-edge mesh editing, non-destructive modifier stacks,
//! kitbash hierarchies, and `rndr_motion::Form` / `Design` CAD bridging.
//!
//! This module provides Lane 2 of `rndr_pipeline`: explicit manifold half-edge
//! topology ([`HalfEdgeMesh`]) designed for hard-surface modeling (robot armor,
//! mechanical joints, panels, and CAD-derived kitbash parts) with:
//!
//! - O(1) topological queries (`face_vertices`, `face_half_edges`, `vertex_edges`,
//!   `edge_faces`, `face_normal`, `face_center`) and strict [`HalfEdgeMesh::validate`].
//! - Direct CAD solid import via [`HalfEdgeMesh::from_form`] reusing
//!   [`rndr_motion::Form`] / [`rndr_motion::Sketch`] / [`rndr_motion::Design`].
//! - Edge loop/ring selection, face extrusion, face inset, edge-loop bridging,
//!   spatial vertex welding, and weighted edge beveling.
//! - Hard/smooth normal splitting ([`HalfEdgeMesh::to_render_triangles`]) and
//!   sculpt interop ([`HalfEdgeMesh::to_sculpt_parts`]).
//! - Non-destructive [`ModifierStack`] (`Mirror`, `Solidify`, `Bevel`,
//!   `Subdivide`, `LinearArray`, `RadialArray`).
//! - Pivot-based [`KitbashAssembly`] hierarchies that flatten into a single
//!   validated [`HalfEdgeMesh`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::f32::consts::{PI, TAU};

use glam::{DVec3, Mat4, Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};

/// Strongly typed index into [`HalfEdgeMesh`] vertices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct VertId(pub u32);

/// Strongly typed index into [`HalfEdgeMesh`] undirected edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct EdgeId(pub u32);

/// Strongly typed index into [`HalfEdgeMesh`] directed half-edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct HalfEdgeId(pub u32);

/// Strongly typed index into [`HalfEdgeMesh`] polygon faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct FaceId(pub u32);

/// A vertex stored in a [`HalfEdgeMesh`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PolyVertex {
    /// Vertex position in mesh space.
    pub position: Vec3,
    /// Texture coordinates in normalized UV space.
    pub uv: [f32; 2],
}

/// Per-edge modeling, shading, subdivision, and UV attributes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EdgeAttrs {
    /// Chamfer width weight in `0.0..=1.0` for hard-surface bevel operations.
    pub bevel_weight: f32,
    /// Subdivision sharpness in `0.0..=1.0` (`0.0` = smooth, `1.0` = sharp crease).
    pub crease: f32,
    /// Marks this edge as a UV unwrap cut seam (splits render vertices).
    pub is_seam: bool,
    /// Forces a hard shading split across this edge regardless of dihedral angle.
    pub is_sharp: bool,
}

/// A directed half-edge circulating counter-clockwise around its owning face.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HalfEdge {
    /// Starting vertex of this directed half-edge.
    pub origin: VertId,
    /// Opposite directed half-edge on the adjacent face, or `None` on an open boundary.
    pub twin: Option<HalfEdgeId>,
    /// Next half-edge around the owning face loop.
    pub next: HalfEdgeId,
    /// Previous half-edge around the owning face loop.
    pub prev: HalfEdgeId,
    /// Owning polygon face.
    pub face: FaceId,
    /// Undirected parent edge shared with `twin` (if present).
    pub edge: EdgeId,
}

/// An undirected edge in a [`HalfEdgeMesh`], referencing one canonical half-edge and its attributes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PolyEdge {
    /// One canonical directed half-edge belonging to this undirected edge.
    pub half_edge: HalfEdgeId,
    /// Bevel, crease, UV seam, and hard-edge attributes.
    pub attrs: EdgeAttrs,
}

/// A polygon face (triangle, quad, or n-gon) in a [`HalfEdgeMesh`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PolyFace {
    /// Entry half-edge of this face's counter-clockwise boundary loop.
    pub half_edge: HalfEdgeId,
    /// Material slot index assigned to this face.
    pub material_slot: u32,
    /// Smoothing group identifier (`0` = default smooth group).
    pub smooth_group: u32,
}

/// Triangulated, render-ready mesh output with hard-edge normal splits and per-triangle materials.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderTriMesh {
    /// Per-vertex 3D positions in mesh space.
    pub positions: Vec<Vec3>,
    /// Per-vertex unit shading normals.
    pub normals: Vec<Vec3>,
    /// Per-vertex UV coordinates.
    pub uvs: Vec<[f32; 2]>,
    /// Triangle index buffer (`indices.len() % 3 == 0`).
    pub indices: Vec<u32>,
    /// Material slot per triangle (`triangle_materials.len() == indices.len() / 3`).
    pub triangle_materials: Vec<u32>,
}

/// Explicit manifold half-edge polygon mesh supporting hard-surface modeling operations.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HalfEdgeMesh {
    vertices: Vec<PolyVertex>,
    edges: Vec<PolyEdge>,
    half_edges: Vec<HalfEdge>,
    faces: Vec<PolyFace>,
    /// Precomputed incident undirected edges per vertex for O(valence) queries.
    vertex_incident_edges: Vec<Vec<EdgeId>>,
    /// Precomputed outgoing half-edges per vertex for O(valence) fan traversal.
    vertex_outgoing_hes: Vec<Vec<HalfEdgeId>>,
}

/// Face specification used internally when rebuilding half-edge connectivity.
struct FaceSpec {
    verts: Vec<u32>,
    material_slot: u32,
    smooth_group: u32,
}

impl HalfEdgeMesh {
    /// Builds a validated half-edge mesh from vertex positions and polygon vertex-index loops.
    ///
    /// Returns `Err` if any face has fewer than 3 vertices, references an out-of-bounds
    /// vertex, repeats a vertex within the same face, or creates non-manifold edge
    /// connectivity (more than 2 incident faces or conflicting winding on an edge).
    pub fn from_polygons(positions: Vec<Vec3>, faces: Vec<Vec<u32>>) -> Result<Self, String> {
        let vertices = positions
            .into_iter()
            .map(|position| PolyVertex {
                position,
                uv: spherical_uv(position),
            })
            .collect();
        let specs = faces
            .into_iter()
            .map(|verts| FaceSpec {
                verts,
                material_slot: 0,
                smooth_group: 0,
            })
            .collect();
        Self::from_parts(vertices, specs, &HashMap::new())
    }

    /// Creates an axis-aligned box centered at the origin with half-extents `half_extents`.
    pub fn box_mesh(half_extents: Vec3) -> Self {
        let hx = half_extents.x.abs().max(1e-6);
        let hy = half_extents.y.abs().max(1e-6);
        let hz = half_extents.z.abs().max(1e-6);
        let coords = [
            Vec3::new(-hx, -hy, hz),  // 0: front-bottom-left
            Vec3::new(hx, -hy, hz),   // 1: front-bottom-right
            Vec3::new(hx, hy, hz),    // 2: front-top-right
            Vec3::new(-hx, hy, hz),   // 3: front-top-left
            Vec3::new(-hx, -hy, -hz), // 4: back-bottom-left
            Vec3::new(hx, -hy, -hz),  // 5: back-bottom-right
            Vec3::new(hx, hy, -hz),   // 6: back-top-right
            Vec3::new(-hx, hy, -hz),  // 7: back-top-left
        ];
        let faces = vec![
            vec![0, 1, 2, 3], // +Z front
            vec![5, 4, 7, 6], // -Z back
            vec![1, 5, 6, 2], // +X right
            vec![4, 0, 3, 7], // -X left
            vec![3, 2, 6, 7], // +Y top
            vec![4, 5, 1, 0], // -Y bottom
        ];
        Self::from_polygons(coords.to_vec(), faces).expect("box_mesh topology is always valid")
    }

    /// Creates a closed cylinder aligned along the Y axis centered at the origin.
    ///
    /// `extent` specifies the radial distance from the Y axis, `height` is the total
    /// Y span, and `segments` is the number of circumferential subdivisions (minimum 3).
    pub fn cylinder_mesh(extent: f32, height: f32, segments: u32) -> Self {
        Self::cylinder_with_rings(extent, height, segments, 1)
    }

    /// Creates a closed cylinder with `height_rings` vertical quad rings along its barrel.
    ///
    /// Useful when interior circumferential edge loops and vertical edge rings are needed.
    pub fn cylinder_with_rings(extent: f32, height: f32, segments: u32, height_rings: u32) -> Self {
        let segs = segments.max(3);
        let rings = height_rings.max(1);
        let r = extent.abs().max(1e-6);
        let half_h = height.abs().max(1e-6) * 0.5;

        let mut vertices = Vec::with_capacity(((rings + 1) * segs) as usize);
        for iy in 0..=rings {
            let v = iy as f32 / rings as f32;
            let y = -half_h + v * (half_h * 2.0);
            for ix in 0..segs {
                let u = ix as f32 / segs as f32;
                let angle = u * TAU;
                // Place vertices clockwise in XZ (sin, cos) so increasing ix goes CCW around +Y.
                let (sin_a, cos_a) = angle.sin_cos();
                let position = Vec3::new(r * sin_a, y, r * cos_a);
                vertices.push(PolyVertex {
                    position,
                    uv: [u, v],
                });
            }
        }

        let mut specs = Vec::with_capacity((rings * segs + 2) as usize);
        // Side quad strips facing radially outward.
        for iy in 0..rings {
            let row0 = iy * segs;
            let row1 = (iy + 1) * segs;
            for ix in 0..segs {
                let next_ix = (ix + 1) % segs;
                let a = row0 + ix;
                let b = row0 + next_ix;
                let c = row1 + next_ix;
                let d = row1 + ix;
                specs.push(FaceSpec {
                    verts: vec![a, b, c, d],
                    material_slot: 0,
                    smooth_group: 0,
                });
            }
        }

        // Top cap (+Y outward CCW: ascending ix around +Y).
        let top_row = rings * segs;
        let top_cap: Vec<u32> = (0..segs).map(|ix| top_row + ix).collect();
        specs.push(FaceSpec {
            verts: top_cap,
            material_slot: 0,
            smooth_group: 0,
        });

        // Bottom cap (-Y outward CCW: descending ix around +Y).
        let bottom_cap: Vec<u32> = (0..segs).rev().collect();
        specs.push(FaceSpec {
            verts: bottom_cap,
            material_slot: 0,
            smooth_group: 0,
        });

        Self::from_parts(vertices, specs, &HashMap::new())
            .expect("cylinder_mesh topology is always valid")
    }

    /// Creates an open quad grid lying on the `Y = 0` plane facing `+Y`.
    pub fn grid_mesh(cols: u32, rows: u32, size: [f32; 2]) -> Self {
        let cols = cols.max(1);
        let rows = rows.max(1);
        let span_x = size[0].abs().max(1e-6);
        let span_z = size[1].abs().max(1e-6);
        let half_x = span_x * 0.5;
        let half_z = span_z * 0.5;
        let stride = cols + 1;

        let mut vertices = Vec::with_capacity(((cols + 1) * (rows + 1)) as usize);
        for iz in 0..=rows {
            let v = iz as f32 / rows as f32;
            let z = -half_z + v * span_z;
            for ix in 0..=cols {
                let u = ix as f32 / cols as f32;
                let x = -half_x + u * span_x;
                vertices.push(PolyVertex {
                    position: Vec3::new(x, 0.0, z),
                    uv: [u, v],
                });
            }
        }

        let mut specs = Vec::with_capacity((cols * rows) as usize);
        for iz in 0..rows {
            for ix in 0..cols {
                let v00 = iz * stride + ix;
                let v10 = iz * stride + (ix + 1);
                let v11 = (iz + 1) * stride + (ix + 1);
                let v01 = (iz + 1) * stride + ix;
                // CCW facing +Y: (v01 - v00) x (v11 - v00) = +Y.
                specs.push(FaceSpec {
                    verts: vec![v00, v01, v11, v10],
                    material_slot: 0,
                    smooth_group: 0,
                });
            }
        }

        Self::from_parts(vertices, specs, &HashMap::new())
            .expect("grid_mesh topology is always valid")
    }

    /// Bridges any [`rndr_motion::Form`] (extruded/lathed [`rndr_motion::Sketch`] or
    /// parametric [`rndr_motion::Design`] solid) directly into a validated [`HalfEdgeMesh`].
    ///
    /// Vertices are un-normalized into the form's scene dimensions (`form.size()`),
    /// deduplicated across shared corners, and stripped of degenerate pole triangles.
    pub fn from_form(form: &rndr_motion::Form) -> Result<Self, String> {
        let tris = form.rough();
        if tris.is_empty() {
            return Err("Form produced no triangles".to_string());
        }
        let size = form.size();
        let max_dim = size.max_element().max(1e-3);
        let quantum = (max_dim * 1e-4).max(1e-6);
        let inv_quantum = 1.0 / quantum;

        let quantize = |p: Vec3| -> [i64; 3] {
            [
                (f64::from(p.x) * f64::from(inv_quantum)).round() as i64,
                (f64::from(p.y) * f64::from(inv_quantum)).round() as i64,
                (f64::from(p.z) * f64::from(inv_quantum)).round() as i64,
            ]
        };

        let mut positions: Vec<Vec3> = Vec::new();
        let mut dedup: HashMap<[i64; 3], u32> = HashMap::new();
        let mut faces: Vec<Vec<u32>> = Vec::with_capacity(tris.len());
        let mut seen_directed: HashSet<(u32, u32)> = HashSet::new();

        for [a, b, c] in tris {
            let pa = a * size;
            let pb = b * size;
            let pc = c * size;
            if !pa.is_finite() || !pb.is_finite() || !pc.is_finite() {
                continue;
            }
            let area2 = (pb - pa).cross(pc - pa).length();
            if area2 < quantum * quantum * 1e-4 {
                continue;
            }
            let mut idx = [0u32; 3];
            for (slot, pos) in [pa, pb, pc].into_iter().enumerate() {
                let key = quantize(pos);
                let vid = *dedup.entry(key).or_insert_with(|| {
                    let next = positions.len() as u32;
                    positions.push(pos);
                    next
                });
                idx[slot] = vid;
            }
            if idx[0] == idx[1] || idx[1] == idx[2] || idx[2] == idx[0] {
                continue;
            }
            // Skip duplicate directed edges from degenerate CAD seams if any exist.
            let edges = [(idx[0], idx[1]), (idx[1], idx[2]), (idx[2], idx[0])];
            if edges.iter().any(|e| seen_directed.contains(e)) {
                continue;
            }
            for e in edges {
                seen_directed.insert(e);
            }
            faces.push(vec![idx[0], idx[1], idx[2]]);
        }

        if faces.is_empty() {
            return Err("Form contained only degenerate triangles".to_string());
        }

        // Compact away any unreferenced vertices.
        let mut remap: HashMap<u32, u32> = HashMap::new();
        let mut compact_positions = Vec::with_capacity(positions.len());
        for face in &mut faces {
            for vid in face.iter_mut() {
                let mapped = *remap.entry(*vid).or_insert_with(|| {
                    let next = compact_positions.len() as u32;
                    compact_positions.push(positions[*vid as usize]);
                    next
                });
                *vid = mapped;
            }
        }

        let mesh = Self::from_polygons(compact_positions, faces)?;
        mesh.validate()?;
        Ok(mesh)
    }

    /// Returns a read-only slice of all vertices.
    pub fn vertices(&self) -> &[PolyVertex] {
        &self.vertices
    }

    /// Returns a mutable slice of all vertices (for repositioning or UV editing).
    pub fn vertices_mut(&mut self) -> &mut [PolyVertex] {
        &mut self.vertices
    }

    /// Returns a read-only slice of all undirected edges.
    pub fn edges(&self) -> &[PolyEdge] {
        &self.edges
    }

    /// Returns a read-only slice of all directed half-edges.
    pub fn half_edges(&self) -> &[HalfEdge] {
        &self.half_edges
    }

    /// Returns a read-only slice of all polygon faces.
    pub fn faces(&self) -> &[PolyFace] {
        &self.faces
    }

    /// Returns a mutable slice of all polygon faces (for assigning material slots or smooth groups).
    pub fn faces_mut(&mut self) -> &mut [PolyFace] {
        &mut self.faces
    }

    /// Returns the number of vertices in this mesh.
    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }

    /// Returns the number of undirected edges in this mesh.
    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    /// Returns the number of directed half-edges in this mesh.
    pub fn half_edge_count(&self) -> usize {
        self.half_edges.len()
    }

    /// Returns the number of polygon faces in this mesh.
    pub fn face_count(&self) -> usize {
        self.faces.len()
    }

    /// Returns the destination vertex of a directed half-edge.
    pub fn half_edge_dest(&self, he: HalfEdgeId) -> Option<VertId> {
        let h = self.half_edges.get(he.0 as usize)?;
        self.half_edges.get(h.next.0 as usize).map(|n| n.origin)
    }

    /// Returns the two endpoint vertices of an undirected edge.
    pub fn edge_vertices(&self, edge: EdgeId) -> Option<(VertId, VertId)> {
        let pe = self.edges.get(edge.0 as usize)?;
        let h = self.half_edges.get(pe.half_edge.0 as usize)?;
        let dst = self.half_edge_dest(pe.half_edge)?;
        Some((h.origin, dst))
    }

    /// Returns the attributes of an undirected edge.
    pub fn edge_attrs(&self, edge: EdgeId) -> Option<EdgeAttrs> {
        self.edges.get(edge.0 as usize).map(|e| e.attrs)
    }

    /// Returns the ordered counter-clockwise vertex loop of `face`.
    pub fn face_vertices(&self, face: FaceId) -> Vec<VertId> {
        self.face_half_edges(face)
            .into_iter()
            .map(|he| self.half_edges[he.0 as usize].origin)
            .collect()
    }

    /// Returns the ordered counter-clockwise half-edge loop of `face`.
    pub fn face_half_edges(&self, face: FaceId) -> Vec<HalfEdgeId> {
        let Some(poly) = self.faces.get(face.0 as usize) else {
            return Vec::new();
        };
        let start = poly.half_edge;
        let mut out = Vec::new();
        let mut cur = start;
        let limit = self.half_edges.len();
        for _ in 0..limit {
            let Some(he) = self.half_edges.get(cur.0 as usize) else {
                break;
            };
            out.push(cur);
            cur = he.next;
            if cur == start {
                break;
            }
        }
        out
    }

    /// Returns all undirected edges incident to `vert` in O(valence) time.
    pub fn vertex_edges(&self, vert: VertId) -> Vec<EdgeId> {
        self.vertex_incident_edges
            .get(vert.0 as usize)
            .cloned()
            .unwrap_or_default()
    }

    /// Returns the 1 or 2 faces incident to undirected `edge` in O(1) time.
    pub fn edge_faces(&self, edge: EdgeId) -> Vec<FaceId> {
        let Some(pe) = self.edges.get(edge.0 as usize) else {
            return Vec::new();
        };
        let Some(he) = self.half_edges.get(pe.half_edge.0 as usize) else {
            return Vec::new();
        };
        let mut faces = vec![he.face];
        if let Some(twin_id) = he.twin {
            if let Some(twin) = self.half_edges.get(twin_id.0 as usize) {
                faces.push(twin.face);
            }
        }
        faces
    }

    /// Computes the unit geometric normal of `face` using Newell's method.
    pub fn face_normal(&self, face: FaceId) -> Vec3 {
        let verts = self.face_vertices(face);
        if verts.len() < 3 {
            return Vec3::Y;
        }
        let mut n = DVec3::ZERO;
        let count = verts.len();
        for i in 0..count {
            let p0 = self.vertices[verts[i].0 as usize].position.as_dvec3();
            let p1 = self.vertices[verts[(i + 1) % count].0 as usize]
                .position
                .as_dvec3();
            n.x += (p0.y - p1.y) * (p0.z + p1.z);
            n.y += (p0.z - p1.z) * (p0.x + p1.x);
            n.z += (p0.x - p1.x) * (p0.y + p1.y);
        }
        let len = n.length();
        if len.is_finite() && len > 1e-12 {
            (n / len).as_vec3()
        } else {
            Vec3::Y
        }
    }

    /// Computes the centroid (arithmetic mean of vertex positions) of `face`.
    pub fn face_center(&self, face: FaceId) -> Vec3 {
        let verts = self.face_vertices(face);
        if verts.is_empty() {
            return Vec3::ZERO;
        }
        let sum: Vec3 = verts
            .iter()
            .map(|v| self.vertices[v.0 as usize].position)
            .sum();
        sum / verts.len() as f32
    }

    /// Validates all half-edge invariants: finite vertices, closed `next`/`prev` cycles,
    /// twin symmetry, valid references, and manifold edge valence `<= 2`.
    pub fn validate(&self) -> Result<(), String> {
        let v_count = self.vertices.len();
        let e_count = self.edges.len();
        let he_count = self.half_edges.len();
        let f_count = self.faces.len();

        for (i, v) in self.vertices.iter().enumerate() {
            if !v.position.is_finite() || !v.uv[0].is_finite() || !v.uv[1].is_finite() {
                return Err(format!("vertex {i} has non-finite position or uv"));
            }
        }

        if self.vertex_incident_edges.len() != v_count || self.vertex_outgoing_hes.len() != v_count
        {
            return Err("vertex adjacency table length mismatch".to_string());
        }

        let mut visited_hes = vec![false; he_count];
        let mut edge_he_counts = vec![0u32; e_count];
        let mut undirected_edge_ids: HashMap<(u32, u32), EdgeId> = HashMap::new();

        for (fi, face) in self.faces.iter().enumerate() {
            let fid = FaceId(fi as u32);
            let start = face.half_edge;
            if (start.0 as usize) >= he_count {
                return Err(format!("face {fi} references out-of-bounds half-edge"));
            }

            let mut cur = start;
            let mut loop_len = 0usize;
            let mut face_verts = HashSet::new();

            loop {
                let idx = cur.0 as usize;
                if idx >= he_count {
                    return Err(format!("face {fi} half-edge {idx} out of bounds"));
                }
                if visited_hes[idx] {
                    return Err(format!(
                        "half-edge {idx} visited more than once (broken cycle or shared across faces)"
                    ));
                }
                visited_hes[idx] = true;
                loop_len += 1;
                if loop_len > he_count {
                    return Err(format!("face {fi} half-edge cycle exceeded mesh size"));
                }

                let he = &self.half_edges[idx];
                if he.face != fid {
                    return Err(format!(
                        "half-edge {idx} belongs to face {:?}, expected {fid:?}",
                        he.face
                    ));
                }
                if (he.origin.0 as usize) >= v_count {
                    return Err(format!(
                        "half-edge {idx} origin {:?} out of bounds",
                        he.origin
                    ));
                }
                if !face_verts.insert(he.origin) {
                    return Err(format!("face {fi} repeats vertex {:?}", he.origin));
                }
                if (he.edge.0 as usize) >= e_count {
                    return Err(format!("half-edge {idx} edge {:?} out of bounds", he.edge));
                }
                if (he.next.0 as usize) >= he_count || (he.prev.0 as usize) >= he_count {
                    return Err(format!("half-edge {idx} next/prev out of bounds"));
                }
                if self.half_edges[he.next.0 as usize].prev != cur {
                    return Err(format!(
                        "half-edge {idx} next.prev mismatch (expected {cur:?})"
                    ));
                }
                if self.half_edges[he.prev.0 as usize].next != cur {
                    return Err(format!(
                        "half-edge {idx} prev.next mismatch (expected {cur:?})"
                    ));
                }

                let dst = self.half_edges[he.next.0 as usize].origin;
                if dst == he.origin {
                    return Err(format!("half-edge {idx} is a self-loop on {:?}", he.origin));
                }

                edge_he_counts[he.edge.0 as usize] += 1;
                let pair = ordered_pair(he.origin.0, dst.0);
                if let Some(&existing_edge) = undirected_edge_ids.get(&pair) {
                    if existing_edge != he.edge {
                        return Err(format!(
                            "non-manifold edge between vertices {pair:?} split across {:?} and {:?}",
                            existing_edge, he.edge
                        ));
                    }
                } else {
                    undirected_edge_ids.insert(pair, he.edge);
                }

                cur = he.next;
                if cur == start {
                    break;
                }
            }

            if loop_len < 3 {
                return Err(format!(
                    "face {fi} has only {loop_len} vertices (minimum 3)"
                ));
            }
        }

        for (i, &seen) in visited_hes.iter().enumerate() {
            if !seen {
                return Err(format!("orphan half-edge {i} not reachable from any face"));
            }
        }

        for (i, he) in self.half_edges.iter().enumerate() {
            let hid = HalfEdgeId(i as u32);
            if (he.face.0 as usize) >= f_count {
                return Err(format!("half-edge {i} face {:?} out of bounds", he.face));
            }
            if let Some(tid) = he.twin {
                if tid == hid {
                    return Err(format!("half-edge {i} is its own twin"));
                }
                let Some(twin) = self.half_edges.get(tid.0 as usize) else {
                    return Err(format!("half-edge {i} twin {tid:?} out of bounds"));
                };
                if twin.twin != Some(hid) {
                    return Err(format!("half-edge {i} twin symmetry violated with {tid:?}"));
                }
                if twin.edge != he.edge {
                    return Err(format!(
                        "half-edge {i} and twin {tid:?} disagree on edge id"
                    ));
                }
                let dst = self.half_edges[he.next.0 as usize].origin;
                let twin_dst = self.half_edges[twin.next.0 as usize].origin;
                if twin.origin != dst || twin_dst != he.origin {
                    return Err(format!(
                        "half-edge {i} and twin {tid:?} endpoints are not opposite"
                    ));
                }
            }
        }

        for (ei, edge) in self.edges.iter().enumerate() {
            let eid = EdgeId(ei as u32);
            let Some(he) = self.half_edges.get(edge.half_edge.0 as usize) else {
                return Err(format!("edge {ei} canonical half-edge out of bounds"));
            };
            if he.edge != eid {
                return Err(format!(
                    "edge {ei} canonical half-edge points to {:?}",
                    he.edge
                ));
            }
            let count = edge_he_counts[ei];
            if count == 0 || count > 2 {
                return Err(format!(
                    "edge {ei} has non-manifold valence {count} (must be 1 or 2)"
                ));
            }
        }

        Ok(())
    }

    /// Replaces all attributes on `edge`.
    pub fn set_edge_attrs(&mut self, edge: EdgeId, mut attrs: EdgeAttrs) -> Result<(), String> {
        let pe = self
            .edges
            .get_mut(edge.0 as usize)
            .ok_or_else(|| format!("edge {edge:?} out of bounds"))?;
        if !attrs.bevel_weight.is_finite() || !attrs.crease.is_finite() {
            return Err("edge weights must be finite".to_string());
        }
        attrs.bevel_weight = attrs.bevel_weight.clamp(0.0, 1.0);
        attrs.crease = attrs.crease.clamp(0.0, 1.0);
        pe.attrs = attrs;
        Ok(())
    }

    /// Marks or unmarks `edge` as a UV unwrap seam.
    pub fn mark_seam(&mut self, edge: EdgeId, is_seam: bool) -> Result<(), String> {
        let pe = self
            .edges
            .get_mut(edge.0 as usize)
            .ok_or_else(|| format!("edge {edge:?} out of bounds"))?;
        pe.attrs.is_seam = is_seam;
        Ok(())
    }

    /// Marks or unmarks `edge` as a hard shading crease.
    pub fn mark_sharp(&mut self, edge: EdgeId, is_sharp: bool) -> Result<(), String> {
        let pe = self
            .edges
            .get_mut(edge.0 as usize)
            .ok_or_else(|| format!("edge {edge:?} out of bounds"))?;
        pe.attrs.is_sharp = is_sharp;
        Ok(())
    }

    /// Sets the bevel weight (`0.0..=1.0`) on `edge`.
    pub fn set_bevel_weight(&mut self, edge: EdgeId, weight: f32) -> Result<(), String> {
        if !weight.is_finite() {
            return Err("bevel weight must be finite".to_string());
        }
        let pe = self
            .edges
            .get_mut(edge.0 as usize)
            .ok_or_else(|| format!("edge {edge:?} out of bounds"))?;
        pe.attrs.bevel_weight = weight.clamp(0.0, 1.0);
        Ok(())
    }

    /// Sets the subdivision crease weight (`0.0..=1.0`) on `edge`.
    pub fn set_edge_crease(&mut self, edge: EdgeId, crease: f32) -> Result<(), String> {
        if !crease.is_finite() {
            return Err("crease weight must be finite".to_string());
        }
        let pe = self
            .edges
            .get_mut(edge.0 as usize)
            .ok_or_else(|| format!("edge {edge:?} out of bounds"))?;
        pe.attrs.crease = crease.clamp(0.0, 1.0);
        Ok(())
    }

    /// Auto-marks interior edges whose dihedral angle exceeds `angle_deg` as sharp.
    ///
    /// Returns the number of edges marked sharp.
    pub fn mark_sharp_by_angle(&mut self, angle_deg: f32) -> usize {
        let threshold = angle_deg.clamp(0.0, 180.0);
        let face_normals: Vec<Vec3> = (0..self.faces.len())
            .map(|fi| self.face_normal(FaceId(fi as u32)))
            .collect();
        let mut sharp_count = 0usize;
        for ei in 0..self.edges.len() {
            let he_id = self.edges[ei].half_edge;
            let he = &self.half_edges[he_id.0 as usize];
            if let Some(twin_id) = he.twin {
                let f0 = he.face.0 as usize;
                let f1 = self.half_edges[twin_id.0 as usize].face.0 as usize;
                let dot = face_normals[f0].dot(face_normals[f1]).clamp(-1.0, 1.0);
                let dihedral = dot.acos().to_degrees();
                let sharp = dihedral > threshold;
                self.edges[ei].attrs.is_sharp = sharp;
                if sharp {
                    sharp_count += 1;
                }
            }
        }
        sharp_count
    }

    /// Walks an edge loop in both directions from `start` through valence-4 interior
    /// vertices (and along straight open boundaries when starting on a boundary edge).
    pub fn select_edge_loop(&self, start: EdgeId) -> Vec<EdgeId> {
        let Some(pe) = self.edges.get(start.0 as usize) else {
            return Vec::new();
        };
        let he0 = pe.half_edge;
        let is_boundary_start = self.half_edges[he0.0 as usize].twin.is_none();

        let mut visited = HashSet::new();
        visited.insert(start);

        let forward = self.walk_edge_loop_dir(he0, is_boundary_start, &mut visited);

        // Walk the opposite direction starting across he0.origin.
        let backward = if let Some(twin) = self.half_edges[he0.0 as usize].twin {
            self.walk_edge_loop_dir(twin, is_boundary_start, &mut visited)
        } else {
            self.walk_boundary_loop_backward(he0, &mut visited)
        };

        let mut result = Vec::with_capacity(backward.len() + 1 + forward.len());
        result.extend(backward.into_iter().rev());
        result.push(start);
        result.extend(forward);
        result
    }

    /// Walks parallel opposite edges across quad strips in both directions from `start`.
    pub fn select_edge_ring(&self, start: EdgeId) -> Vec<EdgeId> {
        let Some(pe) = self.edges.get(start.0 as usize) else {
            return Vec::new();
        };
        let he0 = pe.half_edge;

        let mut visited = HashSet::new();
        visited.insert(start);

        let forward = self.walk_edge_ring_dir(he0, &mut visited);
        let backward = if let Some(twin) = self.half_edges[he0.0 as usize].twin {
            self.walk_edge_ring_dir(twin, &mut visited)
        } else {
            Vec::new()
        };

        let mut result = Vec::with_capacity(backward.len() + 1 + forward.len());
        result.extend(backward.into_iter().rev());
        result.push(start);
        result.extend(forward);
        result
    }

    /// Extrudes the selected face island along its averaged normal by `distance`,
    /// creating manifold side quads and returning the [`FaceId`]s of the new cap faces.
    pub fn extrude_faces(
        &mut self,
        faces: &[FaceId],
        distance: f32,
    ) -> Result<Vec<FaceId>, String> {
        if !distance.is_finite() {
            return Err("extrude distance must be finite".to_string());
        }
        let selected = self.dedup_valid_faces(faces)?;
        let selected_set: HashSet<FaceId> = selected.iter().copied().collect();

        // Compute averaged island normal.
        let mut avg_n = Vec3::ZERO;
        for &fid in &selected {
            avg_n += self.face_normal(fid);
        }
        let island_normal = avg_n.normalize_or_zero();

        // Collect all vertices in selected faces and identify boundary half-edges.
        let mut boundary_hes: Vec<HalfEdgeId> = Vec::new();
        let mut selected_verts: HashSet<VertId> = HashSet::new();
        for &fid in &selected {
            for he_id in self.face_half_edges(fid) {
                let he = &self.half_edges[he_id.0 as usize];
                selected_verts.insert(he.origin);
                let is_island_boundary = match he.twin {
                    None => true,
                    Some(tid) => !selected_set.contains(&self.half_edges[tid.0 as usize].face),
                };
                if is_island_boundary {
                    boundary_hes.push(he_id);
                }
            }
        }

        // Vertices that stay anchored on the base rim (used by unselected faces or on island boundary).
        let mut anchored_verts: HashSet<VertId> = HashSet::new();
        for &he_id in &boundary_hes {
            let he = &self.half_edges[he_id.0 as usize];
            anchored_verts.insert(he.origin);
            if let Some(dst) = self.half_edge_dest(he_id) {
                anchored_verts.insert(dst);
            }
        }
        for fi in 0..self.faces.len() {
            let fid = FaceId(fi as u32);
            if !selected_set.contains(&fid) {
                for v in self.face_vertices(fid) {
                    if selected_verts.contains(&v) {
                        anchored_verts.insert(v);
                    }
                }
            }
        }

        // Fallback per-vertex extrusion direction if the island normal cancels out (e.g. closed shell).
        let vertex_normals = self.compute_smooth_vertex_normals();
        let extrude_offset = |v: VertId| -> Vec3 {
            let dir = if island_normal.length_squared() > 1e-6 {
                island_normal
            } else {
                vertex_normals[v.0 as usize]
            };
            dir * distance
        };

        let mut new_vertices = self.vertices.clone();
        let mut vert_remap: HashMap<VertId, u32> = HashMap::new();

        for &v in &selected_verts {
            let offset = extrude_offset(v);
            if anchored_verts.contains(&v) {
                let mut cloned = self.vertices[v.0 as usize].clone();
                cloned.position += offset;
                let new_id = new_vertices.len() as u32;
                new_vertices.push(cloned);
                vert_remap.insert(v, new_id);
            } else {
                new_vertices[v.0 as usize].position += offset;
                vert_remap.insert(v, v.0);
            }
        }

        let mut edge_attrs = self.collect_edge_attrs_map();
        let mut new_faces: Vec<FaceSpec> =
            Vec::with_capacity(self.faces.len() + boundary_hes.len());
        let mut cap_face_ids = Vec::with_capacity(selected.len());

        // Emit untouched faces and remapped cap faces.
        for fi in 0..self.faces.len() {
            let fid = FaceId(fi as u32);
            let poly = &self.faces[fi];
            let loop_verts = self.face_vertices(fid);
            if selected_set.contains(&fid) {
                let mapped: Vec<u32> = loop_verts.iter().map(|v| vert_remap[v]).collect();
                cap_face_ids.push(FaceId(new_faces.len() as u32));
                new_faces.push(FaceSpec {
                    verts: mapped,
                    material_slot: poly.material_slot,
                    smooth_group: poly.smooth_group,
                });
            } else {
                new_faces.push(FaceSpec {
                    verts: loop_verts.into_iter().map(|v| v.0).collect(),
                    material_slot: poly.material_slot,
                    smooth_group: poly.smooth_group,
                });
            }
        }

        // Emit clean side quads along every island boundary half-edge.
        for he_id in boundary_hes {
            let he = &self.half_edges[he_id.0 as usize];
            let u = he.origin;
            let v = self.half_edge_dest(he_id).expect("valid half-edge");
            let u_top = vert_remap[&u];
            let v_top = vert_remap[&v];
            let owner = &self.faces[he.face.0 as usize];
            new_faces.push(FaceSpec {
                verts: vec![u.0, v.0, v_top, u_top],
                material_slot: owner.material_slot,
                smooth_group: owner.smooth_group,
            });
            // Preserve rim attributes onto the extruded cap rim edge too.
            let old_attrs = self.edges[he.edge.0 as usize].attrs;
            if old_attrs != EdgeAttrs::default() {
                edge_attrs.insert(ordered_pair(u_top, v_top), old_attrs);
            }
        }

        let rebuilt = Self::from_parts(new_vertices, new_faces, &edge_attrs)?;
        rebuilt.validate()?;
        *self = rebuilt;
        Ok(cap_face_ids)
    }

    /// Insets the selected face island by `amount` (`0.0 < amount < 1.0`) with an optional
    /// normal push/pull `depth`, creating clean border frame quads and returning the new
    /// inset cap [`FaceId`]s.
    pub fn inset_faces(
        &mut self,
        faces: &[FaceId],
        amount: f32,
        depth: f32,
    ) -> Result<Vec<FaceId>, String> {
        if !amount.is_finite() || amount <= 0.0 || amount >= 1.0 {
            return Err("inset amount must be strictly between 0.0 and 1.0".to_string());
        }
        if !depth.is_finite() {
            return Err("inset depth must be finite".to_string());
        }
        let selected = self.dedup_valid_faces(faces)?;
        let selected_set: HashSet<FaceId> = selected.iter().copied().collect();

        let mut avg_n = Vec3::ZERO;
        let mut boundary_hes: Vec<HalfEdgeId> = Vec::new();
        let mut selected_verts: HashSet<VertId> = HashSet::new();

        for &fid in &selected {
            avg_n += self.face_normal(fid);
            for he_id in self.face_half_edges(fid) {
                let he = &self.half_edges[he_id.0 as usize];
                selected_verts.insert(he.origin);
                let is_island_boundary = match he.twin {
                    None => true,
                    Some(tid) => !selected_set.contains(&self.half_edges[tid.0 as usize].face),
                };
                if is_island_boundary {
                    boundary_hes.push(he_id);
                }
            }
        }

        if boundary_hes.is_empty() {
            return Err("cannot inset a closed shell with no island boundary".to_string());
        }

        let island_normal = avg_n.normalize_or(Vec3::Y);
        let island_center: Vec3 = selected_verts
            .iter()
            .map(|v| self.vertices[v.0 as usize].position)
            .sum::<Vec3>()
            / selected_verts.len() as f32;
        let island_uv: [f32; 2] = {
            let (mut su, mut sv) = (0.0f32, 0.0f32);
            for v in &selected_verts {
                su += self.vertices[v.0 as usize].uv[0];
                sv += self.vertices[v.0 as usize].uv[1];
            }
            let n = selected_verts.len() as f32;
            [su / n, sv / n]
        };

        let mut anchored_verts: HashSet<VertId> = HashSet::new();
        for &he_id in &boundary_hes {
            let he = &self.half_edges[he_id.0 as usize];
            anchored_verts.insert(he.origin);
            if let Some(dst) = self.half_edge_dest(he_id) {
                anchored_verts.insert(dst);
            }
        }
        for fi in 0..self.faces.len() {
            let fid = FaceId(fi as u32);
            if !selected_set.contains(&fid) {
                for v in self.face_vertices(fid) {
                    if selected_verts.contains(&v) {
                        anchored_verts.insert(v);
                    }
                }
            }
        }

        let mut new_vertices = self.vertices.clone();
        let mut vert_remap: HashMap<VertId, u32> = HashMap::new();

        for &v in &selected_verts {
            let orig = &self.vertices[v.0 as usize];
            let inset_pos = orig.position.lerp(island_center, amount) + island_normal * depth;
            let inset_uv = [
                orig.uv[0] + (island_uv[0] - orig.uv[0]) * amount,
                orig.uv[1] + (island_uv[1] - orig.uv[1]) * amount,
            ];
            if anchored_verts.contains(&v) {
                let new_id = new_vertices.len() as u32;
                new_vertices.push(PolyVertex {
                    position: inset_pos,
                    uv: inset_uv,
                });
                vert_remap.insert(v, new_id);
            } else {
                new_vertices[v.0 as usize] = PolyVertex {
                    position: inset_pos,
                    uv: inset_uv,
                };
                vert_remap.insert(v, v.0);
            }
        }

        let edge_attrs = self.collect_edge_attrs_map();
        let mut new_faces: Vec<FaceSpec> =
            Vec::with_capacity(self.faces.len() + boundary_hes.len());
        let mut inset_cap_ids = Vec::with_capacity(selected.len());

        for fi in 0..self.faces.len() {
            let fid = FaceId(fi as u32);
            let poly = &self.faces[fi];
            let loop_verts = self.face_vertices(fid);
            if selected_set.contains(&fid) {
                let mapped: Vec<u32> = loop_verts.iter().map(|v| vert_remap[v]).collect();
                inset_cap_ids.push(FaceId(new_faces.len() as u32));
                new_faces.push(FaceSpec {
                    verts: mapped,
                    material_slot: poly.material_slot,
                    smooth_group: poly.smooth_group,
                });
            } else {
                new_faces.push(FaceSpec {
                    verts: loop_verts.into_iter().map(|v| v.0).collect(),
                    material_slot: poly.material_slot,
                    smooth_group: poly.smooth_group,
                });
            }
        }

        for he_id in boundary_hes {
            let he = &self.half_edges[he_id.0 as usize];
            let u = he.origin;
            let v = self.half_edge_dest(he_id).expect("valid half-edge");
            let u_in = vert_remap[&u];
            let v_in = vert_remap[&v];
            let owner = &self.faces[he.face.0 as usize];
            new_faces.push(FaceSpec {
                verts: vec![u.0, v.0, v_in, u_in],
                material_slot: owner.material_slot,
                smooth_group: owner.smooth_group,
            });
        }

        let rebuilt = Self::from_parts(new_vertices, new_faces, &edge_attrs)?;
        rebuilt.validate()?;
        *self = rebuilt;
        Ok(inset_cap_ids)
    }

    /// Connects two open boundary vertex loops of equal length with aligned, minimal-twist
    /// quads assigned to `material_slot`, returning the newly created [`FaceId`]s.
    pub fn bridge_edge_loops(
        &mut self,
        loop_a: &[VertId],
        loop_b: &[VertId],
        material_slot: u32,
    ) -> Result<Vec<FaceId>, String> {
        let n = loop_a.len();
        if n < 3 {
            return Err("bridge loops must contain at least 3 vertices".to_string());
        }
        if loop_b.len() != n {
            return Err(format!(
                "bridge loop lengths must match (got {n} and {})",
                loop_b.len()
            ));
        }

        let mut seen_a = HashSet::new();
        for &v in loop_a {
            if (v.0 as usize) >= self.vertices.len() {
                return Err(format!("loop_a vertex {v:?} out of bounds"));
            }
            if !seen_a.insert(v) {
                return Err(format!("loop_a repeats vertex {v:?}"));
            }
        }
        let mut seen_b = HashSet::new();
        for &v in loop_b {
            if (v.0 as usize) >= self.vertices.len() {
                return Err(format!("loop_b vertex {v:?} out of bounds"));
            }
            if !seen_b.insert(v) {
                return Err(format!("loop_b repeats vertex {v:?}"));
            }
            if seen_a.contains(&v) {
                return Err(format!("loop_a and loop_b share vertex {v:?}"));
            }
        }

        // Orient each loop according to its existing open boundary half-edges.
        // For manifold twin compatibility, the bridge quad [a[i], a[i+1], b[i+1], b[i]]
        // needs existing loop_a boundary half-edges running a[i+1] -> a[i], and existing
        // loop_b boundary half-edges running b[i] -> b[i+1].
        let a_ring = self.orient_boundary_loop(loop_a, false)?;
        let b_ring = self.orient_boundary_loop(loop_b, true)?;

        // Pick cyclic shift of b_ring minimizing sum of squared edge lengths (minimal twist).
        let mut best_shift = 0usize;
        let mut best_cost = f32::INFINITY;
        for shift in 0..n {
            let mut cost = 0.0f32;
            for i in 0..n {
                let pa = self.vertices[a_ring[i].0 as usize].position;
                let pb = self.vertices[b_ring[(i + shift) % n].0 as usize].position;
                cost += pa.distance_squared(pb);
            }
            if cost < best_cost {
                best_cost = cost;
                best_shift = shift;
            }
        }

        let edge_attrs = self.collect_edge_attrs_map();
        let mut specs = self.collect_face_specs();
        let mut bridge_ids = Vec::with_capacity(n);

        for i in 0..n {
            let next_i = (i + 1) % n;
            let a0 = a_ring[i].0;
            let a1 = a_ring[next_i].0;
            let b0 = b_ring[(i + best_shift) % n].0;
            let b1 = b_ring[(next_i + best_shift) % n].0;
            bridge_ids.push(FaceId(specs.len() as u32));
            specs.push(FaceSpec {
                verts: vec![a0, a1, b1, b0],
                material_slot,
                smooth_group: 0,
            });
        }

        let rebuilt = Self::from_parts(self.vertices.clone(), specs, &edge_attrs)?;
        rebuilt.validate()?;
        *self = rebuilt;
        Ok(bridge_ids)
    }

    /// Merges vertices within `threshold` Euclidean distance, removes degenerate faces,
    /// rebuilds clean half-edge topology, and returns the number of vertices eliminated.
    pub fn weld_vertices(&mut self, threshold: f32) -> usize {
        if !threshold.is_finite() || threshold < 0.0 || self.vertices.len() < 2 {
            return 0;
        }
        let old_count = self.vertices.len();
        let cell = threshold.max(1e-6);
        let inv_cell = 1.0 / cell;
        let thresh_sq = threshold * threshold;

        let mut grid: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
        let mut parent: Vec<usize> = (0..old_count).collect();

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
            if ra != rb {
                if ra < rb {
                    parent[rb] = ra;
                } else {
                    parent[ra] = rb;
                }
            }
        }

        for (i, v) in self.vertices.iter().enumerate() {
            let gx = (f64::from(v.position.x) * f64::from(inv_cell)).floor() as i64;
            let gy = (f64::from(v.position.y) * f64::from(inv_cell)).floor() as i64;
            let gz = (f64::from(v.position.z) * f64::from(inv_cell)).floor() as i64;
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        if let Some(bucket) = grid.get(&[gx + dx, gy + dy, gz + dz]) {
                            for &j in bucket {
                                if v.position.distance_squared(self.vertices[j].position)
                                    <= thresh_sq
                                {
                                    union(&mut parent, i, j);
                                }
                            }
                        }
                    }
                }
            }
            grid.entry([gx, gy, gz]).or_default().push(i);
        }

        // Accumulate averaged position/UV per cluster.
        let mut root_to_new: HashMap<usize, u32> = HashMap::new();
        let mut pos_sums: Vec<DVec3> = Vec::new();
        let mut uv_sums: Vec<[f64; 2]> = Vec::new();
        let mut counts: Vec<u32> = Vec::new();
        let mut old_to_new: Vec<u32> = vec![0; old_count];

        for i in 0..old_count {
            let root = find(&mut parent, i);
            let nid = *root_to_new.entry(root).or_insert_with(|| {
                let next = pos_sums.len() as u32;
                pos_sums.push(DVec3::ZERO);
                uv_sums.push([0.0, 0.0]);
                counts.push(0);
                next
            });
            old_to_new[i] = nid;
            pos_sums[nid as usize] += self.vertices[i].position.as_dvec3();
            uv_sums[nid as usize][0] += f64::from(self.vertices[i].uv[0]);
            uv_sums[nid as usize][1] += f64::from(self.vertices[i].uv[1]);
            counts[nid as usize] += 1;
        }

        let merged_vertices: Vec<PolyVertex> = (0..pos_sums.len())
            .map(|i| {
                let inv = 1.0 / f64::from(counts[i]);
                PolyVertex {
                    position: (pos_sums[i] * inv).as_vec3(),
                    uv: [(uv_sums[i][0] * inv) as f32, (uv_sums[i][1] * inv) as f32],
                }
            })
            .collect();

        // Remap edge attributes, combining attributes if edges merge.
        let mut merged_attrs: HashMap<(u32, u32), EdgeAttrs> = HashMap::new();
        for ei in 0..self.edges.len() {
            let Some((u, v)) = self.edge_vertices(EdgeId(ei as u32)) else {
                continue;
            };
            let nu = old_to_new[u.0 as usize];
            let nv = old_to_new[v.0 as usize];
            if nu == nv {
                continue;
            }
            let attrs = self.edges[ei].attrs;
            let key = ordered_pair(nu, nv);
            merged_attrs
                .entry(key)
                .and_modify(|existing| {
                    existing.bevel_weight = existing.bevel_weight.max(attrs.bevel_weight);
                    existing.crease = existing.crease.max(attrs.crease);
                    existing.is_seam |= attrs.is_seam;
                    existing.is_sharp |= attrs.is_sharp;
                })
                .or_insert(attrs);
        }

        // Remap faces, dropping collapsed or duplicate-directed-edge degenerate faces.
        let mut new_faces: Vec<FaceSpec> = Vec::with_capacity(self.faces.len());
        let mut used_directed: HashSet<(u32, u32)> = HashSet::new();

        for fi in 0..self.faces.len() {
            let poly = &self.faces[fi];
            let raw = self.face_vertices(FaceId(fi as u32));
            let mut cleaned: Vec<u32> = Vec::with_capacity(raw.len());
            for v in raw {
                let mapped = old_to_new[v.0 as usize];
                if cleaned.last().copied() != Some(mapped) {
                    cleaned.push(mapped);
                }
            }
            while cleaned.len() > 1 && cleaned.first() == cleaned.last() {
                cleaned.pop();
            }
            if cleaned.len() < 3 {
                continue;
            }
            // Reject faces with non-adjacent repeated vertices (pinched bowtie face).
            let unique: HashSet<u32> = cleaned.iter().copied().collect();
            if unique.len() != cleaned.len() {
                continue;
            }
            let mut conflicts = false;
            for i in 0..cleaned.len() {
                let a = cleaned[i];
                let b = cleaned[(i + 1) % cleaned.len()];
                if used_directed.contains(&(a, b)) {
                    conflicts = true;
                    break;
                }
            }
            if conflicts {
                continue;
            }
            for i in 0..cleaned.len() {
                let a = cleaned[i];
                let b = cleaned[(i + 1) % cleaned.len()];
                used_directed.insert((a, b));
            }
            new_faces.push(FaceSpec {
                verts: cleaned,
                material_slot: poly.material_slot,
                smooth_group: poly.smooth_group,
            });
        }

        // Compact unused vertices if degenerate faces were dropped.
        let mut final_map: HashMap<u32, u32> = HashMap::new();
        let mut final_vertices: Vec<PolyVertex> = Vec::with_capacity(merged_vertices.len());
        for face in &mut new_faces {
            for vid in &mut face.verts {
                let next = *final_map.entry(*vid).or_insert_with(|| {
                    let id = final_vertices.len() as u32;
                    final_vertices.push(merged_vertices[*vid as usize].clone());
                    id
                });
                *vid = next;
            }
        }
        let mut final_attrs: HashMap<(u32, u32), EdgeAttrs> = HashMap::new();
        for ((a, b), attrs) in merged_attrs {
            if let (Some(&na), Some(&nb)) = (final_map.get(&a), final_map.get(&b)) {
                final_attrs.insert(ordered_pair(na, nb), attrs);
            }
        }

        if let Ok(rebuilt) = Self::from_parts(final_vertices, new_faces, &final_attrs) {
            if rebuilt.validate().is_ok() {
                let eliminated = old_count.saturating_sub(rebuilt.vertices.len());
                *self = rebuilt;
                return eliminated;
            }
        }
        0
    }

    /// Creates chamfer strips along the selected interior `edges`, scaled by `width` and
    /// each edge's [`EdgeAttrs::bevel_weight`] (edges with `bevel_weight == 0.0` default to
    /// multiplier `1.0` when explicitly passed).
    ///
    /// Handles single edges, edge loops, full-solid chamfers (creating corner polygons at
    /// vertices with 3+ beveled edges), and edges meeting open mesh boundaries. Returns the
    /// [`FaceId`]s of all newly generated bevel strip and corner faces.
    pub fn bevel_edges(&mut self, edges: &[EdgeId], width: f32) -> Result<Vec<FaceId>, String> {
        if !width.is_finite() || width <= 0.0 {
            return Err("bevel width must be finite and positive".to_string());
        }

        let mut bevel_widths: HashMap<EdgeId, f32> = HashMap::new();
        let mut ordered_edges: Vec<EdgeId> = Vec::new();
        for &eid in edges {
            let pe = self
                .edges
                .get(eid.0 as usize)
                .ok_or_else(|| format!("edge {eid:?} out of bounds"))?;
            if self.half_edges[pe.half_edge.0 as usize].twin.is_none() {
                // Only interior edges have two faces to chamfer across.
                continue;
            }
            if bevel_widths.contains_key(&eid) {
                continue;
            }
            let weight = if pe.attrs.bevel_weight > 0.0 {
                pe.attrs.bevel_weight
            } else {
                1.0
            };
            bevel_widths.insert(eid, width * weight);
            ordered_edges.push(eid);
        }

        if ordered_edges.is_empty() {
            return Err("no interior edges selected for bevel".to_string());
        }

        // Precompute edge lengths for safe chamfer clamping so faces never invert.
        let mut edge_len: Vec<f32> = vec![0.0; self.edges.len()];
        for (ei, len_slot) in edge_len.iter_mut().enumerate() {
            if let Some((u, v)) = self.edge_vertices(EdgeId(ei as u32)) {
                *len_slot = self.vertices[u.0 as usize]
                    .position
                    .distance(self.vertices[v.0 as usize].position);
            }
        }

        // For each vertex v, determine the replacement vertices per incident face corner (face, v),
        // plus any newly generated corner polygons or end-cap triangles.
        let mut new_vertices: Vec<PolyVertex> = Vec::new();
        // Maps (face_id, vert_id) -> 1 or 2 replacement vertex indices in face winding order.
        let mut corner_replacements: HashMap<(FaceId, VertId), Vec<u32>> = HashMap::new();
        // Maps (edge_id, vert_id) -> (vert_on_canonical_face_side, vert_on_twin_face_side).
        let mut bevel_edge_ends: HashMap<(EdgeId, VertId), (u32, u32)> = HashMap::new();
        let mut corner_faces: Vec<FaceSpec> = Vec::new();

        for vi in 0..self.vertices.len() {
            let vid = VertId(vi as u32);
            let inc_edges = &self.vertex_incident_edges[vi];
            let beveled_here: Vec<EdgeId> = inc_edges
                .iter()
                .copied()
                .filter(|e| bevel_widths.contains_key(e))
                .collect();

            if beveled_here.is_empty() {
                // Untouched vertex: keep verbatim.
                let nid = new_vertices.len() as u32;
                new_vertices.push(self.vertices[vi].clone());
                for &he_id in &self.vertex_outgoing_hes[vi] {
                    let fid = self.half_edges[he_id.0 as usize].face;
                    corner_replacements.insert((fid, vid), vec![nid]);
                }
                continue;
            }

            // Build the ordered fan of outgoing half-edges around `vid`.
            let (fan_hes, is_closed_fan) = self.vertex_fan_outgoing(vid);
            if fan_hes.is_empty() {
                continue;
            }

            let m = fan_hes.len();
            // In `fan_hes`, each `fan_hes[i]` leaves `vid` in face `f_i` along edge `e_out[i]`.
            // The incoming edge to `vid` in `f_i` is `prev(fan_hes[i]).edge`.
            // When `is_closed_fan`, `e_out[i]` is shared between `f_i` (outgoing) and `f_{(i+1)%m}` (incoming).
            // When `!is_closed_fan`, `f_0`'s incoming edge is a boundary edge and `f_{m-1}`'s outgoing edge is a boundary edge.
            let p = self.vertices[vi].position;
            let base_uv = self.vertices[vi].uv;

            let slide_along = |edge: EdgeId, dist: f32| -> (Vec3, [f32; 2]) {
                let (a, b) = self.edge_vertices(edge).expect("valid edge");
                let other = if a == vid { b } else { a };
                let p_other = self.vertices[other.0 as usize].position;
                let uv_other = self.vertices[other.0 as usize].uv;
                let len = edge_len[edge.0 as usize].max(1e-6);
                let clamped = dist.min(0.45 * len);
                let t = clamped / len;
                (
                    p.lerp(p_other, t),
                    [
                        base_uv[0] + (uv_other[0] - base_uv[0]) * t,
                        base_uv[1] + (uv_other[1] - base_uv[1]) * t,
                    ],
                )
            };

            if is_closed_fan {
                let beveled_indices: Vec<usize> = (0..m)
                    .filter(|&i| {
                        bevel_widths.contains_key(&self.half_edges[fan_hes[i].0 as usize].edge)
                    })
                    .collect();
                let k = beveled_indices.len();

                if k == 1 {
                    // Exactly one beveled edge at an interior vertex.
                    let bi = beveled_indices[0];
                    let e_bev = self.half_edges[fan_hes[bi].0 as usize].edge;
                    let w = bevel_widths[&e_bev];

                    // Rotate fan so `bi` is index 0: f_0 has outgoing e_bev, f_1 has incoming e_bev.
                    let f = |offset: usize| -> HalfEdgeId { fan_hes[(bi + offset) % m] };
                    let f0_he = f(0);
                    let f1_he = f(1);
                    let e_prev_f0 =
                        self.half_edges[self.half_edges[f0_he.0 as usize].prev.0 as usize].edge;
                    let e_out_f1 = self.half_edges[f1_he.0 as usize].edge;

                    let (p0, uv0) = slide_along(e_prev_f0, w);
                    let (p1, uv1) = slide_along(e_out_f1, w);
                    let v0_id = new_vertices.len() as u32;
                    new_vertices.push(PolyVertex {
                        position: p0,
                        uv: uv0,
                    });
                    let v1_id = new_vertices.len() as u32;
                    new_vertices.push(PolyVertex {
                        position: p1,
                        uv: uv1,
                    });

                    let f0 = self.half_edges[f0_he.0 as usize].face;
                    let f1 = self.half_edges[f1_he.0 as usize].face;
                    corner_replacements.insert((f0, vid), vec![v0_id]);
                    corner_replacements.insert((f1, vid), vec![v1_id]);

                    // Record bevel quad endpoints for (e_bev, vid).
                    self.record_bevel_end(&mut bevel_edge_ends, e_bev, vid, f0, v0_id, v1_id);

                    if m == 3 {
                        // Single opposite face absorbs the chamfer segment directly (e.g. cube corner).
                        let f2 = self.half_edges[f(2).0 as usize].face;
                        corner_replacements.insert((f2, vid), vec![v1_id, v0_id]);
                    } else {
                        // Keep original vertex for intermediate faces and emit end-cap triangle.
                        let v_orig = new_vertices.len() as u32;
                        new_vertices.push(self.vertices[vi].clone());

                        let f2 = self.half_edges[f(2).0 as usize].face;
                        corner_replacements.insert((f2, vid), vec![v1_id, v_orig]);

                        for offset in 3..(m - 1) {
                            let fm = self.half_edges[f(offset).0 as usize].face;
                            corner_replacements.insert((fm, vid), vec![v_orig]);
                        }

                        let f_last = self.half_edges[f(m - 1).0 as usize].face;
                        corner_replacements.insert((f_last, vid), vec![v_orig, v0_id]);

                        let cap_mat = self.faces[f0.0 as usize].material_slot;
                        corner_faces.push(FaceSpec {
                            verts: vec![v1_id, v0_id, v_orig],
                            material_slot: cap_mat,
                            smooth_group: 0,
                        });
                    }
                } else {
                    // k >= 2 beveled edges partition the closed fan into k contiguous sectors.
                    // Sector r spans faces from (beveled_indices[r] + 1) ..= beveled_indices[(r + 1) % k].
                    let mut sector_verts: Vec<u32> = Vec::with_capacity(k);

                    for r in 0..k {
                        let start_bev = beveled_indices[r];
                        let end_bev = beveled_indices[(r + 1) % k];
                        let e_start = self.half_edges[fan_hes[start_bev].0 as usize].edge;
                        let e_end = self.half_edges[fan_hes[end_bev].0 as usize].edge;
                        let w_start = bevel_widths[&e_start];
                        let w_end = bevel_widths[&e_end];

                        let mut sector_faces: Vec<usize> = Vec::new();
                        let mut idx = (start_bev + 1) % m;
                        loop {
                            sector_faces.push(idx);
                            if idx == end_bev {
                                break;
                            }
                            idx = (idx + 1) % m;
                        }

                        let (pos, uv) = if sector_faces.len() == 1 {
                            // Single face bounded by two beveled edges: offset along both edges.
                            let (p_a, uv_a) = slide_along(e_start, w_end);
                            let (p_b, uv_b) = slide_along(e_end, w_start);
                            (
                                p + (p_a - p) + (p_b - p),
                                [
                                    base_uv[0] + (uv_a[0] - base_uv[0]) + (uv_b[0] - base_uv[0]),
                                    base_uv[1] + (uv_a[1] - base_uv[1]) + (uv_b[1] - base_uv[1]),
                                ],
                            )
                        } else {
                            // Multiple faces separated by internal non-beveled edges:
                            // slide along the average of internal non-beveled edges in this sector.
                            let internal_count = sector_faces.len() - 1;
                            let avg_w = 0.5 * (w_start + w_end);
                            let mut sum_p = Vec3::ZERO;
                            let mut sum_uv = [0.0f32; 2];
                            for &fi_idx in &sector_faces[..internal_count] {
                                let e_int = self.half_edges[fan_hes[fi_idx].0 as usize].edge;
                                let (pi, uvi) = slide_along(e_int, avg_w);
                                sum_p += pi;
                                sum_uv[0] += uvi[0];
                                sum_uv[1] += uvi[1];
                            }
                            let inv = 1.0 / internal_count as f32;
                            (sum_p * inv, [sum_uv[0] * inv, sum_uv[1] * inv])
                        };

                        let sid = new_vertices.len() as u32;
                        new_vertices.push(PolyVertex { position: pos, uv });
                        sector_verts.push(sid);

                        for &fi_idx in &sector_faces {
                            let fid = self.half_edges[fan_hes[fi_idx].0 as usize].face;
                            corner_replacements.insert((fid, vid), vec![sid]);
                        }
                    }

                    // Record bevel edge endpoints across adjacent sectors.
                    for (r, &bev_idx) in beveled_indices.iter().enumerate() {
                        let e_bev = self.half_edges[fan_hes[bev_idx].0 as usize].edge;
                        let f_before = self.half_edges[fan_hes[bev_idx].0 as usize].face;
                        let s_before = (r + k - 1) % k;
                        let s_after = r;
                        self.record_bevel_end(
                            &mut bevel_edge_ends,
                            e_bev,
                            vid,
                            f_before,
                            sector_verts[s_before],
                            sector_verts[s_after],
                        );
                    }

                    // For k >= 3, emit the outward CCW corner polygon (reverse sector order).
                    if k >= 3 {
                        let first_face =
                            self.half_edges[fan_hes[beveled_indices[0]].0 as usize].face;
                        let corner_verts: Vec<u32> = sector_verts.into_iter().rev().collect();
                        corner_faces.push(FaceSpec {
                            verts: corner_verts,
                            material_slot: self.faces[first_face.0 as usize].material_slot,
                            smooth_group: 0,
                        });
                    }
                }
            } else {
                // Open boundary vertex: fan_hes[0..m] is an open chain of faces.
                // Internal edges between fan_hes[i] and fan_hes[i+1] are for i in 0..(m-1).
                let mut split_points: Vec<usize> = Vec::new();
                for (i, &he_id) in fan_hes.iter().enumerate().take(m.saturating_sub(1)) {
                    let e = self.half_edges[he_id.0 as usize].edge;
                    if bevel_widths.contains_key(&e) {
                        split_points.push(i);
                    }
                }

                // Partition 0..m into open sectors separated by `split_points`.
                let mut sector_ranges: Vec<(usize, usize)> = Vec::new();
                let mut start_idx = 0usize;
                for &sp in &split_points {
                    sector_ranges.push((start_idx, sp));
                    start_idx = sp + 1;
                }
                sector_ranges.push((start_idx, m - 1));

                let mut sector_verts: Vec<u32> = Vec::with_capacity(sector_ranges.len());
                for (r, &(s_begin, s_end)) in sector_ranges.iter().enumerate() {
                    let (pos, uv) = if r == 0 {
                        // First open sector: slide along the leading boundary edge of fan_hes[0].
                        let e_b = self.half_edges
                            [self.half_edges[fan_hes[0].0 as usize].prev.0 as usize]
                            .edge;
                        let e_split = self.half_edges[fan_hes[s_end].0 as usize].edge;
                        slide_along(e_b, bevel_widths[&e_split])
                    } else if r + 1 == sector_ranges.len() {
                        // Last open sector: slide along the trailing boundary edge of fan_hes[m-1].
                        let e_b = self.half_edges[fan_hes[m - 1].0 as usize].edge;
                        let e_split = self.half_edges[fan_hes[s_begin - 1].0 as usize].edge;
                        slide_along(e_b, bevel_widths[&e_split])
                    } else {
                        // Middle sector bounded by two beveled edges.
                        let e_l = self.half_edges[fan_hes[s_begin - 1].0 as usize].edge;
                        let e_r = self.half_edges[fan_hes[s_end].0 as usize].edge;
                        if s_begin == s_end {
                            let (pa, uva) = slide_along(e_l, bevel_widths[&e_r]);
                            let (pb, uvb) = slide_along(e_r, bevel_widths[&e_l]);
                            (
                                p + (pa - p) + (pb - p),
                                [
                                    base_uv[0] + (uva[0] - base_uv[0]) + (uvb[0] - base_uv[0]),
                                    base_uv[1] + (uva[1] - base_uv[1]) + (uvb[1] - base_uv[1]),
                                ],
                            )
                        } else {
                            let avg_w = 0.5 * (bevel_widths[&e_l] + bevel_widths[&e_r]);
                            let e_mid = self.half_edges[fan_hes[s_begin].0 as usize].edge;
                            slide_along(e_mid, avg_w)
                        }
                    };

                    let sid = new_vertices.len() as u32;
                    new_vertices.push(PolyVertex { position: pos, uv });
                    sector_verts.push(sid);

                    for &he_id in &fan_hes[s_begin..=s_end] {
                        let fid = self.half_edges[he_id.0 as usize].face;
                        corner_replacements.insert((fid, vid), vec![sid]);
                    }
                }

                for (r, &sp) in split_points.iter().enumerate() {
                    let e_bev = self.half_edges[fan_hes[sp].0 as usize].edge;
                    let f_before = self.half_edges[fan_hes[sp].0 as usize].face;
                    self.record_bevel_end(
                        &mut bevel_edge_ends,
                        e_bev,
                        vid,
                        f_before,
                        sector_verts[r],
                        sector_verts[r + 1],
                    );
                }
            }
        }

        // Rebuild original faces with replaced corner vertices.
        let mut new_faces: Vec<FaceSpec> =
            Vec::with_capacity(self.faces.len() + ordered_edges.len() + corner_faces.len());
        for fi in 0..self.faces.len() {
            let fid = FaceId(fi as u32);
            let poly = &self.faces[fi];
            let mut verts = Vec::new();
            for v in self.face_vertices(fid) {
                if let Some(repl) = corner_replacements.get(&(fid, v)) {
                    verts.extend_from_slice(repl);
                }
            }
            new_faces.push(FaceSpec {
                verts,
                material_slot: poly.material_slot,
                smooth_group: poly.smooth_group,
            });
        }

        // Emit chamfer quads for each beveled edge.
        let mut added_face_ids: Vec<FaceId> =
            Vec::with_capacity(ordered_edges.len() + corner_faces.len());
        for &eid in &ordered_edges {
            let he0_id = self.edges[eid.0 as usize].half_edge;
            let he0 = &self.half_edges[he0_id.0 as usize];
            let u = he0.origin;
            let v = self.half_edge_dest(he0_id).expect("valid half-edge");
            let (u_f0, u_f1) = bevel_edge_ends[&(eid, u)];
            let (v_f0, v_f1) = bevel_edge_ends[&(eid, v)];
            // f0 traverses u_f0 -> v_f0, so chamfer quad traverses v_f0 -> u_f0 -> u_f1 -> v_f1.
            added_face_ids.push(FaceId(new_faces.len() as u32));
            new_faces.push(FaceSpec {
                verts: vec![v_f0, u_f0, u_f1, v_f1],
                material_slot: self.faces[he0.face.0 as usize].material_slot,
                smooth_group: 0,
            });
        }

        // Append corner polygons / end-cap triangles.
        for cf in corner_faces {
            added_face_ids.push(FaceId(new_faces.len() as u32));
            new_faces.push(cf);
        }

        let rebuilt = Self::from_parts(new_vertices, new_faces, &HashMap::new())?;
        rebuilt.validate()?;
        *self = rebuilt;
        Ok(added_face_ids)
    }

    /// Exports a triangulated render mesh with hard/smooth vertex normal splits across
    /// `is_sharp` edges, `is_seam` edges, material slot boundaries, smoothing group
    /// changes, and dihedral angles exceeding `auto_smooth_deg`.
    pub fn to_render_triangles(&self, auto_smooth_deg: f32) -> RenderTriMesh {
        let f_count = self.faces.len();
        if f_count == 0 {
            return RenderTriMesh {
                positions: Vec::new(),
                normals: Vec::new(),
                uvs: Vec::new(),
                indices: Vec::new(),
                triangle_materials: Vec::new(),
            };
        }

        let threshold = auto_smooth_deg.clamp(0.0, 180.0);
        let mut face_normals = Vec::with_capacity(f_count);
        let mut face_areas = Vec::with_capacity(f_count);
        for fi in 0..f_count {
            let fid = FaceId(fi as u32);
            face_normals.push(self.face_normal(fid));
            face_areas.push(self.face_area(fid).max(1e-8));
        }

        // Precompute hard-split flag for every undirected edge.
        let mut is_split_edge = vec![false; self.edges.len()];
        for (ei, pe) in self.edges.iter().enumerate() {
            let he = &self.half_edges[pe.half_edge.0 as usize];
            let Some(tid) = he.twin else {
                is_split_edge[ei] = true;
                continue;
            };
            let f0 = he.face.0 as usize;
            let f1 = self.half_edges[tid.0 as usize].face.0 as usize;
            let attrs = pe.attrs;
            let dihedral = face_normals[f0]
                .dot(face_normals[f1])
                .clamp(-1.0, 1.0)
                .acos()
                .to_degrees();
            is_split_edge[ei] = attrs.is_sharp
                || attrs.is_seam
                || self.faces[f0].material_slot != self.faces[f1].material_slot
                || self.faces[f0].smooth_group != self.faces[f1].smooth_group
                || dihedral > threshold;
        }

        // Partition each vertex's incident faces into smooth fans connected across non-split edges.
        let mut positions = Vec::new();
        let mut normals = Vec::new();
        let mut uvs = Vec::new();
        let mut corner_vertex: HashMap<(FaceId, VertId), u32> = HashMap::new();

        for vi in 0..self.vertices.len() {
            let vid = VertId(vi as u32);
            let outgoing = &self.vertex_outgoing_hes[vi];
            if outgoing.is_empty() {
                continue;
            }
            let inc_faces: Vec<FaceId> = outgoing
                .iter()
                .map(|&he_id| self.half_edges[he_id.0 as usize].face)
                .collect();

            // Build local adjacency among `inc_faces` across non-split edges incident to `vid`.
            let mut face_to_local: HashMap<FaceId, usize> = HashMap::new();
            for (idx, &fid) in inc_faces.iter().enumerate() {
                face_to_local.insert(fid, idx);
            }
            let mut adj: Vec<Vec<usize>> = vec![Vec::new(); inc_faces.len()];
            for &eid in &self.vertex_incident_edges[vi] {
                if is_split_edge[eid.0 as usize] {
                    continue;
                }
                let ef = self.edge_faces(eid);
                if ef.len() == 2 {
                    if let (Some(&a), Some(&b)) =
                        (face_to_local.get(&ef[0]), face_to_local.get(&ef[1]))
                    {
                        adj[a].push(b);
                        adj[b].push(a);
                    }
                }
            }

            let mut visited = vec![false; inc_faces.len()];
            for start in 0..inc_faces.len() {
                if visited[start] {
                    continue;
                }
                let mut stack = vec![start];
                visited[start] = true;
                let mut group = Vec::new();
                while let Some(cur) = stack.pop() {
                    group.push(inc_faces[cur]);
                    for &nbr in &adj[cur] {
                        if !visited[nbr] {
                            visited[nbr] = true;
                            stack.push(nbr);
                        }
                    }
                }

                // Compute area-weighted smooth normal across this fan.
                let mut accum = DVec3::ZERO;
                for &fid in &group {
                    accum += face_normals[fid.0 as usize].as_dvec3()
                        * f64::from(face_areas[fid.0 as usize]);
                }
                let len = accum.length();
                let smooth_n = if len.is_finite() && len > 1e-12 {
                    (accum / len).as_vec3()
                } else {
                    face_normals[group[0].0 as usize]
                };

                let out_idx = positions.len() as u32;
                positions.push(self.vertices[vi].position);
                normals.push(smooth_n);
                uvs.push(self.vertices[vi].uv);

                for fid in group {
                    corner_vertex.insert((fid, vid), out_idx);
                }
            }
        }

        let mut indices = Vec::new();
        let mut triangle_materials = Vec::new();

        for fi in 0..f_count {
            let fid = FaceId(fi as u32);
            let verts = self.face_vertices(fid);
            if verts.len() < 3 {
                continue;
            }
            let mat = self.faces[fi].material_slot;
            let tris = triangulate_polygon(&verts, &self.vertices, face_normals[fi]);
            for [va, vb, vc] in tris {
                indices.push(corner_vertex[&(fid, va)]);
                indices.push(corner_vertex[&(fid, vb)]);
                indices.push(corner_vertex[&(fid, vc)]);
                triangle_materials.push(mat);
            }
        }

        RenderTriMesh {
            positions,
            normals,
            uvs,
            indices,
            triangle_materials,
        }
    }

    /// Extracts smooth [`rndr_motion::SculptVertex`] records and polygon face index lists
    /// ready to construct an [`rndr_motion::SculptMesh`].
    pub fn to_sculpt_parts(&self) -> (Vec<rndr_motion::SculptVertex>, Vec<Vec<u32>>) {
        let smooth_normals = self.compute_smooth_vertex_normals();
        let vertices = self
            .vertices
            .iter()
            .zip(smooth_normals)
            .map(|(v, normal)| rndr_motion::SculptVertex {
                position: v.position,
                normal,
                uv: v.uv,
                mask: 0.0,
            })
            .collect();
        let faces = (0..self.faces.len())
            .map(|fi| {
                self.face_vertices(FaceId(fi as u32))
                    .into_iter()
                    .map(|v| v.0)
                    .collect()
            })
            .collect();
        (vertices, faces)
    }

    /// Converts this half-edge mesh directly into an [`rndr_motion::SculptMesh`]
    /// preserving polygon faces and smooth vertex normals.
    pub fn to_sculpt_mesh(&self) -> rndr_motion::SculptMesh {
        let (vertices, faces) = self.to_sculpt_parts();
        rndr_motion::SculptMesh::from_parts(vertices, faces)
    }

    // -------------------------------------------------------------------------
    // Internal helpers
    // -------------------------------------------------------------------------

    fn from_parts(
        vertices: Vec<PolyVertex>,
        face_specs: Vec<FaceSpec>,
        edge_attrs_map: &HashMap<(u32, u32), EdgeAttrs>,
    ) -> Result<Self, String> {
        let v_count = vertices.len();
        for (i, v) in vertices.iter().enumerate() {
            if !v.position.is_finite() || !v.uv[0].is_finite() || !v.uv[1].is_finite() {
                return Err(format!("vertex {i} has non-finite coordinates"));
            }
        }

        let mut half_edges: Vec<HalfEdge> = Vec::new();
        let mut edges: Vec<PolyEdge> = Vec::new();
        let mut faces: Vec<PolyFace> = Vec::with_capacity(face_specs.len());
        let mut directed_map: HashMap<(u32, u32), HalfEdgeId> = HashMap::new();
        let mut vertex_incident_edges: Vec<Vec<EdgeId>> = vec![Vec::new(); v_count];
        let mut vertex_outgoing_hes: Vec<Vec<HalfEdgeId>> = vec![Vec::new(); v_count];

        for (fi, spec) in face_specs.iter().enumerate() {
            let n = spec.verts.len();
            if n < 3 {
                return Err(format!("face {fi} has fewer than 3 vertices ({n})"));
            }
            let mut seen = HashSet::with_capacity(n);
            for &vid in &spec.verts {
                if (vid as usize) >= v_count {
                    return Err(format!("face {fi} references out-of-bounds vertex {vid}"));
                }
                if !seen.insert(vid) {
                    return Err(format!("face {fi} contains duplicate vertex {vid}"));
                }
            }

            let fid = FaceId(fi as u32);
            let base_he = half_edges.len() as u32;
            faces.push(PolyFace {
                half_edge: HalfEdgeId(base_he),
                material_slot: spec.material_slot,
                smooth_group: spec.smooth_group,
            });

            for i in 0..n {
                let u = spec.verts[i];
                let v = spec.verts[(i + 1) % n];
                if directed_map.contains_key(&(u, v)) {
                    return Err(format!(
                        "non-manifold directed edge ({u} -> {v}) shared by multiple faces"
                    ));
                }

                let he_id = HalfEdgeId(base_he + i as u32);
                let next_id = HalfEdgeId(base_he + ((i + 1) % n) as u32);
                let prev_id = HalfEdgeId(base_he + ((i + n - 1) % n) as u32);

                let (twin, edge_id) = if let Some(&twin_id) = directed_map.get(&(v, u)) {
                    let existing_edge = half_edges[twin_id.0 as usize].edge;
                    if half_edges[twin_id.0 as usize].twin.is_some() {
                        return Err(format!("edge ({u}, {v}) exceeds manifold valence 2"));
                    }
                    half_edges[twin_id.0 as usize].twin = Some(he_id);
                    (Some(twin_id), existing_edge)
                } else {
                    let eid = EdgeId(edges.len() as u32);
                    let attrs = edge_attrs_map
                        .get(&ordered_pair(u, v))
                        .copied()
                        .unwrap_or_default();
                    edges.push(PolyEdge {
                        half_edge: he_id,
                        attrs,
                    });
                    vertex_incident_edges[u as usize].push(eid);
                    vertex_incident_edges[v as usize].push(eid);
                    (None, eid)
                };

                directed_map.insert((u, v), he_id);
                vertex_outgoing_hes[u as usize].push(he_id);
                half_edges.push(HalfEdge {
                    origin: VertId(u),
                    twin,
                    next: next_id,
                    prev: prev_id,
                    face: fid,
                    edge: edge_id,
                });
            }
        }

        Ok(Self {
            vertices,
            edges,
            half_edges,
            faces,
            vertex_incident_edges,
            vertex_outgoing_hes,
        })
    }

    fn collect_edge_attrs_map(&self) -> HashMap<(u32, u32), EdgeAttrs> {
        let mut map = HashMap::new();
        for (ei, pe) in self.edges.iter().enumerate() {
            if pe.attrs != EdgeAttrs::default() {
                if let Some((u, v)) = self.edge_vertices(EdgeId(ei as u32)) {
                    map.insert(ordered_pair(u.0, v.0), pe.attrs);
                }
            }
        }
        map
    }

    fn collect_face_specs(&self) -> Vec<FaceSpec> {
        (0..self.faces.len())
            .map(|fi| {
                let poly = &self.faces[fi];
                FaceSpec {
                    verts: self
                        .face_vertices(FaceId(fi as u32))
                        .into_iter()
                        .map(|v| v.0)
                        .collect(),
                    material_slot: poly.material_slot,
                    smooth_group: poly.smooth_group,
                }
            })
            .collect()
    }

    fn dedup_valid_faces(&self, faces: &[FaceId]) -> Result<Vec<FaceId>, String> {
        if faces.is_empty() {
            return Err("no faces selected".to_string());
        }
        let mut seen = HashSet::new();
        let mut out = Vec::with_capacity(faces.len());
        for &fid in faces {
            if (fid.0 as usize) >= self.faces.len() {
                return Err(format!("face {fid:?} out of bounds"));
            }
            if seen.insert(fid) {
                out.push(fid);
            }
        }
        Ok(out)
    }

    fn face_area(&self, face: FaceId) -> f32 {
        let verts = self.face_vertices(face);
        if verts.len() < 3 {
            return 0.0;
        }
        let p0 = self.vertices[verts[0].0 as usize].position.as_dvec3();
        let mut sum = DVec3::ZERO;
        for k in 1..(verts.len() - 1) {
            let p1 = self.vertices[verts[k].0 as usize].position.as_dvec3();
            let p2 = self.vertices[verts[k + 1].0 as usize].position.as_dvec3();
            sum += (p1 - p0).cross(p2 - p0);
        }
        (sum.length() * 0.5) as f32
    }

    fn compute_smooth_vertex_normals(&self) -> Vec<Vec3> {
        let mut accum = vec![DVec3::ZERO; self.vertices.len()];
        for fi in 0..self.faces.len() {
            let verts = self.face_vertices(FaceId(fi as u32));
            if verts.len() < 3 {
                continue;
            }
            let p0 = self.vertices[verts[0].0 as usize].position.as_dvec3();
            for k in 1..(verts.len() - 1) {
                let p1 = self.vertices[verts[k].0 as usize].position.as_dvec3();
                let p2 = self.vertices[verts[k + 1].0 as usize].position.as_dvec3();
                let w = (p1 - p0).cross(p2 - p0);
                accum[verts[0].0 as usize] += w;
                accum[verts[k].0 as usize] += w;
                accum[verts[k + 1].0 as usize] += w;
            }
        }
        accum
            .into_iter()
            .map(|n| {
                let len = n.length();
                if len.is_finite() && len > 1e-12 {
                    (n / len).as_vec3()
                } else {
                    Vec3::Y
                }
            })
            .collect()
    }

    /// Walks straight through valence-4 interior vertices (or straight valence-3 boundary
    /// vertices when `is_boundary_walk` is true) starting from `start_he`.
    fn walk_edge_loop_dir(
        &self,
        start_he: HalfEdgeId,
        is_boundary_walk: bool,
        visited: &mut HashSet<EdgeId>,
    ) -> Vec<EdgeId> {
        let mut out = Vec::new();
        let mut cur = start_he;

        while let Some(v) = self.half_edge_dest(cur) {
            let valence = self.vertex_incident_edges[v.0 as usize].len();

            let next_he = if is_boundary_walk {
                // Continue along an open boundary through straight (valence 3) vertices.
                if valence != 3 {
                    break;
                }
                self.next_boundary_half_edge_from(v, self.half_edges[cur.0 as usize].edge)
            } else {
                // Interior straight-through step requires valence 4 with all interior edges.
                if valence != 4 {
                    break;
                }
                let h1 = self.half_edges[cur.0 as usize].next;
                let Some(t1) = self.half_edges[h1.0 as usize].twin else {
                    break;
                };
                let h2 = self.half_edges[t1.0 as usize].next;
                // Ensure the opposite vertex fan is closed (not a boundary).
                if self.half_edges[h2.0 as usize].twin.is_none() {
                    break;
                }
                Some(h2)
            };

            let Some(nh) = next_he else {
                break;
            };
            let next_edge = self.half_edges[nh.0 as usize].edge;
            if !visited.insert(next_edge) {
                break;
            }
            out.push(next_edge);
            cur = nh;
        }
        out
    }

    fn walk_boundary_loop_backward(
        &self,
        start_he: HalfEdgeId,
        visited: &mut HashSet<EdgeId>,
    ) -> Vec<EdgeId> {
        let mut out = Vec::new();
        let mut cur = start_he;

        loop {
            let v = self.half_edges[cur.0 as usize].origin;
            if self.vertex_incident_edges[v.0 as usize].len() != 3 {
                break;
            }
            let cur_edge = self.half_edges[cur.0 as usize].edge;
            // Find the other boundary half-edge ending at `v`.
            let prev_he = self.prev_boundary_half_edge_into(v, cur_edge);
            let Some(ph) = prev_he else {
                break;
            };
            let prev_edge = self.half_edges[ph.0 as usize].edge;
            if !visited.insert(prev_edge) {
                break;
            }
            out.push(prev_edge);
            cur = ph;
        }
        out
    }

    fn next_boundary_half_edge_from(&self, v: VertId, exclude: EdgeId) -> Option<HalfEdgeId> {
        for &he_id in &self.vertex_outgoing_hes[v.0 as usize] {
            let he = &self.half_edges[he_id.0 as usize];
            if he.twin.is_none() && he.edge != exclude {
                return Some(he_id);
            }
        }
        None
    }

    fn prev_boundary_half_edge_into(&self, v: VertId, exclude: EdgeId) -> Option<HalfEdgeId> {
        for &eid in &self.vertex_incident_edges[v.0 as usize] {
            if eid == exclude {
                continue;
            }
            let he_id = self.edges[eid.0 as usize].half_edge;
            let he = &self.half_edges[he_id.0 as usize];
            if he.twin.is_none() && self.half_edge_dest(he_id) == Some(v) {
                return Some(he_id);
            }
        }
        None
    }

    fn walk_edge_ring_dir(
        &self,
        start_he: HalfEdgeId,
        visited: &mut HashSet<EdgeId>,
    ) -> Vec<EdgeId> {
        let mut out = Vec::new();
        let mut cur = start_he;

        loop {
            let face = self.half_edges[cur.0 as usize].face;
            let loop_hes = self.face_half_edges(face);
            if loop_hes.len() != 4 {
                break;
            }
            let opp = self.half_edges[self.half_edges[cur.0 as usize].next.0 as usize].next;
            let opp_edge = self.half_edges[opp.0 as usize].edge;
            if !visited.insert(opp_edge) {
                break;
            }
            out.push(opp_edge);
            let Some(twin) = self.half_edges[opp.0 as usize].twin else {
                break;
            };
            cur = twin;
        }
        out
    }

    fn orient_boundary_loop(
        &self,
        verts: &[VertId],
        want_same_dir_as_existing: bool,
    ) -> Result<Vec<VertId>, String> {
        let n = verts.len();
        let mut forward_matches = 0usize;
        let mut backward_matches = 0usize;

        for i in 0..n {
            let u = verts[i];
            let v = verts[(i + 1) % n];
            let mut found_dir: Option<bool> = None;
            for &eid in &self.vertex_incident_edges[u.0 as usize] {
                let he_id = self.edges[eid.0 as usize].half_edge;
                let he = &self.half_edges[he_id.0 as usize];
                let dst = self.half_edge_dest(he_id).expect("valid half-edge");
                if (he.origin == u && dst == v) || (he.origin == v && dst == u) {
                    if he.twin.is_some() {
                        return Err(format!(
                            "bridge edge ({u:?}, {v:?}) is not an open boundary edge"
                        ));
                    }
                    found_dir = Some(he.origin == u && dst == v);
                    break;
                }
            }
            match found_dir {
                Some(true) => forward_matches += 1,
                Some(false) => backward_matches += 1,
                None => {
                    return Err(format!(
                        "bridge loop vertices {u:?} and {v:?} are not connected by a boundary edge"
                    ));
                }
            }
        }

        if forward_matches == n {
            if want_same_dir_as_existing {
                Ok(verts.to_vec())
            } else {
                let mut rev = verts.to_vec();
                rev.reverse();
                Ok(rev)
            }
        } else if backward_matches == n {
            if want_same_dir_as_existing {
                let mut rev = verts.to_vec();
                rev.reverse();
                Ok(rev)
            } else {
                Ok(verts.to_vec())
            }
        } else {
            Err("bridge loop boundary edges do not have consistent winding".to_string())
        }
    }

    /// Returns the ordered outgoing half-edges around `vid` in `twin -> next` order,
    /// along with whether the fan is closed (interior vertex) or open (boundary vertex).
    fn vertex_fan_outgoing(&self, vid: VertId) -> (Vec<HalfEdgeId>, bool) {
        let outgoing = &self.vertex_outgoing_hes[vid.0 as usize];
        if outgoing.is_empty() {
            return (Vec::new(), false);
        }

        // If `vid` lies on a boundary, start at the outgoing half-edge whose incoming `prev`
        // half-edge has `twin == None`.
        let mut start = outgoing[0];
        let mut is_boundary = false;
        for &he_id in outgoing {
            let prev_id = self.half_edges[he_id.0 as usize].prev;
            if self.half_edges[prev_id.0 as usize].twin.is_none() {
                start = he_id;
                is_boundary = true;
                break;
            }
        }

        let mut fan = Vec::with_capacity(outgoing.len());
        let mut cur = start;
        let limit = outgoing.len() + 1;
        for _ in 0..limit {
            fan.push(cur);
            let Some(twin_id) = self.half_edges[cur.0 as usize].twin else {
                // Reached the trailing boundary edge.
                return (fan, false);
            };
            let next_out = self.half_edges[twin_id.0 as usize].next;
            if next_out == start {
                return (fan, !is_boundary);
            }
            cur = next_out;
        }
        (fan, !is_boundary)
    }

    fn record_bevel_end(
        &self,
        map: &mut HashMap<(EdgeId, VertId), (u32, u32)>,
        edge: EdgeId,
        vid: VertId,
        face_before: FaceId,
        v_before: u32,
        v_after: u32,
    ) {
        let canonical_face = self.half_edges[self.edges[edge.0 as usize].half_edge.0 as usize].face;
        if face_before == canonical_face {
            map.insert((edge, vid), (v_before, v_after));
        } else {
            map.insert((edge, vid), (v_after, v_before));
        }
    }

    /// Merges multiple transformed or raw meshes into a single [`HalfEdgeMesh`].
    ///
    /// Disconnected solids (chain links, kitbash parts, cloth panels) stay as
    /// separate manifold shells inside one mesh. A negative-determinant transform
    /// flips winding so mirrored instances keep outward normals.
    pub fn merge_meshes(parts: &[(HalfEdgeMesh, Mat4)]) -> Result<Self, String> {
        let mut vertices = Vec::new();
        let mut faces = Vec::new();
        let mut edge_attrs: HashMap<(u32, u32), EdgeAttrs> = HashMap::new();

        for (mesh, xform) in parts {
            let base_v = vertices.len() as u32;
            let flip_winding = xform.determinant() < 0.0;

            for v in &mesh.vertices {
                let pos = xform.transform_point3(v.position);
                if !pos.is_finite() {
                    return Err("transformed mesh produced non-finite vertex position".to_string());
                }
                vertices.push(PolyVertex {
                    position: pos,
                    uv: v.uv,
                });
            }

            for fi in 0..mesh.faces.len() {
                let poly = &mesh.faces[fi];
                let mut fverts: Vec<u32> = mesh
                    .face_vertices(FaceId(fi as u32))
                    .into_iter()
                    .map(|v| base_v + v.0)
                    .collect();
                if flip_winding {
                    fverts.reverse();
                }
                faces.push(FaceSpec {
                    verts: fverts,
                    material_slot: poly.material_slot,
                    smooth_group: poly.smooth_group,
                });
            }

            for (ei, pe) in mesh.edges.iter().enumerate() {
                if pe.attrs != EdgeAttrs::default() {
                    if let Some((u, v)) = mesh.edge_vertices(EdgeId(ei as u32)) {
                        edge_attrs.insert(ordered_pair(base_v + u.0, base_v + v.0), pe.attrs);
                    }
                }
            }
        }

        let merged = Self::from_parts(vertices, faces, &edge_attrs)?;
        merged.validate()?;
        Ok(merged)
    }
}

// =============================================================================
// Non-Destructive Modifier Stack
// =============================================================================

/// Principal coordinate axis used by symmetry and radial array modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SymmetryAxis {
    /// World X axis (`X = 0` mirror plane).
    X,
    /// World Y axis (`Y = 0` mirror plane).
    Y,
    /// World Z axis (`Z = 0` mirror plane).
    Z,
}

impl SymmetryAxis {
    fn unit_vec(self) -> Vec3 {
        match self {
            Self::X => Vec3::X,
            Self::Y => Vec3::Y,
            Self::Z => Vec3::Z,
        }
    }

    fn coord(self, v: Vec3) -> f32 {
        match self {
            Self::X => v.x,
            Self::Y => v.y,
            Self::Z => v.z,
        }
    }

    fn mirror(self, v: Vec3) -> Vec3 {
        match self {
            Self::X => Vec3::new(-v.x, v.y, v.z),
            Self::Y => Vec3::new(v.x, -v.y, v.z),
            Self::Z => Vec3::new(v.x, v.y, -v.z),
        }
    }
}

/// A single non-destructive geometric modifier evaluated inside a [`ModifierStack`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Modifier {
    /// Mirrors geometry across the `axis = 0` plane and welds centerline vertices.
    Mirror {
        /// Symmetry plane normal axis.
        axis: SymmetryAxis,
        /// Distance threshold for welding vertices along the symmetry plane.
        weld_threshold: f32,
    },
    /// Shells open surfaces into closed double-sided solid plates of `thickness`.
    Solidify {
        /// Shell thickness in mesh units.
        thickness: f32,
    },
    /// Chamfers edges by `width`, optionally restricting to weighted edges.
    Bevel {
        /// Base chamfer width.
        width: f32,
        /// When `true`, only bevels edges with `bevel_weight > 0.0`.
        only_weighted: bool,
    },
    /// Catmull-Clark quad subdivision respecting per-edge `crease` weights.
    Subdivide {
        /// Number of subdivision iterations (`0` is a no-op).
        levels: u32,
    },
    /// Repeats geometry linearly `count` times spaced by `offset`.
    LinearArray {
        /// Total copy count including the original.
        count: u32,
        /// Per-step translation offset.
        offset: Vec3,
    },
    /// Repeats geometry `count` times evenly around `axis` through the origin.
    RadialArray {
        /// Total copy count distributed evenly across a full revolution.
        count: u32,
        /// Axis of rotation passing through the origin.
        axis: SymmetryAxis,
    },
    /// Edge chips, dents, and noise-based surface roughening for metal, stone, and wood.
    Weather {
        /// Edge-chip strength in `0.0..=1.0`.
        chip: f32,
        /// Dent strength in `0.0..=1.0`.
        dent: f32,
        /// High-frequency roughness amplitude in mesh units.
        rough: f32,
        /// Deterministic seed for chips, dents, and noise.
        seed: u32,
    },
    /// Emboss or deboss a relief pattern onto faces that look along `direction`.
    Carve {
        /// Procedural pattern, or a grayscale height field when [`CarvePattern::HeightMap`].
        pattern: crate::hard_surface::CarvePattern,
        /// Push vertices out (`Emboss`) or in (`Deboss`).
        mode: crate::hard_surface::CarveMode,
        /// World-space projection origin on the target surface.
        origin: Vec3,
        /// Projection direction (typically the outward face normal).
        direction: Vec3,
        /// World-space half-width of the relief stamp.
        extent: f32,
        /// Signed displacement scale in mesh units.
        strength: f32,
        /// Optional grayscale height samples in row-major `0.0..=1.0`.
        height_map: Vec<f32>,
        /// Height-map width in texels (`0` when unused).
        height_width: u32,
        /// Height-map height in texels (`0` when unused).
        height_height: u32,
    },
}

/// Non-destructive modifier stack over an immutable base [`HalfEdgeMesh`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModifierStack {
    /// Base control cage, untouched by [`Self::evaluate`].
    pub base: HalfEdgeMesh,
    /// Ordered `(modifier, enabled)` entries evaluated sequentially.
    pub modifiers: Vec<(Modifier, bool)>,
}

impl ModifierStack {
    /// Creates an empty modifier stack around `base`.
    pub fn new(base: HalfEdgeMesh) -> Self {
        Self {
            base,
            modifiers: Vec::new(),
        }
    }

    /// Appends an enabled modifier to the end of the stack.
    pub fn push(&mut self, modifier: Modifier) {
        self.modifiers.push((modifier, true));
    }

    /// Enables or disables the modifier at `index`.
    pub fn set_enabled(&mut self, index: usize, enabled: bool) -> Result<(), String> {
        let entry = self
            .modifiers
            .get_mut(index)
            .ok_or_else(|| format!("modifier index {index} out of bounds"))?;
        entry.1 = enabled;
        Ok(())
    }

    /// Evaluates all enabled modifiers in order, returning a new validated [`HalfEdgeMesh`]
    /// while leaving `self.base` completely untouched.
    pub fn evaluate(&self) -> Result<HalfEdgeMesh, String> {
        let mut current = self.base.clone();
        for (modifier, enabled) in &self.modifiers {
            if !*enabled {
                continue;
            }
            current = apply_modifier(&current, modifier)?;
        }
        current.validate()?;
        Ok(current)
    }
}

fn apply_modifier(mesh: &HalfEdgeMesh, modifier: &Modifier) -> Result<HalfEdgeMesh, String> {
    match modifier {
        Modifier::Mirror {
            axis,
            weld_threshold,
        } => apply_mirror(mesh, *axis, *weld_threshold),
        Modifier::Solidify { thickness } => apply_solidify(mesh, *thickness),
        Modifier::Bevel {
            width,
            only_weighted,
        } => apply_bevel_modifier(mesh, *width, *only_weighted),
        Modifier::Subdivide { levels } => apply_subdivide(mesh, *levels),
        Modifier::LinearArray { count, offset } => apply_linear_array(mesh, *count, *offset),
        Modifier::RadialArray { count, axis } => apply_radial_array(mesh, *count, *axis),
        Modifier::Weather {
            chip,
            dent,
            rough,
            seed,
        } => crate::hard_surface::apply_weather(
            mesh,
            &crate::hard_surface::WeatherSpec {
                chip: *chip,
                dent: *dent,
                rough: *rough,
                seed: *seed,
            },
        ),
        Modifier::Carve {
            pattern,
            mode,
            origin,
            direction,
            extent,
            strength,
            height_map,
            height_width,
            height_height,
        } => crate::hard_surface::apply_carve(
            mesh,
            &crate::hard_surface::CarveSpec {
                pattern: *pattern,
                mode: *mode,
                origin: *origin,
                direction: *direction,
                extent: *extent,
                strength: *strength,
                height_map: height_map.clone(),
                height_width: *height_width,
                height_height: *height_height,
            },
        ),
    }
}

fn apply_mirror(
    mesh: &HalfEdgeMesh,
    axis: SymmetryAxis,
    weld_threshold: f32,
) -> Result<HalfEdgeMesh, String> {
    if !weld_threshold.is_finite() || weld_threshold < 0.0 {
        return Err("mirror weld_threshold must be finite and non-negative".to_string());
    }
    let plane_eps = weld_threshold.max(1e-6);

    // Filter out any faces lying entirely on the symmetry plane so mirroring a capped
    // half-solid produces a clean watertight shell without internal coplanar faces.
    let mut kept_faces: Vec<FaceId> = Vec::with_capacity(mesh.face_count());
    for fi in 0..mesh.face_count() {
        let fid = FaceId(fi as u32);
        let verts = mesh.face_vertices(fid);
        let on_plane = verts
            .iter()
            .all(|v| axis.coord(mesh.vertices[v.0 as usize].position).abs() <= plane_eps);
        if !on_plane {
            kept_faces.push(fid);
        }
    }
    if kept_faces.is_empty() {
        return Ok(mesh.clone());
    }

    let orig_v_count = mesh.vertices.len() as u32;
    let mut vertices = Vec::with_capacity(mesh.vertices.len() * 2);
    vertices.extend(mesh.vertices.iter().cloned());
    for v in &mesh.vertices {
        vertices.push(PolyVertex {
            position: axis.mirror(v.position),
            uv: v.uv,
        });
    }

    let mut specs = Vec::with_capacity(kept_faces.len() * 2);
    for &fid in &kept_faces {
        let poly = &mesh.faces[fid.0 as usize];
        let orig: Vec<u32> = mesh.face_vertices(fid).into_iter().map(|v| v.0).collect();
        let mirrored: Vec<u32> = orig.iter().rev().map(|&v| orig_v_count + v).collect();
        specs.push(FaceSpec {
            verts: orig,
            material_slot: poly.material_slot,
            smooth_group: poly.smooth_group,
        });
        specs.push(FaceSpec {
            verts: mirrored,
            material_slot: poly.material_slot,
            smooth_group: poly.smooth_group,
        });
    }

    let mut edge_attrs = mesh.collect_edge_attrs_map();
    let orig_attrs: Vec<((u32, u32), EdgeAttrs)> =
        edge_attrs.iter().map(|(&k, &v)| (k, v)).collect();
    for ((u, v), attrs) in orig_attrs {
        edge_attrs.insert(ordered_pair(orig_v_count + u, orig_v_count + v), attrs);
    }

    let mut combined = HalfEdgeMesh::from_parts(vertices, specs, &edge_attrs)?;
    if weld_threshold > 0.0 {
        combined.weld_vertices(weld_threshold);
    }
    combined.validate()?;
    Ok(combined)
}

fn apply_solidify(mesh: &HalfEdgeMesh, thickness: f32) -> Result<HalfEdgeMesh, String> {
    if !thickness.is_finite() {
        return Err("solidify thickness must be finite".to_string());
    }
    if thickness.abs() < 1e-7 {
        return Ok(mesh.clone());
    }

    let v_count = mesh.vertices.len();
    let normals = mesh.compute_smooth_vertex_normals();

    // Ensure the top shell always lies on the +normal side of the back shell so outward
    // winding stays consistent for both positive and negative thickness values.
    let (top_shift, back_shift) = if thickness > 0.0 {
        (0.0f32, -thickness)
    } else {
        (-thickness, 0.0f32)
    };

    let mut vertices = Vec::with_capacity(v_count * 2);
    for (v, &n) in mesh.vertices.iter().zip(&normals) {
        vertices.push(PolyVertex {
            position: v.position + n * top_shift,
            uv: v.uv,
        });
    }
    for (v, &n) in mesh.vertices.iter().zip(&normals) {
        vertices.push(PolyVertex {
            position: v.position + n * back_shift,
            uv: v.uv,
        });
    }

    let offset = v_count as u32;
    let mut specs = Vec::with_capacity(mesh.face_count() * 2);
    for fi in 0..mesh.face_count() {
        let poly = &mesh.faces[fi];
        let front: Vec<u32> = mesh
            .face_vertices(FaceId(fi as u32))
            .into_iter()
            .map(|v| v.0)
            .collect();
        let back: Vec<u32> = front.iter().rev().map(|&v| offset + v).collect();
        specs.push(FaceSpec {
            verts: front,
            material_slot: poly.material_slot,
            smooth_group: poly.smooth_group,
        });
        specs.push(FaceSpec {
            verts: back,
            material_slot: poly.material_slot,
            smooth_group: poly.smooth_group,
        });
    }

    // Stitch all open boundary half-edges with outward-facing rim quads.
    for (hi, he) in mesh.half_edges.iter().enumerate() {
        if he.twin.is_some() {
            continue;
        }
        let u = he.origin.0;
        let v = mesh
            .half_edge_dest(HalfEdgeId(hi as u32))
            .expect("valid half-edge")
            .0;
        let owner = &mesh.faces[he.face.0 as usize];
        specs.push(FaceSpec {
            verts: vec![v, u, offset + u, offset + v],
            material_slot: owner.material_slot,
            smooth_group: owner.smooth_group,
        });
    }

    let mut edge_attrs = mesh.collect_edge_attrs_map();
    let orig_attrs: Vec<((u32, u32), EdgeAttrs)> =
        edge_attrs.iter().map(|(&k, &v)| (k, v)).collect();
    for ((u, v), attrs) in orig_attrs {
        edge_attrs.insert(ordered_pair(offset + u, offset + v), attrs);
    }

    let solid = HalfEdgeMesh::from_parts(vertices, specs, &edge_attrs)?;
    solid.validate()?;
    Ok(solid)
}

fn apply_bevel_modifier(
    mesh: &HalfEdgeMesh,
    width: f32,
    only_weighted: bool,
) -> Result<HalfEdgeMesh, String> {
    if !width.is_finite() || width <= 0.0 {
        return Ok(mesh.clone());
    }
    let mut target: Vec<EdgeId> = Vec::new();
    for (ei, pe) in mesh.edges.iter().enumerate() {
        if mesh.half_edges[pe.half_edge.0 as usize].twin.is_none() {
            continue;
        }
        let select = if only_weighted {
            pe.attrs.bevel_weight > 0.0
        } else {
            pe.attrs.bevel_weight > 0.0 || pe.attrs.is_sharp
        };
        if select {
            target.push(EdgeId(ei as u32));
        }
    }
    if target.is_empty() && !only_weighted {
        for (ei, pe) in mesh.edges.iter().enumerate() {
            if mesh.half_edges[pe.half_edge.0 as usize].twin.is_some() {
                target.push(EdgeId(ei as u32));
            }
        }
    }
    if target.is_empty() {
        return Ok(mesh.clone());
    }
    let mut out = mesh.clone();
    out.bevel_edges(&target, width)?;
    Ok(out)
}

fn apply_subdivide(mesh: &HalfEdgeMesh, levels: u32) -> Result<HalfEdgeMesh, String> {
    let mut current = mesh.clone();
    for _ in 0..levels {
        let next_vertices = current
            .vertex_count()
            .saturating_add(current.edges().len())
            .saturating_add(current.face_count());
        if next_vertices > crate::sculpt_surface::MAX_SCULPT_VERTEX_BUDGET {
            return Err(format!(
                "poly subdivision exceeded the {} vertex budget",
                crate::sculpt_surface::MAX_SCULPT_VERTEX_BUDGET
            ));
        }
        current = subdivide_catmull_clark_creased(&current)?;
    }
    Ok(current)
}

fn subdivide_catmull_clark_creased(mesh: &HalfEdgeMesh) -> Result<HalfEdgeMesh, String> {
    let v_count = mesh.vertices.len();
    let e_count = mesh.edges.len();
    let f_count = mesh.faces.len();
    if v_count == 0 || f_count == 0 {
        return Ok(mesh.clone());
    }

    // 1. Face points.
    let mut face_points = Vec::with_capacity(f_count);
    let mut face_uvs = Vec::with_capacity(f_count);
    for fi in 0..f_count {
        let verts = mesh.face_vertices(FaceId(fi as u32));
        let inv = 1.0 / verts.len() as f32;
        let mut p = Vec3::ZERO;
        let mut uv = [0.0f32; 2];
        for v in &verts {
            p += mesh.vertices[v.0 as usize].position;
            uv[0] += mesh.vertices[v.0 as usize].uv[0];
            uv[1] += mesh.vertices[v.0 as usize].uv[1];
        }
        face_points.push(p * inv);
        face_uvs.push([uv[0] * inv, uv[1] * inv]);
    }

    // 2. Edge points (semi-sharp crease blending).
    let mut edge_points = Vec::with_capacity(e_count);
    let mut edge_uvs = Vec::with_capacity(e_count);
    let mut edge_mids = Vec::with_capacity(e_count);
    for ei in 0..e_count {
        let eid = EdgeId(ei as u32);
        let (u, v) = mesh.edge_vertices(eid).expect("valid edge");
        let pu = mesh.vertices[u.0 as usize].position;
        let pv = mesh.vertices[v.0 as usize].position;
        let uvu = mesh.vertices[u.0 as usize].uv;
        let uvv = mesh.vertices[v.0 as usize].uv;
        let mid_p = (pu + pv) * 0.5;
        let mid_uv = [(uvu[0] + uvv[0]) * 0.5, (uvu[1] + uvv[1]) * 0.5];
        edge_mids.push(mid_p);

        let ef = mesh.edge_faces(eid);
        let crease = mesh.edges[ei].attrs.crease.clamp(0.0, 1.0);
        if ef.len() == 2 && crease < 1.0 {
            let smooth_p =
                (pu + pv + face_points[ef[0].0 as usize] + face_points[ef[1].0 as usize]) * 0.25;
            let smooth_uv = [
                (uvu[0] + uvv[0] + face_uvs[ef[0].0 as usize][0] + face_uvs[ef[1].0 as usize][0])
                    * 0.25,
                (uvu[1] + uvv[1] + face_uvs[ef[0].0 as usize][1] + face_uvs[ef[1].0 as usize][1])
                    * 0.25,
            ];
            edge_points.push(smooth_p.lerp(mid_p, crease));
            edge_uvs.push([
                smooth_uv[0] + (mid_uv[0] - smooth_uv[0]) * crease,
                smooth_uv[1] + (mid_uv[1] - smooth_uv[1]) * crease,
            ]);
        } else {
            edge_points.push(mid_p);
            edge_uvs.push(mid_uv);
        }
    }

    // 3. Updated original vertex points (respecting boundary and creased edges).
    let mut new_vertices = Vec::with_capacity(v_count + f_count + e_count);
    for vi in 0..v_count {
        let vid = VertId(vi as u32);
        let p = mesh.vertices[vi].position;
        let uv = mesh.vertices[vi].uv;
        let inc_edges = &mesh.vertex_incident_edges[vi];
        let inc_faces: Vec<FaceId> = mesh.vertex_outgoing_hes[vi]
            .iter()
            .map(|&he_id| mesh.half_edges[he_id.0 as usize].face)
            .collect();

        let mut boundary_nbrs = Vec::new();
        let mut creased_nbrs: Vec<(Vec3, f32)> = Vec::new();
        for &eid in inc_edges {
            let (a, b) = mesh.edge_vertices(eid).expect("valid edge");
            let other = if a == vid { b } else { a };
            let other_p = mesh.vertices[other.0 as usize].position;
            let he = &mesh.half_edges[mesh.edges[eid.0 as usize].half_edge.0 as usize];
            if he.twin.is_none() {
                boundary_nbrs.push(other_p);
            } else if mesh.edges[eid.0 as usize].attrs.crease > 0.0 {
                creased_nbrs.push((other_p, mesh.edges[eid.0 as usize].attrs.crease));
            }
        }

        let new_p = if !boundary_nbrs.is_empty() {
            if boundary_nbrs.len() == 2 {
                (boundary_nbrs[0] + p * 6.0 + boundary_nbrs[1]) * 0.125
            } else {
                p
            }
        } else if inc_faces.is_empty() || inc_edges.is_empty() {
            p
        } else {
            let n = inc_edges.len() as f32;
            let f_avg: Vec3 = inc_faces
                .iter()
                .map(|fid| face_points[fid.0 as usize])
                .sum::<Vec3>()
                / inc_faces.len() as f32;
            let r_avg: Vec3 = inc_edges
                .iter()
                .map(|eid| edge_mids[eid.0 as usize])
                .sum::<Vec3>()
                / n;
            let smooth_p = (f_avg + r_avg * 2.0 + p * (n - 3.0)) / n;

            if creased_nbrs.len() == 2 {
                let crease_p = (creased_nbrs[0].0 + p * 6.0 + creased_nbrs[1].0) * 0.125;
                let w = ((creased_nbrs[0].1 + creased_nbrs[1].1) * 0.5).clamp(0.0, 1.0);
                smooth_p.lerp(crease_p, w)
            } else if creased_nbrs.len() >= 3 {
                let w = (creased_nbrs.iter().map(|(_, c)| *c).sum::<f32>()
                    / creased_nbrs.len() as f32)
                    .clamp(0.0, 1.0);
                smooth_p.lerp(p, w)
            } else {
                smooth_p
            }
        };

        new_vertices.push(PolyVertex {
            position: new_p,
            uv,
        });
    }

    let face_vert_base = v_count as u32;
    for fi in 0..f_count {
        new_vertices.push(PolyVertex {
            position: face_points[fi],
            uv: face_uvs[fi],
        });
    }

    let edge_vert_base = (v_count + f_count) as u32;
    for ei in 0..e_count {
        new_vertices.push(PolyVertex {
            position: edge_points[ei],
            uv: edge_uvs[ei],
        });
    }

    // 4. Propagate parent edge attributes onto split child edges.
    let mut child_attrs: HashMap<(u32, u32), EdgeAttrs> = HashMap::new();
    for (ei, pe) in mesh.edges.iter().enumerate() {
        if pe.attrs != EdgeAttrs::default() {
            if let Some((u, v)) = mesh.edge_vertices(EdgeId(ei as u32)) {
                let mid_v = edge_vert_base + ei as u32;
                child_attrs.insert(ordered_pair(u.0, mid_v), pe.attrs);
                child_attrs.insert(ordered_pair(mid_v, v.0), pe.attrs);
            }
        }
    }

    // 5. Split each k-gon face into k quad faces.
    let mut new_faces = Vec::new();
    for fi in 0..f_count {
        let fid = FaceId(fi as u32);
        let poly = &mesh.faces[fi];
        let hes = mesh.face_half_edges(fid);
        let k = hes.len();
        let fv = face_vert_base + fi as u32;
        for i in 0..k {
            let cur_he = &mesh.half_edges[hes[i].0 as usize];
            let prev_he = &mesh.half_edges[hes[(i + k - 1) % k].0 as usize];
            let v_curr = cur_he.origin.0;
            let e_next = edge_vert_base + cur_he.edge.0;
            let e_prev = edge_vert_base + prev_he.edge.0;
            new_faces.push(FaceSpec {
                verts: vec![v_curr, e_next, fv, e_prev],
                material_slot: poly.material_slot,
                smooth_group: poly.smooth_group,
            });
        }
    }

    let subdivided = HalfEdgeMesh::from_parts(new_vertices, new_faces, &child_attrs)?;
    subdivided.validate()?;
    Ok(subdivided)
}

fn apply_linear_array(
    mesh: &HalfEdgeMesh,
    count: u32,
    offset: Vec3,
) -> Result<HalfEdgeMesh, String> {
    if !offset.is_finite() {
        return Err("linear array offset must be finite".to_string());
    }
    if count <= 1 {
        return Ok(mesh.clone());
    }
    let parts: Vec<(HalfEdgeMesh, Mat4)> = (0..count)
        .map(|i| (mesh.clone(), Mat4::from_translation(offset * (i as f32))))
        .collect();
    HalfEdgeMesh::merge_meshes(&parts)
}

fn apply_radial_array(
    mesh: &HalfEdgeMesh,
    count: u32,
    axis: SymmetryAxis,
) -> Result<HalfEdgeMesh, String> {
    if count <= 1 {
        return Ok(mesh.clone());
    }
    let axis_vec = axis.unit_vec();
    let step = TAU / count as f32;
    let parts: Vec<(HalfEdgeMesh, Mat4)> = (0..count)
        .map(|i| {
            let rot = Quat::from_axis_angle(axis_vec, step * (i as f32));
            (mesh.clone(), Mat4::from_quat(rot))
        })
        .collect();
    HalfEdgeMesh::merge_meshes(&parts)
}

// =============================================================================
// Kitbash Asset Library & Pivot Hierarchy
// =============================================================================

/// A reusable hard-surface kitbash mesh asset with a local transform pivot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KitbashPart {
    /// Unique part name referenced by [`AssemblyNode::part_name`].
    pub name: String,
    /// Local pivot origin subtracted before applying node scale/rotation/translation.
    pub pivot: Vec3,
    /// Half-edge mesh geometry for this part.
    pub mesh: HalfEdgeMesh,
}

/// One instance node in a hierarchical [`KitbashAssembly`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AssemblyNode {
    /// Human-readable node name (e.g. `"UpperArm"`).
    pub name: String,
    /// Name of the [`KitbashPart`] instanced at this node.
    pub part_name: String,
    /// Optional index of the parent node in [`KitbashAssembly::nodes`].
    pub parent: Option<usize>,
    /// Local translation relative to `parent` (or world origin if root).
    pub translation: Vec3,
    /// Local rotation quaternion relative to `parent`.
    pub rotation: Quat,
    /// Local non-uniform scale relative to `parent`.
    pub scale: Vec3,
}

/// Reusable kitbash library and parent-child node hierarchy for modular hard-surface assemblies.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct KitbashAssembly {
    /// Registered reusable kitbash parts keyed by name.
    pub parts: BTreeMap<String, KitbashPart>,
    /// Ordered hierarchy of placed assembly nodes.
    pub nodes: Vec<AssemblyNode>,
}

impl KitbashAssembly {
    /// Creates an empty kitbash assembly.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers or replaces a reusable [`KitbashPart`] in this assembly.
    pub fn add_part(&mut self, part: KitbashPart) {
        self.parts.insert(part.name.clone(), part);
    }

    /// Bridges an [`rndr_motion::Form`] CAD solid directly into a registered [`KitbashPart`].
    pub fn add_form_part(
        &mut self,
        name: impl Into<String>,
        pivot: Vec3,
        form: &rndr_motion::Form,
    ) -> Result<(), String> {
        let name = name.into();
        let mesh = HalfEdgeMesh::from_form(form)?;
        self.add_part(KitbashPart { name, pivot, mesh });
        Ok(())
    }

    /// Looks up a registered [`KitbashPart`] by name.
    pub fn get_part(&self, name: &str) -> Option<&KitbashPart> {
        self.parts.get(name)
    }

    /// Appends an [`AssemblyNode`] to the hierarchy and returns its node index.
    pub fn add_node(&mut self, node: AssemblyNode) -> Result<usize, String> {
        if let Some(parent) = node.parent {
            if parent >= self.nodes.len() {
                return Err(format!(
                    "parent node index {parent} out of bounds (current node count {})",
                    self.nodes.len()
                ));
            }
        }
        if !self.parts.contains_key(&node.part_name) {
            return Err(format!("unknown kitbash part '{}'", node.part_name));
        }
        let idx = self.nodes.len();
        self.nodes.push(node);
        Ok(idx)
    }

    /// Computes the composed world-space transform matrix for `node_index`.
    pub fn world_transform(&self, node_index: usize) -> Result<Mat4, String> {
        if node_index >= self.nodes.len() {
            return Err(format!("node index {node_index} out of bounds"));
        }
        let mut chain = Vec::new();
        let mut visited = HashSet::new();
        let mut cur = Some(node_index);
        while let Some(idx) = cur {
            if !visited.insert(idx) {
                return Err(format!("cycle detected in kitbash hierarchy at node {idx}"));
            }
            let node = self
                .nodes
                .get(idx)
                .ok_or_else(|| format!("invalid parent node index {idx}"))?;
            chain.push(node);
            cur = node.parent;
        }

        let mut world = Mat4::IDENTITY;
        for node in chain.into_iter().rev() {
            let rot = if node.rotation.length_squared() > 1e-12 {
                node.rotation.normalize()
            } else {
                Quat::IDENTITY
            };
            let local = Mat4::from_scale_rotation_translation(node.scale, rot, node.translation);
            world *= local;
        }
        Ok(world)
    }

    /// Flattens every node in the hierarchy (applying part pivots and inherited world
    /// transforms) into a single validated [`HalfEdgeMesh`].
    pub fn flatten_to_mesh(&self) -> Result<HalfEdgeMesh, String> {
        if self.nodes.is_empty() {
            return Err("cannot flatten an empty kitbash assembly".to_string());
        }
        let mut instances = Vec::with_capacity(self.nodes.len());
        for (idx, node) in self.nodes.iter().enumerate() {
            let part = self.parts.get(&node.part_name).ok_or_else(|| {
                format!(
                    "node '{}' references missing part '{}'",
                    node.name, node.part_name
                )
            })?;
            let world = self.world_transform(idx)?;
            let pivot_xform = world * Mat4::from_translation(-part.pivot);
            instances.push((part.mesh.clone(), pivot_xform));
        }
        HalfEdgeMesh::merge_meshes(&instances)
    }
}

// =============================================================================
// Geometry Utilities
// =============================================================================

fn ordered_pair(a: u32, b: u32) -> (u32, u32) {
    if a <= b {
        (a, b)
    } else {
        (b, a)
    }
}

fn spherical_uv(p: Vec3) -> [f32; 2] {
    let dir = p.normalize_or(Vec3::Y);
    let u = 0.5 + dir.z.atan2(dir.x) / TAU;
    let v = 0.5 - dir.y.clamp(-1.0, 1.0).asin() / PI;
    [u, v]
}

/// Triangulates a polygon loop (triangle, quad, or arbitrary n-gon) via ear clipping
/// projected onto `face_normal`, falling back to fan triangulation if nearly degenerate.
fn triangulate_polygon(
    verts: &[VertId],
    mesh_verts: &[PolyVertex],
    face_normal: Vec3,
) -> Vec<[VertId; 3]> {
    let n = verts.len();
    if n < 3 {
        return Vec::new();
    }
    if n == 3 {
        return vec![[verts[0], verts[1], verts[2]]];
    }
    if n == 4 {
        return vec![
            [verts[0], verts[1], verts[2]],
            [verts[0], verts[2], verts[3]],
        ];
    }

    // Build orthonormal 2D basis in the face plane.
    let normal = face_normal.normalize_or(Vec3::Y);
    let helper = if normal.y.abs() < 0.9 {
        Vec3::Y
    } else {
        Vec3::X
    };
    let tangent = helper.cross(normal).normalize_or(Vec3::X);
    let bitangent = normal.cross(tangent);

    let pts2d: Vec<Vec2> = verts
        .iter()
        .map(|v| {
            let p = mesh_verts[v.0 as usize].position;
            Vec2::new(p.dot(tangent), p.dot(bitangent))
        })
        .collect();

    let mut remaining: Vec<usize> = (0..n).collect();
    let mut tris = Vec::with_capacity(n - 2);

    while remaining.len() > 3 {
        let len = remaining.len();
        let mut clipped = false;
        for i in 0..len {
            let i_prev = remaining[(i + len - 1) % len];
            let i_curr = remaining[i];
            let i_next = remaining[(i + 1) % len];
            let a = pts2d[i_prev];
            let b = pts2d[i_curr];
            let c = pts2d[i_next];
            if (b - a).perp_dot(c - a) <= 1e-8 {
                continue;
            }
            let contains_other = remaining.iter().any(|&idx| {
                idx != i_prev
                    && idx != i_curr
                    && idx != i_next
                    && point_in_tri_2d(pts2d[idx], a, b, c)
            });
            if !contains_other {
                tris.push([verts[i_prev], verts[i_curr], verts[i_next]]);
                remaining.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            // Fallback to fan triangulation for collinear/degenerate remainder.
            for k in 1..(remaining.len() - 1) {
                tris.push([
                    verts[remaining[0]],
                    verts[remaining[k]],
                    verts[remaining[k + 1]],
                ]);
            }
            return tris;
        }
    }
    if remaining.len() == 3 {
        tris.push([
            verts[remaining[0]],
            verts[remaining[1]],
            verts[remaining[2]],
        ]);
    }
    tris
}

fn point_in_tri_2d(p: Vec2, a: Vec2, b: Vec2, c: Vec2) -> bool {
    let c1 = (b - a).perp_dot(p - a);
    let c2 = (c - b).perp_dot(p - b);
    let c3 = (a - c).perp_dot(p - c);
    c1 >= -1e-7 && c2 >= -1e-7 && c3 >= -1e-7
}

// =============================================================================
// Unit Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use rndr_motion::{Corner, Form, Make, Sketch};

    fn find_edge(mesh: &HalfEdgeMesh, u: VertId, v: VertId) -> EdgeId {
        let target = ordered_pair(u.0, v.0);
        for ei in 0..mesh.edge_count() {
            let eid = EdgeId(ei as u32);
            if let Some((a, b)) = mesh.edge_vertices(eid) {
                if ordered_pair(a.0, b.0) == target {
                    return eid;
                }
            }
        }
        panic!("edge ({u:?}, {v:?}) not found");
    }

    #[test]
    fn primitives_and_form_bridge_pass_validation() {
        let b = HalfEdgeMesh::box_mesh(Vec3::new(1.0, 2.0, 0.5));
        b.validate().expect("box_mesh should validate");
        assert_eq!(b.vertex_count(), 8);
        assert_eq!(b.face_count(), 6);
        assert_eq!(b.edge_count(), 12);
        assert_eq!(b.half_edge_count(), 24);
        assert_eq!(b.vertex_edges(VertId(0)).len(), 3);
        assert_eq!(b.edge_faces(EdgeId(0)).len(), 2);
        assert!((b.face_normal(FaceId(0)) - Vec3::Z).length() < 1e-5);
        assert!((b.face_center(FaceId(0)) - Vec3::new(0.0, 0.0, 0.5)).length() < 1e-5);

        let cyl = HalfEdgeMesh::cylinder_mesh(0.75, 2.0, 12);
        cyl.validate().expect("cylinder_mesh should validate");
        assert_eq!(cyl.vertex_count(), 24);
        assert_eq!(cyl.face_count(), 14);
        assert_eq!(cyl.edge_count(), 36);

        let grid = HalfEdgeMesh::grid_mesh(4, 3, [4.0, 3.0]);
        grid.validate().expect("grid_mesh should validate");
        assert_eq!(grid.vertex_count(), 20);
        assert_eq!(grid.face_count(), 12);
        assert!((grid.face_normal(FaceId(0)) - Vec3::Y).length() < 1e-5);

        // Extruded standing Form from a real rndr_motion::Sketch (beveled armor plate outline).
        let sketch = Sketch {
            outline: vec![
                Corner::sharp([-1.0, -0.5]),
                Corner::sharp([1.0, -0.5]),
                Corner::sharp([0.8, 0.5]),
                Corner::sharp([-0.8, 0.5]),
            ],
            holes: Vec::new(),
            make: Make::Standing,
            thick: 0.4,
            soft: 0.0,
        };
        let form = Form::new(sketch).expect("valid sketch");
        let from_extruded = HalfEdgeMesh::from_form(&form).expect("from_form extruded");
        from_extruded
            .validate()
            .expect("extruded Form half-edge mesh must validate");
        assert!(from_extruded.face_count() >= 12);
        assert!(from_extruded.vertex_count() >= 8);

        // Lathed / spun Form from a real rndr_motion::Sketch.
        let spun_sketch = Sketch {
            outline: vec![
                Corner::sharp([0.0, -0.6]),
                Corner::sharp([0.5, -0.5]),
                Corner::sharp([0.4, 0.5]),
                Corner::sharp([0.0, 0.6]),
            ],
            holes: Vec::new(),
            make: Make::Spun,
            thick: 1.0,
            soft: 0.0,
        };
        let spun_form = Form::new(spun_sketch).expect("valid spun sketch");
        let from_spun = HalfEdgeMesh::from_form(&spun_form).expect("from_form spun");
        from_spun
            .validate()
            .expect("spun Form half-edge mesh must validate");
        assert!(from_spun.face_count() >= 36);
    }

    #[test]
    fn edge_loop_and_edge_ring_selection_on_grid_and_cylinder() {
        // 4x3 grid: 5 columns (stride 5) x 4 rows of vertices.
        let grid = HalfEdgeMesh::grid_mesh(4, 3, [4.0, 3.0]);
        // Interior vertical edge between (x=2, z=1) -> vert 7 and (x=2, z=2) -> vert 12.
        let mid_v_edge = find_edge(&grid, VertId(7), VertId(12));
        let v_loop = grid.select_edge_loop(mid_v_edge);
        // Should traverse all 3 vertical segments in column x=2: (2-7), (7-12), (12-17).
        assert_eq!(v_loop.len(), 3);
        let expected_loop = vec![
            find_edge(&grid, VertId(2), VertId(7)),
            find_edge(&grid, VertId(7), VertId(12)),
            find_edge(&grid, VertId(12), VertId(17)),
        ];
        assert_eq!(
            v_loop.iter().copied().collect::<HashSet<_>>(),
            expected_loop.into_iter().collect::<HashSet<_>>()
        );

        // Edge ring from the same vertical edge should walk horizontally across all 4 columns
        // in row 1, collecting 5 parallel vertical edges: (5-10), (6-11), (7-12), (8-13), (9-14).
        let v_ring = grid.select_edge_ring(mid_v_edge);
        assert_eq!(v_ring.len(), 5);
        let expected_ring: HashSet<EdgeId> = (0..=4)
            .map(|ix| find_edge(&grid, VertId(5 + ix), VertId(10 + ix)))
            .collect();
        assert_eq!(
            v_ring.iter().copied().collect::<HashSet<_>>(),
            expected_ring
        );

        // Multi-ring cylinder (8 segments, 2 height rings): middle circumferential ring is a
        // closed valence-4 edge loop of length 8, and any vertical edge forms a closed ring of 8.
        let cyl = HalfEdgeMesh::cylinder_with_rings(1.0, 2.0, 8, 2);
        cyl.validate().expect("multi-ring cylinder valid");
        // Middle ring vertices are 8..16.
        let circ_edge = find_edge(&cyl, VertId(8), VertId(9));
        let circ_loop = cyl.select_edge_loop(circ_edge);
        assert_eq!(circ_loop.len(), 8);
        let expected_circ: HashSet<EdgeId> = (0..8)
            .map(|i| find_edge(&cyl, VertId(8 + i), VertId(8 + (i + 1) % 8)))
            .collect();
        assert_eq!(
            circ_loop.iter().copied().collect::<HashSet<_>>(),
            expected_circ
        );

        let vert_edge = find_edge(&cyl, VertId(0), VertId(8));
        let side_ring = cyl.select_edge_ring(vert_edge);
        assert_eq!(side_ring.len(), 8);
        let expected_side_ring: HashSet<EdgeId> = (0..8)
            .map(|i| find_edge(&cyl, VertId(i), VertId(8 + i)))
            .collect();
        assert_eq!(
            side_ring.iter().copied().collect::<HashSet<_>>(),
            expected_side_ring
        );
    }

    #[test]
    fn extrude_inset_bridge_weld_and_bevel_preserve_valid_topology() {
        // 1. Extrude top face (+Y, FaceId(4)) of a box.
        let mut ext_box = HalfEdgeMesh::box_mesh(Vec3::ONE);
        let caps = ext_box
            .extrude_faces(&[FaceId(4)], 1.5)
            .expect("extrude_faces");
        ext_box.validate().expect("extruded box valid");
        assert_eq!(caps.len(), 1);
        assert_eq!(ext_box.face_count(), 10); // 6 original + 4 side quads
        assert_eq!(ext_box.vertex_count(), 12); // 8 original + 4 new cap verts
        assert!((ext_box.face_center(caps[0]).y - 2.5).abs() < 1e-5);

        // 2. Inset front face (+Z, FaceId(0)) of a box with recessed depth.
        let mut inset_box = HalfEdgeMesh::box_mesh(Vec3::ONE);
        let inset_caps = inset_box
            .inset_faces(&[FaceId(0)], 0.25, -0.2)
            .expect("inset_faces");
        inset_box.validate().expect("inset box valid");
        assert_eq!(inset_caps.len(), 1);
        assert_eq!(inset_box.face_count(), 10);
        assert_eq!(inset_box.vertex_count(), 12);
        assert!((inset_box.face_center(inset_caps[0]).z - 0.8).abs() < 1e-5);

        // 3. Bridge two open square rims facing each other along Y.
        let positions = vec![
            // Lower open cap at y = 0 facing -Y (so open boundary rim faces +Y)
            Vec3::new(-1.0, 0.0, -1.0),
            Vec3::new(1.0, 0.0, -1.0),
            Vec3::new(1.0, 0.0, 1.0),
            Vec3::new(-1.0, 0.0, 1.0),
            // Upper open cap at y = 2 facing +Y (so open boundary rim faces -Y)
            Vec3::new(-1.0, 2.0, -1.0),
            Vec3::new(-1.0, 2.0, 1.0),
            Vec3::new(1.0, 2.0, 1.0),
            Vec3::new(1.0, 2.0, -1.0),
        ];
        let faces = vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]];
        let mut bridge_mesh = HalfEdgeMesh::from_polygons(positions, faces).expect("two caps");
        bridge_mesh.validate().expect("initial caps valid");
        let loop_a = [VertId(0), VertId(1), VertId(2), VertId(3)];
        let loop_b = [VertId(4), VertId(5), VertId(6), VertId(7)];
        let bridged = bridge_mesh
            .bridge_edge_loops(&loop_a, &loop_b, 3)
            .expect("bridge_edge_loops");
        bridge_mesh.validate().expect("bridged box valid");
        assert_eq!(bridged.len(), 4);
        assert_eq!(bridge_mesh.face_count(), 6);
        // Every edge should now be closed (interior valence 2).
        assert!(bridge_mesh.edges().iter().all(|e| {
            bridge_mesh.half_edges()[e.half_edge.0 as usize]
                .twin
                .is_some()
        }));
        for fid in bridged {
            assert_eq!(bridge_mesh.faces()[fid.0 as usize].material_slot, 3);
        }

        // 4. Weld two adjacent quads with duplicated shared seam vertices.
        let dup_positions = vec![
            Vec3::new(-1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(-1.0, 0.0, 1.0),
            Vec3::new(0.001, 0.0, 0.0), // near-duplicate of 1
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 1.0),
            Vec3::new(0.001, 0.0, 1.0), // near-duplicate of 2
        ];
        let dup_faces = vec![vec![0, 3, 2, 1], vec![4, 7, 6, 5]];
        let mut weld_mesh = HalfEdgeMesh::from_polygons(dup_positions, dup_faces).expect("dup");
        assert_eq!(weld_mesh.vertex_count(), 8);
        let welded = weld_mesh.weld_vertices(0.01);
        weld_mesh.validate().expect("welded mesh valid");
        assert_eq!(welded, 2);
        assert_eq!(weld_mesh.vertex_count(), 6);
        assert_eq!(weld_mesh.face_count(), 2);

        // 5a. Bevel a single edge of a box (valence-3 corners absorb chamfer cleanly).
        let mut single_bevel = HalfEdgeMesh::box_mesh(Vec3::ONE);
        let top_front = find_edge(&single_bevel, VertId(2), VertId(3));
        single_bevel.set_bevel_weight(top_front, 0.5).unwrap();
        let added = single_bevel
            .bevel_edges(&[top_front], 0.4)
            .expect("single edge bevel");
        single_bevel.validate().expect("single bevel box valid");
        assert_eq!(added.len(), 1);
        assert_eq!(single_bevel.face_count(), 7);
        assert_eq!(single_bevel.vertex_count(), 10);

        // 5b. Bevel the top 4-edge loop of a box (k=2 corners).
        let mut rim_bevel = HalfEdgeMesh::box_mesh(Vec3::ONE);
        let top_loop = vec![
            find_edge(&rim_bevel, VertId(3), VertId(2)),
            find_edge(&rim_bevel, VertId(2), VertId(6)),
            find_edge(&rim_bevel, VertId(6), VertId(7)),
            find_edge(&rim_bevel, VertId(7), VertId(3)),
        ];
        let rim_added = rim_bevel
            .bevel_edges(&top_loop, 0.2)
            .expect("top rim bevel");
        rim_bevel.validate().expect("rim bevel box valid");
        assert_eq!(rim_added.len(), 4);
        assert_eq!(rim_bevel.face_count(), 10);
        assert_eq!(rim_bevel.vertex_count(), 12);

        // 5c. Bevel all 12 edges of a box (k=3 corners -> 12 edge quads + 8 corner tris).
        let mut full_bevel = HalfEdgeMesh::box_mesh(Vec3::ONE);
        let all_edges: Vec<EdgeId> = (0..full_bevel.edge_count())
            .map(|i| EdgeId(i as u32))
            .collect();
        let all_added = full_bevel
            .bevel_edges(&all_edges, 0.15)
            .expect("full box bevel");
        full_bevel.validate().expect("full bevel box valid");
        assert_eq!(all_added.len(), 20); // 12 edge quads + 8 corner triangles
        assert_eq!(full_bevel.face_count(), 26); // 6 original + 12 + 8
        assert_eq!(full_bevel.vertex_count(), 24);
    }

    #[test]
    fn render_triangles_split_hard_normals_and_smooth_curved_cylinders() {
        // Hard box: mark sharp by angle (all 12 90-degree edges become sharp).
        let mut b = HalfEdgeMesh::box_mesh(Vec3::ONE);
        let marked = b.mark_sharp_by_angle(45.0);
        assert_eq!(marked, 12);

        // Even with a very wide auto_smooth_deg (170°), explicit is_sharp forces 24 split vertices!
        let hard_tris = b.to_render_triangles(170.0);
        assert_eq!(hard_tris.positions.len(), 24);
        assert_eq!(hard_tris.indices.len(), 36); // 6 quads * 2 tris * 3 indices
        assert_eq!(hard_tris.triangle_materials.len(), 12);
        // At corner (+1, +1, +1), there must be 3 distinct axis-aligned normals (+X, +Y, +Z).
        let corner_normals: Vec<Vec3> = hard_tris
            .positions
            .iter()
            .zip(&hard_tris.normals)
            .filter(|(p, _)| (**p - Vec3::ONE).length() < 1e-4)
            .map(|(_, n)| *n)
            .collect();
        assert_eq!(corner_normals.len(), 3);
        assert!(corner_normals
            .iter()
            .any(|n| (*n - Vec3::X).length() < 1e-4));
        assert!(corner_normals
            .iter()
            .any(|n| (*n - Vec3::Y).length() < 1e-4));
        assert!(corner_normals
            .iter()
            .any(|n| (*n - Vec3::Z).length() < 1e-4));

        // 24-segment cylinder: dihedral along barrel is 15° (< 45°), cap rims are 90° (> 45°).
        let cyl = HalfEdgeMesh::cylinder_mesh(1.0, 2.0, 24);
        let cyl_tris = cyl.to_render_triangles(45.0);
        // 24 barrel vertices at top + 24 at bottom + 24 top cap + 24 bottom cap = 96 split verts
        // (side seams are NOT split because 15° < 45°, while 90° cap rims ARE split!).
        assert_eq!(cyl_tris.positions.len(), 96);
        // Verify barrel vertices have smooth radial normals (y == 0) while cap vertices have |y| == 1.
        let mut radial_count = 0usize;
        let mut cap_count = 0usize;
        for (&pos, &n) in cyl_tris.positions.iter().zip(&cyl_tris.normals) {
            if n.y.abs() > 0.99 {
                cap_count += 1;
            } else {
                let expected_radial = Vec3::new(pos.x, 0.0, pos.z).normalize();
                assert!(
                    (n - expected_radial).length() < 1e-4,
                    "barrel normal {n:?} should match radial {expected_radial:?}"
                );
                radial_count += 1;
            }
        }
        assert_eq!(radial_count, 48);
        assert_eq!(cap_count, 48);

        // Verify sculpt interop parts export matches vertex & face counts with unit normals.
        let (sculpt_verts, sculpt_faces) = cyl.to_sculpt_parts();
        assert_eq!(sculpt_verts.len(), cyl.vertex_count());
        assert_eq!(sculpt_faces.len(), cyl.face_count());
        assert!(sculpt_verts
            .iter()
            .all(|v| (v.normal.length() - 1.0).abs() < 1e-4));
    }

    #[test]
    fn modifier_stack_evaluates_non_destructively() {
        // Half-armor plate lying on X >= 0 (1x1 grid shifted so left edge touches X = 0).
        let mut base = HalfEdgeMesh::grid_mesh(1, 1, [1.0, 1.0]);
        for v in base.vertices_mut() {
            v.position.x += 0.5;
        }
        let base_snapshot = base.clone();

        let mut stack = ModifierStack::new(base);
        stack.push(Modifier::Mirror {
            axis: SymmetryAxis::X,
            weld_threshold: 1e-4,
        });
        stack.push(Modifier::Solidify { thickness: 0.2 });
        stack.push(Modifier::Bevel {
            width: 0.03,
            only_weighted: false,
        });
        stack.push(Modifier::Subdivide { levels: 1 });
        stack.push(Modifier::LinearArray {
            count: 2,
            offset: Vec3::new(0.0, 0.0, 2.0),
        });
        stack.push(Modifier::RadialArray {
            count: 3,
            axis: SymmetryAxis::Y,
        });

        let evaluated = stack.evaluate().expect("modifier stack evaluation");
        evaluated.validate().expect("evaluated stack valid");

        // Base mesh MUST remain completely untouched!
        assert_eq!(stack.base, base_snapshot);
        assert_eq!(stack.base.face_count(), 1);
        assert_eq!(stack.base.vertex_count(), 4);

        // Disabling LinearArray and RadialArray evaluates just Mirror + Solidify + Bevel + Subdivide.
        stack.set_enabled(4, false).unwrap();
        stack.set_enabled(5, false).unwrap();
        let single_plate = stack.evaluate().expect("single plate evaluation");
        single_plate.validate().expect("single plate valid");
        assert_eq!(evaluated.face_count(), single_plate.face_count() * 6);
        assert_eq!(evaluated.vertex_count(), single_plate.vertex_count() * 6);

        // Verify Mirror + Solidify alone yields a closed manifold box spanning x in [-1, 1].
        stack.set_enabled(2, false).unwrap();
        stack.set_enabled(3, false).unwrap();
        let mirrored_solid = stack.evaluate().expect("mirrored solid");
        mirrored_solid.validate().expect("mirrored solid valid");
        // 2 mirrored top quads + 2 bottom quads + 6 perimeter rim quads = 10 faces, all closed!
        assert_eq!(mirrored_solid.face_count(), 10);
        assert!(mirrored_solid.edges().iter().all(|e| {
            mirrored_solid.half_edges()[e.half_edge.0 as usize]
                .twin
                .is_some()
        }));
        let min_x = mirrored_solid
            .vertices()
            .iter()
            .map(|v| v.position.x)
            .fold(f32::INFINITY, f32::min);
        let max_x = mirrored_solid
            .vertices()
            .iter()
            .map(|v| v.position.x)
            .fold(f32::NEG_INFINITY, f32::max);
        assert!((min_x + 1.0).abs() < 1e-4);
        assert!((max_x - 1.0).abs() < 1e-4);
    }

    #[test]
    fn kitbash_assembly_composes_robot_arm_hierarchy_and_flattens() {
        let mut assembly = KitbashAssembly::new();

        // Chassis from a real rndr_motion::Form extruded CAD solid!
        let chassis_sketch = Sketch {
            outline: vec![
                Corner::sharp([-0.6, -0.8]),
                Corner::sharp([0.6, -0.8]),
                Corner::sharp([0.8, 0.8]),
                Corner::sharp([-0.8, 0.8]),
            ],
            holes: Vec::new(),
            make: Make::Standing,
            thick: 0.6,
            soft: 0.0,
        };
        let chassis_form = Form::new(chassis_sketch).expect("chassis form");
        assembly
            .add_form_part("Chassis", Vec3::ZERO, &chassis_form)
            .expect("add_form_part");

        // Reusable cylindrical shoulder joint and boxed arm segments with local pivots.
        assembly.add_part(KitbashPart {
            name: "Joint".to_string(),
            pivot: Vec3::ZERO,
            mesh: HalfEdgeMesh::cylinder_mesh(0.25, 0.4, 8),
        });
        assembly.add_part(KitbashPart {
            name: "ArmSegment".to_string(),
            // Pivot sits at the top of the segment (y = +0.5) so rotating bends cleanly around the joint.
            pivot: Vec3::new(0.0, 0.5, 0.0),
            mesh: HalfEdgeMesh::box_mesh(Vec3::new(0.18, 0.5, 0.18)),
        });

        let chassis_idx = assembly
            .add_node(AssemblyNode {
                name: "Chassis".to_string(),
                part_name: "Chassis".to_string(),
                parent: None,
                translation: Vec3::new(0.0, 1.5, 0.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            })
            .unwrap();
        let shoulder_idx = assembly
            .add_node(AssemblyNode {
                name: "ShoulderJoint".to_string(),
                part_name: "Joint".to_string(),
                parent: Some(chassis_idx),
                translation: Vec3::new(0.9, 0.4, 0.0),
                rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
                scale: Vec3::ONE,
            })
            .unwrap();
        let upper_arm_idx = assembly
            .add_node(AssemblyNode {
                name: "UpperArm".to_string(),
                part_name: "ArmSegment".to_string(),
                parent: Some(shoulder_idx),
                translation: Vec3::new(0.0, -0.2, 0.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            })
            .unwrap();
        let forearm_idx = assembly
            .add_node(AssemblyNode {
                name: "ForearmArmor".to_string(),
                part_name: "ArmSegment".to_string(),
                parent: Some(upper_arm_idx),
                translation: Vec3::new(0.0, -1.0, 0.0),
                rotation: Quat::from_rotation_x(-0.4),
                scale: Vec3::new(0.9, 0.85, 0.9),
            })
            .unwrap();

        // Check composed world transform of ForearmArmor.
        let forearm_world = assembly.world_transform(forearm_idx).unwrap();
        assert!(forearm_world.w_axis.truncate().is_finite());
        assert!(forearm_world.w_axis.x > 1.5); // Extended out to +X after 90-deg shoulder rotation.

        // Flatten entire hierarchy into a single validated HalfEdgeMesh.
        let merged = assembly.flatten_to_mesh().expect("flatten_to_mesh");
        merged.validate().expect("flattened robot arm valid");

        let expected_faces = assembly.get_part("Chassis").unwrap().mesh.face_count()
            + assembly.get_part("Joint").unwrap().mesh.face_count()
            + assembly.get_part("ArmSegment").unwrap().mesh.face_count() * 2;
        assert_eq!(merged.face_count(), expected_faces);

        // Ensure JSON round-trip serialization works for HalfEdgeMesh, ModifierStack, and KitbashAssembly.
        let json = serde_json::to_string(&assembly).expect("serialize assembly");
        let roundtrip: KitbashAssembly = serde_json::from_str(&json).expect("deserialize assembly");
        assert_eq!(roundtrip, assembly);
    }

    #[test]
    fn open_grid_bevel_and_valence4_endcap_bevel_validate() {
        // Interior edge on a 2x1 open grid (both endpoints lie on mesh boundary).
        let mut grid2x1 = HalfEdgeMesh::grid_mesh(2, 1, [2.0, 1.0]);
        let mid_edge = find_edge(&grid2x1, VertId(1), VertId(4));
        let added = grid2x1
            .bevel_edges(&[mid_edge], 0.15)
            .expect("open grid interior edge bevel");
        grid2x1.validate().expect("beveled 2x1 grid valid");
        assert_eq!(added.len(), 1);
        assert_eq!(grid2x1.face_count(), 3);

        // Single interior edge on a 2x2 grid ending at valence-4 interior vertex 4.
        let mut grid2x2 = HalfEdgeMesh::grid_mesh(2, 2, [2.0, 2.0]);
        let edge_to_center = find_edge(&grid2x2, VertId(1), VertId(4));
        let added_center = grid2x2
            .bevel_edges(&[edge_to_center], 0.12)
            .expect("valence-4 endcap bevel");
        grid2x2.validate().expect("beveled 2x2 grid valid");
        // 1 chamfer quad + 1 end-cap triangle at valence-4 interior vertex 4.
        assert_eq!(added_center.len(), 2);
        assert_eq!(grid2x2.face_count(), 6);
    }

    #[test]
    fn creased_subdivision_and_seam_material_normal_splits() {
        // Compare fully creased box vs smooth box under Catmull-Clark subdivision.
        let smooth_box = HalfEdgeMesh::box_mesh(Vec3::ONE);
        let mut creased_box = HalfEdgeMesh::box_mesh(Vec3::ONE);
        for ei in 0..creased_box.edge_count() {
            creased_box.set_edge_crease(EdgeId(ei as u32), 1.0).unwrap();
        }
        let mut smooth_stack = ModifierStack::new(smooth_box);
        smooth_stack.push(Modifier::Subdivide { levels: 1 });
        let smooth_sub = smooth_stack.evaluate().unwrap();

        let mut creased_stack = ModifierStack::new(creased_box);
        creased_stack.push(Modifier::Subdivide { levels: 1 });
        let creased_sub = creased_stack.evaluate().unwrap();

        assert_eq!(smooth_sub.face_count(), 24);
        assert_eq!(creased_sub.face_count(), 24);
        // Creased box preserves outer corner distance (sqrt(3)), whereas smooth box shrinks inward.
        let max_dist = |m: &HalfEdgeMesh| {
            m.vertices()
                .iter()
                .map(|v| v.position.length())
                .fold(0.0f32, f32::max)
        };
        assert!(max_dist(&creased_sub) > max_dist(&smooth_sub) + 0.25);

        // Verify UV seam and material slot boundaries split vertices even on a flat coplanar grid.
        let mut flat = HalfEdgeMesh::grid_mesh(2, 1, [2.0, 1.0]);
        let baseline = flat.to_render_triangles(45.0);
        assert_eq!(baseline.positions.len(), 6); // All shared on flat grid.

        let seam = find_edge(&flat, VertId(1), VertId(4));
        flat.mark_seam(seam, true).unwrap();
        let with_seam = flat.to_render_triangles(45.0);
        assert_eq!(with_seam.positions.len(), 8); // Seam vertices 1 & 4 split cleanly.

        flat.mark_seam(seam, false).unwrap();
        flat.faces_mut()[1].material_slot = 2;
        let with_mat = flat.to_render_triangles(45.0);
        assert_eq!(with_mat.positions.len(), 8); // Material boundary splits vertices too.
        assert_eq!(with_mat.triangle_materials, vec![0, 0, 2, 2]);
    }

    #[test]
    fn mirrored_kitbash_limb_reverses_winding_and_non_manifold_rejected() {
        let mut assembly = KitbashAssembly::new();
        assembly.add_part(KitbashPart {
            name: "Armor".to_string(),
            pivot: Vec3::ZERO,
            mesh: HalfEdgeMesh::box_mesh(Vec3::new(0.5, 0.5, 0.5)),
        });
        assembly
            .add_node(AssemblyNode {
                name: "RightArmor".to_string(),
                part_name: "Armor".to_string(),
                parent: None,
                translation: Vec3::new(1.0, 0.0, 0.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            })
            .unwrap();
        assembly
            .add_node(AssemblyNode {
                name: "LeftArmorMirrored".to_string(),
                part_name: "Armor".to_string(),
                parent: None,
                translation: Vec3::new(-1.0, 0.0, 0.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::new(-1.0, 1.0, 1.0),
            })
            .unwrap();

        let flat = assembly.flatten_to_mesh().expect("mirrored flatten");
        flat.validate().expect("mirrored flatten valid");
        // Verify every face on the mirrored box still has outward normal pointing away from (-1, 0, 0).
        for fi in 6..12 {
            let fid = FaceId(fi as u32);
            let out_dir = flat.face_center(fid) - Vec3::new(-1.0, 0.0, 0.0);
            assert!(
                flat.face_normal(fid).dot(out_dir) > 0.0,
                "mirrored face {fi} normal must point outward"
            );
        }

        // Non-manifold input (3 triangles sharing the same edge 0-1) must be rejected.
        let bad_positions = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.5, 1.0, 0.0),
            Vec3::new(0.5, -1.0, 0.0),
            Vec3::new(0.5, 0.0, 1.0),
        ];
        let bad_faces = vec![vec![0, 1, 2], vec![1, 0, 3], vec![0, 1, 4]];
        assert!(HalfEdgeMesh::from_polygons(bad_positions, bad_faces).is_err());
    }
}
