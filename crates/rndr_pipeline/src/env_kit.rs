//! Deterministic CRPG Environment Construction Kit: terrain-conforming spline
//! builders (roads, stone stairs, timber fences, coastal docks) and modular
//! architectural/natural environment assets (SDF rock formations, split-roof
//! thatch cottages with cutaway bounds, structural timber frames, weathered
//! stone ruins, and a cohesive coastal village assembler).
//!
//! Every asset in this module is 100% deterministic, GPU-free CPU code that
//! reuses [`crate::sdf_sculpt`], [`crate::poly_edit`], [`crate::material_stack`],
//! [`crate::bake`], and [`crate::bundle`], cooking geometry-aware PBR textures
//! into valid glTF 2.0 (`.glb`) buffers directly readable by
//! [`rndr_motion::Model::read`].

use std::collections::{BTreeMap, HashMap};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

use glam::{Mat3, Mat4, Quat, Vec3};
use rndr_motion::{
    BakedPbrMaps, GeometryMasks, Terrain, TerrainMaterialStack, TerrainSplatMap, VegetationField,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::bake::{
    bake_high_to_low, compute_vertex_tangents, unwrap_and_pack_uvs_with_options, BakeConfig,
    BakeTriMesh, UvPackOptions, UvPackingMode, UvUnwrapConfig,
};
use crate::bundle::optimize_vertex_cache;
use crate::material_stack::{
    LayerSurface, LinearRgb, MaterialLayer, MaterialStack, SmartMask, StackBlendMode,
};
use crate::poly_edit::{FaceId, HalfEdgeMesh, Modifier, ModifierStack, RenderTriMesh};
use crate::sdf_sculpt::{extract_surface_nets, SdfBoolOp, SdfField, SdfPrimitive, SparseSdfGrid};

// ---------------------------------------------------------------------------
// Internal Deterministic RNG & Math Helpers
// ---------------------------------------------------------------------------

/// Deterministic SplitMix64-backed PRNG for repeatable environment authoring.
struct DetRng {
    state: u64,
}

impl DetRng {
    fn new(seed: u32) -> Self {
        let s = (seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xBF58_476D_1CE4_E5B9;
        Self {
            state: if s == 0 { 0xD1B5_4A32_D192_ED03 } else { s },
        }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Returns a deterministic float in `[0.0, 1.0)`.
    fn next_f32(&mut self) -> f32 {
        let bits = (self.next_u64() >> 40) as u32;
        (bits as f32) / ((1_u32 << 24) as f32)
    }

    /// Returns a deterministic float in `[min, max]`.
    fn range(&mut self, min: f32, max: f32) -> f32 {
        min + (max - min) * self.next_f32()
    }

    /// Returns a deterministic signed float in `[-amp, +amp]`.
    fn signed(&mut self, amp: f32) -> f32 {
        (self.next_f32() * 2.0 - 1.0) * amp
    }

    /// Returns a deterministic `u32` seed for child decals or features.
    fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }
}

#[inline]
fn sanitize_pos(v: f32, fallback: f32, min: f32, max: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        fallback.clamp(min, max)
    }
}

#[inline]
fn sanitize_tex_size(size: u32) -> u32 {
    size.clamp(32, 512)
}

#[inline]
fn canon_f32(v: f32) -> f32 {
    if !v.is_finite() || v == 0.0 {
        0.0
    } else {
        v
    }
}

fn terrain_height(terrain: Option<&Terrain>, x: f32, z: f32, fallback_y: f32) -> f32 {
    terrain.map_or(fallback_y, |t| t.height_at(x, z))
}

fn terrain_normal(terrain: Option<&Terrain>, x: f32, z: f32) -> Vec3 {
    terrain.map_or(Vec3::Y, |t| t.normal_at(x, z))
}

// ---------------------------------------------------------------------------
// 1. World Spline, Uniform Sampling, Decals & Asset GLB Packaging
// ---------------------------------------------------------------------------

/// A single uniformly sampled point and orthonormal frame along a [`WorldSpline`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SplineSample {
    /// World-space position along the spline (conformed to terrain when supplied).
    pub position: Vec3,
    /// Unit forward tangent pointing along increasing arc length.
    pub tangent: Vec3,
    /// Unit horizontal/surface right axis (`tangent.cross(normal)`).
    pub right: Vec3,
    /// Unit surface normal (`Terrain::normal_at` when conformed, else `+Y`).
    pub normal: Vec3,
    /// Cumulative arc-length distance from the spline start in world units.
    pub distance: f32,
    /// Normalized spline parameter in `[0.0, 1.0]`.
    pub t: f32,
}

/// Catmull-Rom 3D world-space spline supporting open paths and closed loops.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldSpline {
    /// Ordered 3D control points interpolated by the Catmull-Rom curve.
    pub control_points: Vec<Vec3>,
    /// Whether the spline wraps smoothly from the last control point back to the first.
    pub closed: bool,
}

impl WorldSpline {
    /// Constructs a new [`WorldSpline`] from `control_points` and loop flag `closed`.
    pub fn new(control_points: Vec<Vec3>, closed: bool) -> Self {
        Self {
            control_points,
            closed,
        }
    }

    /// Returns the number of Catmull-Rom curve segments in this spline.
    fn segment_count(&self) -> usize {
        let n = self.control_points.len();
        if n < 2 {
            0
        } else if self.closed {
            n
        } else {
            n - 1
        }
    }

    /// Evaluates the Catmull-Rom position and unit forward tangent at normalized parameter `t`.
    ///
    /// For open splines, `t` is clamped to `[0.0, 1.0]`; for closed splines, `t` wraps modulo `1.0`.
    pub fn evaluate(&self, t: f32) -> (Vec3, Vec3) {
        let n = self.control_points.len();
        if n == 0 {
            return (Vec3::ZERO, Vec3::X);
        }
        if n == 1 {
            return (self.control_points[0], Vec3::X);
        }

        let t_clean = if t.is_finite() { t } else { 0.0 };
        let seg_count = self.segment_count();
        let u_norm = if self.closed {
            t_clean.rem_euclid(1.0)
        } else {
            t_clean.clamp(0.0, 1.0)
        };

        let scaled = u_norm * seg_count as f32;
        let seg_idx = (scaled.floor() as usize).min(seg_count - 1);
        let u = (scaled - seg_idx as f32).clamp(0.0, 1.0);

        let (p0, p1, p2, p3) = self.segment_control_points(seg_idx);
        let pos = catmull_rom_position(p0, p1, p2, p3, u);
        let deriv = catmull_rom_derivative(p0, p1, p2, p3, u);
        let tangent = if deriv.length_squared() > 1e-10 {
            deriv.normalize()
        } else {
            (p2 - p1).normalize_or(Vec3::X)
        };
        (pos, tangent)
    }

    /// Computes approximate total arc length using `steps_per_segment` subdivisions per span.
    pub fn total_length(&self, steps_per_segment: usize) -> f32 {
        let seg_count = self.segment_count();
        if seg_count == 0 {
            return 0.0;
        }
        let steps = steps_per_segment.max(1) * seg_count;
        let mut prev = self.evaluate(0.0).0;
        let mut total = 0.0_f32;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let curr = self.evaluate(t).0;
            total += curr.distance(prev);
            prev = curr;
        }
        total
    }

    /// Resamples the spline at uniform arc-length `spacing`, optionally conforming
    /// every sample's vertical `Y` coordinate and surface normal to `terrain`.
    pub fn sample_uniform(&self, spacing: f32, terrain: Option<&Terrain>) -> Vec<SplineSample> {
        let seg_count = self.segment_count();
        if seg_count == 0 {
            return self
                .control_points
                .first()
                .map(|&p| {
                    let pos = Vec3::new(p.x, terrain_height(terrain, p.x, p.z, p.y), p.z);
                    let normal = terrain_normal(terrain, pos.x, pos.z);
                    let tangent = orthonormal_tangent(Vec3::X, normal);
                    let right = tangent.cross(normal).normalize_or(Vec3::Z);
                    vec![SplineSample {
                        position: pos,
                        tangent,
                        right,
                        normal,
                        distance: 0.0,
                        t: 0.0,
                    }]
                })
                .unwrap_or_default();
        }

        let step_len = sanitize_pos(spacing, 1.0, 0.05, 100.0);
        let dense_steps = (seg_count * 24).clamp(24, 4096);
        let mut lut_t = Vec::with_capacity(dense_steps + 1);
        let mut lut_dist = Vec::with_capacity(dense_steps + 1);
        let mut lut_pos = Vec::with_capacity(dense_steps + 1);

        let mut prev_pos = self.evaluate(0.0).0;
        if let Some(ter) = terrain {
            prev_pos.y = ter.height_at(prev_pos.x, prev_pos.z);
        }
        let mut accum = 0.0_f32;
        lut_t.push(0.0_f32);
        lut_dist.push(0.0_f32);
        lut_pos.push(prev_pos);

        for i in 1..=dense_steps {
            let t = i as f32 / dense_steps as f32;
            let mut p = self.evaluate(t).0;
            if let Some(ter) = terrain {
                p.y = ter.height_at(p.x, p.z);
            }
            accum += p.distance(prev_pos);
            lut_t.push(t);
            lut_dist.push(accum);
            lut_pos.push(p);
            prev_pos = p;
        }

        let total_len = accum;
        if total_len <= 1e-5 {
            let pos = lut_pos[0];
            let normal = terrain_normal(terrain, pos.x, pos.z);
            let tangent = orthonormal_tangent(self.evaluate(0.0).1, normal);
            let right = tangent.cross(normal).normalize_or(Vec3::Z);
            return vec![SplineSample {
                position: pos,
                tangent,
                right,
                normal,
                distance: 0.0,
                t: 0.0,
            }];
        }

        let intervals = ((total_len / step_len).round() as usize).max(1);
        let sample_count = if self.closed {
            intervals.max(3)
        } else {
            intervals + 1
        };

        let mut raw_samples: Vec<(Vec3, Vec3, f32, f32)> = Vec::with_capacity(sample_count);
        let mut cursor = 0usize;
        for idx in 0..sample_count {
            let target_dist = if self.closed {
                (idx as f32 / sample_count as f32) * total_len
            } else if idx + 1 == sample_count {
                total_len
            } else {
                (idx as f32 / (sample_count - 1) as f32) * total_len
            };

            while cursor + 1 < lut_dist.len() && lut_dist[cursor + 1] < target_dist {
                cursor += 1;
            }
            let d0 = lut_dist[cursor];
            let d1 = lut_dist[(cursor + 1).min(lut_dist.len() - 1)];
            let frac = if (d1 - d0) > 1e-6 {
                ((target_dist - d0) / (d1 - d0)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let t0 = lut_t[cursor];
            let t1 = lut_t[(cursor + 1).min(lut_t.len() - 1)];
            let t_val = t0 + (t1 - t0) * frac;
            let (mut pos, raw_tan) = self.evaluate(t_val);
            if let Some(ter) = terrain {
                pos.y = ter.height_at(pos.x, pos.z);
            }
            raw_samples.push((pos, raw_tan, target_dist, t_val));
        }

        let count = raw_samples.len();
        let mut samples = Vec::with_capacity(count);
        for i in 0..count {
            let (pos, raw_tan, dist, t_val) = raw_samples[i];
            let normal = terrain_normal(terrain, pos.x, pos.z);

            // Derive 3D terrain-following tangent from neighbor samples when possible.
            let slope_tan = if count >= 2 {
                let dir = if self.closed {
                    let prev_p = raw_samples[(i + count - 1) % count].0;
                    let next_p = raw_samples[(i + 1) % count].0;
                    next_p - prev_p
                } else if i == 0 {
                    raw_samples[1].0 - pos
                } else if i + 1 == count {
                    pos - raw_samples[i - 1].0
                } else {
                    raw_samples[i + 1].0 - raw_samples[i - 1].0
                };
                if dir.length_squared() > 1e-8 {
                    dir.normalize()
                } else {
                    raw_tan
                }
            } else {
                raw_tan
            };

            let right = {
                let r = slope_tan.cross(normal);
                if r.length_squared() > 1e-8 {
                    r.normalize()
                } else {
                    let fallback = if normal.y.abs() < 0.9 {
                        Vec3::Y
                    } else {
                        Vec3::Z
                    };
                    slope_tan.cross(fallback).normalize_or(Vec3::X)
                }
            };

            samples.push(SplineSample {
                position: pos,
                tangent: slope_tan,
                right,
                normal,
                distance: dist,
                t: t_val,
            });
        }

        samples
    }

    fn segment_control_points(&self, seg_idx: usize) -> (Vec3, Vec3, Vec3, Vec3) {
        let pts = &self.control_points;
        let n = pts.len();
        if self.closed {
            let i0 = (seg_idx + n - 1) % n;
            let i1 = seg_idx % n;
            let i2 = (seg_idx + 1) % n;
            let i3 = (seg_idx + 2) % n;
            (pts[i0], pts[i1], pts[i2], pts[i3])
        } else {
            let p1 = pts[seg_idx];
            let p2 = pts[seg_idx + 1];
            let p0 = if seg_idx == 0 {
                p1 + (p1 - p2)
            } else {
                pts[seg_idx - 1]
            };
            let p3 = if seg_idx + 2 >= n {
                p2 + (p2 - p1)
            } else {
                pts[seg_idx + 2]
            };
            (p0, p1, p2, p3)
        }
    }
}

fn catmull_rom_position(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, u: f32) -> Vec3 {
    let u2 = u * u;
    let u3 = u2 * u;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * u
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * u2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * u3)
}

fn catmull_rom_derivative(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, u: f32) -> Vec3 {
    let u2 = u * u;
    0.5 * ((-p0 + p2)
        + 2.0 * (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * u
        + 3.0 * (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * u2)
}

fn orthonormal_tangent(tangent: Vec3, normal: Vec3) -> Vec3 {
    let proj = tangent - normal * tangent.dot(normal);
    if proj.length_squared() > 1e-8 {
        proj.normalize()
    } else if normal.x.abs() < 0.9 {
        Vec3::X.cross(normal).normalize_or(Vec3::Z)
    } else {
        Vec3::Z.cross(normal).normalize_or(Vec3::X)
    }
}

/// Semantic category for a lightweight world-space environment decal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EnvDecalKind {
    /// Earthy roadside soil, mud, or trampled ground splash.
    Dirt,
    /// Damp coastal moss creeping over stone bases and shaded ledges.
    Moss,
    /// Footpath, cart-rut, or step-tread surface wear.
    Wear,
    /// Fractured stone cobble or rubble crack overlays around ruins.
    CrackedStone,
    /// Shallow rain or tidal puddle darkening near docks and roads.
    Puddle,
}

/// World-space projected decal record emitted by environment kit builders so
/// scene renderers can stamp grounded dirt, moss, wear, cracks, and puddles.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnvDecalSpec {
    /// World-space center of the oriented decal projection volume.
    pub position: Vec3,
    /// World-space orientation quaternion (local `+Y` aligns with surface normal).
    pub rotation: Quat,
    /// Half-extents `(hx, hy, hz)` of the decal projection box in local coordinates.
    pub half_extents: Vec3,
    /// Semantic surface detail category.
    pub kind: EnvDecalKind,
    /// Linear RGB tint color `[r, g, b]` in `[0.0, 1.0]`.
    pub color_rgb: [f32; 3],
    /// Peak opacity multiplier in `[0.0, 1.0]`.
    pub opacity: f32,
    /// Edge feather softness in `[0.0, 1.0]`.
    pub edge_softness: f32,
    /// Deterministic per-decal noise variation seed.
    pub seed: u32,
    /// Layering priority (higher values render on top of lower priorities).
    pub priority: i32,
}

impl EnvDecalSpec {
    /// Constructs a surface-aligned [`EnvDecalSpec`] oriented to `normal` and rotated by `yaw`.
    #[allow(clippy::too_many_arguments)]
    pub fn aligned(
        position: Vec3,
        normal: Vec3,
        yaw: f32,
        half_extents: Vec3,
        kind: EnvDecalKind,
        color_rgb: [f32; 3],
        opacity: f32,
        edge_softness: f32,
        seed: u32,
        priority: i32,
    ) -> Self {
        let up = normal.normalize_or(Vec3::Y);
        let align = Quat::from_rotation_arc(Vec3::Y, up);
        let spin = Quat::from_axis_angle(up, yaw);
        Self {
            position,
            rotation: (spin * align).normalize(),
            half_extents: half_extents.abs().max(Vec3::splat(0.05)),
            kind,
            color_rgb,
            opacity: opacity.clamp(0.0, 1.0),
            edge_softness: edge_softness.clamp(0.0, 1.0),
            seed,
            priority,
        }
    }

    /// Converts this kit decal specification into a renderable [`rndr_motion::WorldDecal`].
    pub fn to_world_decal(&self) -> rndr_motion::WorldDecal {
        let kind = match self.kind {
            EnvDecalKind::Dirt => rndr_motion::DecalKind::Dirt,
            EnvDecalKind::Moss => rndr_motion::DecalKind::Moss,
            EnvDecalKind::Wear => rndr_motion::DecalKind::Wear,
            EnvDecalKind::CrackedStone => rndr_motion::DecalKind::CrackedStone,
            EnvDecalKind::Puddle => rndr_motion::DecalKind::Puddle,
        };
        rndr_motion::WorldDecal {
            position: self.position,
            rotation: self.rotation,
            half_extents: self.half_extents,
            kind,
            color: rndr_core::Color::rgb(
                // design-lint: 3D world-space decal pigment converted from authored EnvDecalSpec.
                self.color_rgb[0].clamp(0.0, 1.0),
                self.color_rgb[1].clamp(0.0, 1.0),
                self.color_rgb[2].clamp(0.0, 1.0),
            ),
            opacity: self.opacity,
            edge_softness: self.edge_softness,
            ring_width: 0.14,
            phase: (self.seed % 10_000) as f32 * 0.017,
            priority: self.priority,
        }
    }
}

/// Compiled environment asset packaged as a self-contained binary glTF 2.0
/// (`.glb`) buffer with embedded cooked PBR textures, tangents, and bounds.
#[derive(Clone, Debug)]
pub struct EnvAssetGlb {
    /// Human-readable asset identifier exported as glTF scene/mesh name.
    pub name: String,
    /// Self-contained 4-byte-aligned glTF 2.0 `.glb` bytes readable by `rndr_motion::Model::read`.
    pub glb_bytes: Vec<u8>,
    /// Total exported vertex count across all primitives.
    pub vertex_count: usize,
    /// Total exported triangle count across all primitives.
    pub triangle_count: usize,
    /// Axis-aligned minimum corner of all exported vertex positions.
    pub bounds_min: Vec3,
    /// Axis-aligned maximum corner of all exported vertex positions.
    pub bounds_max: Vec3,
}

impl EnvAssetGlb {
    /// Parses this cooked `.glb` and mounts it into `scene` at exact 1:1 world-meter
    /// scale, positioned at `anchor` and rotated by `yaw` radians around `+Y`.
    ///
    /// Returns the bone index in [`rndr_motion::Scene3d::cubes`] so callers can drive
    /// per-asset roof cutaways or hero-occlusion opacity fades directly.
    pub fn mount_in_scene(
        &self,
        scene: &mut rndr_motion::Scene3d,
        anchor: Vec3,
        yaw: f32,
    ) -> Result<usize, String> {
        let model = std::sync::Arc::new(rndr_motion::Model::read(self.glb_bytes.clone())?);
        let local_center = (self.bounds_min + self.bounds_max) * 0.5;
        let extent = (self.bounds_max - self.bounds_min).max(Vec3::splat(1e-4));
        let rot = Quat::from_rotation_y(yaw);
        let bone_index = scene.cubes.len();
        scene.cubes.push(rndr_motion::Cube {
            shape: rndr_motion::Shape::Bone,
            position: anchor + rot * local_center,
            rotation: rot,
            scale: extent,
            color: rndr_core::Color::WHITE,
            look: rndr_motion::Look::default(),
            ..rndr_motion::Cube::default()
        });
        scene.skins.push(rndr_motion::Skin {
            model,
            bones: vec![bone_index],
            morphs: Vec::new(),
        });
        Ok(bone_index)
    }
}

// ---------------------------------------------------------------------------
// Internal Mesh Assembly & Half-Edge Geometry Helpers
// ---------------------------------------------------------------------------

/// Incremental builder that merges multiple [`HalfEdgeMesh`] or [`RenderTriMesh`]
/// parts with world transforms and material slot assignments.
#[derive(Default)]
struct MeshAssembler {
    positions: Vec<Vec3>,
    normals: Vec<Vec3>,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u32>,
    triangle_materials: Vec<u32>,
}

impl MeshAssembler {
    fn new() -> Self {
        Self::default()
    }

    fn append_render_mesh(
        &mut self,
        mesh: &RenderTriMesh,
        transform: Mat4,
        material_slot_override: Option<u32>,
    ) {
        if mesh.positions.is_empty() || mesh.indices.len() < 3 {
            return;
        }
        let base = self.positions.len() as u32;
        let normal_mat = Mat3::from_mat4(transform).inverse().transpose();
        let det = transform.determinant();
        let flip_winding = det < 0.0;

        for i in 0..mesh.positions.len() {
            let p = transform.transform_point3(mesh.positions[i]);
            let raw_n = mesh.normals.get(i).copied().unwrap_or(Vec3::Y);
            let n = (normal_mat * raw_n).normalize_or(Vec3::Y);
            let uv = mesh.uvs.get(i).copied().unwrap_or([0.0, 0.0]);
            self.positions.push(p);
            self.normals.push(n);
            self.uvs.push(uv);
        }

        for (tri_idx, &[a, b, c]) in mesh.indices.as_chunks::<3>().0.iter().enumerate() {
            if flip_winding {
                self.indices.push(base + a);
                self.indices.push(base + c);
                self.indices.push(base + b);
            } else {
                self.indices.push(base + a);
                self.indices.push(base + b);
                self.indices.push(base + c);
            }
            let slot = material_slot_override
                .unwrap_or_else(|| mesh.triangle_materials.get(tri_idx).copied().unwrap_or(0));
            self.triangle_materials.push(slot);
        }
    }

    fn append_half_edge(
        &mut self,
        mesh: &HalfEdgeMesh,
        transform: Mat4,
        material_slot: u32,
        auto_smooth_deg: f32,
    ) {
        let mut tri = mesh.to_render_triangles(auto_smooth_deg);
        assign_box_projected_uvs(&mut tri);
        self.append_render_mesh(&tri, transform, Some(material_slot));
    }

    fn finish(self) -> RenderTriMesh {
        RenderTriMesh {
            positions: self.positions,
            normals: self.normals,
            uvs: self.uvs,
            indices: self.indices,
            triangle_materials: self.triangle_materials,
        }
    }
}

/// Assigns clean triplanar box-projected UVs based on each vertex's dominant normal axis.
fn assign_box_projected_uvs(mesh: &mut RenderTriMesh) {
    let mut min_p = Vec3::splat(f32::INFINITY);
    let mut max_p = Vec3::splat(f32::NEG_INFINITY);
    for &p in &mesh.positions {
        min_p = min_p.min(p);
        max_p = max_p.max(p);
    }
    let span = (max_p - min_p).max(Vec3::splat(1e-4));
    let scale = span.max_element().max(1e-4);

    mesh.uvs.resize(mesh.positions.len(), [0.0, 0.0]);
    for i in 0..mesh.positions.len() {
        let rel = (mesh.positions[i] - min_p) / scale;
        let n = mesh.normals.get(i).copied().unwrap_or(Vec3::Y).abs();
        let uv = if n.y >= n.x && n.y >= n.z {
            [rel.x, rel.z]
        } else if n.x >= n.z {
            [rel.z, rel.y]
        } else {
            [rel.x, rel.y]
        };
        mesh.uvs[i] = [uv[0].clamp(0.0, 1.0), uv[1].clamp(0.0, 1.0)];
    }
}

/// Builds a closed beveled box using [`HalfEdgeMesh::box_mesh`] and [`ModifierStack`].
fn beveled_box(half_extents: Vec3, bevel_width: f32) -> HalfEdgeMesh {
    let hx = half_extents.x.abs().max(0.005);
    let hy = half_extents.y.abs().max(0.005);
    let hz = half_extents.z.abs().max(0.005);
    let base = HalfEdgeMesh::box_mesh(Vec3::new(hx, hy, hz));
    let max_bevel = hx.min(hy).min(hz) * 0.32;
    let w = bevel_width.clamp(0.0, max_bevel);
    if w <= 1e-4 {
        return base;
    }
    let mut stack = ModifierStack::new(base.clone());
    stack.push(Modifier::Bevel {
        width: w,
        only_weighted: false,
    });
    stack.evaluate().unwrap_or(base)
}

/// Builds a closed cylinder with optional chamfered caps using [`HalfEdgeMesh::cylinder_mesh`].
fn beveled_cylinder(diameter: f32, height: f32, segments: u32, bevel_width: f32) -> HalfEdgeMesh {
    let r = (diameter * 0.5).abs().max(0.01);
    let h = height.abs().max(0.02);
    let base = HalfEdgeMesh::cylinder_mesh(r, h, segments.max(6));
    let max_bevel = r.min(h * 0.5) * 0.25;
    let w = bevel_width.clamp(0.0, max_bevel);
    if w <= 1e-4 {
        return base;
    }
    let mut stack = ModifierStack::new(base.clone());
    stack.push(Modifier::Bevel {
        width: w,
        only_weighted: false,
    });
    stack.evaluate().unwrap_or(base)
}

/// Computes an oriented transform placing a box aligned along `+Z` from `start` to `end`
/// with total length returned alongside the matrix.
fn oriented_span_transform(start: Vec3, end: Vec3, up_hint: Vec3) -> (Mat4, f32) {
    let delta = end - start;
    let len = delta.length();
    let mid = (start + end) * 0.5;
    if len <= 1e-5 {
        return (Mat4::from_translation(mid), 0.0);
    }
    let fwd = delta / len;
    let up_ref = if fwd.dot(up_hint).abs() > 0.96 {
        Vec3::X
    } else {
        up_hint.normalize_or(Vec3::Y)
    };
    let right = fwd.cross(up_ref).normalize_or(Vec3::X);
    let up = right.cross(fwd).normalize_or(Vec3::Y);
    let rot = Mat3::from_cols(right, up, fwd);
    let mat = Mat4::from_mat3(rot);
    (Mat4::from_translation(mid) * mat, len)
}

/// Builds a closed watertight triangulated prism by sweeping a 2D closed profile
/// `(right_offset, normal_offset, u_coord, material_slot)` along `samples`.
///
/// When `conform_to_terrain` is `true`, each ring vertex's world Y is snapped to
/// `terrain.height_at(vx, vz) + normal_offset` so sloped roadways never float.
fn build_swept_closed_ribbon(
    samples: &[SplineSample],
    closed: bool,
    profile: &[(f32, f32, f32, u32)],
    terrain: Option<&Terrain>,
    conform_to_terrain: bool,
) -> RenderTriMesh {
    let ring_n = profile.len();
    let sample_n = samples.len();
    if ring_n < 3 || sample_n < 2 {
        return RenderTriMesh {
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
            indices: Vec::new(),
            triangle_materials: Vec::new(),
        };
    }

    let total_dist = samples.last().map_or(1.0, |s| s.distance).max(1e-3);

    // Compute per-ring 3D vertex positions.
    let mut rings: Vec<Vec<Vec3>> = Vec::with_capacity(sample_n);
    for s in samples {
        let mut ring = Vec::with_capacity(ring_n);
        for &(r_off, y_off, _, _) in profile {
            let mut p = s.position + s.right * r_off + Vec3::Y * y_off;
            if conform_to_terrain {
                if let Some(ter) = terrain {
                    p.y = ter.height_at(p.x, p.z) + y_off;
                }
            }
            ring.push(p);
        }
        rings.push(ring);
    }

    let mut positions: Vec<Vec3> = Vec::new();
    let mut normals: Vec<Vec3> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut triangle_materials: Vec<u32> = Vec::new();

    let push_tri = |positions: &mut Vec<Vec3>,
                    normals: &mut Vec<Vec3>,
                    uvs: &mut Vec<[f32; 2]>,
                    indices: &mut Vec<u32>,
                    triangle_materials: &mut Vec<u32>,
                    p0: Vec3,
                    p1: Vec3,
                    p2: Vec3,
                    uv0: [f32; 2],
                    uv1: [f32; 2],
                    uv2: [f32; 2],
                    slot: u32| {
        let n = (p1 - p0).cross(p2 - p0).normalize_or(Vec3::Y);
        let base = positions.len() as u32;
        positions.push(p0);
        positions.push(p1);
        positions.push(p2);
        normals.push(n);
        normals.push(n);
        normals.push(n);
        uvs.push(uv0);
        uvs.push(uv1);
        uvs.push(uv2);
        indices.push(base);
        indices.push(base + 1);
        indices.push(base + 2);
        triangle_materials.push(slot);
    };

    let segs = if closed { sample_n } else { sample_n - 1 };
    for i in 0..segs {
        let next_i = (i + 1) % sample_n;
        let v0 = (samples[i].distance / total_dist).clamp(0.0, 1.0);
        let v1 = if closed && next_i == 0 {
            1.0
        } else {
            (samples[next_i].distance / total_dist).clamp(0.0, 1.0)
        };

        for k in 0..ring_n {
            let kn = (k + 1) % ring_n;
            let p00 = rings[i][k];
            let p01 = rings[i][kn];
            let p11 = rings[next_i][kn];
            let p10 = rings[next_i][k];

            let u0 = profile[k].2;
            let u1 = profile[kn].2;
            let slot = profile[k].3;

            // Outward winding: (+right) x (+tangent) = +normal on top surface.
            push_tri(
                &mut positions,
                &mut normals,
                &mut uvs,
                &mut indices,
                &mut triangle_materials,
                p00,
                p01,
                p11,
                [u0, v0],
                [u1, v0],
                [u1, v1],
                slot,
            );
            push_tri(
                &mut positions,
                &mut normals,
                &mut uvs,
                &mut indices,
                &mut triangle_materials,
                p00,
                p11,
                p10,
                [u0, v0],
                [u1, v1],
                [u0, v1],
                slot,
            );
        }
    }

    // Watertight end caps for open splines.
    if !closed {
        let start_center: Vec3 =
            rings[0].iter().copied().fold(Vec3::ZERO, |a, b| a + b) / ring_n as f32;
        for k in 0..ring_n {
            let kn = (k + 1) % ring_n;
            let slot = profile[k].3;
            // Start cap normal points along -tangent; shares reverse half-edge (p01 -> p00).
            push_tri(
                &mut positions,
                &mut normals,
                &mut uvs,
                &mut indices,
                &mut triangle_materials,
                start_center,
                rings[0][kn],
                rings[0][k],
                [0.5, 0.0],
                [profile[kn].2, 0.0],
                [profile[k].2, 0.0],
                slot,
            );
        }

        let last = sample_n - 1;
        let end_center: Vec3 =
            rings[last].iter().copied().fold(Vec3::ZERO, |a, b| a + b) / ring_n as f32;
        for k in 0..ring_n {
            let kn = (k + 1) % ring_n;
            let slot = profile[k].3;
            // End cap normal points along +tangent; shares reverse half-edge (p10 -> p11).
            push_tri(
                &mut positions,
                &mut normals,
                &mut uvs,
                &mut indices,
                &mut triangle_materials,
                end_center,
                rings[last][k],
                rings[last][kn],
                [0.5, 1.0],
                [profile[k].2, 1.0],
                [profile[kn].2, 1.0],
                slot,
            );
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

// ---------------------------------------------------------------------------
// Internal Geometry-Aware Material Cooking & GLB 2.0 Packaging
// ---------------------------------------------------------------------------

fn encode_rgba8_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 {
        return Err("PNG dimensions must be non-zero".to_string());
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "PNG buffer dimensions overflowed".to_string())?;
    if rgba.len() != expected {
        return Err(format!(
            "RGBA8 buffer length {} does not match {}x{}x4 ({expected})",
            rgba.len(),
            width,
            height
        ));
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder.set_filter(png::Filter::Sub);
    let mut writer = encoder
        .write_header()
        .map_err(|err| format!("failed to write PNG header: {err}"))?;
    writer
        .write_image_data(rgba)
        .map_err(|err| format!("failed to write PNG image data: {err}"))?;
    drop(writer);
    Ok(out)
}

struct EncodedPbrPngs {
    albedo_png: Vec<u8>,
    surface_png: Vec<u8>,
    normal_png: Option<Vec<u8>>,
}

fn encode_pbr_pngs(pbr: &BakedPbrMaps) -> Result<EncodedPbrPngs, String> {
    let albedo_png = encode_rgba8_png(pbr.width, pbr.height, &pbr.albedo_rgba8)?;
    let surface_png = encode_rgba8_png(pbr.width, pbr.height, &pbr.metallic_roughness_rgba8)?;
    let normal_rgba = pbr.bake_normal_map();
    let normal_png = if !normal_rgba.is_empty() {
        Some(encode_rgba8_png(pbr.width, pbr.height, &normal_rgba)?)
    } else {
        None
    };
    Ok(EncodedPbrPngs {
        albedo_png,
        surface_png,
        normal_png,
    })
}

/// Computes per-vertex signed curvature (`0.5` flat, `> 0.5` convex, `< 0.5` concave)
/// and heuristic cavity AO (`0..=1`) from welded neighborhood geometry.
fn compute_mesh_vertex_curvature_and_ao(mesh: &BakeTriMesh) -> (Vec<f32>, Vec<f32>) {
    let v_count = mesh.positions.len();
    if v_count == 0 {
        return (Vec::new(), Vec::new());
    }

    // Weld coincident positions so hard-edged meshes still measure true dihedral angles.
    let mut weld_map: HashMap<[i64; 3], usize> = HashMap::with_capacity(v_count);
    let mut weld_of = vec![0usize; v_count];
    let mut weld_pos: Vec<Vec3> = Vec::new();
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    for (i, &p) in mesh.positions.iter().enumerate() {
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
        let key = [
            (p.x as f64 * 1e4).round() as i64,
            (p.y as f64 * 1e4).round() as i64,
            (p.z as f64 * 1e4).round() as i64,
        ];
        let wid = *weld_map.entry(key).or_insert_with(|| {
            let id = weld_pos.len();
            weld_pos.push(p);
            id
        });
        weld_of[i] = wid;
    }

    let w_count = weld_pos.len();
    let mut smooth_n = vec![Vec3::ZERO; w_count];
    let mut neighbors: Vec<Vec<usize>> = vec![Vec::new(); w_count];

    for &[i0, i1, i2] in mesh.indices.as_chunks::<3>().0 {
        let a = i0 as usize;
        let b = i1 as usize;
        let c = i2 as usize;
        if a >= v_count || b >= v_count || c >= v_count {
            continue;
        }
        let pa = mesh.positions[a];
        let pb = mesh.positions[b];
        let pc = mesh.positions[c];
        let fn_unnorm = (pb - pa).cross(pc - pa);
        let wa = weld_of[a];
        let wb = weld_of[b];
        let wc = weld_of[c];
        smooth_n[wa] += fn_unnorm;
        smooth_n[wb] += fn_unnorm;
        smooth_n[wc] += fn_unnorm;
        if wa != wb {
            neighbors[wa].push(wb);
            neighbors[wb].push(wa);
        }
        if wb != wc {
            neighbors[wb].push(wc);
            neighbors[wc].push(wb);
        }
        if wc != wa {
            neighbors[wc].push(wa);
            neighbors[wa].push(wc);
        }
    }

    for n in &mut smooth_n {
        *n = n.normalize_or(Vec3::Y);
    }

    let mut weld_curv = vec![0.5_f32; w_count];
    let mut weld_ao = vec![0.85_f32; w_count];
    let y_span = (max_y - min_y).max(0.25);

    for wi in 0..w_count {
        let nbrs = &neighbors[wi];
        let p = weld_pos[wi];
        let n = smooth_n[wi];
        let mut signed_curv = 0.0_f32;
        if !nbrs.is_empty() {
            let mut accum = 0.0_f32;
            for &nj in nbrs {
                let d = weld_pos[nj] - p;
                let len = d.length();
                if len > 1e-5 {
                    // Positive when neighbors sit behind the tangent plane (convex corner).
                    accum += -d.dot(n) / len;
                }
            }
            signed_curv = accum / nbrs.len() as f32;
        }
        let curv01 = (0.5 + signed_curv * 1.15).clamp(0.0, 1.0);
        weld_curv[wi] = curv01;

        let height_frac = ((p.y - min_y) / y_span).clamp(0.0, 1.0);
        let concavity = (0.5 - curv01).max(0.0) * 2.0;
        let sky_factor = (n.y * 0.5 + 0.5).clamp(0.0, 1.0);
        let ao =
            (0.38 + 0.34 * height_frac + 0.28 * sky_factor - 0.42 * concavity).clamp(0.08, 1.0);
        weld_ao[wi] = ao;
    }

    let curv = (0..v_count).map(|i| weld_curv[weld_of[i]]).collect();
    let ao = (0..v_count).map(|i| weld_ao[weld_of[i]]).collect();
    (curv, ao)
}

/// Fast CPU UV rasterizer populating [`GeometryMasks`] with exact interpolated
/// world positions, world normals, curvature, and ambient occlusion plus seam dilation.
fn rasterize_geometry_masks(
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

    let (vert_curv, vert_ao) = compute_mesh_vertex_curvature_and_ao(mesh);

    let mut world_pos = vec![[0.0_f32; 3]; total];
    let mut world_norm = vec![[0.0_f32, 1.0, 0.0]; total];
    let mut curvature = vec![0.5_f32; total];
    let mut ao = vec![0.85_f32; total];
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
        let min_y = (y0.min(y1).min(y2).floor() as isize).clamp(0, h as isize - 1) as usize;
        let max_y = (y0.max(y1).max(y2).ceil() as isize).clamp(0, h as isize - 1) as usize;

        let pa = mesh.positions[a];
        let pb = mesh.positions[b];
        let pc = mesh.positions[c];
        let na = mesh.normals.get(a).copied().unwrap_or(Vec3::Y);
        let nb = mesh.normals.get(b).copied().unwrap_or(Vec3::Y);
        let nc = mesh.normals.get(c).copied().unwrap_or(Vec3::Y);
        let ca = vert_curv[a];
        let cb = vert_curv[b];
        let cc = vert_curv[c];
        let aoa = vert_ao[a];
        let aob = vert_ao[b];
        let aoc = vert_ao[c];

        for py in min_y..=max_y {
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

    // 8-neighbor gutter dilation so UV seams never sample default background texels.
    let mut next_cov = covered.clone();
    let mut next_pos = world_pos.clone();
    let mut next_norm = world_norm.clone();
    let mut next_curv = curvature.clone();
    let mut next_ao = ao.clone();

    for _ in 0..dilation_px {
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
        covered.clone_from(&next_cov);
        world_pos.clone_from(&next_pos);
        world_norm.clone_from(&next_norm);
        curvature.clone_from(&next_curv);
        ao.clone_from(&next_ao);
        if !changed {
            break;
        }
    }

    // Fill any remaining isolated uncovered texels with mesh centroid so triplanar lookups stay coherent.
    let centroid = mesh
        .positions
        .iter()
        .copied()
        .fold(Vec3::ZERO, |a, b| a + b)
        / v_count as f32;
    for idx in 0..total {
        if !covered[idx] {
            world_pos[idx] = centroid.to_array();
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

/// Extracts a compact single-slot [`BakeTriMesh`] for all triangles matching `target_slot`.
fn extract_material_slot_submesh(mesh: &RenderTriMesh, target_slot: u32) -> BakeTriMesh {
    let mut remap: HashMap<u32, u32> = HashMap::new();
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    let mut indices = Vec::new();

    for (tri_idx, &[a, b, c]) in mesh.indices.as_chunks::<3>().0.iter().enumerate() {
        let slot = mesh.triangle_materials.get(tri_idx).copied().unwrap_or(0);
        if slot != target_slot {
            continue;
        }
        for orig in [a, b, c] {
            let new_idx = *remap.entry(orig).or_insert_with(|| {
                let idx = positions.len() as u32;
                let oi = orig as usize;
                positions.push(mesh.positions.get(oi).copied().unwrap_or(Vec3::ZERO));
                normals.push(mesh.normals.get(oi).copied().unwrap_or(Vec3::Y));
                uvs.push(mesh.uvs.get(oi).copied().unwrap_or([0.0, 0.0]));
                idx
            });
            indices.push(new_idx);
        }
    }

    let tri_count = indices.len() / 3;
    BakeTriMesh {
        positions,
        normals,
        uvs,
        indices,
        triangle_materials: vec![target_slot; tri_count],
    }
}

/// Cooks geometry-aware PBR textures from each slot's [`MaterialStack`] and packages
/// all primitives into a single self-contained 4-byte-aligned glTF 2.0 `.glb` buffer.
fn cook_and_package_glb(
    asset_name: &str,
    mesh: &RenderTriMesh,
    materials: &[(&str, MaterialStack)],
    texture_size: u32,
    use_bvh_bake: bool,
    unwrap_uvs: bool,
) -> Result<EnvAssetGlb, String> {
    const TARGET_ARRAY_BUFFER: u32 = 34962;
    const TARGET_ELEMENT_ARRAY_BUFFER: u32 = 34963;
    const COMPONENT_UNSIGNED_INT: u32 = 5125;
    const COMPONENT_FLOAT: u32 = 5126;
    const MODE_TRIANGLES: u32 = 4;

    let tex_size = sanitize_tex_size(texture_size);
    if mesh.positions.is_empty() || mesh.indices.len() < 3 {
        return Ok(EnvAssetGlb {
            name: asset_name.to_string(),
            glb_bytes: Vec::new(),
            vertex_count: 0,
            triangle_count: 0,
            bounds_min: Vec3::ZERO,
            bounds_max: Vec3::ZERO,
        });
    }

    // Collect distinct non-empty material slots in ascending deterministic order.
    let mut slot_set: BTreeMap<u32, ()> = BTreeMap::new();
    let tri_total = mesh.indices.len() / 3;
    for tri_idx in 0..tri_total {
        let slot = mesh.triangle_materials.get(tri_idx).copied().unwrap_or(0);
        slot_set.insert(slot, ());
    }

    let mut bin: Vec<u8> = Vec::new();
    let mut views: Vec<Value> = Vec::new();
    let mut accessors: Vec<Value> = Vec::new();
    let mut primitives: Vec<Value> = Vec::new();
    let mut gltf_materials: Vec<Value> = Vec::new();
    let mut images: Vec<Value> = Vec::new();
    let mut textures: Vec<Value> = Vec::new();

    let mut total_verts = 0usize;
    let mut total_tris = 0usize;
    let mut global_min = Vec3::splat(f32::INFINITY);
    let mut global_max = Vec3::splat(f32::NEG_INFINITY);

    let mut push_view = |bytes: &[u8], target: Option<u32>| -> usize {
        let offset = bin.len();
        bin.extend_from_slice(bytes);
        bin.resize(bin.len().next_multiple_of(4), 0);
        let mut view = json!({
            "buffer": 0,
            "byteOffset": offset,
            "byteLength": bytes.len(),
        });
        if let Some(t) = target {
            view["target"] = json!(t);
        }
        views.push(view);
        views.len() - 1
    };

    for &slot in slot_set.keys() {
        let mut sub = extract_material_slot_submesh(mesh, slot);
        if sub.positions.is_empty() || sub.indices.len() < 3 {
            continue;
        }

        if unwrap_uvs {
            let uv_opts = UvPackOptions {
                base: UvUnwrapConfig {
                    angle_threshold_deg: 66.0,
                    gutter_px: 3,
                    atlas_size: tex_size,
                    split_by_material: false,
                },
                conformal_iterations: 4,
                packing_mode: UvPackingMode::RotatedSkyline,
            };
            if let Ok(unwrapped) = unwrap_and_pack_uvs_with_options(&sub, &[], &uv_opts) {
                sub = unwrapped.mesh;
            }
        }

        let masks = if use_bvh_bake {
            let bake_cfg = BakeConfig {
                width: tex_size,
                height: tex_size,
                cage_offset: 0.08,
                max_ray_distance: 0.35,
                ao_samples: 6,
                ao_max_distance: 1.2,
                thickness_samples: 0,
                thickness_max_distance: 1.0,
                dilation_px: 3,
            };
            bake_high_to_low(&sub, &sub, &bake_cfg)
                .map(|b| b.to_geometry_masks())
                .unwrap_or_else(|_| rasterize_geometry_masks(&sub, tex_size, tex_size, 3))
        } else {
            rasterize_geometry_masks(&sub, tex_size, tex_size, 3)
        };

        let (mat_name, stack) = materials
            .get(slot as usize)
            .or_else(|| materials.first())
            .ok_or_else(|| "at least one MaterialStack is required".to_string())?;
        let graph = stack.compile_to_material_graph()?;
        let pbr = graph
            .bake_with_geometry(tex_size, tex_size, &masks)
            .map_err(|err| err.to_string())?;
        let encoded = encode_pbr_pngs(&pbr)?;

        let vert_count = sub.positions.len();
        let index_count = (sub.indices.len() / 3) * 3;
        let optimized_indices = optimize_vertex_cache(&sub.indices[..index_count], vert_count);
        let tangents =
            compute_vertex_tangents(&sub.positions, &sub.normals, &sub.uvs, &optimized_indices);

        // Pack POSITION and bounds.
        let mut min_p = [f32::INFINITY; 3];
        let mut max_p = [f32::NEG_INFINITY; 3];
        let mut pos_bytes = Vec::with_capacity(vert_count * 12);
        for &p in &sub.positions {
            let arr = p.to_array();
            for (axis, &raw) in arr.iter().enumerate() {
                let v = canon_f32(raw);
                if v < min_p[axis] {
                    min_p[axis] = v;
                }
                if v > max_p[axis] {
                    max_p[axis] = v;
                }
                pos_bytes.extend_from_slice(&v.to_le_bytes());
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
        global_min = global_min.min(Vec3::from(min_clean));
        global_max = global_max.max(Vec3::from(max_clean));
        let pos_view = push_view(&pos_bytes, Some(TARGET_ARRAY_BUFFER));

        // Pack NORMAL.
        let mut norm_bytes = Vec::with_capacity(vert_count * 12);
        for i in 0..vert_count {
            let n = sub.normals.get(i).copied().unwrap_or(Vec3::Y).to_array();
            for c in n {
                norm_bytes.extend_from_slice(&canon_f32(c).to_le_bytes());
            }
        }
        let norm_view = push_view(&norm_bytes, Some(TARGET_ARRAY_BUFFER));

        // Pack TEXCOORD_0.
        let mut uv_bytes = Vec::with_capacity(vert_count * 8);
        for i in 0..vert_count {
            let uv = sub.uvs.get(i).copied().unwrap_or([0.0, 0.0]);
            for c in uv {
                uv_bytes.extend_from_slice(&canon_f32(c).to_le_bytes());
            }
        }
        let uv_view = push_view(&uv_bytes, Some(TARGET_ARRAY_BUFFER));

        // Pack TANGENT (VEC4).
        let mut tan_bytes = Vec::with_capacity(vert_count * 16);
        for t in &tangents {
            for c in t {
                tan_bytes.extend_from_slice(&canon_f32(*c).to_le_bytes());
            }
        }
        let tan_view = push_view(&tan_bytes, Some(TARGET_ARRAY_BUFFER));

        // Pack INDICES.
        let mut idx_bytes = Vec::with_capacity(optimized_indices.len() * 4);
        for &idx in &optimized_indices {
            idx_bytes.extend_from_slice(&idx.to_le_bytes());
        }
        let idx_view = push_view(&idx_bytes, Some(TARGET_ELEMENT_ARRAY_BUFFER));

        let pos_acc = accessors.len();
        accessors.push(json!({
            "bufferView": pos_view,
            "byteOffset": 0,
            "componentType": COMPONENT_FLOAT,
            "count": vert_count,
            "type": "VEC3",
            "min": min_clean,
            "max": max_clean,
        }));
        let norm_acc = accessors.len();
        accessors.push(json!({
            "bufferView": norm_view,
            "byteOffset": 0,
            "componentType": COMPONENT_FLOAT,
            "count": vert_count,
            "type": "VEC3",
        }));
        let uv_acc = accessors.len();
        accessors.push(json!({
            "bufferView": uv_view,
            "byteOffset": 0,
            "componentType": COMPONENT_FLOAT,
            "count": vert_count,
            "type": "VEC2",
        }));
        let tan_acc = accessors.len();
        accessors.push(json!({
            "bufferView": tan_view,
            "byteOffset": 0,
            "componentType": COMPONENT_FLOAT,
            "count": vert_count,
            "type": "VEC4",
        }));
        let idx_acc = accessors.len();
        accessors.push(json!({
            "bufferView": idx_view,
            "byteOffset": 0,
            "componentType": COMPONENT_UNSIGNED_INT,
            "count": optimized_indices.len(),
            "type": "SCALAR",
        }));

        // Embed PNG textures and create glTF PBR material.
        let albedo_view = push_view(&encoded.albedo_png, None);
        let albedo_tex_idx = textures.len();
        images.push(json!({ "bufferView": albedo_view, "mimeType": "image/png" }));
        textures.push(json!({ "source": albedo_tex_idx, "sampler": 0 }));

        let surface_view = push_view(&encoded.surface_png, None);
        let surface_tex_idx = textures.len();
        images.push(json!({ "bufferView": surface_view, "mimeType": "image/png" }));
        textures.push(json!({ "source": surface_tex_idx, "sampler": 0 }));

        let mut mat = Map::new();
        mat.insert("name".into(), json!(mat_name));
        mat.insert(
            "pbrMetallicRoughness".into(),
            json!({
                "baseColorFactor": [1.0, 1.0, 1.0, 1.0],
                "baseColorTexture": { "index": albedo_tex_idx },
                "metallicFactor": 1.0,
                "roughnessFactor": 1.0,
                "metallicRoughnessTexture": { "index": surface_tex_idx },
            }),
        );
        if let Some(normal_png) = &encoded.normal_png {
            let normal_view = push_view(normal_png, None);
            let normal_tex_idx = textures.len();
            images.push(json!({ "bufferView": normal_view, "mimeType": "image/png" }));
            textures.push(json!({ "source": normal_tex_idx, "sampler": 0 }));
            mat.insert("normalTexture".into(), json!({ "index": normal_tex_idx }));
        }

        let mat_idx = gltf_materials.len();
        gltf_materials.push(Value::Object(mat));

        primitives.push(json!({
            "attributes": {
                "POSITION": pos_acc,
                "NORMAL": norm_acc,
                "TEXCOORD_0": uv_acc,
                "TANGENT": tan_acc,
            },
            "indices": idx_acc,
            "material": mat_idx,
            "mode": MODE_TRIANGLES,
        }));

        total_verts += vert_count;
        total_tris += optimized_indices.len() / 3;
    }

    if primitives.is_empty() {
        return Ok(EnvAssetGlb {
            name: asset_name.to_string(),
            glb_bytes: Vec::new(),
            vertex_count: 0,
            triangle_count: 0,
            bounds_min: Vec3::ZERO,
            bounds_max: Vec3::ZERO,
        });
    }

    let mut doc = Map::new();
    doc.insert(
        "asset".into(),
        json!({
            "version": "2.0",
            "generator": "rndr_pipeline::env_kit",
        }),
    );
    doc.insert("scene".into(), json!(0));
    doc.insert(
        "scenes".into(),
        json!([{
            "name": asset_name,
            "nodes": [0],
        }]),
    );
    doc.insert(
        "nodes".into(),
        json!([{
            "name": asset_name,
            "mesh": 0,
        }]),
    );
    doc.insert(
        "meshes".into(),
        json!([{
            "name": asset_name,
            "primitives": primitives,
        }]),
    );
    doc.insert("materials".into(), json!(gltf_materials));
    doc.insert("textures".into(), json!(textures));
    doc.insert("images".into(), json!(images));
    doc.insert(
        "samplers".into(),
        json!([{
            "magFilter": 9729,
            "minFilter": 9987,
            "wrapS": 10497,
            "wrapT": 10497,
        }]),
    );
    doc.insert("accessors".into(), json!(accessors));
    doc.insert("bufferViews".into(), json!(views));
    doc.insert("buffers".into(), json!([{ "byteLength": bin.len() }]));

    let mut json_bytes = serde_json::to_vec(&Value::Object(doc))
        .map_err(|err| format!("failed to serialize glTF JSON: {err}"))?;
    json_bytes.resize(json_bytes.len().next_multiple_of(4), b' ');

    let total_len = 12usize
        .checked_add(8 + json_bytes.len())
        .and_then(|n| n.checked_add(8 + bin.len()))
        .ok_or_else(|| "GLB payload size overflowed".to_string())?;
    let total_len_u32 =
        u32::try_from(total_len).map_err(|_| "GLB payload exceeds 4 GiB limit".to_string())?;

    let mut glb = Vec::with_capacity(total_len);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2_u32.to_le_bytes());
    glb.extend_from_slice(&total_len_u32.to_le_bytes());
    glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"JSON");
    glb.extend_from_slice(&json_bytes);
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"BIN\0");
    glb.extend_from_slice(&bin);

    Ok(EnvAssetGlb {
        name: asset_name.to_string(),
        glb_bytes: glb,
        vertex_count: total_verts,
        triangle_count: total_tris,
        bounds_min: global_min,
        bounds_max: global_max,
    })
}

// ---------------------------------------------------------------------------
// Curated Geometry-Aware CRPG PBR Material Stacks
// ---------------------------------------------------------------------------

fn flagstone_road_material(seed: u32) -> MaterialStack {
    MaterialStack::new("coastal_flagstone_road")
        .with_bump_strength(1.35)
        .with_layer(MaterialLayer::new(
            "worn_flagstone_base",
            LayerSurface::solid(LinearRgb::new(0.41, 0.39, 0.35), 0.78, 0.0)
                .with_variation(0.24, 3.8, seed.wrapping_add(11))
                .with_height(0.18),
            SmartMask::Full,
        ))
        .with_layer(
            MaterialLayer::new(
                "mortar_crevice_earth",
                LayerSurface::solid(LinearRgb::new(0.21, 0.18, 0.14), 0.94, 0.0)
                    .with_variation(0.18, 6.0, seed.wrapping_add(23))
                    .with_height(-0.28),
                SmartMask::RecessGrime {
                    ao_weight: 0.75,
                    curvature_weight: 0.65,
                    contrast: 1.4,
                    breakup_scale: 4.5,
                    seed: seed.wrapping_add(31),
                },
            )
            .with_opacity(0.85),
        )
        .with_layer(
            MaterialLayer::new(
                "polished_wheel_wear",
                LayerSurface::solid(LinearRgb::new(0.50, 0.48, 0.43), 0.56, 0.0).with_height(0.10),
                SmartMask::ChamferWear {
                    curvature_threshold: 0.52,
                    sharpness: 3.5,
                    scratch_scale: 5.5,
                    scratch_contrast: 0.45,
                    seed: seed.wrapping_add(47),
                },
            )
            .with_opacity(0.55),
        )
}

fn granite_curb_material(seed: u32) -> MaterialStack {
    MaterialStack::new("granite_road_curb")
        .with_bump_strength(1.4)
        .with_layer(MaterialLayer::new(
            "dressed_granite",
            LayerSurface::solid(LinearRgb::new(0.47, 0.46, 0.43), 0.80, 0.0)
                .with_variation(0.22, 4.2, seed.wrapping_add(61))
                .with_height(0.16),
            SmartMask::Full,
        ))
        .with_layer(
            MaterialLayer::new(
                "chipped_curb_arris",
                LayerSurface::solid(LinearRgb::new(0.60, 0.58, 0.54), 0.68, 0.0).with_height(0.08),
                SmartMask::ChamferWear {
                    curvature_threshold: 0.54,
                    sharpness: 4.2,
                    scratch_scale: 6.5,
                    scratch_contrast: 0.55,
                    seed: seed.wrapping_add(73),
                },
            )
            .with_opacity(0.65),
        )
        .with_layer(
            MaterialLayer::new(
                "curb_moss_edge",
                LayerSurface::solid(LinearRgb::new(0.18, 0.30, 0.14), 0.90, 0.0)
                    .with_variation(0.20, 5.0, seed.wrapping_add(89))
                    .with_height(0.06),
                SmartMask::TopDust {
                    normal_threshold: 0.72,
                    sharpness: 4.0,
                    breakup_scale: 3.4,
                    seed: seed.wrapping_add(97),
                },
            )
            .with_opacity(0.42),
        )
}

fn stair_masonry_material(seed: u32) -> MaterialStack {
    MaterialStack::new("coastal_stair_granite")
        .with_bump_strength(1.95)
        .with_layer(MaterialLayer::new(
            "chipped_granite_slab",
            LayerSurface::solid(LinearRgb::new(0.47, 0.46, 0.42), 0.80, 0.0)
                .with_variation(0.26, 5.2, seed.wrapping_add(101))
                .with_height(0.20),
            SmartMask::Full,
        ))
        .with_layer(
            MaterialLayer::new(
                "granite_mineral_grain",
                LayerSurface::solid(LinearRgb::new(0.32, 0.31, 0.28), 0.88, 0.0).with_height(-0.18),
                SmartMask::TriplanarNoise {
                    scale: 6.4,
                    blend_sharpness: 5.0,
                    octaves: 4,
                    seed: seed.wrapping_add(107),
                },
            )
            .with_opacity(0.48)
            .with_blend_mode(StackBlendMode::Multiply),
        )
        .with_layer(
            MaterialLayer::new(
                "riser_cavity_dirt",
                LayerSurface::solid(LinearRgb::new(0.18, 0.16, 0.12), 0.96, 0.0).with_height(-0.30),
                SmartMask::RecessGrime {
                    ao_weight: 0.86,
                    curvature_weight: 0.78,
                    contrast: 1.85,
                    breakup_scale: 5.2,
                    seed: seed.wrapping_add(113),
                },
            )
            .with_opacity(0.86),
        )
        .with_layer(
            MaterialLayer::new(
                "chipped_nosing_wear",
                LayerSurface::solid(LinearRgb::new(0.65, 0.63, 0.57), 0.58, 0.0).with_height(0.16),
                SmartMask::ChamferWear {
                    curvature_threshold: 0.54,
                    sharpness: 5.4,
                    scratch_scale: 7.2,
                    scratch_contrast: 0.58,
                    seed: seed.wrapping_add(127),
                },
            )
            .with_opacity(0.70),
        )
        .with_layer(
            MaterialLayer::new(
                "stair_joint_moss",
                LayerSurface::solid(LinearRgb::new(0.16, 0.31, 0.12), 0.92, 0.0)
                    .with_variation(0.24, 5.5, seed.wrapping_add(139))
                    .with_height(0.10),
                SmartMask::TopDust {
                    normal_threshold: 0.74,
                    sharpness: 8.5,
                    breakup_scale: 4.4,
                    seed: seed.wrapping_add(149),
                },
            )
            .with_opacity(0.42),
        )
}

fn stair_earthy_riser_material(seed: u32) -> MaterialStack {
    MaterialStack::new("coastal_stair_earthy_riser")
        .with_bump_strength(1.80)
        .with_layer(MaterialLayer::new(
            "compacted_riser_earth",
            LayerSurface::solid(LinearRgb::new(0.19, 0.16, 0.12), 0.96, 0.0)
                .with_variation(0.28, 6.2, seed.wrapping_add(163))
                .with_height(-0.18),
            SmartMask::Full,
        ))
        .with_layer(
            MaterialLayer::new(
                "riser_seam_moss",
                LayerSurface::solid(LinearRgb::new(0.14, 0.27, 0.10), 0.94, 0.0)
                    .with_variation(0.22, 5.8, seed.wrapping_add(173))
                    .with_height(0.12),
                SmartMask::TriplanarNoise {
                    scale: 5.2,
                    blend_sharpness: 3.5,
                    octaves: 4,
                    seed: seed.wrapping_add(181),
                },
            )
            .with_opacity(0.55),
        )
}

fn weathered_timber_material(seed: u32, damp_water_y: Option<f32>) -> MaterialStack {
    let mut stack = MaterialStack::new("weathered_coastal_timber")
        .with_bump_strength(1.55)
        .with_layer(MaterialLayer::new(
            "aged_oak_grain",
            LayerSurface::solid(LinearRgb::new(0.32, 0.23, 0.16), 0.84, 0.0)
                .with_variation(0.28, 8.2, seed.wrapping_add(201))
                .with_height(0.22),
            SmartMask::Full,
        ))
        .with_layer(
            MaterialLayer::new(
                "sun_bleached_crest",
                LayerSurface::solid(LinearRgb::new(0.47, 0.42, 0.35), 0.78, 0.0)
                    .with_variation(0.18, 5.6, seed.wrapping_add(211))
                    .with_height(0.08),
                SmartMask::TopDust {
                    normal_threshold: 0.64,
                    sharpness: 3.8,
                    breakup_scale: 3.6,
                    seed: seed.wrapping_add(223),
                },
            )
            .with_opacity(0.54),
        )
        .with_layer(
            MaterialLayer::new(
                "joint_rot_grime",
                LayerSurface::solid(LinearRgb::new(0.13, 0.10, 0.07), 0.95, 0.0).with_height(-0.24),
                SmartMask::RecessGrime {
                    ao_weight: 0.80,
                    curvature_weight: 0.60,
                    contrast: 1.55,
                    breakup_scale: 6.2,
                    seed: seed.wrapping_add(229),
                },
            )
            .with_opacity(0.74),
        );

    if let Some(water_y) = damp_water_y {
        stack = stack.with_layer(
            MaterialLayer::new(
                "tidal_waterline_damp",
                LayerSurface::solid(LinearRgb::new(0.10, 0.14, 0.10), 0.34, 0.0)
                    .with_variation(0.18, 4.5, seed.wrapping_add(241))
                    .with_height(-0.10),
                SmartMask::HeightBand {
                    min_y: water_y - 3.2,
                    max_y: water_y + 0.48,
                    softness: 0.32,
                },
            )
            .with_opacity(0.90),
        );
    }

    stack
}

fn dock_driftwood_material(seed: u32, water_y: f32) -> MaterialStack {
    MaterialStack::new("coastal_driftwood_planks")
        .with_bump_strength(1.85)
        .with_layer(MaterialLayer::new(
            "driftwood_grey_brown_base",
            LayerSurface::solid(LinearRgb::new(0.36, 0.32, 0.27), 0.86, 0.0)
                .with_variation(0.30, 9.2, seed.wrapping_add(251))
                .with_height(0.24),
            SmartMask::Full,
        ))
        .with_layer(
            MaterialLayer::new(
                "weathered_wood_grain_streaks",
                LayerSurface::solid(LinearRgb::new(0.22, 0.18, 0.14), 0.93, 0.0).with_height(-0.26),
                SmartMask::TriplanarNoise {
                    scale: 9.5,
                    blend_sharpness: 5.5,
                    octaves: 5,
                    seed: seed.wrapping_add(257),
                },
            )
            .with_opacity(0.55)
            .with_blend_mode(StackBlendMode::Multiply),
        )
        .with_layer(
            MaterialLayer::new(
                "salt_bleached_plank_top",
                LayerSurface::solid(LinearRgb::new(0.53, 0.49, 0.43), 0.78, 0.0)
                    .with_variation(0.22, 6.4, seed.wrapping_add(263))
                    .with_height(0.10),
                SmartMask::TopDust {
                    normal_threshold: 0.70,
                    sharpness: 5.2,
                    breakup_scale: 4.5,
                    seed: seed.wrapping_add(269),
                },
            )
            .with_opacity(0.62),
        )
        .with_layer(
            MaterialLayer::new(
                "splintered_plank_edges",
                LayerSurface::solid(LinearRgb::new(0.58, 0.54, 0.47), 0.72, 0.0).with_height(0.12),
                SmartMask::ChamferWear {
                    curvature_threshold: 0.54,
                    sharpness: 5.0,
                    scratch_scale: 8.0,
                    scratch_contrast: 0.60,
                    seed: seed.wrapping_add(271),
                },
            )
            .with_opacity(0.55),
        )
        .with_layer(
            MaterialLayer::new(
                "plank_joint_grime",
                LayerSurface::solid(LinearRgb::new(0.12, 0.10, 0.08), 0.96, 0.0).with_height(-0.28),
                SmartMask::RecessGrime {
                    ao_weight: 0.84,
                    curvature_weight: 0.68,
                    contrast: 1.7,
                    breakup_scale: 6.5,
                    seed: seed.wrapping_add(277),
                },
            )
            .with_opacity(0.78),
        )
        .with_layer(
            MaterialLayer::new(
                "tidal_algae_waterline",
                LayerSurface::solid(LinearRgb::new(0.09, 0.15, 0.10), 0.30, 0.0)
                    .with_variation(0.22, 5.0, seed.wrapping_add(281))
                    .with_height(-0.10),
                SmartMask::HeightBand {
                    min_y: water_y - 3.5,
                    max_y: water_y + 0.50,
                    softness: 0.30,
                },
            )
            .with_opacity(0.92),
        )
}

fn coastal_limestone_rock_material(moss_amount: f32, seed: u32) -> MaterialStack {
    let moss = moss_amount.clamp(0.0, 1.0);
    // Crisp upward-facing horizontal shelf mask (`normal.y > 0.72`) modulated by strata elevation
    // and sharp micro-breakup so moss clings cleanly to flat rock terraces instead of airbrushed
    // gradients on vertical fracture walls.
    let shelf_moss_mask = SmartMask::TopDust {
        normal_threshold: 0.73,
        sharpness: 10.5,
        breakup_scale: 4.8,
        seed: seed.wrapping_add(367),
    }
    .multiply(SmartMask::HeightBand {
        min_y: 0.16,
        max_y: 12.0,
        softness: 0.22,
    });
    let upper_cushion_moss = SmartMask::TopDust {
        normal_threshold: 0.80,
        sharpness: 13.0,
        breakup_scale: 6.0,
        seed: seed.wrapping_add(379),
    };

    MaterialStack::new("fractured_stratified_granite")
        .with_bump_strength(2.35)
        .with_layer(MaterialLayer::new(
            "granite_cleavage_core",
            LayerSurface::solid(LinearRgb::new(0.42, 0.40, 0.36), 0.86, 0.0)
                .with_variation(0.28, 4.6, seed.wrapping_add(307))
                .with_height(0.22),
            SmartMask::Full,
        ))
        .with_layer(
            MaterialLayer::new(
                "sedimentary_strata_veins",
                LayerSurface::solid(LinearRgb::new(0.27, 0.25, 0.21), 0.91, 0.0)
                    .with_variation(0.24, 6.8, seed.wrapping_add(313))
                    .with_height(-0.32),
                SmartMask::TriplanarNoise {
                    scale: 3.6,
                    blend_sharpness: 6.0,
                    octaves: 5,
                    seed: seed.wrapping_add(317),
                },
            )
            .with_opacity(0.64)
            .with_blend_mode(StackBlendMode::Multiply),
        )
        .with_layer(
            MaterialLayer::new(
                "chiseled_cleavage_ridges",
                LayerSurface::solid(LinearRgb::new(0.64, 0.61, 0.55), 0.72, 0.0).with_height(0.24),
                SmartMask::ChamferWear {
                    curvature_threshold: 0.56,
                    sharpness: 6.8,
                    scratch_scale: 7.4,
                    scratch_contrast: 0.65,
                    seed: seed.wrapping_add(331),
                },
            )
            .with_opacity(0.72),
        )
        .with_layer(
            MaterialLayer::new(
                "fracture_crack_cavity_ao",
                LayerSurface::solid(LinearRgb::new(0.11, 0.10, 0.08), 0.97, 0.0).with_height(-0.44),
                SmartMask::RecessGrime {
                    ao_weight: 0.92,
                    curvature_weight: 0.86,
                    contrast: 2.2,
                    breakup_scale: 5.5,
                    seed: seed.wrapping_add(347),
                },
            )
            .with_opacity(0.92),
        )
        .with_layer(
            MaterialLayer::new(
                "strata_shelf_moss_carpet",
                LayerSurface::solid(LinearRgb::new(0.15, 0.31, 0.10), 0.92, 0.0)
                    .with_variation(0.24, 5.4, seed.wrapping_add(359))
                    .with_height(0.18),
                shelf_moss_mask,
            )
            .with_opacity(moss),
        )
        .with_layer(
            MaterialLayer::new(
                "sunlit_ledge_moss_cushion",
                LayerSurface::solid(LinearRgb::new(0.24, 0.40, 0.13), 0.90, 0.0)
                    .with_variation(0.20, 6.2, seed.wrapping_add(383))
                    .with_height(0.20),
                upper_cushion_moss,
            )
            .with_opacity(moss * 0.72),
        )
}

fn cottage_plinth_material(seed: u32) -> MaterialStack {
    let base_seam_damp = SmartMask::HeightBand {
        min_y: -0.45,
        max_y: 0.62,
        softness: 0.35,
    }
    .multiply(SmartMask::TriplanarNoise {
        scale: 4.8,
        blend_sharpness: 3.5,
        octaves: 4,
        seed: seed.wrapping_add(419),
    });

    MaterialStack::new("cottage_stone_plinth")
        .with_bump_strength(1.90)
        .with_layer(MaterialLayer::new(
            "fieldstone_rubble",
            LayerSurface::solid(LinearRgb::new(0.39, 0.37, 0.33), 0.86, 0.0)
                .with_variation(0.30, 5.2, seed.wrapping_add(401))
                .with_height(0.26),
            SmartMask::Full,
        ))
        .with_layer(
            MaterialLayer::new(
                "chipped_quoin_edges",
                LayerSurface::solid(LinearRgb::new(0.56, 0.53, 0.47), 0.74, 0.0).with_height(0.14),
                SmartMask::ChamferWear {
                    curvature_threshold: 0.55,
                    sharpness: 5.2,
                    scratch_scale: 6.4,
                    scratch_contrast: 0.58,
                    seed: seed.wrapping_add(405),
                },
            )
            .with_opacity(0.62),
        )
        .with_layer(
            MaterialLayer::new(
                "mortar_crevice_moss",
                LayerSurface::solid(LinearRgb::new(0.15, 0.23, 0.11), 0.94, 0.0).with_height(-0.28),
                SmartMask::RecessGrime {
                    ao_weight: 0.86,
                    curvature_weight: 0.70,
                    contrast: 1.8,
                    breakup_scale: 5.2,
                    seed: seed.wrapping_add(409),
                },
            )
            .with_opacity(0.82),
        )
        .with_layer(
            MaterialLayer::new(
                "ground_seam_damp_moss",
                LayerSurface::solid(LinearRgb::new(0.13, 0.24, 0.10), 0.91, 0.0)
                    .with_variation(0.20, 6.0, seed.wrapping_add(415))
                    .with_height(0.08),
                base_seam_damp,
            )
            .with_opacity(0.75),
        )
}

fn cottage_plaster_material(seed: u32) -> MaterialStack {
    // Rising damp & moss streaks creeping up from the wall-ground plinth seam.
    let rising_damp_streaks = SmartMask::HeightBand {
        min_y: -0.35,
        max_y: 1.15,
        softness: 0.55,
    }
    .multiply(SmartMask::TriplanarNoise {
        scale: 4.4,
        blend_sharpness: 3.0,
        octaves: 4,
        seed: seed.wrapping_add(437),
    });

    MaterialStack::new("whitewashed_lime_plaster")
        .with_bump_strength(1.05)
        .with_layer(MaterialLayer::new(
            "lime_plaster",
            LayerSurface::solid(LinearRgb::new(0.80, 0.76, 0.67), 0.87, 0.0)
                .with_variation(0.18, 4.2, seed.wrapping_add(421))
                .with_height(0.10),
            SmartMask::Full,
        ))
        .with_layer(
            MaterialLayer::new(
                "rain_base_splash",
                LayerSurface::solid(LinearRgb::new(0.41, 0.37, 0.29), 0.93, 0.0)
                    .with_variation(0.22, 5.5, seed.wrapping_add(433))
                    .with_height(-0.08),
                SmartMask::HeightBand {
                    min_y: -0.5,
                    max_y: 0.88,
                    softness: 0.45,
                },
            )
            .with_opacity(0.68),
        )
        .with_layer(
            MaterialLayer::new(
                "rising_damp_moss_streaks",
                LayerSurface::solid(LinearRgb::new(0.21, 0.28, 0.14), 0.94, 0.0)
                    .with_variation(0.24, 6.4, seed.wrapping_add(439))
                    .with_height(-0.06),
                rising_damp_streaks,
            )
            .with_opacity(0.72),
        )
        .with_layer(
            MaterialLayer::new(
                "eave_shadow_grime",
                LayerSurface::solid(LinearRgb::new(0.38, 0.35, 0.30), 0.93, 0.0).with_height(-0.12),
                SmartMask::RecessGrime {
                    ao_weight: 0.78,
                    curvature_weight: 0.52,
                    contrast: 1.55,
                    breakup_scale: 4.2,
                    seed: seed.wrapping_add(443),
                },
            )
            .with_opacity(0.58),
        )
}

fn cottage_timber_material(seed: u32) -> MaterialStack {
    MaterialStack::new("dark_structural_oak")
        .with_bump_strength(1.55)
        .with_layer(MaterialLayer::new(
            "tarred_oak_base",
            LayerSurface::solid(LinearRgb::new(0.19, 0.13, 0.09), 0.83, 0.0)
                .with_variation(0.26, 7.6, seed.wrapping_add(457))
                .with_height(0.20),
            SmartMask::Full,
        ))
        .with_layer(
            MaterialLayer::new(
                "worn_beam_chamfer",
                LayerSurface::solid(LinearRgb::new(0.34, 0.26, 0.18), 0.74, 0.0).with_height(0.10),
                SmartMask::ChamferWear {
                    curvature_threshold: 0.54,
                    sharpness: 4.4,
                    scratch_scale: 7.5,
                    scratch_contrast: 0.55,
                    seed: seed.wrapping_add(463),
                },
            )
            .with_opacity(0.60),
        )
}

fn cottage_thatch_material(seed: u32, eave_y: f32) -> MaterialStack {
    MaterialStack::new("golden_layered_thatch")
        .with_bump_strength(2.25)
        .with_layer(MaterialLayer::new(
            "golden_straw_base",
            LayerSurface::solid(LinearRgb::new(0.55, 0.43, 0.22), 0.92, 0.0)
                .with_variation(0.34, 11.5, seed.wrapping_add(503))
                .with_height(0.34),
            SmartMask::Full,
        ))
        .with_layer(
            MaterialLayer::new(
                "bundled_reed_courses",
                LayerSurface::solid(LinearRgb::new(0.36, 0.27, 0.13), 0.96, 0.0).with_height(-0.32),
                SmartMask::TriplanarNoise {
                    scale: 8.5,
                    blend_sharpness: 3.5,
                    octaves: 5,
                    seed: seed.wrapping_add(509),
                },
            )
            .with_opacity(0.62)
            .with_blend_mode(StackBlendMode::Multiply),
        )
        .with_layer(
            MaterialLayer::new(
                "fringe_edge_sun_bleach",
                LayerSurface::solid(LinearRgb::new(0.68, 0.57, 0.34), 0.88, 0.0).with_height(0.16),
                SmartMask::ChamferWear {
                    curvature_threshold: 0.53,
                    sharpness: 4.6,
                    scratch_scale: 9.0,
                    scratch_contrast: 0.65,
                    seed: seed.wrapping_add(515),
                },
            )
            .with_opacity(0.48),
        )
        .with_layer(
            MaterialLayer::new(
                "damp_eave_drip",
                LayerSurface::solid(LinearRgb::new(0.22, 0.17, 0.09), 0.96, 0.0).with_height(-0.20),
                SmartMask::HeightBand {
                    min_y: eave_y - 0.7,
                    max_y: eave_y + 0.42,
                    softness: 0.32,
                },
            )
            .with_opacity(0.68),
        )
        .with_layer(
            MaterialLayer::new(
                "ridge_moss_patches",
                LayerSurface::solid(LinearRgb::new(0.18, 0.31, 0.11), 0.94, 0.0)
                    .with_variation(0.24, 5.2, seed.wrapping_add(521))
                    .with_height(0.14),
                SmartMask::TopDust {
                    normal_threshold: 0.72,
                    sharpness: 7.5,
                    breakup_scale: 4.2,
                    seed: seed.wrapping_add(541),
                },
            )
            .with_opacity(0.44),
        )
}

fn market_awning_material(seed: u32) -> MaterialStack {
    MaterialStack::new("coastal_market_linen")
        .with_bump_strength(1.05)
        .with_layer(MaterialLayer::new(
            "terracotta_linen",
            LayerSurface::solid(LinearRgb::new(0.64, 0.31, 0.19), 0.88, 0.0)
                .with_variation(0.18, 4.8, seed.wrapping_add(601))
                .with_height(0.10),
            SmartMask::Full,
        ))
        .with_layer(
            MaterialLayer::new(
                "woven_canvas_threads",
                LayerSurface::solid(LinearRgb::new(0.78, 0.68, 0.52), 0.90, 0.0).with_height(0.16),
                SmartMask::FabricWeave {
                    warp_scale: 20.0,
                    weft_scale: 20.0,
                    thread_contrast: 0.62,
                },
            )
            .with_opacity(0.42),
        )
}

fn ancient_ruins_material(weathering: f32, seed: u32) -> MaterialStack {
    let w = weathering.clamp(0.0, 1.0);
    let base_seam_streaks = SmartMask::HeightBand {
        min_y: -0.5,
        max_y: 0.95,
        softness: 0.48,
    }
    .multiply(SmartMask::TriplanarNoise {
        scale: 4.6,
        blend_sharpness: 3.5,
        octaves: 4,
        seed: seed.wrapping_add(743),
    });

    MaterialStack::new("weathered_ancient_limestone")
        .with_bump_strength(2.15)
        .with_layer(MaterialLayer::new(
            "carved_limestone",
            LayerSurface::solid(LinearRgb::new(0.49, 0.47, 0.42), 0.85, 0.0)
                .with_variation(0.28, 4.2, seed.wrapping_add(701))
                .with_height(0.24),
            SmartMask::Full,
        ))
        .with_layer(
            MaterialLayer::new(
                "chipped_ashlar_edges",
                LayerSurface::solid(LinearRgb::new(0.67, 0.64, 0.58), 0.72, 0.0).with_height(0.18),
                SmartMask::ChamferWear {
                    curvature_threshold: 0.54,
                    sharpness: 6.2,
                    scratch_scale: 6.8,
                    scratch_contrast: 0.62,
                    seed: seed.wrapping_add(709),
                },
            )
            .with_opacity(0.50 + 0.38 * w),
        )
        .with_layer(
            MaterialLayer::new(
                "joint_erosion_dirt",
                LayerSurface::solid(LinearRgb::new(0.14, 0.12, 0.09), 0.97, 0.0).with_height(-0.36),
                SmartMask::RecessGrime {
                    ao_weight: 0.88,
                    curvature_weight: 0.80,
                    contrast: 2.0,
                    breakup_scale: 4.8,
                    seed: seed.wrapping_add(719),
                },
            )
            .with_opacity(0.60 + 0.34 * w),
        )
        .with_layer(
            MaterialLayer::new(
                "ruin_ledge_moss",
                LayerSurface::solid(LinearRgb::new(0.14, 0.31, 0.11), 0.93, 0.0)
                    .with_variation(0.26, 4.8, seed.wrapping_add(727))
                    .with_height(0.18),
                SmartMask::TopDust {
                    normal_threshold: 0.72,
                    sharpness: 8.5,
                    breakup_scale: 3.8,
                    seed: seed.wrapping_add(733),
                },
            )
            .with_opacity(0.38 + 0.55 * w),
        )
        .with_layer(
            MaterialLayer::new(
                "ground_damp_moss_streaks",
                LayerSurface::solid(LinearRgb::new(0.16, 0.24, 0.12), 0.92, 0.0)
                    .with_variation(0.22, 5.5, seed.wrapping_add(751))
                    .with_height(-0.06),
                base_seam_streaks,
            )
            .with_opacity(0.62 * w.max(0.35)),
        )
}

// ---------------------------------------------------------------------------
// 2. Spline Road Builder
// ---------------------------------------------------------------------------

/// Specification for generating a terrain-conforming cobblestone & curbed road
/// along a [`WorldSpline`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SplineRoadSpec {
    /// Asset name exported into the generated GLB.
    pub name: String,
    /// Centerline spline path in world space.
    pub spline: WorldSpline,
    /// Usable carriageway width between curbs in world units.
    pub width: f32,
    /// Width of each flanking chamfered stone curb.
    pub curb_width: f32,
    /// Height of the stone curbs above the carriageway edges.
    pub curb_height: f32,
    /// Subtle vertical crown along the road center for rainwater runoff.
    pub crown_height: f32,
    /// Depth that outer curb skirts sink into the terrain so cross-slopes never float.
    pub skirt_depth: f32,
    /// Longitudinal cross-section sampling interval along the spline.
    pub sample_spacing: f32,
    /// Dirt shoulder width painted into [`TerrainSplatMap`] beyond the stone roadbed.
    pub dirt_border_width: f32,
    /// Vegetation exclusion feather width beyond the road shoulders.
    pub veg_feather: f32,
    /// Terrain splat layer index painted for the cobblestone core (default `2`).
    pub road_layer: usize,
    /// Terrain splat layer index painted for the earthy shoulders (default `1`).
    pub dirt_layer: usize,
    /// Square texture resolution in texels for cooked PBR maps.
    pub texture_size: u32,
    /// Deterministic seed driving material variation and roadside decals.
    pub seed: u32,
}

impl SplineRoadSpec {
    /// Creates a [`SplineRoadSpec`] with cohesive CRPG village road defaults.
    pub fn new(name: impl Into<String>, spline: WorldSpline) -> Self {
        Self {
            name: name.into(),
            spline,
            width: 3.2,
            curb_width: 0.28,
            curb_height: 0.11,
            crown_height: 0.06,
            skirt_depth: 0.35,
            sample_spacing: 0.9,
            dirt_border_width: 1.2,
            veg_feather: 0.9,
            road_layer: 2,
            dirt_layer: 1,
            texture_size: 128,
            seed: 101,
        }
    }
}

/// Output of [`build_spline_road`], containing the roadbed mesh, cooked PBR GLB,
/// roadside decals, and terrain/vegetation integration payload.
#[derive(Clone, Debug)]
pub struct SplineRoadBuild {
    /// Triangulated watertight roadbed and curb mesh in world coordinates.
    pub mesh: RenderTriMesh,
    /// Cooked binary glTF 2.0 road asset with flagstone and granite curb PBR maps.
    pub asset: EnvAssetGlb,
    /// Roadside dirt, wear, and moss decals following the spline shoulders.
    pub decals: Vec<EnvDecalSpec>,
    /// Sampled 2D `[x, z]` centerline polyline used for terrain splat & vegetation exclusion.
    pub centerline_xz: Vec<[f32; 2]>,
    /// Half-width of the stone roadbed including curbs.
    pub road_half_width: f32,
    /// Width of the dirt transition border along each shoulder.
    pub dirt_border_width: f32,
    /// Feather width for vegetation exclusion beyond the road edge.
    pub veg_feather: f32,
    /// Terrain material splat index for the road core.
    pub road_layer: usize,
    /// Terrain material splat index for the dirt shoulder.
    pub dirt_layer: usize,
}

impl SplineRoadBuild {
    /// Paints this road into `terrain.materials` (initializing a default
    /// [`TerrainMaterialStack`] if absent) and excludes vegetation along the
    /// corridor in `veg.mask`.
    pub fn apply_to_terrain_and_vegetation(
        &self,
        terrain: &mut Terrain,
        veg: &mut VegetationField,
    ) {
        if self.centerline_xz.is_empty() {
            return;
        }
        let world_size = terrain.size.abs().max(1.0);
        if terrain.materials.is_none() {
            let mut stack = TerrainMaterialStack::crpg_coastal_village(64);
            stack.splat = TerrainSplatMap::from_terrain_rules(terrain, 64);
            terrain.materials = Some(Box::new(stack));
        }
        if let Some(materials) = terrain.materials.as_deref_mut() {
            materials.splat.paint_polyline_road(
                world_size,
                &self.centerline_xz,
                self.road_half_width,
                self.dirt_border_width,
                self.road_layer,
                self.dirt_layer,
            );
        }
        veg.mask.exclude_polyline_road(
            world_size,
            &self.centerline_xz,
            self.road_half_width + self.dirt_border_width * 0.35,
            self.veg_feather,
        );
    }
}

/// Generates a terrain-conforming stone-curbed flagstone road along `spec.spline`.
pub fn build_spline_road(spec: &SplineRoadSpec, terrain: Option<&Terrain>) -> SplineRoadBuild {
    let width = sanitize_pos(spec.width, 3.2, 0.6, 20.0);
    let curb_w = sanitize_pos(spec.curb_width, 0.28, 0.06, 2.0);
    let curb_h = sanitize_pos(spec.curb_height, 0.11, 0.02, 0.6);
    let crown_h = sanitize_pos(spec.crown_height, 0.06, 0.0, 0.4);
    let skirt = sanitize_pos(spec.skirt_depth, 0.35, 0.08, 2.0);
    let spacing = sanitize_pos(spec.sample_spacing, 0.9, 0.25, 6.0);

    let samples = spec.spline.sample_uniform(spacing, terrain);
    let hw = width * 0.5;
    let outer_x = hw + curb_w;
    let road_y = 0.04;
    let curb_top_y = road_y + curb_h;
    let chamfer = curb_w * 0.25;
    let bottom_y = -skirt;

    // Closed cross-section profile walked from left skirt up over the road and back under.
    // Tuple: (right_offset, y_offset, u_coord, material_slot)
    let profile: [(f32, f32, f32, u32); 12] = [
        (-outer_x, bottom_y, 0.00, 1),
        (-outer_x, curb_top_y - chamfer * 0.6, 0.06, 1),
        (-outer_x + chamfer, curb_top_y, 0.11, 1),
        (-hw - chamfer * 0.5, curb_top_y, 0.16, 1),
        (-hw, road_y, 0.20, 0),
        (0.0, road_y + crown_h, 0.50, 0),
        (hw, road_y, 0.80, 0),
        (hw + chamfer * 0.5, curb_top_y, 0.84, 1),
        (outer_x - chamfer, curb_top_y, 0.89, 1),
        (outer_x, curb_top_y - chamfer * 0.6, 0.94, 1),
        (outer_x, bottom_y, 1.00, 1),
        (0.0, bottom_y - 0.05, 0.50, 1),
    ];

    let mesh = build_swept_closed_ribbon(&samples, spec.spline.closed, &profile, terrain, true);
    let mats = [
        ("road_flagstone", flagstone_road_material(spec.seed)),
        ("road_curb_granite", granite_curb_material(spec.seed)),
    ];
    let asset = cook_and_package_glb(&spec.name, &mesh, &mats, spec.texture_size, false, false)
        .unwrap_or_else(|_| EnvAssetGlb {
            name: spec.name.clone(),
            glb_bytes: Vec::new(),
            vertex_count: 0,
            triangle_count: 0,
            bounds_min: Vec3::ZERO,
            bounds_max: Vec3::ZERO,
        });

    // Emit deterministic roadside dirt, moss, and centerline wear decals.
    let mut rng = DetRng::new(spec.seed.wrapping_add(17));
    let mut decals = Vec::new();
    let stride = (samples.len() / 8).max(1);
    for (i, s) in samples.iter().enumerate() {
        if i % stride != 0 {
            continue;
        }
        let yaw = s.tangent.x.atan2(s.tangent.z);
        for side in [-1.0_f32, 1.0_f32] {
            let offset = side * (outer_x + 0.35 + rng.range(0.0, 0.25));
            let mut pos = s.position + s.right * offset;
            pos.y = terrain_height(terrain, pos.x, pos.z, pos.y);
            let normal = terrain_normal(terrain, pos.x, pos.z);
            let is_moss = rng.next_f32() < 0.32;
            let (kind, color_rgb, opacity, prio) = if is_moss {
                (EnvDecalKind::Moss, [0.18, 0.31, 0.13], 0.58, 12)
            } else {
                (EnvDecalKind::Dirt, [0.28, 0.23, 0.17], 0.65, 10)
            };
            decals.push(EnvDecalSpec::aligned(
                pos,
                normal,
                yaw + rng.signed(0.45),
                Vec3::new(rng.range(0.55, 0.95), 0.35, rng.range(0.75, 1.35)),
                kind,
                color_rgb,
                opacity,
                0.65,
                rng.next_u32(),
                prio,
            ));
        }

        // Centerline footpath / cart wear decal.
        decals.push(EnvDecalSpec::aligned(
            s.position + Vec3::Y * (road_y + crown_h * 0.5),
            s.normal,
            yaw,
            Vec3::new(hw * 0.62, 0.25, spacing * 1.15),
            EnvDecalKind::Wear,
            [0.33, 0.29, 0.23],
            0.42,
            0.70,
            rng.next_u32(),
            15,
        ));
    }

    let centerline_xz = samples
        .iter()
        .map(|s| [s.position.x, s.position.z])
        .collect();

    SplineRoadBuild {
        mesh,
        asset,
        decals,
        centerline_xz,
        road_half_width: outer_x,
        dirt_border_width: sanitize_pos(spec.dirt_border_width, 1.2, 0.0, 10.0),
        veg_feather: sanitize_pos(spec.veg_feather, 0.9, 0.0, 10.0),
        road_layer: spec.road_layer,
        dirt_layer: spec.dirt_layer,
    }
}

// ---------------------------------------------------------------------------
// 3. Spline Stairs Builder
// ---------------------------------------------------------------------------

/// Specification for generating stepped stone stairs with bevelled treads,
/// solid risers, and flanking masonry cheek walls along a [`WorldSpline`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SplineStairsSpec {
    /// Asset name exported into the generated GLB.
    pub name: String,
    /// Centerline spline ascending or descending the terrain slope.
    pub spline: WorldSpline,
    /// Clear tread width between the flanking cheek walls.
    pub width: f32,
    /// Target vertical rise per step in world units.
    pub step_rise: f32,
    /// Target horizontal run per step in world units.
    pub step_run: f32,
    /// Front nosing overhang lip of each bevelled stone tread.
    pub nosing_overhang: f32,
    /// Thickness of each flanking masonry cheek wall.
    pub cheek_wall_width: f32,
    /// Height of the cheek walls above each step's tread surface.
    pub cheek_wall_height: f32,
    /// Foundation embed depth below terrain so risers and cheek walls never float.
    pub embed_depth: f32,
    /// Square texture resolution in texels for cooked PBR maps.
    pub texture_size: u32,
    /// Deterministic seed for stone jitter and step wear/moss decals.
    pub seed: u32,
}

impl SplineStairsSpec {
    /// Creates a [`SplineStairsSpec`] with natural stone staircase defaults.
    pub fn new(name: impl Into<String>, spline: WorldSpline) -> Self {
        Self {
            name: name.into(),
            spline,
            width: 2.3,
            step_rise: 0.22,
            step_run: 0.42,
            nosing_overhang: 0.04,
            cheek_wall_width: 0.34,
            cheek_wall_height: 0.52,
            embed_depth: 0.65,
            texture_size: 128,
            seed: 202,
        }
    }
}

/// Output of [`build_spline_stairs`], including the staircase mesh, cooked GLB,
/// step decals, and step count.
#[derive(Clone, Debug)]
pub struct SplineStairsBuild {
    /// Triangulated manifold masonry staircase mesh in world space.
    pub mesh: RenderTriMesh,
    /// Cooked binary glTF 2.0 staircase asset with weathered stair masonry PBR maps.
    pub asset: EnvAssetGlb,
    /// Step wear and cheek-wall moss decals placed along the stair flight.
    pub decals: Vec<EnvDecalSpec>,
    /// Total number of discrete stone steps built along the spline.
    pub step_count: usize,
}

/// Generates stepped bevelled stone treads, grounded risers, and flanking masonry
/// cheek walls ascending `terrain` along `spec.spline`.
pub fn build_spline_stairs(
    spec: &SplineStairsSpec,
    terrain: Option<&Terrain>,
) -> SplineStairsBuild {
    let width = sanitize_pos(spec.width, 2.3, 0.5, 12.0);
    let step_rise = sanitize_pos(spec.step_rise, 0.22, 0.08, 0.6);
    let step_run = sanitize_pos(spec.step_run, 0.42, 0.18, 1.5);
    let nosing = sanitize_pos(spec.nosing_overhang, 0.04, 0.0, 0.12);
    let cheek_w = sanitize_pos(spec.cheek_wall_width, 0.34, 0.10, 1.5);
    let cheek_h = sanitize_pos(spec.cheek_wall_height, 0.52, 0.15, 2.0);
    let embed = sanitize_pos(spec.embed_depth, 0.65, 0.15, 3.0);

    let total_len = spec.spline.total_length(12).max(step_run);
    let p_start = spec.spline.evaluate(0.0).0;
    let p_end = spec.spline.evaluate(1.0).0;
    let y_start = terrain_height(terrain, p_start.x, p_start.z, p_start.y);
    let y_end = terrain_height(terrain, p_end.x, p_end.z, p_end.y);
    let delta_y = (y_end - y_start).abs();

    let count_by_run = (total_len / step_run).ceil() as usize;
    let count_by_rise = (delta_y / step_rise).ceil() as usize;
    let step_count = count_by_run.max(count_by_rise).clamp(2, 96);

    let actual_spacing = (total_len / step_count as f32).max(0.18);
    let samples = spec.spline.sample_uniform(actual_spacing, terrain);
    let actual_steps = samples.len().saturating_sub(1).max(1);

    let tread_thick = 0.095_f32;
    let slab_cols = ((width / 0.62).round() as usize).clamp(3, 5);
    let joint_clear = 0.032_f32;

    let mut rng = DetRng::new(spec.seed);
    let mut assembler = MeshAssembler::new();
    let mut decals = Vec::new();

    for i in 0..actual_steps {
        let s0 = samples[i];
        let s1 = samples[(i + 1).min(samples.len() - 1)];
        let mid_xz = (s0.position + s1.position) * 0.5;
        let run_dir = Vec3::new(
            s1.position.x - s0.position.x,
            0.0,
            s1.position.z - s0.position.z,
        );
        let run_len = run_dir.length().max(actual_spacing * 0.6);
        let fwd_h =
            run_dir.normalize_or(Vec3::new(s0.tangent.x, 0.0, s0.tangent.z).normalize_or(Vec3::Z));
        let right_h = fwd_h.cross(Vec3::Y).normalize_or(Vec3::X);

        let frac = (i as f32 + 0.5) / actual_steps as f32;
        let linear_y = y_start + (y_end - y_start) * frac;
        let ter_y = terrain_height(terrain, mid_xz.x, mid_xz.z, linear_y);
        let tread_top_y = ter_y.max(linear_y) + 0.06 + rng.signed(0.009);
        let base_y = ter_y.min(linear_y) - embed;

        let rot = Mat3::from_cols(right_h, Vec3::Y, fwd_h);
        let orient = Mat4::from_mat3(rot);

        // 1. Dark earthy/mossy grounded riser & soil mortar bed (slot 1) recessed slightly
        //    under the granite slab nosing so deep shadow lines separate each step.
        let riser_top = (tread_top_y - tread_thick * 0.72).max(base_y + 0.12);
        let riser_h = (riser_top - base_y).max(0.12);
        let riser_center = Vec3::new(mid_xz.x, base_y + riser_h * 0.5, mid_xz.z);
        let riser_box = beveled_box(
            Vec3::new(width * 0.49, riser_h * 0.5, run_len * 0.48),
            0.012,
        );
        assembler.append_half_edge(
            &riser_box,
            Mat4::from_translation(riser_center) * orient,
            1,
            40.0,
        );

        // 2. Individual staggered, irregular weathered granite tread slabs (slot 0) with
        //    running-bond width variation, chipped bevel corners, and subtle height/pitch jitter.
        let mut raw_weights = Vec::with_capacity(slab_cols);
        let mut w_sum = 0.0_f32;
        for c in 0..slab_cols {
            // Alternate wider/narrower outer slabs every step for authentic running-bond joints.
            let bond_bias = if (i + c) % 2 == 0 { 1.18 } else { 0.84 };
            let w = (bond_bias + rng.signed(0.18)).max(0.45);
            raw_weights.push(w);
            w_sum += w;
        }
        let usable_w = (width - joint_clear * (slab_cols.saturating_sub(1) as f32)).max(0.35);
        let mut cursor_x = -width * 0.5;
        for w in raw_weights {
            let slab_w = usable_w * (w / w_sum);
            let slab_cx = cursor_x + slab_w * 0.5;
            cursor_x += slab_w + joint_clear;

            let slab_thick = tread_thick * rng.range(0.88, 1.16);
            let slab_depth = (run_len + nosing) * rng.range(0.94, 1.08);
            let chip_bevel = rng.range(0.018, 0.032).min(slab_thick * 0.30);
            let slab_mesh = beveled_box(
                Vec3::new(slab_w * 0.5, slab_thick * 0.5, slab_depth * 0.5),
                chip_bevel,
            );
            let slab_rot = Quat::from_euler(
                glam::EulerRot::YXZ,
                rng.signed(0.035),
                rng.signed(0.024),
                rng.signed(0.022),
            );
            let slab_pos = Vec3::new(
                mid_xz.x + right_h.x * slab_cx,
                tread_top_y - slab_thick * 0.48 + rng.signed(0.014),
                mid_xz.z + right_h.z * slab_cx,
            ) - fwd_h * (nosing * 0.38 + rng.signed(0.022));
            assembler.append_half_edge(
                &slab_mesh,
                Mat4::from_translation(slab_pos) * orient * Mat4::from_quat(slab_rot),
                0,
                38.0,
            );
        }

        // 3. Rough staggered stone flank kerbs & weathered capstones grounded into the slope.
        for side in [-1.0_f32, 1.0_f32] {
            let kerb_w = cheek_w * rng.range(0.86, 1.18);
            let lateral = right_h * (side * (width * 0.5 + kerb_w * 0.48 + rng.signed(0.025)));
            let wall_xz = mid_xz + lateral;
            let wall_ter_y = terrain_height(terrain, wall_xz.x, wall_xz.z, ter_y);
            let wall_base = wall_ter_y.min(base_y) - 0.16;
            let wall_top = tread_top_y + cheek_h * rng.range(0.82, 1.14);
            let wall_h = (wall_top - wall_base).max(0.30);
            let wall_center = Vec3::new(wall_xz.x, wall_base + wall_h * 0.5, wall_xz.z);
            let kerb_rot = Quat::from_euler(
                glam::EulerRot::YXZ,
                rng.signed(0.045),
                rng.signed(0.030),
                rng.signed(0.030),
            );
            let wall_box = beveled_box(
                Vec3::new(kerb_w * 0.5, wall_h * 0.5, run_len * rng.range(0.50, 0.62)),
                rng.range(0.022, 0.036),
            );
            assembler.append_half_edge(
                &wall_box,
                Mat4::from_translation(wall_center) * orient * Mat4::from_quat(kerb_rot),
                0,
                38.0,
            );

            // Chipped irregular coping stone crowning alternating kerb blocks.
            if (i + usize::from(side > 0.0)) % 2 == 0 {
                let cap_thick = rng.range(0.055, 0.090);
                let cap_box = beveled_box(
                    Vec3::new(
                        (kerb_w + 0.06) * 0.5,
                        cap_thick * 0.5,
                        (run_len * 0.60).max(0.14),
                    ),
                    0.024,
                );
                let cap_center = Vec3::new(wall_xz.x, wall_top + cap_thick * 0.45, wall_xz.z);
                assembler.append_half_edge(
                    &cap_box,
                    Mat4::from_translation(cap_center) * orient * Mat4::from_quat(kerb_rot),
                    0,
                    40.0,
                );
            }
        }

        // Emit step-wear and cheek-moss decals every few steps.
        if i % 3 == 0 {
            let yaw = fwd_h.x.atan2(fwd_h.z);
            decals.push(EnvDecalSpec::aligned(
                Vec3::new(mid_xz.x, tread_top_y + 0.01, mid_xz.z),
                Vec3::Y,
                yaw,
                Vec3::new(width * 0.34, 0.16, run_len * 0.55),
                EnvDecalKind::Wear,
                [0.34, 0.31, 0.26],
                0.48,
                0.60,
                rng.next_u32(),
                18,
            ));

            let moss_side = if i % 6 == 0 { -1.0_f32 } else { 1.0_f32 };
            let moss_pos = Vec3::new(
                mid_xz.x + right_h.x * moss_side * (width * 0.44),
                tread_top_y + 0.02,
                mid_xz.z + right_h.z * moss_side * (width * 0.44),
            );
            decals.push(EnvDecalSpec::aligned(
                moss_pos,
                Vec3::Y,
                yaw + rng.signed(0.5),
                Vec3::new(0.28, 0.18, run_len * 0.65),
                EnvDecalKind::Moss,
                [0.16, 0.30, 0.12],
                0.62,
                0.55,
                rng.next_u32(),
                19,
            ));
        }
    }

    let mesh = assembler.finish();
    let mats = [
        ("stair_granite_slabs", stair_masonry_material(spec.seed)),
        (
            "stair_earthy_risers",
            stair_earthy_riser_material(spec.seed),
        ),
    ];
    let asset = cook_and_package_glb(&spec.name, &mesh, &mats, spec.texture_size, false, true)
        .unwrap_or_else(|_| EnvAssetGlb {
            name: spec.name.clone(),
            glb_bytes: Vec::new(),
            vertex_count: 0,
            triangle_count: 0,
            bounds_min: Vec3::ZERO,
            bounds_max: Vec3::ZERO,
        });

    SplineStairsBuild {
        mesh,
        asset,
        decals,
        step_count: actual_steps,
    }
}

// ---------------------------------------------------------------------------
// 4. Spline Fence Builder
// ---------------------------------------------------------------------------

/// Specification for generating weathered timber posts and double horizontal
/// rails following terrain slope along a [`WorldSpline`], with optional gate openings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SplineFenceSpec {
    /// Asset name exported into the generated GLB.
    pub name: String,
    /// Path spline along which fence posts are driven.
    pub spline: WorldSpline,
    /// Target distance between consecutive timber posts.
    pub post_spacing: f32,
    /// Height of fence posts above terrain surface.
    pub post_height: f32,
    /// Cross-sectional width of each fence post.
    pub post_width: f32,
    /// Burial depth of posts below terrain surface.
    pub embed_depth: f32,
    /// Elevation of the lower horizontal rail above ground.
    pub rail_height_lower: f32,
    /// Elevation of the upper horizontal rail above ground.
    pub rail_height_upper: f32,
    /// Cross-sectional thickness of horizontal rails.
    pub rail_thickness: f32,
    /// Optional normalized spline parameter intervals `[t_start, t_end]` omitted for gates.
    pub gate_ranges: Vec<[f32; 2]>,
    /// Square texture resolution in texels for cooked PBR maps.
    pub texture_size: u32,
    /// Deterministic seed driving subtle organic post lean and wood variation.
    pub seed: u32,
}

impl SplineFenceSpec {
    /// Creates a [`SplineFenceSpec`] with rustic coastal pasture fence defaults.
    pub fn new(name: impl Into<String>, spline: WorldSpline) -> Self {
        Self {
            name: name.into(),
            spline,
            post_spacing: 2.2,
            post_height: 1.15,
            post_width: 0.14,
            embed_depth: 0.42,
            rail_height_lower: 0.42,
            rail_height_upper: 0.88,
            rail_thickness: 0.075,
            gate_ranges: Vec::new(),
            texture_size: 128,
            seed: 303,
        }
    }
}

/// Output of [`build_spline_fence`], containing the fence mesh, cooked timber GLB,
/// and placement counts.
#[derive(Clone, Debug)]
pub struct SplineFenceBuild {
    /// Triangulated manifold timber fence mesh in world coordinates.
    pub mesh: RenderTriMesh,
    /// Cooked binary glTF 2.0 timber fence asset.
    pub asset: EnvAssetGlb,
    /// Number of timber posts placed along the spline.
    pub post_count: usize,
    /// Number of double-rail spans connecting adjacent posts.
    pub rail_span_count: usize,
}

fn in_gate_range(t: f32, ranges: &[[f32; 2]]) -> bool {
    ranges.iter().any(|&[a, b]| {
        let lo = a.min(b);
        let hi = a.max(b);
        t > lo && t < hi
    })
}

/// Generates weathered timber posts driven into terrain and slope-following
/// double rails along `spec.spline`, honoring `spec.gate_ranges`.
pub fn build_spline_fence(spec: &SplineFenceSpec, terrain: Option<&Terrain>) -> SplineFenceBuild {
    let post_spacing = sanitize_pos(spec.post_spacing, 2.2, 0.5, 10.0);
    let post_h = sanitize_pos(spec.post_height, 1.15, 0.4, 4.0);
    let post_w = sanitize_pos(spec.post_width, 0.14, 0.05, 0.5);
    let embed = sanitize_pos(spec.embed_depth, 0.42, 0.1, 2.0);
    let rail_lo = sanitize_pos(spec.rail_height_lower, 0.42, 0.1, post_h * 0.75);
    let rail_hi = sanitize_pos(spec.rail_height_upper, 0.88, rail_lo + 0.1, post_h * 0.95);
    let rail_t = sanitize_pos(spec.rail_thickness, 0.075, 0.03, 0.25);

    let samples = spec.spline.sample_uniform(post_spacing, terrain);
    let mut rng = DetRng::new(spec.seed);
    let mut assembler = MeshAssembler::new();

    let total_post_h = post_h + embed;
    let std_post_mesh = beveled_box(
        Vec3::new(post_w * 0.5, total_post_h * 0.5, post_w * 0.5),
        0.016,
    );
    let gate_post_mesh = beveled_box(
        Vec3::new(post_w * 0.68, (total_post_h + 0.16) * 0.5, post_w * 0.68),
        0.022,
    );

    let mut active_flags = Vec::with_capacity(samples.len());
    let mut post_count = 0usize;

    for (i, s) in samples.iter().enumerate() {
        let skipped = in_gate_range(s.t, &spec.gate_ranges);
        active_flags.push(!skipped);
        if skipped {
            continue;
        }
        // Check if this post flanks a gate opening so it becomes a sturdier king-post.
        let flanks_gate = (i > 0 && in_gate_range(samples[i - 1].t, &spec.gate_ranges))
            || (i + 1 < samples.len() && in_gate_range(samples[i + 1].t, &spec.gate_ranges));

        let yaw = s.tangent.x.atan2(s.tangent.z);
        let lean = Quat::from_euler(
            glam::EulerRot::YXZ,
            yaw + rng.signed(0.06),
            rng.signed(0.035),
            rng.signed(0.035),
        );
        let center_y = s.position.y + (post_h - embed) * 0.5 + if flanks_gate { 0.08 } else { 0.0 };
        let center = Vec3::new(s.position.x, center_y, s.position.z);
        let post_mesh = if flanks_gate {
            &gate_post_mesh
        } else {
            &std_post_mesh
        };
        assembler.append_half_edge(
            post_mesh,
            Mat4::from_translation(center) * Mat4::from_quat(lean),
            0,
            40.0,
        );
        post_count += 1;
    }

    let mut rail_span_count = 0usize;
    let span_count = if spec.spline.closed {
        samples.len()
    } else {
        samples.len().saturating_sub(1)
    };

    for i in 0..span_count {
        let j = (i + 1) % samples.len();
        if !active_flags[i] || !active_flags[j] {
            continue;
        }
        let s0 = samples[i];
        let s1 = samples[j];
        let mid_t = if spec.spline.closed && j == 0 {
            0.5 * (s0.t + 1.0)
        } else {
            0.5 * (s0.t + s1.t)
        };
        if in_gate_range(mid_t, &spec.gate_ranges) {
            continue;
        }

        for &rail_h in &[rail_lo, rail_hi] {
            let p0 = s0.position + Vec3::Y * (rail_h + rng.signed(0.015));
            let p1 = s1.position + Vec3::Y * (rail_h + rng.signed(0.015));
            let (xform, len) = oriented_span_transform(p0, p1, Vec3::Y);
            if len > 0.05 {
                let rail_mesh = beveled_box(
                    Vec3::new(rail_t * 0.42, rail_t * 0.58, (len + post_w * 0.5) * 0.5),
                    0.01,
                );
                assembler.append_half_edge(&rail_mesh, xform, 0, 40.0);
            }
        }
        rail_span_count += 1;
    }

    let mesh = assembler.finish();
    let mats = [("fence_timber", weathered_timber_material(spec.seed, None))];
    let asset = cook_and_package_glb(&spec.name, &mesh, &mats, spec.texture_size, false, true)
        .unwrap_or_else(|_| EnvAssetGlb {
            name: spec.name.clone(),
            glb_bytes: Vec::new(),
            vertex_count: 0,
            triangle_count: 0,
            bounds_min: Vec3::ZERO,
            bounds_max: Vec3::ZERO,
        });

    SplineFenceBuild {
        mesh,
        asset,
        post_count,
        rail_span_count,
    }
}

// ---------------------------------------------------------------------------
// 5. Spline Dock Builder
// ---------------------------------------------------------------------------

/// Specification for generating a coastal timber pier along a [`WorldSpline`]
/// over water with seabed-anchored pilings, stringers, organic planks, and bollards.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SplineDockSpec {
    /// Asset name exported into the generated GLB.
    pub name: String,
    /// Centerline spline extending from shoreline out over water.
    pub spline: WorldSpline,
    /// Pier deck width in world units.
    pub deck_width: f32,
    /// Pier deck top elevation above `water_level`.
    pub deck_elevation: f32,
    /// World-space water surface Y level.
    pub water_level: f32,
    /// Longitudinal spacing between timber piling bents.
    pub piling_spacing: f32,
    /// Diameter of cylindrical vertical timber pilings.
    pub piling_diameter: f32,
    /// Width of each transverse wooden deck plank along the pier axis.
    pub plank_width: f32,
    /// Vertical thickness of each deck plank.
    pub plank_thickness: f32,
    /// Center-to-center spacing between adjacent deck planks.
    pub plank_spacing: f32,
    /// Square texture resolution in texels for cooked PBR maps.
    pub texture_size: u32,
    /// Deterministic seed driving subtle plank jitter and damp wear decals.
    pub seed: u32,
}

impl SplineDockSpec {
    /// Creates a [`SplineDockSpec`] with rustic coastal fishing pier defaults.
    pub fn new(name: impl Into<String>, spline: WorldSpline, water_level: f32) -> Self {
        Self {
            name: name.into(),
            spline,
            deck_width: 2.8,
            deck_elevation: 0.85,
            water_level,
            piling_spacing: 2.5,
            piling_diameter: 0.26,
            plank_width: 0.23,
            plank_thickness: 0.065,
            plank_spacing: 0.27,
            texture_size: 128,
            seed: 404,
        }
    }
}

/// Output of [`build_spline_dock`], containing the pier mesh, cooked damp timber GLB,
/// deck decals, piling/plank counts, and deepest seabed piling Y coordinate.
#[derive(Clone, Debug)]
pub struct SplineDockBuild {
    /// Triangulated manifold timber pier mesh in world coordinates.
    pub mesh: RenderTriMesh,
    /// Cooked binary glTF 2.0 coastal timber dock asset.
    pub asset: EnvAssetGlb,
    /// Damp wood wear, moss, and puddle decals along the pier deck.
    pub decals: Vec<EnvDecalSpec>,
    /// Total number of seabed-anchored timber pilings generated.
    pub piling_count: usize,
    /// Total number of individual transverse deck planks generated.
    pub plank_count: usize,
    /// Lowest Y coordinate reached by any piling base (guaranteed below `water_level`).
    pub lowest_piling_y: f32,
}

/// Generates a coastal timber pier along `spec.spline` with pilings anchored down
/// into the seabed (`terrain.height_at(x, z).min(water_level - 1.4)`), stringers,
/// organic jittered deck planks, and end mooring bollards.
pub fn build_spline_dock(spec: &SplineDockSpec, terrain: Option<&Terrain>) -> SplineDockBuild {
    let deck_w = sanitize_pos(spec.deck_width, 2.8, 1.0, 10.0);
    let deck_elev = sanitize_pos(spec.deck_elevation, 0.85, 0.25, 4.0);
    let water_y = if spec.water_level.is_finite() {
        spec.water_level
    } else {
        0.0
    };
    let deck_y = water_y + deck_elev;
    let piling_spacing = sanitize_pos(spec.piling_spacing, 2.5, 1.0, 8.0);
    let piling_diam = sanitize_pos(spec.piling_diameter, 0.26, 0.12, 0.65);
    let plank_w = sanitize_pos(spec.plank_width, 0.23, 0.08, 0.8);
    let plank_t = sanitize_pos(spec.plank_thickness, 0.065, 0.03, 0.25);
    let plank_spacing = sanitize_pos(spec.plank_spacing, 0.27, plank_w * 1.02, 1.2);

    // Sample horizontally at constant pier deck elevation (no terrain conform for level pier).
    let bent_samples = spec.spline.sample_uniform(piling_spacing, None);
    let plank_samples = spec.spline.sample_uniform(plank_spacing, None);

    let mut rng = DetRng::new(spec.seed);
    let mut assembler = MeshAssembler::new();
    let mut decals = Vec::new();
    let mut piling_count = 0usize;
    let mut lowest_piling_y = f32::INFINITY;

    let piling_lateral = deck_w * 0.5 - piling_diam * 0.55;
    let stringer_y = deck_y - plank_t - 0.11;
    let cap_beam_y = stringer_y - 0.12;

    // 1. Timber piling bents + transverse cap beams + diagonal X-braces + mooring bollards.
    for (bi, s) in bent_samples.iter().enumerate() {
        let is_end = bi + 1 == bent_samples.len();
        let is_bollard = is_end || bi % 2 == 1;
        let fwd_h = Vec3::new(s.tangent.x, 0.0, s.tangent.z).normalize_or(Vec3::Z);
        let right_h = fwd_h.cross(Vec3::Y).normalize_or(Vec3::X);

        for side in [-1.0_f32, 1.0_f32] {
            let px = s.position.x + right_h.x * (side * piling_lateral);
            let pz = s.position.z + right_h.z * (side * piling_lateral);
            let ter_y = terrain_height(terrain, px, pz, water_y - 1.6);
            // Anchor strictly down into seabed at or below `water_level - 1.4` plus embed.
            let seabed_y = ter_y.min(water_y - 1.4) - 0.35;
            lowest_piling_y = lowest_piling_y.min(seabed_y);

            let top_y = if is_end {
                deck_y + 0.58
            } else if is_bollard {
                deck_y + 0.42
            } else {
                deck_y - plank_t * 0.5
            };
            let h = (top_y - seabed_y).max(0.6);
            let diam = if is_end {
                piling_diam * 1.22
            } else if is_bollard {
                piling_diam * 1.08
            } else {
                piling_diam
            };
            let piling = beveled_cylinder(diam, h, 8, 0.022);
            let tilt = Quat::from_euler(
                glam::EulerRot::YXZ,
                rng.signed(0.25),
                rng.signed(0.022),
                rng.signed(0.022),
            );
            let pos = Vec3::new(px, seabed_y + h * 0.5, pz);
            assembler.append_half_edge(
                &piling,
                Mat4::from_translation(pos) * Mat4::from_quat(tilt),
                0,
                48.0,
            );
            piling_count += 1;

            // Sturdy mooring bollard rope-cleat collar rings & weathered cap.
            if is_bollard {
                let collar_hi = beveled_cylinder(diam * 1.30, 0.085, 8, 0.016);
                assembler.append_half_edge(
                    &collar_hi,
                    Mat4::from_translation(Vec3::new(px, top_y - 0.13, pz)),
                    0,
                    45.0,
                );
                if is_end {
                    let collar_lo = beveled_cylinder(diam * 1.22, 0.07, 8, 0.014);
                    assembler.append_half_edge(
                        &collar_lo,
                        Mat4::from_translation(Vec3::new(px, top_y - 0.28, pz)),
                        0,
                        45.0,
                    );
                }
            }
        }

        // Transverse cap beam tying left and right pilings together.
        let p_left = Vec3::new(s.position.x, cap_beam_y, s.position.z)
            - right_h * (piling_lateral + piling_diam * 0.34);
        let p_right = Vec3::new(s.position.x, cap_beam_y, s.position.z)
            + right_h * (piling_lateral + piling_diam * 0.34);
        let (cap_xf, cap_len) = oriented_span_transform(p_left, p_right, Vec3::Y);
        if cap_len > 0.2 {
            let beam = beveled_box(Vec3::new(0.11, 0.10, cap_len * 0.5), 0.014);
            assembler.append_half_edge(&beam, cap_xf, 0, 40.0);
        }

        // Diagonal timber piling X-braces tying each bent across the waterline.
        let brace_top_y = cap_beam_y - 0.06;
        let brace_bot_y = (water_y - 0.18).min(brace_top_y - 0.45);
        let b_l_top = Vec3::new(
            s.position.x - right_h.x * piling_lateral,
            brace_top_y,
            s.position.z - right_h.z * piling_lateral,
        );
        let b_r_top = Vec3::new(
            s.position.x + right_h.x * piling_lateral,
            brace_top_y,
            s.position.z + right_h.z * piling_lateral,
        );
        let b_l_bot = Vec3::new(
            s.position.x - right_h.x * piling_lateral,
            brace_bot_y,
            s.position.z - right_h.z * piling_lateral,
        );
        let b_r_bot = Vec3::new(
            s.position.x + right_h.x * piling_lateral,
            brace_bot_y,
            s.position.z + right_h.z * piling_lateral,
        );
        for (a, b, offset_sign) in [(b_l_top, b_r_bot, 1.0_f32), (b_r_top, b_l_bot, -1.0_f32)] {
            let shift = fwd_h * (offset_sign * 0.07);
            let (xf, len) = oriented_span_transform(a + shift, b + shift, Vec3::Y);
            if len > 0.25 {
                let brace = beveled_box(Vec3::new(0.055, 0.085, len * 0.5), 0.010);
                assembler.append_half_edge(&brace, xf, 0, 40.0);
            }
        }
    }

    // 2. Longitudinal cross-stringers, diagonal knee-braces, and rustic side curb timbers.
    let stringer_offsets = [-piling_lateral * 0.88, 0.0, piling_lateral * 0.88];
    for bi in 0..bent_samples.len().saturating_sub(1) {
        let s0 = bent_samples[bi];
        let s1 = bent_samples[bi + 1];
        let r0 = Vec3::new(s0.tangent.x, 0.0, s0.tangent.z)
            .normalize_or(Vec3::Z)
            .cross(Vec3::Y)
            .normalize_or(Vec3::X);
        let r1 = Vec3::new(s1.tangent.x, 0.0, s1.tangent.z)
            .normalize_or(Vec3::Z)
            .cross(Vec3::Y)
            .normalize_or(Vec3::X);

        for &lat in &stringer_offsets {
            let a = Vec3::new(
                s0.position.x + r0.x * lat,
                stringer_y,
                s0.position.z + r0.z * lat,
            );
            let b = Vec3::new(
                s1.position.x + r1.x * lat,
                stringer_y,
                s1.position.z + r1.z * lat,
            );
            let (xf, len) = oriented_span_transform(a, b, Vec3::Y);
            if len > 0.1 {
                let strg = beveled_box(Vec3::new(0.085, 0.10, (len + 0.16) * 0.5), 0.012);
                assembler.append_half_edge(&strg, xf, 0, 40.0);
            }
        }

        // Longitudinal diagonal piling knee-braces on outer flanks.
        for side in [-1.0_f32, 1.0_f32] {
            let lat = side * piling_lateral;
            let p0_low = Vec3::new(
                s0.position.x + r0.x * lat,
                cap_beam_y - 0.52,
                s0.position.z + r0.z * lat,
            );
            let p1_low = Vec3::new(
                s1.position.x + r1.x * lat,
                cap_beam_y - 0.52,
                s1.position.z + r1.z * lat,
            );
            let mid_high = Vec3::new(
                (s0.position.x + r0.x * lat + s1.position.x + r1.x * lat) * 0.5,
                stringer_y - 0.02,
                (s0.position.z + r0.z * lat + s1.position.z + r1.z * lat) * 0.5,
            );
            for knee_start in [p0_low, p1_low] {
                let (kxf, klen) = oriented_span_transform(knee_start, mid_high, Vec3::Y);
                if klen > 0.25 {
                    let knee = beveled_box(Vec3::new(0.055, 0.075, klen * 0.48), 0.010);
                    assembler.append_half_edge(&knee, kxf, 0, 40.0);
                }
            }
        }
    }

    // 3. Individually varied weathered driftwood deck planks with crisp plank-to-plank gaps,
    //    subtle warp/height jitter, and occasional butt-jointed two-board spans.
    let eff_plank_w = plank_w.min(plank_spacing * 0.78).max(0.07);
    let plank_template = beveled_box(
        Vec3::new(deck_w * 0.5, plank_t * 0.5, eff_plank_w * 0.5),
        0.009,
    );
    let mut plank_count = 0usize;
    for (pi, s) in plank_samples.iter().enumerate() {
        let fwd_h = Vec3::new(s.tangent.x, 0.0, s.tangent.z).normalize_or(Vec3::Z);
        let right_h = fwd_h.cross(Vec3::Y).normalize_or(Vec3::X);
        let rot = Mat3::from_cols(right_h, Vec3::Y, fwd_h);
        let split_plank = rng.next_f32() < 0.34;

        if split_plank {
            let split_frac = rng.range(0.38, 0.62);
            let seam_clear = 0.030_f32;
            let left_len = (deck_w * split_frac - seam_clear * 0.5).max(0.35);
            let right_len = (deck_w * (1.0 - split_frac) - seam_clear * 0.5).max(0.35);
            let segments = [
                (-deck_w * 0.5 + left_len * 0.5, left_len),
                (deck_w * 0.5 - right_len * 0.5, right_len),
            ];
            for (lat_c, seg_len) in segments {
                let jitter_rot = Quat::from_euler(
                    glam::EulerRot::YXZ,
                    rng.signed(0.026),
                    rng.signed(0.018),
                    rng.signed(0.016),
                );
                let y_jit = rng.signed(0.014);
                let z_jit = rng.signed(0.010);
                let w_jit = rng.range(0.90, 1.06);
                let t_jit = rng.range(0.88, 1.14);
                let pos = Vec3::new(
                    s.position.x + right_h.x * lat_c + fwd_h.x * z_jit,
                    deck_y - plank_t * 0.5 + y_jit,
                    s.position.z + right_h.z * lat_c + fwd_h.z * z_jit,
                );
                let seg_scale = Vec3::new((seg_len / deck_w) * rng.range(0.97, 1.03), t_jit, w_jit);
                assembler.append_half_edge(
                    &plank_template,
                    Mat4::from_translation(pos)
                        * Mat4::from_mat3(rot)
                        * Mat4::from_quat(jitter_rot)
                        * Mat4::from_scale(seg_scale),
                    0,
                    38.0,
                );
            }
            plank_count += 1;
        } else {
            let jitter_rot = Quat::from_euler(
                glam::EulerRot::YXZ,
                rng.signed(0.028),
                rng.signed(0.018),
                rng.signed(0.014),
            );
            let y_jit = rng.signed(0.014);
            let lat_jit = rng.signed(0.065);
            let len_scale = rng.range(0.95, 1.07);
            let w_scale = rng.range(0.90, 1.05);
            let t_scale = rng.range(0.88, 1.14);
            let pos = Vec3::new(
                s.position.x + right_h.x * lat_jit,
                deck_y - plank_t * 0.5 + y_jit,
                s.position.z + right_h.z * lat_jit,
            );
            assembler.append_half_edge(
                &plank_template,
                Mat4::from_translation(pos)
                    * Mat4::from_mat3(rot)
                    * Mat4::from_quat(jitter_rot)
                    * Mat4::from_scale(Vec3::new(len_scale, t_scale, w_scale)),
                0,
                38.0,
            );
            plank_count += 1;
        }

        // Emit damp wood wear / tidal puddle decals periodically along the pier deck.
        if pi % 9 == 2 {
            let yaw = fwd_h.x.atan2(fwd_h.z);
            let is_puddle = rng.next_f32() < 0.35;
            let (kind, color_rgb, opacity, prio) = if is_puddle {
                (EnvDecalKind::Puddle, [0.14, 0.19, 0.21], 0.55, 22)
            } else {
                (EnvDecalKind::Wear, [0.22, 0.18, 0.13], 0.52, 20)
            };
            decals.push(EnvDecalSpec::aligned(
                Vec3::new(
                    s.position.x + right_h.x * rng.signed(deck_w * 0.22),
                    deck_y + 0.015,
                    s.position.z + right_h.z * rng.signed(deck_w * 0.22),
                ),
                Vec3::Y,
                yaw + rng.signed(0.3),
                Vec3::new(rng.range(0.45, 0.85), 0.12, rng.range(0.55, 1.05)),
                kind,
                color_rgb,
                opacity,
                0.60,
                rng.next_u32(),
                prio,
            ));
        }
    }

    if !lowest_piling_y.is_finite() {
        lowest_piling_y = water_y - 1.75;
    }

    let mesh = assembler.finish();
    let mats = [(
        "dock_coastal_driftwood",
        dock_driftwood_material(spec.seed, water_y),
    )];
    let asset = cook_and_package_glb(&spec.name, &mesh, &mats, spec.texture_size, false, true)
        .unwrap_or_else(|_| EnvAssetGlb {
            name: spec.name.clone(),
            glb_bytes: Vec::new(),
            vertex_count: 0,
            triangle_count: 0,
            bounds_min: Vec3::ZERO,
            bounds_max: Vec3::ZERO,
        });

    SplineDockBuild {
        mesh,
        asset,
        decals,
        piling_count,
        plank_count,
        lowest_piling_y,
    }
}

// ---------------------------------------------------------------------------
// 6. Modular Rock Formations (SparseSdfGrid + SmoothUnion + Surface Nets)
// ---------------------------------------------------------------------------

/// Specification for sculpting a stratified coastal rock formation using
/// [`SparseSdfGrid`], [`SdfBoolOp::SmoothUnion`], and [`extract_surface_nets`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RockFormationSpec {
    /// Asset name exported into the generated GLB.
    pub name: String,
    /// World-space placement anchor used to position surrounding base decals.
    pub origin: Vec3,
    /// Overall half-extents `(hx, hy, hz)` of the sculpted outcrop.
    pub extent: Vec3,
    /// Number of smooth-unioned organic boulder lobes (`2..=14`).
    pub boulder_count: usize,
    /// Number of horizontal coastal strata ledges (`1..=6`).
    pub strata_layers: usize,
    /// World-space voxel edge length for [`SparseSdfGrid`] sampling.
    pub voxel_size: f32,
    /// Smooth-union fillet width passed to [`SdfBoolOp::SmoothUnion`].
    pub smooth_blend: f32,
    /// Upward-facing coastal moss coverage intensity in `[0.0, 1.0]`.
    pub moss_amount: f32,
    /// Square texture resolution in texels for cooked PBR maps.
    pub texture_size: u32,
    /// Deterministic seed controlling boulder cluster layout and strata offsets.
    pub seed: u32,
}

impl RockFormationSpec {
    /// Creates a [`RockFormationSpec`] with coastal limestone outcrop defaults.
    pub fn new(name: impl Into<String>, seed: u32) -> Self {
        Self {
            name: name.into(),
            origin: Vec3::ZERO,
            extent: Vec3::new(2.1, 1.7, 1.8),
            boulder_count: 6,
            strata_layers: 3,
            voxel_size: 0.22,
            smooth_blend: 0.36,
            moss_amount: 0.68,
            texture_size: 128,
            seed,
        }
    }
}

/// Output of [`build_rock_formation`], containing the Surface Nets mesh,
/// BVH-baked geometry-aware PBR GLB, base moss/dirt decals, and sparse chunk telemetry.
#[derive(Clone, Debug)]
pub struct RockFormationBuild {
    /// Extracted and grounded watertight rock outcrop mesh in local asset space.
    pub mesh: RenderTriMesh,
    /// Cooked binary glTF 2.0 rock outcrop with upward moss and cavity dirt PBR maps.
    pub asset: EnvAssetGlb,
    /// Surrounding base moss and soil decals anchored around `spec.origin`.
    pub decals: Vec<EnvDecalSpec>,
    /// Number of allocated `8x8x8` narrow-band SDF chunks used during extraction.
    pub sdf_chunk_count: usize,
}

/// Projects a watertight extracted rock mesh onto sharp angular Voronoi fracture
/// cleavage planes, terraced horizontal sedimentary strata ledges, and recessed
/// V-grooved fracture cracks. Purely a function of vertex position so welded
/// topology remains 100% watertight 2-manifold.
fn apply_voronoi_fracture_and_strata(positions: &mut [Vec3], ext: Vec3, strata: usize, seed: u32) {
    if positions.is_empty() {
        return;
    }

    let mut min_p = Vec3::splat(f32::INFINITY);
    let mut max_p = Vec3::splat(f32::NEG_INFINITY);
    for &p in positions.iter() {
        min_p = min_p.min(p);
        max_p = max_p.max(p);
    }
    let center = (min_p + max_p) * 0.5;
    let inv_ext = Vec3::new(
        1.0 / ext.x.max(0.25),
        1.0 / ext.y.max(0.25),
        1.0 / ext.z.max(0.25),
    );
    let y_min = min_p.y;
    let y_span = (max_p.y - min_p.y).max(0.35);

    let mut rng = DetRng::new(seed.wrapping_add(911));

    // 16 deterministic 3D Voronoi fracture cell sites around the outcrop shell.
    let mut sites: Vec<(Vec3, f32)> = Vec::with_capacity(16);
    for i in 0..16 {
        let golden = (i as f32 + 0.5) / 16.0;
        let phi = (1.0 - 2.0 * golden).clamp(-1.0, 1.0).acos();
        let theta = (i as f32) * 2.399_963_2 + rng.signed(0.28);
        let dir = Vec3::new(phi.sin() * theta.cos(), phi.cos(), phi.sin() * theta.sin());
        let radial = rng.range(0.52, 0.92);
        let plane_bias = rng.range(-0.08, 0.08);
        sites.push((dir * radial, plane_bias));
    }

    // 6 tilted angular cleavage fault planes that chisel off blobby round profiles.
    let mut cleavage_planes: Vec<(Vec3, f32)> = Vec::with_capacity(6);
    for k in 0..6 {
        let az = (k as f32 / 6.0) * TAU + rng.signed(0.32);
        let tilt = rng.range(0.24, 0.68);
        let n = Vec3::new(
            az.cos() * tilt.cos(),
            tilt.sin() * if k % 3 == 0 { 0.35 } else { 0.85 },
            az.sin() * tilt.cos(),
        )
        .normalize_or(Vec3::Y);
        let dist = rng.range(0.68, 0.94);
        cleavage_planes.push((n, dist));
    }

    let strata_f = strata.clamp(1, 6) as f32;

    for p in positions.iter_mut() {
        let orig = *p;
        let mut u = (orig - center) * inv_ext;

        // 1. Voronoi nearest / second-nearest cell cleavage & V-grooved fracture crack.
        let mut d1 = f32::INFINITY;
        let mut d2 = f32::INFINITY;
        let mut best_site = Vec3::Y;
        let mut best_bias = 0.0_f32;
        for &(site, bias) in &sites {
            let d = (u - site).length();
            if d < d1 {
                d2 = d1;
                d1 = d;
                best_site = site;
                best_bias = bias;
            } else if d < d2 {
                d2 = d;
            }
        }

        let facet_n = best_site.normalize_or(Vec3::Y);
        let plane_dist = (u - best_site).dot(facet_n) - best_bias;
        // Flatten outward bulges toward the cell's cleavage facet plane.
        u -= facet_n * (plane_dist * 0.44);

        // Carve crisp recessed fracture seams along Voronoi cell borders.
        let edge_dist = (d2 - d1).max(0.0);
        let crack_band = 0.21_f32;
        if edge_dist < crack_band {
            let t = 1.0 - edge_dist / crack_band;
            let groove = t * t * 0.145;
            let radial_dir = u.normalize_or(Vec3::Y);
            u -= radial_dir * groove;
        }

        // 2. Angular cleavage half-space clipping for crisp broken-granite planes.
        for &(cn, cd) in &cleavage_planes {
            let excess = u.dot(cn) - cd;
            if excess > 0.0 {
                u -= cn * (excess * 0.78);
            }
        }

        // Reconstruct world-space position from chiseled normalized coordinates.
        let mut chiseled = center + u * ext;

        // 3. Terraced horizontal sedimentary strata ledges with crisp flat moss shelves
        //    and subtle lip overhangs right underneath each stratum step.
        let y_frac = ((chiseled.y - y_min) / y_span).clamp(0.0, 1.0);
        let band = y_frac * strata_f;
        let band_idx = band.floor();
        let f = band - band_idx;
        // Steep riser over f in [0.0..0.38], crisp flat horizontal terrace over [0.38..1.0].
        let stepped_f = if f < 0.38 {
            let s = (f / 0.38).clamp(0.0, 1.0);
            let smooth = s * s * (3.0 - 2.0 * s);
            smooth * 0.88
        } else {
            let s = ((f - 0.38) / 0.62).clamp(0.0, 1.0);
            0.88 + s * 0.12
        };
        let terraced_y = y_min + ((band_idx + stepped_f) / strata_f) * y_span;
        // Blend strongly above the buried base so horizontal shelves stay level and crisp.
        let shelf_weight = ((y_frac - 0.12) / 0.18).clamp(0.0, 1.0) * 0.72;
        chiseled.y = chiseled.y + (terraced_y - chiseled.y) * shelf_weight;

        // Subtle horizontal overhang lip at the top of each riser, undercut right below.
        let horiz = Vec3::new(chiseled.x - center.x, 0.0, chiseled.z - center.z);
        let h_len = horiz.length();
        if h_len > 1e-4 && y_frac > 0.14 {
            let lip = ((f - 0.34) * PI * 2.2).sin() * 0.055 * ext.x.min(ext.z);
            chiseled += (horiz / h_len) * lip;
        }

        *p = chiseled;
    }
}

/// Rebuilds per-corner normals splitting hard cleavage ridges whose dihedral angle
/// exceeds `crease_angle_deg`, while preserving exact welded vertex positions so the
/// mesh remains watertight 2-manifold.
fn rebuild_creased_rock_normals(mesh: &mut RenderTriMesh, crease_angle_deg: f32) {
    let v_count = mesh.positions.len();
    let tri_count = mesh.indices.len() / 3;
    if v_count == 0 || tri_count == 0 {
        return;
    }

    let cos_thresh = crease_angle_deg.to_radians().cos();

    // Weld positions so coincident corners share incident triangle lists.
    let mut weld_map: HashMap<[i64; 3], usize> = HashMap::with_capacity(v_count);
    let mut weld_of = vec![0usize; v_count];
    let mut next_wid = 0usize;
    for (i, &p) in mesh.positions.iter().enumerate() {
        let key = [
            (p.x as f64 * 1e4).round() as i64,
            (p.y as f64 * 1e4).round() as i64,
            (p.z as f64 * 1e4).round() as i64,
        ];
        let wid = *weld_map.entry(key).or_insert_with(|| {
            let id = next_wid;
            next_wid += 1;
            id
        });
        weld_of[i] = wid;
    }

    let mut face_normals = Vec::with_capacity(tri_count);
    let mut face_areas = Vec::with_capacity(tri_count);
    let mut incident: Vec<Vec<usize>> = vec![Vec::new(); next_wid];

    for (ti, &[a, b, c]) in mesh.indices.as_chunks::<3>().0.iter().enumerate() {
        let pa = mesh.positions[a as usize];
        let pb = mesh.positions[b as usize];
        let pc = mesh.positions[c as usize];
        let cross = (pb - pa).cross(pc - pa);
        let area = cross.length();
        let fn_unit = if area > 1e-8 { cross / area } else { Vec3::Y };
        face_normals.push(fn_unit);
        face_areas.push(area.max(1e-6));
        incident[weld_of[a as usize]].push(ti);
        incident[weld_of[b as usize]].push(ti);
        incident[weld_of[c as usize]].push(ti);
    }

    let mut out_pos = Vec::with_capacity(tri_count * 3);
    let mut out_norm = Vec::with_capacity(tri_count * 3);
    let mut out_uv = Vec::with_capacity(tri_count * 3);
    let mut out_idx = Vec::with_capacity(tri_count * 3);
    let mut out_mat = Vec::with_capacity(tri_count);

    for (ti, &[a, b, c]) in mesh.indices.as_chunks::<3>().0.iter().enumerate() {
        let ref_n = face_normals[ti];
        let mat = mesh.triangle_materials.get(ti).copied().unwrap_or(0);
        for orig in [a, b, c] {
            let oi = orig as usize;
            let wid = weld_of[oi];
            let mut accum = Vec3::ZERO;
            for &adj_ti in &incident[wid] {
                let adj_n = face_normals[adj_ti];
                if adj_n.dot(ref_n) >= cos_thresh {
                    accum += adj_n * face_areas[adj_ti];
                }
            }
            let n = accum.normalize_or(ref_n);
            let new_i = out_pos.len() as u32;
            out_pos.push(mesh.positions[oi]);
            out_norm.push(n);
            out_uv.push(mesh.uvs.get(oi).copied().unwrap_or([0.0, 0.0]));
            out_idx.push(new_i);
        }
        out_mat.push(mat);
    }

    mesh.positions = out_pos;
    mesh.normals = out_norm;
    mesh.uvs = out_uv;
    mesh.indices = out_idx;
    mesh.triangle_materials = out_mat;
}

/// Sculpts a multi-boulder Voronoi-fractured, stratified coastal rock formation via
/// [`SparseSdfGrid`], [`SdfBoolOp::SmoothUnion`], [`extract_surface_nets`], and crisp
/// Voronoi cleavage + sedimentary strata faceting, cooking sharp granite + shelf-moss +
/// fracture-cavity PBR maps into an [`EnvAssetGlb`].
pub fn build_rock_formation(spec: &RockFormationSpec) -> RockFormationBuild {
    let ext = Vec3::new(
        sanitize_pos(spec.extent.x, 2.1, 0.5, 10.0),
        sanitize_pos(spec.extent.y, 1.7, 0.4, 8.0),
        sanitize_pos(spec.extent.z, 1.8, 0.5, 10.0),
    );
    let boulders = spec.boulder_count.clamp(2, 14);
    let strata = spec.strata_layers.clamp(1, 6);
    let voxel_size = sanitize_pos(spec.voxel_size, 0.22, 0.08, 0.6);
    let blend = sanitize_pos(spec.smooth_blend, 0.36, 0.05, 1.5);
    let crisp_blend = (blend * 0.28).clamp(0.03, 0.13);
    let crisp_round = (voxel_size * 0.24).clamp(0.015, 0.055);
    let moss = sanitize_pos(spec.moss_amount, 0.68, 0.0, 1.0);

    let mut rng = DetRng::new(spec.seed);
    let mut field = SdfField::new();

    // Primary angular stepped basal granite core (replaces pillowy sphere/ellipsoid core).
    field.push(
        SdfBoolOp::Union,
        SdfPrimitive::RoundedBox {
            center: Vec3::new(0.0, ext.y * 0.42, 0.0),
            half_extents: Vec3::new(ext.x * 0.68, ext.y * 0.52, ext.z * 0.64),
            rounding: crisp_round,
        },
    );

    // Secondary angular stepped rock blocks merged with crisp tight fillets.
    for i in 1..boulders {
        let angle = (i as f32 / (boulders - 1).max(1) as f32) * TAU + rng.signed(0.38);
        let dist = rng.range(0.24, 0.58);
        let cx = angle.cos() * ext.x * dist;
        let cz = angle.sin() * ext.z * dist;
        let cy = ext.y * rng.range(0.22, 0.78);
        let rx = ext.x * rng.range(0.30, 0.56);
        let ry = ext.y * rng.range(0.24, 0.52);
        let rz = ext.z * rng.range(0.30, 0.54);
        field.push(
            SdfBoolOp::SmoothUnion { blend: crisp_blend },
            SdfPrimitive::RoundedBox {
                center: Vec3::new(cx, cy, cz),
                half_extents: Vec3::new(rx, ry, rz),
                rounding: crisp_round,
            },
        );
    }

    // Crisp terraced horizontal sedimentary strata ledges stepping inward with height.
    for s in 0..strata {
        let frac = (s as f32 + 0.5) / strata as f32;
        let ledge_y = ext.y * (0.18 + frac * 0.66);
        let shrink = 1.0 - frac * 0.36;
        field.push(
            SdfBoolOp::SmoothUnion {
                blend: crisp_blend * 0.65,
            },
            SdfPrimitive::RoundedBox {
                center: Vec3::new(rng.signed(ext.x * 0.16), ledge_y, rng.signed(ext.z * 0.16)),
                half_extents: Vec3::new(ext.x * 0.78 * shrink, ext.y * 0.14, ext.z * 0.74 * shrink),
                rounding: (crisp_round * 0.75).max(0.015),
            },
        );
    }

    // Two sharp diagonal fault-line fracture crevices carved into opposing flanks.
    for f_idx in 0..2 {
        let c_ang = rng.range(0.0, TAU) + (f_idx as f32) * PI;
        let crevice_a = Vec3::new(
            c_ang.cos() * ext.x * 0.88,
            ext.y * rng.range(0.45, 0.74),
            c_ang.sin() * ext.z * 0.88,
        );
        let crevice_b = Vec3::new(
            (c_ang + 0.82).cos() * ext.x * 0.88,
            ext.y * rng.range(0.18, 0.42),
            (c_ang + 0.82).sin() * ext.z * 0.88,
        );
        field.push(
            SdfBoolOp::SmoothSubtract {
                blend: crisp_blend * 0.50,
            },
            SdfPrimitive::Capsule {
                start: crevice_a,
                end: crevice_b,
                thickness: ext.min_element() * rng.range(0.10, 0.15),
            },
        );
    }

    let grid = SparseSdfGrid::sample_from_field(&field, voxel_size, 2.5);
    let sdf_chunk_count = grid.active_chunk_count();
    let extracted = extract_surface_nets(&grid, Some(&field));

    let mut bake_mesh = BakeTriMesh::from_extracted(&extracted);

    // Project extracted vertices onto sharp Voronoi cleavage planes, recessed cracks,
    // and flat horizontal sedimentary strata ledges while keeping topology 100% watertight.
    apply_voronoi_fracture_and_strata(&mut bake_mesh.positions, ext, strata, spec.seed);

    // Ground outcrop base slightly below y = 0 so it seats cleanly on sloped hills.
    if let Some(min_y) = bake_mesh.positions.iter().map(|p| p.y).reduce(f32::min) {
        let shift_y = -min_y - 0.14;
        for p in &mut bake_mesh.positions {
            p.y += shift_y;
        }
    }

    let mut mesh = RenderTriMesh {
        positions: bake_mesh.positions,
        normals: bake_mesh.normals,
        uvs: bake_mesh.uvs,
        indices: bake_mesh.indices,
        triangle_materials: bake_mesh.triangle_materials,
    };
    rebuild_creased_rock_normals(&mut mesh, 38.0);
    assign_box_projected_uvs(&mut mesh);

    let mats = [(
        "coastal_limestone_rock",
        coastal_limestone_rock_material(moss, spec.seed),
    )];
    let asset = cook_and_package_glb(&spec.name, &mesh, &mats, spec.texture_size, true, true)
        .unwrap_or_else(|_| EnvAssetGlb {
            name: spec.name.clone(),
            glb_bytes: Vec::new(),
            vertex_count: 0,
            triangle_count: 0,
            bounds_min: Vec3::ZERO,
            bounds_max: Vec3::ZERO,
        });

    // Emit surrounding base moss & dirt decals around the outcrop footprint.
    let mut decals = Vec::new();
    let decal_count = 5;
    for d in 0..decal_count {
        let ang = (d as f32 / decal_count as f32) * TAU + rng.signed(0.25);
        let pos = spec.origin
            + Vec3::new(
                ang.cos() * ext.x * rng.range(0.85, 1.15),
                0.0,
                ang.sin() * ext.z * rng.range(0.85, 1.15),
            );
        let is_moss = d % 2 == 0;
        let (kind, color_rgb, opacity, prio) = if is_moss {
            (
                EnvDecalKind::Moss,
                [0.16, 0.30, 0.12],
                0.68 * moss.max(0.35),
                14,
            )
        } else {
            (EnvDecalKind::Dirt, [0.25, 0.21, 0.16], 0.62, 11)
        };
        decals.push(EnvDecalSpec::aligned(
            pos,
            Vec3::Y,
            ang + rng.signed(0.5),
            Vec3::new(rng.range(0.65, 1.15), 0.30, rng.range(0.65, 1.15)),
            kind,
            color_rgb,
            opacity,
            0.68,
            rng.next_u32(),
            prio,
        ));
    }

    RockFormationBuild {
        mesh,
        asset,
        decals,
        sdf_chunk_count,
    }
}

// ---------------------------------------------------------------------------
// 7. Thatch Roof Cottages (Split Body + Roof GLBs & RoofCutawayBounds)
// ---------------------------------------------------------------------------

/// Specification for generating a modular CRPG coastal thatch-roof cottage with
/// separate body and roof `.glb` assets and interior cutaway bounds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThatchCottageSpec {
    /// Asset base name (`<name>_body` and `<name>_roof`).
    pub name: String,
    /// World-space placement anchor used for [`RoofCutawayBounds`] and base decals.
    pub origin: Vec3,
    /// Overall exterior width along local X.
    pub width: f32,
    /// Overall exterior depth along local Z.
    pub depth: f32,
    /// Wall height from floor level (`y = 0`) to the roof eave plate.
    pub wall_height: f32,
    /// Height of the rustic stone foundation plinth.
    pub plinth_height: f32,
    /// Vertical gable height from eave plate to the roof ridge peak.
    pub roof_pitch_height: f32,
    /// Deep overhanging thatch eaves extending beyond the walls.
    pub roof_overhang: f32,
    /// Thickness of the gabled thatch roof slopes.
    pub thatch_thickness: f32,
    /// Square texture resolution in texels for cooked PBR maps.
    pub texture_size: u32,
    /// Deterministic seed driving material variation and ground decals.
    pub seed: u32,
}

impl ThatchCottageSpec {
    /// Creates a [`ThatchCottageSpec`] with classic CRPG coastal cottage proportions.
    pub fn new(name: impl Into<String>, seed: u32) -> Self {
        Self {
            name: name.into(),
            origin: Vec3::ZERO,
            width: 5.4,
            depth: 4.2,
            wall_height: 2.55,
            plinth_height: 0.55,
            roof_pitch_height: 2.25,
            roof_overhang: 0.55,
            thatch_thickness: 0.34,
            texture_size: 128,
            seed,
        }
    }
}

/// World-space interior trigger volume enabling CRPG tactical roof cutaways
/// to hide only the thatch roof when the camera or party enters a cottage.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoofCutawayBounds {
    /// Scene group name identifying the removable roof node/asset.
    pub group_name: String,
    /// Minimum world-space corner of the interior trigger box.
    pub bounds_min: Vec3,
    /// Maximum world-space corner of the interior trigger box.
    pub bounds_max: Vec3,
    /// World-space Y elevation of the roof eave cutaway plane.
    pub roof_elevation: f32,
}

impl RoofCutawayBounds {
    /// Returns `true` if `point` lies inside this cutaway volume.
    pub fn contains_point(&self, point: Vec3) -> bool {
        point.x >= self.bounds_min.x
            && point.x <= self.bounds_max.x
            && point.y >= self.bounds_min.y
            && point.y <= self.bounds_max.y
            && point.z >= self.bounds_min.z
            && point.z <= self.bounds_max.z
    }

    /// Returns a copy of these cutaway bounds translated by `offset`.
    #[must_use]
    pub fn translated(&self, offset: Vec3) -> Self {
        Self {
            group_name: self.group_name.clone(),
            bounds_min: self.bounds_min + offset,
            bounds_max: self.bounds_max + offset,
            roof_elevation: self.roof_elevation + offset.y,
        }
    }
}

/// Output of [`build_thatch_cottage`], separating the cottage body (plinth,
/// plaster walls, timber framing, chimney) from the overhanging thatch roof so
/// CRPG cutaways hide only the roof.
#[derive(Clone, Debug)]
pub struct ThatchCottageBuild {
    /// Triangulated multi-material mesh of the cottage body (local asset space).
    pub body_mesh: RenderTriMesh,
    /// Triangulated mesh of the overhanging gabled thatch roof (local asset space).
    pub roof_mesh: RenderTriMesh,
    /// Cooked binary glTF 2.0 cottage body asset (stone plinth + plaster + oak framing).
    pub body: EnvAssetGlb,
    /// Cooked binary glTF 2.0 overhanging thatch roof asset.
    pub roof: EnvAssetGlb,
    /// Interior cutaway volume enclosing the cottage floor beneath `roof_elevation`.
    pub cutaway_bounds: RoofCutawayBounds,
    /// Threshold dirt and foundation moss decals placed around the cottage base.
    pub decals: Vec<EnvDecalSpec>,
}

/// Builds a closed triangular gable prism spanning `[-hx, +hx]` in X, `[0, height]` in Y,
/// and `[-hz, +hz]` in Z as a validated [`HalfEdgeMesh`].
fn gable_triangle_prism(hx: f32, height: f32, hz: f32) -> HalfEdgeMesh {
    let coords = vec![
        Vec3::new(-hx, 0.0, hz),     // 0: front-left
        Vec3::new(hx, 0.0, hz),      // 1: front-right
        Vec3::new(0.0, height, hz),  // 2: front-peak
        Vec3::new(-hx, 0.0, -hz),    // 3: back-left
        Vec3::new(hx, 0.0, -hz),     // 4: back-right
        Vec3::new(0.0, height, -hz), // 5: back-peak
    ];
    let faces = vec![
        vec![0, 1, 2],    // +Z front gable
        vec![4, 3, 5],    // -Z back gable
        vec![1, 4, 5, 2], // +X right slope
        vec![3, 0, 2, 5], // -X left slope
        vec![3, 4, 1, 0], // -Y bottom
    ];
    HalfEdgeMesh::from_polygons(coords, faces).expect("gable prism topology is always valid")
}

/// Builds a thick gabled thatch roof shell (single slope wing on +X or -X) as a closed
/// validated [`HalfEdgeMesh`], optionally beveled via [`ModifierStack`].
fn thatch_roof_slope(
    side_sign: f32,
    eave_x: f32,
    eave_y: f32,
    ridge_y: f32,
    half_len_z: f32,
    thickness: f32,
) -> HalfEdgeMesh {
    let sx = side_sign;
    let dx = eave_x * sx;
    let dy = eave_y - ridge_y;
    let slope_vec = Vec3::new(dx, dy, 0.0).normalize_or(Vec3::X);
    let mut outward_n = Vec3::new(-slope_vec.y * sx, slope_vec.x * sx, 0.0).normalize_or(Vec3::Y);
    if outward_n.y < 0.0 {
        outward_n = -outward_n;
    }

    let p_ridge_in = Vec3::new(0.0, ridge_y, 0.0);
    let p_eave_in = Vec3::new(eave_x * sx, eave_y, 0.0);
    let p_ridge_out = p_ridge_in + outward_n * thickness;
    let p_eave_out = p_eave_in + outward_n * (thickness * 1.15);

    // Order vertices consistently so outward faces always wind CCW regardless of side_sign.
    let (a, b, c, d) = if sx > 0.0 {
        (p_ridge_in, p_eave_in, p_eave_out, p_ridge_out)
    } else {
        (p_eave_in, p_ridge_in, p_ridge_out, p_eave_out)
    };

    let coords = vec![
        Vec3::new(a.x, a.y, half_len_z),  // 0
        Vec3::new(b.x, b.y, half_len_z),  // 1
        Vec3::new(c.x, c.y, half_len_z),  // 2
        Vec3::new(d.x, d.y, half_len_z),  // 3
        Vec3::new(a.x, a.y, -half_len_z), // 4
        Vec3::new(b.x, b.y, -half_len_z), // 5
        Vec3::new(c.x, c.y, -half_len_z), // 6
        Vec3::new(d.x, d.y, -half_len_z), // 7
    ];
    let faces = vec![
        vec![0, 1, 2, 3], // +Z front
        vec![5, 4, 7, 6], // -Z back
        vec![1, 5, 6, 2], // outer eave edge
        vec![4, 0, 3, 7], // ridge seam edge
        vec![3, 2, 6, 7], // top thatch slope
        vec![4, 5, 1, 0], // soffit underside
    ];
    let base =
        HalfEdgeMesh::from_polygons(coords, faces).expect("thatch slope topology is always valid");
    let mut stack = ModifierStack::new(base.clone());
    stack.push(Modifier::Bevel {
        width: (thickness * 0.14).min(0.05),
        only_weighted: false,
    });
    stack.evaluate().unwrap_or(base)
}

/// Generates a CRPG coastal thatch-roof cottage using [`HalfEdgeMesh`] (with face
/// inset/extrude reveals) and [`ModifierStack`], emitting separate `body` and `roof`
/// GLBs plus [`RoofCutawayBounds`] for tactical interior visibility.
pub fn build_thatch_cottage(spec: &ThatchCottageSpec) -> ThatchCottageBuild {
    let width = sanitize_pos(spec.width, 5.4, 2.4, 16.0);
    let depth = sanitize_pos(spec.depth, 4.2, 2.2, 14.0);
    let wall_h = sanitize_pos(spec.wall_height, 2.55, 1.8, 6.0);
    let plinth_h = sanitize_pos(spec.plinth_height, 0.55, 0.2, wall_h * 0.45);
    let pitch_h = sanitize_pos(spec.roof_pitch_height, 2.25, 0.8, 5.5);
    let overhang = sanitize_pos(spec.roof_overhang, 0.55, 0.15, 1.5);
    let thatch_t = sanitize_pos(spec.thatch_thickness, 0.34, 0.14, 0.8);

    let hx = width * 0.5;
    let hz = depth * 0.5;
    let embed = 0.28_f32;

    let mut body_asm = MeshAssembler::new();
    let mut detail_rng = DetRng::new(spec.seed.wrapping_add(499));

    // 1. Stone foundation plinth (slot 0) built via HalfEdgeMesh + ModifierStack bevel.
    let plinth_total_h = plinth_h + embed;
    let plinth = beveled_box(Vec3::new(hx + 0.08, plinth_total_h * 0.5, hz + 0.08), 0.045);
    body_asm.append_half_edge(
        &plinth,
        Mat4::from_translation(Vec3::new(0.0, (plinth_h - embed) * 0.5, 0.0)),
        0,
        45.0,
    );

    // 2. Whitewashed plaster wall shell (slot 1) with recessed doorway & window reveals
    //    authored directly using HalfEdgeMesh::inset_faces + extrude_faces!
    let upper_h = (wall_h - plinth_h).max(1.2);
    let mut wall_shell = HalfEdgeMesh::box_mesh(Vec3::new(hx, upper_h * 0.5, hz));
    // Face 0 is +Z front facade, Face 2 is +X right facade, Face 3 is -X left facade.
    if let Ok(front_inset) = wall_shell.inset_faces(&[FaceId(0)], 0.16, 0.0) {
        let _ = wall_shell.extrude_faces(&front_inset, -0.08);
    }
    if let Ok(side_inset) = wall_shell.inset_faces(&[FaceId(2)], 0.24, 0.0) {
        let _ = wall_shell.extrude_faces(&side_inset, -0.07);
    }
    if let Ok(side_l_inset) = wall_shell.inset_faces(&[FaceId(3)], 0.24, 0.0) {
        let _ = wall_shell.extrude_faces(&side_l_inset, -0.07);
    }
    body_asm.append_half_edge(
        &wall_shell,
        Mat4::from_translation(Vec3::new(0.0, plinth_h + upper_h * 0.5, 0.0)),
        1,
        35.0,
    );

    // Triangular plaster gable walls rising above the eave line (slot 1).
    let gable = gable_triangle_prism(hx, pitch_h, hz);
    body_asm.append_half_edge(
        &gable,
        Mat4::from_translation(Vec3::new(0.0, wall_h, 0.0)),
        1,
        35.0,
    );

    // Irregular protruding fieldstone corner quoins & scattered plinth masonry blocks (slot 0)
    // to break up straight architectural wall silhouettes.
    let quoin_courses = ((wall_h / 0.44).round() as usize).clamp(4, 7);
    let quoin_h = (wall_h - 0.18) / quoin_courses as f32;
    for sx in [-1.0_f32, 1.0_f32] {
        for sz in [-1.0_f32, 1.0_f32] {
            for c in 0..quoin_courses {
                let long_x = c % 2 == 0;
                let qx = if long_x {
                    detail_rng.range(0.24, 0.34)
                } else {
                    detail_rng.range(0.15, 0.21)
                };
                let qz = if long_x {
                    detail_rng.range(0.15, 0.21)
                } else {
                    detail_rng.range(0.24, 0.34)
                };
                let qh = quoin_h * detail_rng.range(0.76, 0.94);
                let qy = 0.10 + (c as f32 + 0.5) * quoin_h + detail_rng.signed(0.018);
                let quoin = beveled_box(Vec3::new(qx * 0.5, qh * 0.5, qz * 0.5), 0.026);
                let qrot = Quat::from_euler(
                    glam::EulerRot::YXZ,
                    detail_rng.signed(0.045),
                    detail_rng.signed(0.020),
                    detail_rng.signed(0.020),
                );
                let pos = Vec3::new(
                    sx * (hx + 0.065 - qx * 0.28 + detail_rng.signed(0.018)),
                    qy,
                    sz * (hz + 0.065 - qz * 0.28 + detail_rng.signed(0.018)),
                );
                body_asm.append_half_edge(
                    &quoin,
                    Mat4::from_translation(pos) * Mat4::from_quat(qrot),
                    0,
                    38.0,
                );
            }
        }
    }

    // Protruding fieldstone masonry blocks along lower plinth & wall-plinth belt course.
    for side in [-1.0_f32, 1.0_f32] {
        for k in 0..4 {
            let frac = (k as f32 + 0.5) / 4.0;
            let bz = -hz * 0.72 + frac * (depth * 0.72);
            let stone = beveled_box(
                Vec3::new(
                    detail_rng.range(0.09, 0.14),
                    detail_rng.range(0.11, 0.17),
                    detail_rng.range(0.18, 0.30),
                ),
                0.024,
            );
            let srot = Quat::from_euler(
                glam::EulerRot::YXZ,
                detail_rng.signed(0.06),
                detail_rng.signed(0.03),
                detail_rng.signed(0.03),
            );
            body_asm.append_half_edge(
                &stone,
                Mat4::from_translation(Vec3::new(
                    side * (hx + 0.07 + detail_rng.signed(0.02)),
                    plinth_h * detail_rng.range(0.45, 0.96),
                    bz,
                )) * Mat4::from_quat(srot),
                0,
                38.0,
            );
        }
    }

    // Stone chimney stack rising on the -X gable flank with stepped masonry corbels (slot 0).
    let chim_h = wall_h + pitch_h + 0.65;
    let chimney = beveled_box(Vec3::new(0.42, chim_h * 0.5, 0.46), 0.035);
    body_asm.append_half_edge(
        &chimney,
        Mat4::from_translation(Vec3::new(-hx - 0.18, chim_h * 0.5 - 0.20, -hz * 0.22)),
        0,
        45.0,
    );
    for &corbel_y in &[plinth_h + 0.65, wall_h + 0.35] {
        let corbel = beveled_box(Vec3::new(0.47, 0.12, 0.51), 0.026);
        body_asm.append_half_edge(
            &corbel,
            Mat4::from_translation(Vec3::new(-hx - 0.18, corbel_y, -hz * 0.22)),
            0,
            40.0,
        );
    }
    let chim_cap = beveled_box(Vec3::new(0.52, 0.11, 0.56), 0.026);
    body_asm.append_half_edge(
        &chim_cap,
        Mat4::from_translation(Vec3::new(-hx - 0.18, chim_h - 0.16, -hz * 0.22)),
        0,
        45.0,
    );

    // 3. Dark structural oak timber framing, protruding uneven rafter tails, door & shutters (slot 2).
    let post_t = 0.18_f32;
    let corner_post = beveled_box(Vec3::new(post_t * 0.5, upper_h * 0.5, post_t * 0.5), 0.02);
    for sx in [-1.0_f32, 1.0_f32] {
        for sz in [-1.0_f32, 1.0_f32] {
            body_asm.append_half_edge(
                &corner_post,
                Mat4::from_translation(Vec3::new(
                    sx * (hx + 0.02),
                    plinth_h + upper_h * 0.5,
                    sz * (hz + 0.02),
                )),
                2,
                40.0,
            );
        }
    }

    // Horizontal sill and eave wall plates along front/back and sides.
    let fb_beam = beveled_box(Vec3::new(hx + 0.10, 0.09, 0.09), 0.016);
    let lr_beam = beveled_box(Vec3::new(0.09, 0.09, hz + 0.10), 0.016);
    for &by in &[plinth_h + 0.06, wall_h - 0.06] {
        for sz in [-1.0_f32, 1.0_f32] {
            body_asm.append_half_edge(
                &fb_beam,
                Mat4::from_translation(Vec3::new(0.0, by, sz * (hz + 0.03))),
                2,
                40.0,
            );
        }
        for sx in [-1.0_f32, 1.0_f32] {
            body_asm.append_half_edge(
                &lr_beam,
                Mat4::from_translation(Vec3::new(sx * (hx + 0.03), by, 0.0)),
                2,
                40.0,
            );
        }
    }

    // Exposed uneven protruding timber rafter tails jutting under the eaves on both ±X flanks.
    let slope_ratio = pitch_h / hx.max(0.5);
    let rafter_pairs = ((depth / 0.72).round() as usize).clamp(5, 8);
    for r in 0..rafter_pairs {
        let frac = (r as f32 + 0.5) / rafter_pairs as f32;
        let rz = -hz * 0.90 + frac * (depth * 0.90) + detail_rng.signed(0.04);
        for sx in [-1.0_f32, 1.0_f32] {
            let tail_len = overhang * detail_rng.range(0.68, 0.96);
            let inner = Vec3::new(sx * (hx - 0.14), wall_h - 0.02, rz);
            let outer = Vec3::new(
                sx * (hx + tail_len),
                (wall_h - slope_ratio * tail_len - 0.06 + detail_rng.signed(0.025)).max(1.05),
                rz + detail_rng.signed(0.03),
            );
            append_timber_member(&mut body_asm, inner, outer, 0.10, 0.12, 2);
        }
    }

    // Protruding uneven purlin beam ends poking through the front & back gables (±Z).
    for sz in [-1.0_f32, 1.0_f32] {
        for &(frac_x, frac_y) in &[(-0.52_f32, 0.44_f32), (0.52_f32, 0.44_f32), (0.0, 0.88_f32)] {
            let px = frac_x * hx;
            let py = wall_h + frac_y * pitch_h;
            let poke = overhang * detail_rng.range(0.55, 0.92);
            append_timber_member(
                &mut body_asm,
                Vec3::new(px, py, sz * (hz - 0.12)),
                Vec3::new(px, py + detail_rng.signed(0.02), sz * (hz + poke)),
                0.13,
                0.13,
                2,
            );
        }
    }

    // Plank oak door & timber frame on front (+Z) facade.
    let door_w = 1.05_f32.min(width * 0.28);
    let door_h = 1.88_f32.min(wall_h - 0.35);
    let door_slab = beveled_box(Vec3::new(door_w * 0.5, door_h * 0.5, 0.06), 0.014);
    body_asm.append_half_edge(
        &door_slab,
        Mat4::from_translation(Vec3::new(0.0, door_h * 0.5 + 0.04, hz + 0.02)),
        2,
        40.0,
    );
    let jamb = beveled_box(Vec3::new(0.08, door_h * 0.52, 0.09), 0.014);
    for sx in [-1.0_f32, 1.0_f32] {
        body_asm.append_half_edge(
            &jamb,
            Mat4::from_translation(Vec3::new(
                sx * (door_w * 0.5 + 0.07),
                door_h * 0.52 + 0.02,
                hz + 0.05,
            )),
            2,
            40.0,
        );
    }
    let lintel = beveled_box(Vec3::new(door_w * 0.65, 0.09, 0.11), 0.016);
    body_asm.append_half_edge(
        &lintel,
        Mat4::from_translation(Vec3::new(0.0, door_h + 0.10, hz + 0.06)),
        2,
        40.0,
    );

    // Stone threshold step in front of the doorway (slot 0).
    let doorstep = beveled_box(Vec3::new(door_w * 0.68, 0.11, 0.32), 0.02);
    body_asm.append_half_edge(
        &doorstep,
        Mat4::from_translation(Vec3::new(0.0, 0.05, hz + 0.28)),
        0,
        45.0,
    );

    // Shuttered casement windows flanking the front door (slot 2).
    let win_y = plinth_h + upper_h * 0.52;
    let shutter = beveled_box(Vec3::new(0.24, 0.42, 0.05), 0.012);
    let sill = beveled_box(Vec3::new(0.56, 0.06, 0.11), 0.012);
    for sx in [-1.0_f32, 1.0_f32] {
        let wx = sx * (hx * 0.58);
        body_asm.append_half_edge(
            &sill,
            Mat4::from_translation(Vec3::new(wx, win_y - 0.44, hz + 0.06)),
            2,
            40.0,
        );
        body_asm.append_half_edge(
            &shutter,
            Mat4::from_translation(Vec3::new(wx - 0.30, win_y, hz + 0.06)),
            2,
            40.0,
        );
        body_asm.append_half_edge(
            &shutter,
            Mat4::from_translation(Vec3::new(wx + 0.30, win_y, hz + 0.06)),
            2,
            40.0,
        );
    }

    // 4. Separate multi-tiered ragged overhanging thatch roof with braided ridge cap
    //    and wind-spar pegs (independent GLB for live RoofCutawayVolume!).
    let mut roof_asm = MeshAssembler::new();
    let eave_x = hx + overhang;
    let slope_drop = slope_ratio * overhang;
    let eave_y = (wall_h - slope_drop).max(0.85);
    let ridge_y = wall_h + pitch_h;
    let roof_half_z = hz + overhang * 0.92;

    let right_slope = thatch_roof_slope(1.0, eave_x, eave_y, ridge_y, roof_half_z, thatch_t);
    let left_slope = thatch_roof_slope(-1.0, eave_x, eave_y, ridge_y, roof_half_z, thatch_t);
    roof_asm.append_half_edge(&right_slope, Mat4::IDENTITY, 0, 50.0);
    roof_asm.append_half_edge(&left_slope, Mat4::IDENTITY, 0, 50.0);

    // Multi-tiered overlapping bundled thatch courses stepping down both slopes so sunlight
    // catches deep horizontal shingle shadow bands instead of two flat roof planes.
    let slope_angle = (ridge_y - eave_y).atan2(eave_x.max(0.3));
    let slope_len = eave_x.hypot(ridge_y - eave_y);
    for side in [-1.0_f32, 1.0_f32] {
        let mut outward_n = Vec3::new(side * (ridge_y - eave_y), eave_x, 0.0).normalize_or(Vec3::Y);
        if outward_n.y < 0.0 {
            outward_n = -outward_n;
        }
        let tier_rot = Quat::from_rotation_z(-side * slope_angle);
        for tier in 0..3 {
            let t0 = tier as f32 / 3.0;
            let t1 = (tier + 1) as f32 / 3.0;
            let tm = (t0 + t1) * 0.5;
            let course_len = slope_len / 3.0 + 0.14;
            let course_thick = thatch_t * (0.30 + 0.06 * tier as f32);
            let cx = side * (eave_x * tm);
            let cy = ridge_y + (eave_y - ridge_y) * tm;
            let lift = thatch_t * (0.96 + 0.10 * tier as f32);
            let center = Vec3::new(cx, cy, 0.0) + outward_n * lift;
            let course_mesh = beveled_box(
                Vec3::new(
                    course_len * 0.5,
                    course_thick * 0.5,
                    roof_half_z + 0.03 * tier as f32,
                ),
                0.032,
            );
            roof_asm.append_half_edge(
                &course_mesh,
                Mat4::from_translation(center) * Mat4::from_quat(tier_rot),
                0,
                48.0,
            );
        }

        // Irregular ragged overhanging thatch eave fringe strips along both ±X eaves.
        let fringe_count = ((roof_half_z * 2.0 / 0.48).round() as usize).clamp(7, 14);
        let strip_z = (roof_half_z * 2.0) / fringe_count as f32;
        for f in 0..fringe_count {
            let fz = -roof_half_z + (f as f32 + 0.5) * strip_z;
            let jut = detail_rng.range(0.14, 0.34);
            let droop = detail_rng.range(0.06, 0.20);
            let tuft_thick = thatch_t * detail_rng.range(0.32, 0.54);
            let tuft_w = strip_z * detail_rng.range(0.86, 1.12);
            let tuft_pos = Vec3::new(
                side * (eave_x + jut * 0.42),
                (eave_y + thatch_t * 0.36 - droop * 0.45).max(0.72),
                fz + detail_rng.signed(0.03),
            );
            let tuft_rot = Quat::from_euler(
                glam::EulerRot::YXZ,
                detail_rng.signed(0.08),
                detail_rng.signed(0.04),
                -side * (slope_angle + detail_rng.range(0.05, 0.22)),
            );
            let tuft = beveled_box(Vec3::new(jut * 0.72, tuft_thick * 0.5, tuft_w * 0.5), 0.022);
            roof_asm.append_half_edge(
                &tuft,
                Mat4::from_translation(tuft_pos) * Mat4::from_quat(tuft_rot),
                0,
                45.0,
            );
        }

        // Uneven ragged gable-verge thatch overhang bundles along ±Z gable edges.
        for sz in [-1.0_f32, 1.0_f32] {
            for v in 0..4 {
                let frac = (v as f32 + 0.5) / 4.0;
                let vx = side * (eave_x * frac);
                let vy = (ridge_y + (eave_y - ridge_y) * frac + thatch_t * 0.55).max(0.78);
                let verge_jut = detail_rng.range(0.10, 0.24);
                let verge_len = (slope_len / 4.0) * detail_rng.range(0.92, 1.12);
                let verge = beveled_box(
                    Vec3::new(verge_len * 0.5, thatch_t * 0.32, verge_jut * 0.65),
                    0.024,
                );
                let vrot = Quat::from_euler(
                    glam::EulerRot::YXZ,
                    detail_rng.signed(0.06),
                    sz * detail_rng.range(0.06, 0.16),
                    -side * slope_angle,
                );
                roof_asm.append_half_edge(
                    &verge,
                    Mat4::from_translation(Vec3::new(
                        vx,
                        vy,
                        sz * (roof_half_z + verge_jut * 0.35),
                    )) * Mat4::from_quat(vrot),
                    0,
                    48.0,
                );
            }
        }
    }

    // Uneven bundled thatch eyebrow eave over the front (+Z) cottage doorway.
    let brow_y = (door_h + 0.34).min(wall_h - 0.08).max(1.25);
    let brow_mesh = beveled_box(Vec3::new(door_w * 0.78, 0.13, 0.36), 0.032);
    roof_asm.append_half_edge(
        &brow_mesh,
        Mat4::from_translation(Vec3::new(0.0, brow_y, hz + 0.34)) * Mat4::from_rotation_x(0.28),
        0,
        48.0,
    );

    // Segmented braided bundled thatch ridge cap + crossed oak wind-spar pegs.
    let ridge_segs = ((roof_half_z * 2.0 / 0.85).round() as usize).clamp(4, 9);
    let rseg_len = (roof_half_z * 2.0 + 0.14) / ridge_segs as f32;
    for rs in 0..ridge_segs {
        let rz = -(roof_half_z + 0.07) + (rs as f32 + 0.5) * rseg_len;
        let swell = detail_rng.range(0.90, 1.14);
        let bolster = beveled_box(
            Vec3::new(
                thatch_t * 0.82 * swell,
                thatch_t * 0.58 * swell,
                rseg_len * 0.54,
            ),
            thatch_t * 0.20,
        );
        let rrot = Quat::from_euler(
            glam::EulerRot::YXZ,
            detail_rng.signed(0.04),
            detail_rng.signed(0.03),
            detail_rng.signed(0.04),
        );
        roof_asm.append_half_edge(
            &bolster,
            Mat4::from_translation(Vec3::new(
                0.0,
                ridge_y + thatch_t * 0.72 + detail_rng.signed(0.025),
                rz,
            )) * Mat4::from_quat(rrot),
            0,
            52.0,
        );

        // Crossed weathered oak ridge wind-spar pegs pinning the braided straw crest (slot 1).
        if rs % 2 == 0 {
            let peg_y = ridge_y + thatch_t * 0.96;
            for sx in [-1.0_f32, 1.0_f32] {
                append_timber_member(
                    &mut roof_asm,
                    Vec3::new(-sx * 0.28, peg_y - 0.16, rz),
                    Vec3::new(sx * 0.24, peg_y + 0.24, rz + detail_rng.signed(0.03)),
                    0.045,
                    0.045,
                    1,
                );
            }
        }
    }

    let body_mesh = body_asm.finish();
    let roof_mesh = roof_asm.finish();

    let body_mats = [
        ("cottage_stone_plinth", cottage_plinth_material(spec.seed)),
        ("cottage_lime_plaster", cottage_plaster_material(spec.seed)),
        ("cottage_oak_timber", cottage_timber_material(spec.seed)),
    ];
    let roof_mats = [
        (
            "cottage_straw_thatch",
            cottage_thatch_material(spec.seed, eave_y),
        ),
        ("cottage_ridge_oak", cottage_timber_material(spec.seed)),
    ];

    let body_name = format!("{}_body", spec.name);
    let roof_name = format!("{}_roof", spec.name);

    let body = cook_and_package_glb(
        &body_name,
        &body_mesh,
        &body_mats,
        spec.texture_size,
        false,
        true,
    )
    .unwrap_or_else(|_| EnvAssetGlb {
        name: body_name.clone(),
        glb_bytes: Vec::new(),
        vertex_count: 0,
        triangle_count: 0,
        bounds_min: Vec3::ZERO,
        bounds_max: Vec3::ZERO,
    });

    let roof = cook_and_package_glb(
        &roof_name,
        &roof_mesh,
        &roof_mats,
        spec.texture_size,
        false,
        true,
    )
    .unwrap_or_else(|_| EnvAssetGlb {
        name: roof_name.clone(),
        glb_bytes: Vec::new(),
        vertex_count: 0,
        triangle_count: 0,
        bounds_min: Vec3::ZERO,
        bounds_max: Vec3::ZERO,
    });

    let inner_hx = (hx - 0.15).max(0.5);
    let inner_hz = (hz - 0.15).max(0.5);
    let cutaway_bounds = RoofCutawayBounds {
        group_name: roof_name,
        bounds_min: spec.origin + Vec3::new(-inner_hx, -0.15, -inner_hz),
        bounds_max: spec.origin + Vec3::new(inner_hx, wall_h, inner_hz),
        roof_elevation: spec.origin.y + wall_h,
    };

    // Emit doorstep wear and perimeter foundation moss/dirt decals.
    let mut rng = DetRng::new(spec.seed.wrapping_add(555));
    let mut decals = vec![EnvDecalSpec::aligned(
        spec.origin + Vec3::new(0.0, 0.0, hz + 0.85),
        Vec3::Y,
        0.0,
        Vec3::new(1.1, 0.25, 0.85),
        EnvDecalKind::Dirt,
        [0.29, 0.24, 0.17],
        0.72,
        0.65,
        rng.next_u32(),
        14,
    )];
    for sx in [-1.0_f32, 1.0_f32] {
        decals.push(EnvDecalSpec::aligned(
            spec.origin + Vec3::new(sx * (hx + 0.35), 0.0, rng.signed(hz * 0.45)),
            Vec3::Y,
            rng.range(0.0, TAU),
            Vec3::new(0.75, 0.25, 1.05),
            EnvDecalKind::Moss,
            [0.16, 0.29, 0.12],
            0.58,
            0.70,
            rng.next_u32(),
            13,
        ));
    }

    ThatchCottageBuild {
        body_mesh,
        roof_mesh,
        body,
        roof,
        cutaway_bounds,
        decals,
    }
}

// ---------------------------------------------------------------------------
// 8. Structural Timber Framing Kit (Pergola, MarketStall, WatchtowerFrame)
// ---------------------------------------------------------------------------

/// Architectural archetype for a modular structural timber build.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TimberStructureKind {
    /// Open timber pergola with chamfered corner posts, knee braces, and crown rafters.
    Pergola,
    /// Village market stall with timber counter, knee braces, rafters, and woven awning.
    MarketStall,
    /// Multi-tier cross-braced timber watchtower frame with elevated lookout deck.
    WatchtowerFrame,
}

/// Specification for building a structural oak timber assembly using
/// [`HalfEdgeMesh`] and [`ModifierStack`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimberStructureSpec {
    /// Asset name exported into the generated GLB.
    pub name: String,
    /// Structural timber archetype to construct.
    pub kind: TimberStructureKind,
    /// World-space placement anchor used to emit ground wear decals.
    pub origin: Vec3,
    /// Exterior footprint width along local X.
    pub width: f32,
    /// Exterior footprint depth along local Z.
    pub depth: f32,
    /// Structural height along local Y.
    pub height: f32,
    /// Cross-sectional thickness of primary mortise-and-tenon posts and beams.
    pub timber_thickness: f32,
    /// Square texture resolution in texels for cooked PBR maps.
    pub texture_size: u32,
    /// Deterministic seed driving wood variation and ground decals.
    pub seed: u32,
}

impl TimberStructureSpec {
    /// Creates a [`TimberStructureSpec`] with sensible proportions for `kind`.
    pub fn new(name: impl Into<String>, kind: TimberStructureKind, seed: u32) -> Self {
        let (width, depth, height, thick) = match kind {
            TimberStructureKind::Pergola => (3.8, 2.8, 2.7, 0.16),
            TimberStructureKind::MarketStall => (3.2, 2.1, 2.55, 0.14),
            TimberStructureKind::WatchtowerFrame => (3.4, 3.4, 5.4, 0.20),
        };
        Self {
            name: name.into(),
            kind,
            origin: Vec3::ZERO,
            width,
            depth,
            height,
            timber_thickness: thick,
            texture_size: 128,
            seed,
        }
    }
}

/// Output of [`build_timber_structure`], containing the assembled mesh,
/// cooked weathered oak GLB, archetype tag, and base decals.
#[derive(Clone, Debug)]
pub struct TimberStructureBuild {
    /// Triangulated manifold structural timber mesh in local asset space.
    pub mesh: RenderTriMesh,
    /// Cooked binary glTF 2.0 timber asset with weathered oak (and optional awning) PBR maps.
    pub asset: EnvAssetGlb,
    /// Archetype generated for this build.
    pub kind: TimberStructureKind,
    /// Trampled earth and post-footing wear decals anchored around `spec.origin`.
    pub decals: Vec<EnvDecalSpec>,
}

/// Appends a chamfered timber beam spanning between `start` and `end`.
fn append_timber_member(
    asm: &mut MeshAssembler,
    start: Vec3,
    end: Vec3,
    width: f32,
    height: f32,
    slot: u32,
) {
    let (xf, len) = oriented_span_transform(start, end, Vec3::Y);
    if len <= 0.04 {
        return;
    }
    let member = beveled_box(
        Vec3::new(width * 0.5, height * 0.5, len * 0.5),
        width * 0.12,
    );
    asm.append_half_edge(&member, xf, slot, 40.0);
}

/// Generates a structural oak [`TimberStructureKind`] (`Pergola`, `MarketStall`,
/// or `WatchtowerFrame`) with bevelled posts, diagonal knee braces, and rafters.
pub fn build_timber_structure(spec: &TimberStructureSpec) -> TimberStructureBuild {
    let width = sanitize_pos(spec.width, 3.4, 1.4, 12.0);
    let depth = sanitize_pos(spec.depth, 2.4, 1.2, 12.0);
    let height = sanitize_pos(spec.height, 2.7, 1.8, 12.0);
    let thick = sanitize_pos(spec.timber_thickness, 0.16, 0.08, 0.40);

    let hx = width * 0.5;
    let hz = depth * 0.5;
    let embed = 0.25_f32;
    let mut asm = MeshAssembler::new();
    let mut rng_geom = DetRng::new(spec.seed.wrapping_add(607));

    match spec.kind {
        TimberStructureKind::Pergola => {
            let post = beveled_box(
                Vec3::new(thick * 0.5, (height + embed) * 0.5, thick * 0.5),
                thick * 0.12,
            );
            for sx in [-1.0_f32, 1.0_f32] {
                for sz in [-1.0_f32, 1.0_f32] {
                    let px = sx * (hx - thick * 0.5);
                    let pz = sz * (hz - thick * 0.5);
                    asm.append_half_edge(
                        &post,
                        Mat4::from_translation(Vec3::new(px, (height - embed) * 0.5, pz)),
                        0,
                        40.0,
                    );
                    // Diagonal knee braces along X and Z at the top joint.
                    let brace = (width.min(depth) * 0.22).clamp(0.35, 0.75);
                    append_timber_member(
                        &mut asm,
                        Vec3::new(px, height - brace, pz),
                        Vec3::new(px - sx * brace, height - thick * 0.4, pz),
                        thick * 0.62,
                        thick * 0.62,
                        0,
                    );
                    append_timber_member(
                        &mut asm,
                        Vec3::new(px, height - brace, pz),
                        Vec3::new(px, height - thick * 0.4, pz - sz * brace),
                        thick * 0.62,
                        thick * 0.62,
                        0,
                    );
                }
            }
            // Longitudinal top tie beams with irregular cantilevered overhang.
            for sz in [-1.0_f32, 1.0_f32] {
                let pz = sz * (hz - thick * 0.5);
                append_timber_member(
                    &mut asm,
                    Vec3::new(-hx - 0.32 - rng_geom.range(0.0, 0.14), height, pz),
                    Vec3::new(hx + 0.32 + rng_geom.range(0.0, 0.14), height, pz),
                    thick * 0.9,
                    thick * 1.15,
                    0,
                );
            }
            // Cross rafters crowning the pergola with protruding uneven tails.
            let rafter_count = ((width / 0.55).round() as usize).clamp(4, 12);
            for i in 0..rafter_count {
                let frac = i as f32 / (rafter_count - 1).max(1) as f32;
                let rx = -hx + frac * width + rng_geom.signed(0.025);
                let tail_back = 0.26 + rng_geom.range(0.0, 0.18);
                let tail_front = 0.26 + rng_geom.range(0.0, 0.18);
                let y_jit = rng_geom.signed(0.015);
                append_timber_member(
                    &mut asm,
                    Vec3::new(rx, height + thick * 0.85 + y_jit, -hz - tail_back),
                    Vec3::new(rx, height + thick * 0.85 - y_jit, hz + tail_front),
                    thick * 0.52,
                    thick * 0.85,
                    0,
                );
            }
        }
        TimberStructureKind::MarketStall => {
            let front_h = height;
            let back_h = (height * 0.78).max(1.55);
            for sx in [-1.0_f32, 1.0_f32] {
                let px = sx * (hx - thick * 0.5);
                // Front taller posts (+Z) and rear shorter posts (-Z) for pitched awning.
                let front_post = beveled_box(
                    Vec3::new(thick * 0.5, (front_h + embed) * 0.5, thick * 0.5),
                    thick * 0.12,
                );
                asm.append_half_edge(
                    &front_post,
                    Mat4::from_translation(Vec3::new(
                        px,
                        (front_h - embed) * 0.5,
                        hz - thick * 0.5,
                    )),
                    0,
                    40.0,
                );
                let back_post = beveled_box(
                    Vec3::new(thick * 0.5, (back_h + embed) * 0.5, thick * 0.5),
                    thick * 0.12,
                );
                asm.append_half_edge(
                    &back_post,
                    Mat4::from_translation(Vec3::new(
                        px,
                        (back_h - embed) * 0.5,
                        -hz + thick * 0.5,
                    )),
                    0,
                    40.0,
                );
                // Knee braces on front header.
                append_timber_member(
                    &mut asm,
                    Vec3::new(px, front_h - 0.55, hz - thick * 0.5),
                    Vec3::new(px - sx * 0.55, front_h - 0.06, hz - thick * 0.5),
                    thick * 0.62,
                    thick * 0.62,
                    0,
                );
            }
            // Front & back purlin headers with overhanging beam ends.
            append_timber_member(
                &mut asm,
                Vec3::new(-hx - 0.24, front_h, hz - thick * 0.5),
                Vec3::new(hx + 0.24, front_h, hz - thick * 0.5),
                thick * 0.85,
                thick * 0.95,
                0,
            );
            append_timber_member(
                &mut asm,
                Vec3::new(-hx - 0.22, back_h, -hz + thick * 0.5),
                Vec3::new(hx + 0.22, back_h, -hz + thick * 0.5),
                thick * 0.85,
                thick * 0.95,
                0,
            );
            // Sloped roof rafters with uneven protruding tails.
            let rafters = 5;
            for i in 0..rafters {
                let frac = i as f32 / (rafters - 1) as f32;
                let rx = -hx + frac * width;
                let back_poke = 0.18 + rng_geom.range(0.0, 0.14);
                let front_poke = 0.26 + rng_geom.range(0.0, 0.16);
                append_timber_member(
                    &mut asm,
                    Vec3::new(rx, back_h + 0.06 + rng_geom.signed(0.015), -hz - back_poke),
                    Vec3::new(rx, front_h + 0.06 + rng_geom.signed(0.015), hz + front_poke),
                    thick * 0.55,
                    thick * 0.72,
                    0,
                );
            }
            // Individual hand-hewn counter planks with narrow board joints + front apron skirt.
            let counter_y = 0.92;
            let plank_rows = 3usize;
            let row_depth = (depth * 0.72) / plank_rows as f32;
            for pr in 0..plank_rows {
                let pz = hz * 0.28 - (depth * 0.36) + (pr as f32 + 0.5) * row_depth;
                let board = beveled_box(
                    Vec3::new(hx + 0.04 + rng_geom.signed(0.03), 0.042, row_depth * 0.44),
                    0.012,
                );
                asm.append_half_edge(
                    &board,
                    Mat4::from_translation(Vec3::new(
                        rng_geom.signed(0.02),
                        counter_y + rng_geom.signed(0.008),
                        pz,
                    )),
                    0,
                    40.0,
                );
            }
            let apron = beveled_box(Vec3::new(hx - thick, counter_y * 0.44, 0.05), 0.012);
            asm.append_half_edge(
                &apron,
                Mat4::from_translation(Vec3::new(0.0, counter_y * 0.46, hz - thick * 0.65)),
                0,
                40.0,
            );
            // Woven linen canopy draped across the pitched rafters + ragged front valance tabs (slot 1).
            let p_back = Vec3::new(0.0, back_h + 0.14, -hz - 0.24);
            let p_front = Vec3::new(0.0, front_h + 0.14, hz + 0.32);
            let (canopy_xf, canopy_len) = oriented_span_transform(p_back, p_front, Vec3::Y);
            let canopy = beveled_box(Vec3::new(hx + 0.22, 0.035, canopy_len * 0.5), 0.012);
            asm.append_half_edge(&canopy, canopy_xf, 1, 50.0);

            let valance_tabs = 6usize;
            let tab_w = (width + 0.42) / valance_tabs as f32;
            for vt in 0..valance_tabs {
                let tx = -(hx + 0.21) + (vt as f32 + 0.5) * tab_w;
                let drop_h = rng_geom.range(0.14, 0.24);
                let tab = beveled_box(Vec3::new(tab_w * 0.44, drop_h * 0.5, 0.022), 0.008);
                asm.append_half_edge(
                    &tab,
                    Mat4::from_translation(Vec3::new(tx, front_h + 0.10 - drop_h * 0.5, hz + 0.34))
                        * Mat4::from_rotation_x(rng_geom.signed(0.12)),
                    1,
                    48.0,
                );
            }
        }
        TimberStructureKind::WatchtowerFrame => {
            let deck_y = height * 0.64;
            let post = beveled_box(
                Vec3::new(thick * 0.5, (height + embed) * 0.5, thick * 0.5),
                thick * 0.12,
            );
            let corners = [
                (-hx + thick * 0.5, -hz + thick * 0.5),
                (hx - thick * 0.5, -hz + thick * 0.5),
                (hx - thick * 0.5, hz - thick * 0.5),
                (-hx + thick * 0.5, hz - thick * 0.5),
            ];
            for &(cx, cz) in &corners {
                asm.append_half_edge(
                    &post,
                    Mat4::from_translation(Vec3::new(cx, (height - embed) * 0.5, cz)),
                    0,
                    40.0,
                );
            }
            // Perimeter horizontal beams at mid-tier, deck level, parapet rail, and roof plate.
            for &level_y in &[deck_y * 0.5, deck_y, deck_y + 1.0, height] {
                for ci in 0..4 {
                    let (ax, az) = corners[ci];
                    let (bx, bz) = corners[(ci + 1) % 4];
                    append_timber_member(
                        &mut asm,
                        Vec3::new(ax, level_y, az),
                        Vec3::new(bx, level_y, bz),
                        thick * 0.78,
                        thick * 0.85,
                        0,
                    );
                }
            }
            // Structural X cross-bracing on all 4 faces beneath the lookout platform.
            for ci in 0..4 {
                let (ax, az) = corners[ci];
                let (bx, bz) = corners[(ci + 1) % 4];
                append_timber_member(
                    &mut asm,
                    Vec3::new(ax, 0.15, az),
                    Vec3::new(bx, deck_y - 0.10, bz),
                    thick * 0.52,
                    thick * 0.52,
                    0,
                );
                append_timber_member(
                    &mut asm,
                    Vec3::new(bx, 0.15, bz),
                    Vec3::new(ax, deck_y - 0.10, az),
                    thick * 0.52,
                    thick * 0.52,
                    0,
                );
            }
            // Individual gapped lookout platform deck planks with subtle overhang jitter.
            let deck_planks = ((depth / 0.34).round() as usize).clamp(6, 12);
            let p_step = (depth + 0.16) / deck_planks as f32;
            for dp in 0..deck_planks {
                let pz = -(hz + 0.08) + (dp as f32 + 0.5) * p_step;
                let plank = beveled_box(
                    Vec3::new(hx + 0.10 + rng_geom.signed(0.05), 0.055, p_step * 0.42),
                    0.012,
                );
                asm.append_half_edge(
                    &plank,
                    Mat4::from_translation(Vec3::new(
                        rng_geom.signed(0.03),
                        deck_y + 0.065 + rng_geom.signed(0.008),
                        pz,
                    )),
                    0,
                    38.0,
                );
            }
            // Crown roof rafters meeting at central apex with cantilevered eaves.
            let apex = Vec3::new(0.0, height + 0.95, 0.0);
            for &(cx, cz) in &corners {
                let reach = 1.18 + rng_geom.range(0.0, 0.10);
                append_timber_member(
                    &mut asm,
                    Vec3::new(cx * reach, height - 0.06, cz * reach),
                    apex,
                    thick * 0.65,
                    thick * 0.75,
                    0,
                );
            }
        }
    }

    let mesh = asm.finish();
    let mut mats = vec![("structural_oak", weathered_timber_material(spec.seed, None))];
    if spec.kind == TimberStructureKind::MarketStall {
        mats.push(("market_awning_linen", market_awning_material(spec.seed)));
    }
    let mat_refs: Vec<(&str, MaterialStack)> = mats;
    let asset = cook_and_package_glb(&spec.name, &mesh, &mat_refs, spec.texture_size, false, true)
        .unwrap_or_else(|_| EnvAssetGlb {
            name: spec.name.clone(),
            glb_bytes: Vec::new(),
            vertex_count: 0,
            triangle_count: 0,
            bounds_min: Vec3::ZERO,
            bounds_max: Vec3::ZERO,
        });

    let mut rng = DetRng::new(spec.seed.wrapping_add(613));
    let decals = vec![
        EnvDecalSpec::aligned(
            spec.origin,
            Vec3::Y,
            rng.range(0.0, TAU),
            Vec3::new(hx * 1.15, 0.25, hz * 1.15),
            EnvDecalKind::Wear,
            [0.27, 0.22, 0.16],
            0.55,
            0.70,
            rng.next_u32(),
            12,
        ),
        EnvDecalSpec::aligned(
            spec.origin + Vec3::new(0.0, 0.0, hz + 0.45),
            Vec3::Y,
            0.0,
            Vec3::new(hx * 0.9, 0.22, 0.65),
            EnvDecalKind::Dirt,
            [0.25, 0.21, 0.15],
            0.58,
            0.65,
            rng.next_u32(),
            11,
        ),
    ];

    TimberStructureBuild {
        mesh,
        asset,
        kind: spec.kind,
        decals,
    }
}

// ---------------------------------------------------------------------------
// 9. Weathered Stone Ruins (Archway, BrokenColonnade, RuinedWall)
// ---------------------------------------------------------------------------

/// Architectural archetype for weathered coastal stone ruins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RuinsKind {
    /// Weathered ashlar stone piers supporting a voussoir arch and projecting keystone.
    Archway,
    /// Stepped stylobate with fluted broken columns and a partial fractured entablature.
    BrokenColonnade,
    /// Coursered running-bond ashlar wall with a stepped fractured top and fallen rubble.
    RuinedWall,
}

/// Specification for generating weathered stone ruins using [`HalfEdgeMesh`]
/// and [`ModifierStack`], cooked with mossy limestone PBR maps and base decals.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StoneRuinsSpec {
    /// Asset name exported into the generated GLB.
    pub name: String,
    /// Ruins archetype to generate.
    pub kind: RuinsKind,
    /// World-space placement anchor used to emit base moss/cracked-stone/dirt decals.
    pub origin: Vec3,
    /// Overall footprint width along local X.
    pub width: f32,
    /// Peak ruin height along local Y.
    pub height: f32,
    /// Masonry wall or pier depth along local Z.
    pub depth: f32,
    /// Weathering & moss intensity in `[0.0, 1.0]`.
    pub weathering: f32,
    /// Square texture resolution in texels for cooked PBR maps.
    pub texture_size: u32,
    /// Deterministic seed driving block jitter, fracture heights, and rubble placement.
    pub seed: u32,
}

impl StoneRuinsSpec {
    /// Creates a [`StoneRuinsSpec`] with ancient coastal ruin defaults for `kind`.
    pub fn new(name: impl Into<String>, kind: RuinsKind, seed: u32) -> Self {
        let (width, height, depth) = match kind {
            RuinsKind::Archway => (4.4, 3.8, 1.1),
            RuinsKind::BrokenColonnade => (6.0, 3.6, 1.5),
            RuinsKind::RuinedWall => (5.6, 2.8, 0.95),
        };
        Self {
            name: name.into(),
            kind,
            origin: Vec3::ZERO,
            width,
            height,
            depth,
            weathering: 0.72,
            texture_size: 128,
            seed,
        }
    }
}

/// Output of [`build_stone_ruins`], containing the masonry mesh, cooked mossy
/// limestone GLB, archetype tag, and base moss/cracked-stone/dirt decals.
#[derive(Clone, Debug)]
pub struct StoneRuinsBuild {
    /// Triangulated manifold stone ruins mesh in local asset space.
    pub mesh: RenderTriMesh,
    /// Cooked binary glTF 2.0 weathered stone ruins asset.
    pub asset: EnvAssetGlb,
    /// Ruins archetype generated for this build.
    pub kind: RuinsKind,
    /// Base moss, cracked stone, and dirt decals placed around the ruin footprint.
    pub decals: Vec<EnvDecalSpec>,
}

/// Builds a classical fluted column shaft with a deterministic slanted broken top
/// using [`HalfEdgeMesh::cylinder_with_rings`].
fn fluted_broken_column(diameter: f32, height: f32, flutes: u32, slant: f32) -> HalfEdgeMesh {
    let segs = (flutes.max(6) * 2).min(32);
    let r = (diameter * 0.5).max(0.10);
    let mut mesh = HalfEdgeMesh::cylinder_with_rings(r, height.max(0.4), segs, 4);
    let half_h = height.max(0.4) * 0.5;
    for v in mesh.vertices_mut() {
        let angle = v.position.x.atan2(v.position.z);
        let rad = (v.position.x * v.position.x + v.position.z * v.position.z).sqrt();
        if rad > 1e-4 {
            // Carve subtle concave classical flutes along the barrel.
            let flute_wave = (angle * flutes as f32).cos();
            let carved_r = rad * (1.0 - 0.055 * (0.5 + 0.5 * flute_wave));
            let scale = carved_r / rad;
            v.position.x *= scale;
            v.position.z *= scale;
        }
        // Apply diagonal fracture shear near the broken top of the column.
        if v.position.y > half_h * 0.65 {
            let t = ((v.position.y - half_h * 0.65) / (half_h * 0.35)).clamp(0.0, 1.0);
            v.position.y += slant * (v.position.x / r) * t;
        }
    }
    mesh
}

/// Generates weathered coastal stone ruins (`Archway`, `BrokenColonnade`, or
/// `RuinedWall`) with bevelled ashlar masonry, fluted broken columns, mossy
/// limestone PBR maps, and base moss/cracked-stone/dirt decals.
pub fn build_stone_ruins(spec: &StoneRuinsSpec) -> StoneRuinsBuild {
    let width = sanitize_pos(spec.width, 4.4, 2.0, 14.0);
    let height = sanitize_pos(spec.height, 3.6, 1.6, 10.0);
    let depth = sanitize_pos(spec.depth, 1.1, 0.5, 4.0);
    let weathering = sanitize_pos(spec.weathering, 0.72, 0.0, 1.0);

    let mut rng = DetRng::new(spec.seed);
    let mut asm = MeshAssembler::new();
    let hx = width * 0.5;
    let hz = depth * 0.5;

    match spec.kind {
        RuinsKind::Archway => {
            let pier_w = (width * 0.23).clamp(0.65, 1.4);
            let opening_r = ((width - pier_w * 2.0) * 0.5).max(0.55);
            let spring_y = (height - opening_r - pier_w * 0.35).max(1.2);
            let pier_cx = opening_r + pier_w * 0.5;

            // Stepped plinths and irregular chipped protruding ashlar pier courses.
            for sx in [-1.0_f32, 1.0_f32] {
                let px = sx * pier_cx;
                let plinth = beveled_box(Vec3::new(pier_w * 0.64, 0.30, hz * 1.18), 0.042);
                asm.append_half_edge(
                    &plinth,
                    Mat4::from_translation(Vec3::new(px, 0.10, 0.0)),
                    0,
                    40.0,
                );

                let courses = ((spring_y - 0.35) / 0.40).round().max(2.0) as usize;
                let course_h = (spring_y - 0.35) / courses as f32;
                for c in 0..courses {
                    let cy = 0.35 + (c as f32 + 0.5) * course_h;
                    let w_scale = if c % 2 == 0 {
                        rng.range(0.96, 1.12)
                    } else {
                        rng.range(0.88, 1.04)
                    };
                    let d_scale = rng.range(0.92, 1.10);
                    let chip_bev = rng.range(0.026, 0.048);
                    let block = beveled_box(
                        Vec3::new(pier_w * 0.5 * w_scale, course_h * 0.47, hz * 0.96 * d_scale),
                        chip_bev,
                    );
                    let jitter = Vec3::new(
                        rng.signed(0.045 * weathering),
                        rng.signed(0.010 * weathering),
                        rng.signed(0.038 * weathering),
                    );
                    let brot = Quat::from_euler(
                        glam::EulerRot::YXZ,
                        rng.signed(0.045 * weathering),
                        rng.signed(0.022 * weathering),
                        rng.signed(0.022 * weathering),
                    );
                    asm.append_half_edge(
                        &block,
                        Mat4::from_translation(Vec3::new(px, cy, 0.0) + jitter)
                            * Mat4::from_quat(brot),
                        0,
                        38.0,
                    );

                    // Protruding weathered quoin stone jutting from alternating outer pier corners.
                    if c % 2 == 1 {
                        let quoin = beveled_box(
                            Vec3::new(pier_w * 0.24, course_h * 0.42, hz * 0.52),
                            0.028,
                        );
                        let qpos = Vec3::new(
                            px + sx * (pier_w * 0.44),
                            cy,
                            (if c % 4 == 1 { 1.0 } else { -1.0 }) * hz * 0.56,
                        );
                        asm.append_half_edge(
                            &quoin,
                            Mat4::from_translation(qpos) * Mat4::from_quat(brot),
                            0,
                            38.0,
                        );
                    }
                }

                // Projecting carved chipped impost capital block.
                let impost = beveled_box(Vec3::new(pier_w * 0.60, 0.14, hz * 1.14), 0.034);
                asm.append_half_edge(
                    &impost,
                    Mat4::from_translation(Vec3::new(px, spring_y + 0.04, 0.0)),
                    0,
                    40.0,
                );
            }

            // Semi-circular ring of chipped voussoir arch stones with projecting central keystone.
            let voussoirs = 9usize;
            let arch_mid_r = opening_r + pier_w * 0.36;
            let block_tangential = (PI * arch_mid_r / voussoirs as f32) * 0.96;
            for v in 0..voussoirs {
                let frac = (v as f32 + 0.5) / voussoirs as f32;
                let theta = PI * (1.0 - frac); // Left (+PI) over crown (+PI/2) to right (0)
                let is_keystone = v == voussoirs / 2;
                let radial_h = pier_w
                    * if is_keystone {
                        0.92
                    } else {
                        rng.range(0.64, 0.78)
                    };
                let vx = theta.cos() * arch_mid_r;
                let vy = spring_y + 0.12 + theta.sin() * arch_mid_r;
                let block = beveled_box(
                    Vec3::new(
                        radial_h * 0.5,
                        block_tangential * 0.52,
                        hz * if is_keystone {
                            1.12
                        } else {
                            rng.range(0.90, 1.04)
                        },
                    ),
                    0.030,
                );
                let rot = Quat::from_rotation_z(theta + rng.signed(0.025 * weathering));
                asm.append_half_edge(
                    &block,
                    Mat4::from_translation(Vec3::new(vx, vy, rng.signed(0.025 * weathering)))
                        * Mat4::from_quat(rot),
                    0,
                    38.0,
                );
            }

            // Fractured spandrel & broken top coping stones crowning the archway flanks.
            for sx in [-1.0_f32, 1.0_f32] {
                let cap_x = sx * (pier_cx * 0.86);
                let cap_y = spring_y + arch_mid_r * 0.74;
                let spandrel = beveled_box(
                    Vec3::new(pier_w * 0.44, 0.22, hz * rng.range(0.86, 1.02)),
                    0.032,
                );
                let srot = Quat::from_euler(
                    glam::EulerRot::YXZ,
                    rng.signed(0.06),
                    rng.signed(0.05),
                    sx * rng.range(0.04, 0.14),
                );
                asm.append_half_edge(
                    &spandrel,
                    Mat4::from_translation(Vec3::new(cap_x, cap_y, 0.0)) * Mat4::from_quat(srot),
                    0,
                    38.0,
                );
            }

            // Fallen chipped ashlar blocks scattered near the pier bases.
            for r in 0..5 {
                let side = if r % 2 == 0 { -1.0_f32 } else { 1.0_f32 };
                let rx = side * (pier_cx + rng.range(0.28, 1.18));
                let rz = rng.signed(hz + 0.92);
                let rubble = beveled_box(
                    Vec3::new(
                        rng.range(0.20, 0.42),
                        rng.range(0.14, 0.28),
                        rng.range(0.18, 0.38),
                    ),
                    0.032,
                );
                let rot = Quat::from_euler(
                    glam::EulerRot::YXZ,
                    rng.range(0.0, TAU),
                    rng.signed(0.32),
                    rng.signed(0.26),
                );
                asm.append_half_edge(
                    &rubble,
                    Mat4::from_translation(Vec3::new(rx, 0.12, rz)) * Mat4::from_quat(rot),
                    0,
                    38.0,
                );
            }
        }
        RuinsKind::BrokenColonnade => {
            // Stepped limestone stylobate platform with protruding weathered edge stones.
            let step_lo = beveled_box(Vec3::new(hx + 0.25, 0.18, hz + 0.25), 0.038);
            asm.append_half_edge(
                &step_lo,
                Mat4::from_translation(Vec3::new(0.0, 0.04, 0.0)),
                0,
                40.0,
            );
            let step_hi = beveled_box(Vec3::new(hx, 0.16, hz), 0.034);
            asm.append_half_edge(
                &step_hi,
                Mat4::from_translation(Vec3::new(0.0, 0.32, 0.0)),
                0,
                40.0,
            );

            let cols = 4usize;
            let col_diam = (depth * 0.44).clamp(0.42, 0.85);
            let frac_heights = [1.0_f32, 1.0_f32, 0.62_f32, 0.38_f32];
            let mut col_xs = Vec::with_capacity(cols);

            for (ci, &hf) in frac_heights.iter().enumerate() {
                let frac = ci as f32 / (cols - 1) as f32;
                let cx = -hx * 0.78 + frac * (width * 0.78);
                col_xs.push(cx);
                let base_plinth =
                    beveled_box(Vec3::new(col_diam * 0.64, 0.12, col_diam * 0.64), 0.028);
                asm.append_half_edge(
                    &base_plinth,
                    Mat4::from_translation(Vec3::new(cx, 0.56, 0.0)),
                    0,
                    40.0,
                );

                // Assemble each column from stacked fractured fluted stone drums with subtle
                // seismic horizontal slip and rotational stagger between drums.
                let shaft_h = ((height - 0.85) * hf).max(0.75);
                let drum_count = ((shaft_h / 0.62).round() as usize).clamp(2, 5);
                let drum_h = shaft_h / drum_count as f32;
                for d in 0..drum_count {
                    let is_top = d + 1 == drum_count;
                    let slant = if is_top && hf < 0.99 {
                        0.24 * weathering * if ci % 2 == 0 { 1.0 } else { -1.0 }
                    } else {
                        rng.signed(0.025 * weathering)
                    };
                    let drum_mesh = fluted_broken_column(
                        col_diam * rng.range(0.96, 1.03),
                        drum_h * 0.97,
                        10,
                        slant,
                    );
                    let slip = Vec3::new(
                        rng.signed(0.028 * weathering),
                        0.68 + (d as f32 + 0.5) * drum_h,
                        rng.signed(0.028 * weathering),
                    );
                    let spin = Quat::from_rotation_y(rng.signed(0.22 * weathering));
                    asm.append_half_edge(
                        &drum_mesh,
                        Mat4::from_translation(Vec3::new(cx + slip.x, slip.y, slip.z))
                            * Mat4::from_quat(spin),
                        0,
                        45.0,
                    );
                }

                if hf >= 0.99 {
                    let capital =
                        beveled_box(Vec3::new(col_diam * 0.70, 0.14, col_diam * 0.70), 0.032);
                    asm.append_half_edge(
                        &capital,
                        Mat4::from_translation(Vec3::new(cx, 0.68 + shaft_h + 0.12, 0.0)),
                        0,
                        40.0,
                    );
                }
            }

            // Broken stone entablature lintel + chipped projecting cornice blocks.
            let lintel_w = (col_xs[1] - col_xs[0]).abs() + col_diam * 1.4;
            let lintel = beveled_box(Vec3::new(lintel_w * 0.5, 0.24, col_diam * 0.62), 0.038);
            asm.append_half_edge(
                &lintel,
                Mat4::from_translation(Vec3::new(
                    0.5 * (col_xs[0] + col_xs[1]),
                    height + 0.08,
                    0.0,
                )),
                0,
                40.0,
            );
            let cornice = beveled_box(Vec3::new(lintel_w * 0.42, 0.11, col_diam * 0.74), 0.028);
            asm.append_half_edge(
                &cornice,
                Mat4::from_translation(Vec3::new(
                    0.5 * (col_xs[0] + col_xs[1]) - col_diam * 0.18,
                    height + 0.34,
                    0.0,
                )) * Mat4::from_rotation_z(rng.signed(0.04)),
                0,
                38.0,
            );

            // Two toppled fractured fluted column drums resting beside the broken colonnade end.
            let fallen_a = fluted_broken_column(col_diam, 0.92, 10, 0.16);
            let fall_rot_a = Quat::from_euler(glam::EulerRot::YXZ, 0.45, FRAC_PI_2, 0.06);
            asm.append_half_edge(
                &fallen_a,
                Mat4::from_translation(Vec3::new(hx * 0.40, col_diam * 0.45, hz + 0.80))
                    * Mat4::from_quat(fall_rot_a),
                0,
                48.0,
            );
            let fallen_b = fluted_broken_column(col_diam * 0.96, 0.64, 10, -0.14);
            let fall_rot_b = Quat::from_euler(glam::EulerRot::YXZ, -0.78, FRAC_PI_2, -0.10);
            asm.append_half_edge(
                &fallen_b,
                Mat4::from_translation(Vec3::new(hx * 0.82, col_diam * 0.42, hz + 0.42))
                    * Mat4::from_quat(fall_rot_b),
                0,
                48.0,
            );
        }
        RuinsKind::RuinedWall => {
            let course_h = 0.44_f32;
            let courses = (height / course_h).round().clamp(3.0, 9.0) as usize;
            let cols = (width / 0.88).round().clamp(4.0, 12.0) as usize;
            let block_w = width / cols as f32;

            // Ground footing plinth.
            let footing = beveled_box(Vec3::new(hx + 0.14, 0.22, hz + 0.16), 0.038);
            asm.append_half_edge(
                &footing,
                Mat4::from_translation(Vec3::new(0.0, 0.04, 0.0)),
                0,
                40.0,
            );

            for r in 0..courses {
                let stagger = if r % 2 == 1 { block_w * 0.45 } else { 0.0 };
                for c in 0..cols {
                    let frac_x = (c as f32 + 0.5) / cols as f32;
                    // Create a picturesque stepped ruin profile + central breach at upper courses.
                    let edge_drop = (frac_x * 2.0 - 1.0).abs();
                    let max_r_here = ((courses as f32) * (1.05 - edge_drop * 0.55 * weathering))
                        .round() as usize;
                    let is_breach = r >= courses / 2 && (frac_x - 0.52).abs() < 0.16 * weathering;
                    if r >= max_r_here.max(2) || is_breach {
                        continue;
                    }
                    let bx = (-hx + (c as f32 + 0.5) * block_w + stagger)
                        .clamp(-hx + block_w * 0.45, hx - block_w * 0.45);
                    let by = 0.24 + (r as f32 + 0.5) * course_h + rng.signed(0.015 * weathering);
                    // Protruding/recessed irregular ashlar faces & chipped edges.
                    let protrude_z = rng.range(0.88, 1.16);
                    let w_var = rng.range(0.90, 1.06);
                    let h_var = rng.range(0.90, 1.05);
                    let chip_bev = rng.range(0.026, 0.048);
                    let block = beveled_box(
                        Vec3::new(
                            block_w * 0.48 * w_var,
                            course_h * 0.47 * h_var,
                            hz * 0.94 * protrude_z,
                        ),
                        chip_bev,
                    );
                    let rot = Quat::from_euler(
                        glam::EulerRot::YXZ,
                        rng.signed(0.055 * weathering),
                        rng.signed(0.035 * weathering),
                        rng.signed(0.035 * weathering),
                    );
                    asm.append_half_edge(
                        &block,
                        Mat4::from_translation(Vec3::new(bx, by, rng.signed(0.055 * weathering)))
                            * Mat4::from_quat(rot),
                        0,
                        38.0,
                    );
                }
            }

            // Scattered fallen chipped rubble blocks along the ruined footing.
            for k in 0..6 {
                let rx = rng.range(-hx * 0.88, hx * 0.88);
                let rz = (if k % 2 == 0 { 1.0 } else { -1.0 }) * (hz + rng.range(0.28, 0.92));
                let rubble = beveled_box(
                    Vec3::new(
                        rng.range(0.20, 0.44),
                        rng.range(0.14, 0.28),
                        rng.range(0.18, 0.38),
                    ),
                    0.032,
                );
                let rot = Quat::from_euler(
                    glam::EulerRot::YXZ,
                    rng.range(0.0, TAU),
                    rng.signed(0.36),
                    rng.signed(0.30),
                );
                asm.append_half_edge(
                    &rubble,
                    Mat4::from_translation(Vec3::new(rx, 0.13, rz)) * Mat4::from_quat(rot),
                    0,
                    38.0,
                );
            }
        }
    }

    let mesh = asm.finish();
    let mats = [(
        "ancient_ruins_limestone",
        ancient_ruins_material(weathering, spec.seed),
    )];
    let asset = cook_and_package_glb(&spec.name, &mesh, &mats, spec.texture_size, false, true)
        .unwrap_or_else(|_| EnvAssetGlb {
            name: spec.name.clone(),
            glb_bytes: Vec::new(),
            vertex_count: 0,
            triangle_count: 0,
            bounds_min: Vec3::ZERO,
            bounds_max: Vec3::ZERO,
        });

    // Emit base moss, cracked-stone, and dirt decals around the ruin footprint.
    let decals = vec![
        EnvDecalSpec::aligned(
            spec.origin + Vec3::new(0.0, 0.0, 0.0),
            Vec3::Y,
            rng.signed(0.25),
            Vec3::new(hx * 0.92, 0.28, hz + 0.95),
            EnvDecalKind::CrackedStone,
            [0.36, 0.34, 0.29],
            0.70,
            0.55,
            rng.next_u32(),
            16,
        ),
        EnvDecalSpec::aligned(
            spec.origin + Vec3::new(-hx * 0.72, 0.0, hz * 0.65),
            Vec3::Y,
            rng.range(0.0, TAU),
            Vec3::new(0.95, 0.28, 0.95),
            EnvDecalKind::Moss,
            [0.15, 0.31, 0.12],
            0.74 * weathering.max(0.35),
            0.65,
            rng.next_u32(),
            17,
        ),
        EnvDecalSpec::aligned(
            spec.origin + Vec3::new(hx * 0.68, 0.0, -hz * 0.55),
            Vec3::Y,
            rng.range(0.0, TAU),
            Vec3::new(1.05, 0.28, 0.90),
            EnvDecalKind::Dirt,
            [0.24, 0.20, 0.15],
            0.64,
            0.68,
            rng.next_u32(),
            13,
        ),
    ];

    StoneRuinsBuild {
        mesh,
        asset,
        kind: spec.kind,
        decals,
    }
}

// ---------------------------------------------------------------------------
// 10. Complete Coastal Village Kit Assembler
// ---------------------------------------------------------------------------

/// A modular [`EnvAssetGlb`] placed at a world-space position and Y-axis yaw.
#[derive(Clone, Debug)]
pub struct PlacedEnvAsset {
    /// Instance label inside the assembled environment kit.
    pub name: String,
    /// World-space anchor position (conformed to terrain height).
    pub position: Vec3,
    /// Horizontal Y-axis orientation angle in radians.
    pub yaw: f32,
    /// Cooked binary glTF 2.0 environment asset payload.
    pub asset: EnvAssetGlb,
}

/// Complete, cohesive CRPG coastal village and headland ruins kit assembled on a
/// [`Terrain`] by [`build_coastal_village_kit`].
#[derive(Clone, Debug)]
pub struct CoastalVillageKit {
    /// Master deterministic seed used for the entire village build.
    pub seed: u32,
    /// Coastal water surface Y coordinate.
    pub water_level: f32,
    /// Winding flagstone village road with granite curbs and terrain/vegetation hooks.
    pub road: SplineRoadBuild,
    /// Stepped stone cliff staircase ascending toward the northern ruins bluff.
    pub cliff_stairs: SplineStairsBuild,
    /// Weathered timber pasture fence with a walkable gate opening.
    pub meadow_fence: SplineFenceBuild,
    /// Coastal timber pier extending over the cove with seabed-anchored pilings.
    pub cove_dock: SplineDockBuild,
    /// Two sculpted SDF stratified coastal rock outcrops placed around the headland & bluff.
    pub rock_formations: Vec<PlacedEnvAsset>,
    /// World-space placement position of the thatched village cottage.
    pub cottage_position: Vec3,
    /// World-space Y-axis yaw orientation of the thatched village cottage.
    pub cottage_yaw: f32,
    /// Split-roof thatched coastal cottage with interior [`RoofCutawayBounds`].
    pub cottage: ThatchCottageBuild,
    /// World-space placement position of the village square timber market stall.
    pub market_stall_position: Vec3,
    /// World-space Y-axis yaw orientation of the timber market stall.
    pub market_stall_yaw: f32,
    /// Structural oak timber market stall with woven coastal linen awning.
    pub market_stall: TimberStructureBuild,
    /// World-space placement position of the blufftop weathered stone ruins archway.
    pub stone_ruins_position: Vec3,
    /// World-space Y-axis yaw orientation of the weathered stone ruins archway.
    pub stone_ruins_yaw: f32,
    /// Weathered mossy limestone archway ruins crowning the cliff stairs.
    pub stone_ruins: StoneRuinsBuild,
    /// Unified world-space dirt, moss, wear, cracked-stone, and puddle decals for the village.
    pub decals: Vec<EnvDecalSpec>,
}

impl CoastalVillageKit {
    /// Applies the village road splat and vegetation exclusions (road corridor plus
    /// cottage, market stall, and ruins building footprints) onto `terrain` and `veg`.
    pub fn apply_to_terrain_and_vegetation(
        &self,
        terrain: &mut Terrain,
        veg: &mut VegetationField,
    ) {
        self.road.apply_to_terrain_and_vegetation(terrain, veg);
        let world_size = terrain.size.abs().max(1.0);
        veg.mask.exclude_circle(
            world_size,
            [self.cottage_position.x, self.cottage_position.z],
            4.2,
            0.35,
        );
        veg.mask.exclude_circle(
            world_size,
            [self.market_stall_position.x, self.market_stall_position.z],
            2.9,
            0.35,
        );
        veg.mask.exclude_circle(
            world_size,
            [self.stone_ruins_position.x, self.stone_ruins_position.z],
            3.3,
            0.35,
        );
    }
}

/// Deterministic one-call assembler constructing a cohesive CRPG coastal village
/// and ruins kit conformed to `terrain` and `water_level`.
pub fn build_coastal_village_kit(
    terrain: &Terrain,
    water_level: f32,
    seed: u32,
) -> CoastalVillageKit {
    let half = terrain.size.abs().max(16.0) * 0.5;
    let s = (half / 32.0).clamp(0.45, 2.0);
    let at = |x: f32, z: f32| -> Vec3 {
        let wx = x * s;
        let wz = z * s;
        Vec3::new(wx, terrain.height_at(wx, wz), wz)
    };

    // 1. Winding coastal village flagstone road.
    let road_spline = WorldSpline::new(
        vec![
            at(-18.0, 9.0),
            at(-8.0, 4.5),
            at(1.0, 0.5),
            at(9.5, -4.0),
            at(14.5, -7.5),
        ],
        false,
    );
    let mut road_spec = SplineRoadSpec::new("village_cobble_road", road_spline);
    road_spec.seed = seed.wrapping_add(11);
    road_spec.texture_size = 64;
    let road = build_spline_road(&road_spec, Some(terrain));

    // 2. Cliffside stone stairs rising from village square to the northern bluff.
    let stairs_spline =
        WorldSpline::new(vec![at(-2.0, -4.0), at(-3.5, -9.5), at(-5.5, -14.5)], false);
    let mut stairs_spec = SplineStairsSpec::new("bluff_stone_stairs", stairs_spline);
    stairs_spec.seed = seed.wrapping_add(22);
    stairs_spec.texture_size = 64;
    let cliff_stairs = build_spline_stairs(&stairs_spec, Some(terrain));

    // 3. Meadow timber pasture fence with walkable gate opening.
    let fence_spline = WorldSpline::new(
        vec![
            at(-16.0, 12.5),
            at(-8.0, 11.5),
            at(0.5, 11.8),
            at(9.0, 13.0),
        ],
        false,
    );
    let mut fence_spec = SplineFenceSpec::new("meadow_timber_fence", fence_spline);
    fence_spec.gate_ranges = vec![[0.42, 0.56]];
    fence_spec.seed = seed.wrapping_add(33);
    fence_spec.texture_size = 64;
    let meadow_fence = build_spline_fence(&fence_spec, Some(terrain));

    // 4. Cove timber pier extending from eastern shore out over water.
    let dock_spline = WorldSpline::new(
        vec![
            Vec3::new(15.0 * s, water_level, -8.0 * s),
            Vec3::new(20.0 * s, water_level, -9.5 * s),
            Vec3::new(25.0 * s, water_level, -11.0 * s),
        ],
        false,
    );
    let mut dock_spec = SplineDockSpec::new("cove_timber_dock", dock_spline, water_level);
    dock_spec.seed = seed.wrapping_add(44);
    dock_spec.texture_size = 64;
    let cove_dock = build_spline_dock(&dock_spec, Some(terrain));

    // 5. Two sculpted SDF coastal rock formations.
    let rock1_pos = at(17.0, -15.5);
    let mut rock1_spec = RockFormationSpec::new("headland_rock_outcrop", seed.wrapping_add(55));
    rock1_spec.origin = rock1_pos;
    rock1_spec.texture_size = 64;
    rock1_spec.voxel_size = 0.28;
    let rock1_build = build_rock_formation(&rock1_spec);

    let rock2_pos = at(-12.5, -13.0);
    let mut rock2_spec = RockFormationSpec::new("bluff_rock_cluster", seed.wrapping_add(66));
    rock2_spec.origin = rock2_pos;
    rock2_spec.extent = Vec3::new(1.8, 1.5, 1.6);
    rock2_spec.texture_size = 64;
    rock2_spec.voxel_size = 0.28;
    let rock2_build = build_rock_formation(&rock2_spec);

    let rock_formations = vec![
        PlacedEnvAsset {
            name: "headland_rock_outcrop".to_string(),
            position: rock1_pos,
            yaw: 0.35,
            asset: rock1_build.asset,
        },
        PlacedEnvAsset {
            name: "bluff_rock_cluster".to_string(),
            position: rock2_pos,
            yaw: -0.75,
            asset: rock2_build.asset,
        },
    ];

    // 6. Thatched coastal cottage with separate body & roof GLBs and cutaway bounds.
    let cottage_position = at(-9.0, -2.5);
    let cottage_yaw = 0.32;
    let mut cottage_spec = ThatchCottageSpec::new("coastal_thatch_cottage", seed.wrapping_add(77));
    cottage_spec.origin = cottage_position;
    cottage_spec.texture_size = 64;
    let cottage = build_thatch_cottage(&cottage_spec);

    // 7. Timber market stall in the village square.
    let market_stall_position = at(4.5, 3.8);
    let market_stall_yaw = -2.65;
    let mut stall_spec = TimberStructureSpec::new(
        "village_market_stall",
        TimberStructureKind::MarketStall,
        seed.wrapping_add(88),
    );
    stall_spec.origin = market_stall_position;
    stall_spec.texture_size = 64;
    let market_stall = build_timber_structure(&stall_spec);

    // 8. Weathered stone ruins archway crowning the northern bluff.
    let stone_ruins_position = at(-6.2, -17.5);
    let stone_ruins_yaw = 0.28;
    let mut ruins_spec = StoneRuinsSpec::new(
        "headland_ruins_archway",
        RuinsKind::Archway,
        seed.wrapping_add(99),
    );
    ruins_spec.origin = stone_ruins_position;
    ruins_spec.texture_size = 64;
    let stone_ruins = build_stone_ruins(&ruins_spec);

    // 9. Aggregate all world-space dirt, moss, wear, cracked-stone, and puddle decals.
    let mut decals = Vec::new();
    decals.extend(road.decals.iter().cloned());
    decals.extend(cliff_stairs.decals.iter().cloned());
    decals.extend(cove_dock.decals.iter().cloned());
    decals.extend(rock1_build.decals);
    decals.extend(rock2_build.decals);
    decals.extend(cottage.decals.iter().cloned());
    decals.extend(market_stall.decals.iter().cloned());
    decals.extend(stone_ruins.decals.iter().cloned());

    CoastalVillageKit {
        seed,
        water_level,
        road,
        cliff_stairs,
        meadow_fence,
        cove_dock,
        rock_formations,
        cottage_position,
        cottage_yaw,
        cottage,
        market_stall_position,
        market_stall_yaw,
        market_stall,
        stone_ruins_position,
        stone_ruins_yaw,
        stone_ruins,
        decals,
    }
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use rndr_motion::Model;

    /// Verifies that a triangle mesh is non-empty, has valid in-bounds indices,
    /// finite vertex attributes, and closed welded 2-manifold edge connectivity.
    fn assert_valid_manifold_mesh(mesh: &RenderTriMesh, label: &str) {
        assert!(
            !mesh.positions.is_empty(),
            "{label}: positions must not be empty"
        );
        assert!(
            mesh.indices.len() >= 3,
            "{label}: indices must contain triangles"
        );
        assert_eq!(
            mesh.indices.len() % 3,
            0,
            "{label}: index count must be divisible by 3"
        );
        assert_eq!(
            mesh.triangle_materials.len(),
            mesh.indices.len() / 3,
            "{label}: material slots must match triangle count"
        );

        let v_count = mesh.positions.len();
        for (i, &p) in mesh.positions.iter().enumerate() {
            assert!(p.is_finite(), "{label}: vertex {i} position is non-finite");
        }
        for (i, &n) in mesh.normals.iter().enumerate() {
            assert!(n.is_finite(), "{label}: vertex {i} normal is non-finite");
        }

        let mut weld_map: HashMap<[i64; 3], u32> = HashMap::new();
        let mut weld_id = vec![0_u32; v_count];
        let mut next_wid = 0_u32;
        for (i, &p) in mesh.positions.iter().enumerate() {
            let key = [
                (p.x as f64 * 1e4).round() as i64,
                (p.y as f64 * 1e4).round() as i64,
                (p.z as f64 * 1e4).round() as i64,
            ];
            let id = *weld_map.entry(key).or_insert_with(|| {
                let cur = next_wid;
                next_wid += 1;
                cur
            });
            weld_id[i] = id;
        }

        let mut edge_counts: HashMap<(u32, u32), u32> = HashMap::new();
        let mut non_deg_tris = 0usize;
        for &[i0, i1, i2] in mesh.indices.as_chunks::<3>().0 {
            assert!((i0 as usize) < v_count, "{label}: index out of bounds");
            assert!((i1 as usize) < v_count, "{label}: index out of bounds");
            assert!((i2 as usize) < v_count, "{label}: index out of bounds");
            let a = weld_id[i0 as usize];
            let b = weld_id[i1 as usize];
            let c = weld_id[i2 as usize];
            if a == b || b == c || c == a {
                continue;
            }
            non_deg_tris += 1;
            for (u, v) in [(a, b), (b, c), (c, a)] {
                let key = if u < v { (u, v) } else { (v, u) };
                *edge_counts.entry(key).or_insert(0) += 1;
            }
        }
        assert!(
            non_deg_tris > 0,
            "{label}: must have non-degenerate triangles"
        );
        let boundary_edges = edge_counts.values().filter(|&&cnt| cnt == 1).count();
        assert_eq!(
            boundary_edges, 0,
            "{label}: expected watertight closed manifold mesh, found {boundary_edges} open boundary edges"
        );
    }

    fn assert_valid_glb(asset: &EnvAssetGlb, label: &str) {
        assert!(
            asset.glb_bytes.starts_with(b"glTF"),
            "{label}: must start with glTF binary header"
        );
        assert!(asset.vertex_count > 0, "{label}: vertex_count must be > 0");
        assert!(
            asset.triangle_count > 0,
            "{label}: triangle_count must be > 0"
        );
        assert!(
            asset.bounds_min.cmple(asset.bounds_max).all(),
            "{label}: bounds_min must be <= bounds_max"
        );
        let model = Model::read(asset.glb_bytes.clone())
            .unwrap_or_else(|err| panic!("{label}: rndr_motion::Model::read failed: {err:?}"));
        assert!(
            model.size().length() > 0.0,
            "{label}: parsed Model must have non-zero bounding size"
        );
        assert!(
            model.has_pictures(),
            "{label}: parsed Model must contain embedded cooked PBR textures"
        );
    }

    fn make_coastal_terrain() -> Terrain {
        let mut terrain = Terrain {
            size: 64.0,
            resolution: 32,
            height_scale: 4.5,
            ..Default::default()
        };
        terrain.ensure_heights();
        terrain
    }

    #[test]
    fn world_spline_catmull_rom_uniform_sampling_and_terrain_conformance() {
        let terrain = make_coastal_terrain();
        let spline = WorldSpline::new(
            vec![
                Vec3::new(-12.0, 0.0, -4.0),
                Vec3::new(-4.0, 0.0, 3.0),
                Vec3::new(5.0, 0.0, -2.0),
                Vec3::new(13.0, 0.0, 5.0),
            ],
            false,
        );

        let (p0, t0) = spline.evaluate(0.0);
        let (p1, t1) = spline.evaluate(1.0);
        assert!((p0 - spline.control_points[0]).length() < 1e-4);
        assert!((p1 - spline.control_points[3]).length() < 1e-4);
        assert!((t0.length() - 1.0).abs() < 1e-4);
        assert!((t1.length() - 1.0).abs() < 1e-4);

        let len = spline.total_length(16);
        assert!(len > 25.0, "curved spline length {len} should exceed chord");

        let samples = spline.sample_uniform(1.5, Some(&terrain));
        assert!(samples.len() >= 15);
        for (idx, s) in samples.iter().enumerate() {
            let expected_y = terrain.height_at(s.position.x, s.position.z);
            assert!(
                (s.position.y - expected_y).abs() < 1e-4,
                "sample {idx} y={} did not conform to terrain y={expected_y}",
                s.position.y
            );
            let expected_n = terrain.normal_at(s.position.x, s.position.z);
            assert!(s.normal.dot(expected_n) > 0.999);
            assert!((s.tangent.length() - 1.0).abs() < 1e-4);
            assert!((s.right.length() - 1.0).abs() < 1e-4);
            assert!(s.right.dot(s.normal).abs() < 1e-3);
            if idx > 0 {
                assert!(s.distance > samples[idx - 1].distance);
            }
        }
    }

    #[test]
    fn spline_road_stairs_fence_and_dock_build_manifold_meshes_and_valid_glbs() {
        let terrain = make_coastal_terrain();
        let mut terrain_mut = terrain.clone();
        let mut veg = VegetationField::crpg_coastal_meadow(terrain.size, 42);

        // 1. Spline Road + terrain splat & vegetation exclusion
        let road_spline = WorldSpline::new(
            vec![
                Vec3::new(-14.0, 0.0, 6.0),
                Vec3::new(-3.0, 0.0, 2.0),
                Vec3::new(9.0, 0.0, -3.0),
            ],
            false,
        );
        let mut road_spec = SplineRoadSpec::new("test_road", road_spline);
        road_spec.texture_size = 64;
        let road = build_spline_road(&road_spec, Some(&terrain));
        assert_valid_manifold_mesh(&road.mesh, "spline_road");
        assert_valid_glb(&road.asset, "spline_road");
        assert!(!road.decals.is_empty());

        road.apply_to_terrain_and_vegetation(&mut terrain_mut, &mut veg);
        let mid_pt = road.centerline_xz[road.centerline_xz.len() / 2];
        assert!(
            veg.mask
                .sample_exclusion(terrain_mut.size, mid_pt[0], mid_pt[1])
                > 0.85,
            "road centerline must exclude vegetation"
        );
        let u = (mid_pt[0] / terrain_mut.size + 0.5).clamp(0.0, 1.0);
        let v = (mid_pt[1] / terrain_mut.size + 0.5).clamp(0.0, 1.0);
        let weights = terrain_mut
            .materials
            .as_ref()
            .expect("road apply should initialize terrain materials")
            .splat
            .sample_weights(u, v);
        assert!(
            weights[road.road_layer] > 0.5,
            "road centerline must paint cobblestone splat layer, got {weights:?}"
        );

        // 2. Spline Stairs
        let stairs_spline = WorldSpline::new(
            vec![
                Vec3::new(-2.0, 0.0, -3.0),
                Vec3::new(-2.0, 0.0, -8.0),
                Vec3::new(-2.0, 0.0, -13.0),
            ],
            false,
        );
        let mut stairs_spec = SplineStairsSpec::new("test_stairs", stairs_spline);
        stairs_spec.texture_size = 64;
        let stairs = build_spline_stairs(&stairs_spec, Some(&terrain));
        assert!(stairs.step_count >= 10);
        assert_valid_manifold_mesh(&stairs.mesh, "spline_stairs");
        assert_valid_glb(&stairs.asset, "spline_stairs");
        assert!(!stairs.decals.is_empty());

        // 3. Spline Fence with gate opening
        let fence_spline = WorldSpline::new(
            vec![
                Vec3::new(-12.0, 0.0, 11.0),
                Vec3::new(0.0, 0.0, 10.5),
                Vec3::new(12.0, 0.0, 12.0),
            ],
            false,
        );
        let mut fence_spec = SplineFenceSpec::new("test_fence", fence_spline);
        fence_spec.gate_ranges = vec![[0.42, 0.58]];
        fence_spec.texture_size = 64;
        let fence = build_spline_fence(&fence_spec, Some(&terrain));
        assert!(fence.post_count >= 6);
        assert!(fence.rail_span_count < fence.post_count);
        assert_valid_manifold_mesh(&fence.mesh, "spline_fence");
        assert_valid_glb(&fence.asset, "spline_fence");

        // 4. Spline Dock with seabed-anchored pilings below water_level
        let water_level = 1.25;
        let dock_spline = WorldSpline::new(
            vec![
                Vec3::new(10.0, water_level, -6.0),
                Vec3::new(16.0, water_level, -7.0),
                Vec3::new(22.0, water_level, -8.0),
            ],
            false,
        );
        let mut dock_spec = SplineDockSpec::new("test_dock", dock_spline, water_level);
        dock_spec.texture_size = 64;
        let dock = build_spline_dock(&dock_spec, Some(&terrain));
        assert!(dock.piling_count >= 8);
        assert!(dock.plank_count >= 30);
        assert!(
            dock.lowest_piling_y <= water_level - 1.4,
            "dock pilings must reach into seabed below water_level - 1.4, got {}",
            dock.lowest_piling_y
        );
        assert!(dock.asset.bounds_min.y <= water_level - 1.4);
        assert_valid_manifold_mesh(&dock.mesh, "spline_dock");
        assert_valid_glb(&dock.asset, "spline_dock");
        assert!(!dock.decals.is_empty());
    }

    #[test]
    fn rock_formation_uses_sparse_sdf_surface_nets_and_material_stack() {
        let mut spec = RockFormationSpec::new("coastal_rock", 777);
        spec.texture_size = 64;
        spec.voxel_size = 0.26;
        let rock = build_rock_formation(&spec);

        assert!(
            rock.sdf_chunk_count > 0,
            "must allocate SparseSdfGrid narrow-band chunks"
        );
        assert_valid_manifold_mesh(&rock.mesh, "rock_formation");
        assert_valid_glb(&rock.asset, "rock_formation");
        assert!(rock.decals.iter().any(|d| d.kind == EnvDecalKind::Moss));
        assert!(rock.decals.iter().any(|d| d.kind == EnvDecalKind::Dirt));
    }

    #[test]
    fn thatch_cottage_separates_body_and_roof_glbs_with_cutaway_bounds() {
        let mut spec = ThatchCottageSpec::new("harbor_cottage", 888);
        spec.origin = Vec3::new(3.0, 1.5, -2.0);
        spec.texture_size = 64;
        let cottage = build_thatch_cottage(&spec);

        assert_valid_manifold_mesh(&cottage.body_mesh, "cottage_body");
        assert_valid_manifold_mesh(&cottage.roof_mesh, "cottage_roof");
        assert_valid_glb(&cottage.body, "cottage_body");
        assert_valid_glb(&cottage.roof, "cottage_roof");
        assert_ne!(cottage.body.name, cottage.roof.name);
        assert_ne!(cottage.body.glb_bytes, cottage.roof.glb_bytes);

        // Verify roof sits elevated above cottage floor while cutaway encloses interior floor.
        assert!(cottage.roof.bounds_min.y > 0.5);
        assert!(cottage.body.bounds_min.y < 0.0);
        assert!(
            cottage
                .cutaway_bounds
                .contains_point(spec.origin + Vec3::new(0.0, 0.5, 0.0)),
            "cutaway bounds must enclose interior standing hero"
        );
        assert!(
            !cottage
                .cutaway_bounds
                .contains_point(spec.origin + Vec3::new(0.0, spec.wall_height + 1.0, 0.0)),
            "cutaway bounds must stay below roof peak"
        );
        assert!(
            (cottage.cutaway_bounds.roof_elevation - (spec.origin.y + spec.wall_height)).abs()
                < 1e-4
        );
    }

    #[test]
    fn timber_structures_and_stone_ruins_produce_valid_textured_glbs_and_decals() {
        for kind in [
            TimberStructureKind::Pergola,
            TimberStructureKind::MarketStall,
            TimberStructureKind::WatchtowerFrame,
        ] {
            let mut spec = TimberStructureSpec::new(format!("timber_{kind:?}"), kind, 505);
            spec.texture_size = 64;
            let built = build_timber_structure(&spec);
            assert_eq!(built.kind, kind);
            assert_valid_manifold_mesh(&built.mesh, &spec.name);
            assert_valid_glb(&built.asset, &spec.name);
            assert!(!built.decals.is_empty());
        }

        for kind in [
            RuinsKind::Archway,
            RuinsKind::BrokenColonnade,
            RuinsKind::RuinedWall,
        ] {
            let mut spec = StoneRuinsSpec::new(format!("ruins_{kind:?}"), kind, 606);
            spec.texture_size = 64;
            let built = build_stone_ruins(&spec);
            assert_eq!(built.kind, kind);
            assert_valid_manifold_mesh(&built.mesh, &spec.name);
            assert_valid_glb(&built.asset, &spec.name);
            assert!(built.decals.iter().any(|d| d.kind == EnvDecalKind::Moss));
            assert!(built
                .decals
                .iter()
                .any(|d| d.kind == EnvDecalKind::CrackedStone));
            assert!(built.decals.iter().any(|d| d.kind == EnvDecalKind::Dirt));
        }
    }

    #[test]
    fn coastal_village_kit_assembles_all_components_deterministically() {
        let terrain = make_coastal_terrain();
        let water_level = 0.2;

        let kit_a = build_coastal_village_kit(&terrain, water_level, 2026);
        let kit_b = build_coastal_village_kit(&terrain, water_level, 2026);

        assert_eq!(kit_a.rock_formations.len(), 2);
        assert_valid_glb(&kit_a.road.asset, "village_road");
        assert_valid_glb(&kit_a.cliff_stairs.asset, "village_stairs");
        assert_valid_glb(&kit_a.meadow_fence.asset, "village_fence");
        assert_valid_glb(&kit_a.cove_dock.asset, "village_dock");
        assert_valid_glb(&kit_a.rock_formations[0].asset, "village_rock_0");
        assert_valid_glb(&kit_a.rock_formations[1].asset, "village_rock_1");
        assert_valid_glb(&kit_a.cottage.body, "village_cottage_body");
        assert_valid_glb(&kit_a.cottage.roof, "village_cottage_roof");
        assert_valid_glb(&kit_a.market_stall.asset, "village_market_stall");
        assert_valid_glb(&kit_a.stone_ruins.asset, "village_stone_ruins");

        assert!(kit_a.cove_dock.lowest_piling_y <= water_level - 1.4);
        assert!(kit_a
            .cottage
            .cutaway_bounds
            .contains_point(kit_a.cottage_position + Vec3::new(0.0, 0.5, 0.0)));
        assert!(kit_a.decals.len() >= 15);
        assert!(kit_a.decals.iter().any(|d| d.kind == EnvDecalKind::Dirt));
        assert!(kit_a.decals.iter().any(|d| d.kind == EnvDecalKind::Moss));
        assert!(kit_a.decals.iter().any(|d| d.kind == EnvDecalKind::Wear));
        assert!(kit_a
            .decals
            .iter()
            .any(|d| d.kind == EnvDecalKind::CrackedStone));

        // Strict determinism check across repeated assemblies with the same seed.
        assert_eq!(kit_a.road.asset.glb_bytes, kit_b.road.asset.glb_bytes);
        assert_eq!(kit_a.cottage.body.glb_bytes, kit_b.cottage.body.glb_bytes);
        assert_eq!(kit_a.cottage.roof.glb_bytes, kit_b.cottage.roof.glb_bytes);
        assert_eq!(kit_a.decals, kit_b.decals);

        // Apply kit to terrain & vegetation cleanly.
        let mut ter = terrain.clone();
        let mut veg = VegetationField::crpg_coastal_meadow(ter.size, 2026);
        kit_a.apply_to_terrain_and_vegetation(&mut ter, &mut veg);
        assert!(
            veg.mask
                .sample_exclusion(ter.size, kit_a.cottage_position.x, kit_a.cottage_position.z)
                > 0.9
        );
    }

    #[test]
    fn voronoi_fractured_rock_has_flat_moss_shelves_and_sharp_cleavage_facets() {
        let mut spec = RockFormationSpec::new("fractured_cliff_rock", 9102);
        spec.texture_size = 64;
        spec.voxel_size = 0.24;
        spec.strata_layers = 4;
        let rock = build_rock_formation(&spec);

        assert_valid_manifold_mesh(&rock.mesh, "voronoi_rock");
        assert_valid_glb(&rock.asset, "voronoi_rock");

        let shelf_verts = rock.mesh.normals.iter().filter(|n| n.y > 0.72).count();
        let steep_verts = rock
            .mesh
            .normals
            .iter()
            .filter(|n| n.y.abs() < 0.35)
            .count();
        assert!(
            shelf_verts > 20,
            "expected flat horizontal strata shelves (normal.y > 0.72), got {shelf_verts}"
        );
        assert!(
            steep_verts > 20,
            "expected steep chiseled cleavage walls, got {steep_verts}"
        );
    }

    #[test]
    fn cottage_ragged_thatch_and_staggered_granite_stairs_preserve_contracts() {
        let mut cspec = ThatchCottageSpec::new("ragged_eave_cottage", 4411);
        cspec.texture_size = 64;
        let cottage = build_thatch_cottage(&cspec);

        assert_valid_manifold_mesh(&cottage.body_mesh, "ragged_cottage_body");
        assert_valid_manifold_mesh(&cottage.roof_mesh, "ragged_cottage_roof");
        assert_valid_glb(&cottage.body, "ragged_cottage_body");
        assert_valid_glb(&cottage.roof, "ragged_cottage_roof");
        assert!(
            cottage.roof_mesh.triangle_materials.contains(&0)
                && cottage.roof_mesh.triangle_materials.contains(&1),
            "cottage roof must include both ragged thatch (slot 0) and oak ridge pegs (slot 1)"
        );
        assert!(
            cottage.roof.bounds_min.y > 0.5,
            "ragged eave fringe must remain elevated above floor for cutaway"
        );

        let terrain = make_coastal_terrain();
        let stairs_spline = WorldSpline::new(
            vec![
                Vec3::new(-4.0, 0.0, -2.0),
                Vec3::new(-4.0, 0.0, -7.0),
                Vec3::new(-4.0, 0.0, -11.0),
            ],
            false,
        );
        let mut sspec = SplineStairsSpec::new("granite_cliff_stairs", stairs_spline);
        sspec.texture_size = 64;
        let stairs = build_spline_stairs(&sspec, Some(&terrain));
        assert_valid_manifold_mesh(&stairs.mesh, "granite_stairs");
        assert_valid_glb(&stairs.asset, "granite_stairs");
        assert!(
            stairs.mesh.triangle_materials.contains(&0)
                && stairs.mesh.triangle_materials.contains(&1),
            "stairs must separate chipped granite slabs (slot 0) and earthy mossy risers (slot 1)"
        );
    }
}
