//! Baked static scene lightmaps (indirect diffuse irradiance, directional bounce,
//! and static contact ambient occlusion) plus dynamic character probe extraction.
//!
//! Provides a GPU-free CPU raytracing baker with a lightweight unified BVH over
//! static scene geometry (`Cube`, `Plane`, `Cylinder`, `Sphere`, `Made` forms, and
//! optional translucent tree canopies), edge-aware bilateral spatial denoising,
//! deterministic FNV-1a fingerprinting, CPU sampling matching `lightmap.wgsl`,
//! automatic L0 + L1 [`LightProbe`] grid extraction for dynamic `Skin` characters,
//! and (under `#[cfg(feature = "viewport")]`) GPU uniform/texture residency via
//! [`LightmapGpu`].

use std::f32::consts::{PI, TAU};

use glam::{Mat3, Mat4, Vec3};
use rndr_core::Color;
#[cfg(feature = "viewport")]
use rndr_render::wgpu;
use serde::{Deserialize, Serialize};

use crate::probes::{LightProbe, MAX_LOCAL_PROBES};
use crate::scene::{LocalLightKind, Scene3d, Shape};

/// Total `f32` count of `SceneLightmapUniform` in `lightmap.wgsl` (3 × `vec4<f32>` = 48 bytes):
/// - `0..4`:  `bounds_min_active` (`[bounds_min.x, bounds_min.y, bounds_min.z, active_flag]`)
/// - `4..8`:  `inv_size_intensity` (`[inv_x, inv_y, inv_z, intensity]`)
/// - `8..12`: `params` (`[ao_strength, bounce_strength, hdr_scale, height_falloff]`)
pub const LIGHTMAP_UNIFORM_FLOATS: usize = 12;

/// Normalized XZ border fade margin matching `LM_EDGE_MARGIN` in `lightmap.wgsl`.
const LM_EDGE_MARGIN: f32 = 0.04;

/// Default vertical falloff rate for points outside `[bounds_min.y, bounds_max.y]`.
const DEFAULT_HEIGHT_FALLOFF: f32 = 1.5;

/// Golden angle in radians (`TAU * (1 - 1 / phi)`) for low-discrepancy Fibonacci hemisphere sampling.
const GOLDEN_ANGLE: f32 = 2.399_963_2;

/// Emissive intensity multiplier matching `const GLOW: f32 = 3.2` in `viewport.wgsl`.
const EMISSIVE_GLOW_SCALE: f32 = 3.2;

/// Maximum number of primitives stored inside a single BVH leaf node.
const BVH_LEAF_MAX: usize = 4;

/// Configuration for baking a static [`SceneLightmap`] via [`bake_scene_lightmap`]
/// or [`bake_scene_lightmap_with_canopies`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LightmapConfig {
    /// Grid resolution per XZ axis (clamped to `8..=256`).
    pub resolution: u32,
    /// Cosine-weighted hemisphere rays cast per texel (clamped to `4..=256`).
    pub samples_per_texel: u32,
    /// World-space contact ambient occlusion reach around walls, arches, boulders, and canopies.
    pub ao_radius: f32,
    /// Strength of baked static ambient occlusion applied at render time (`0.0..=1.0`).
    pub ao_strength: f32,
    /// Strength of baked indirect bounce irradiance applied at render time (`>= 0.0`).
    pub bounce_strength: f32,
    /// Overall lightmap brightness multiplier (`>= 0.0`).
    pub intensity: f32,
    /// Multiplier for 1-bounce directional sun color bleeding from sunlit surfaces.
    pub sun_bounce_intensity: f32,
    /// Multiplier for sky dome irradiance accumulated on unoccluded hemisphere rays.
    pub sky_intensity: f32,
    /// Multiplier for indirect bounce from [`Scene3d::lights`] at ray hit points.
    pub local_light_bounce: f32,
    /// Number of edge-aware bilateral 3×3 spatial denoise passes applied after baking.
    pub denoise_passes: u32,
    /// Peak linear irradiance representable in the sqrt-encoded RGBA8 map (`> 0.0`).
    pub hdr_scale: f32,
    /// Extra world-space margin added around static scene bounds on X and Z.
    pub padding: f32,
    /// Deterministic seed controlling per-texel hemisphere rotation jitter.
    pub seed: u32,
}

impl Default for LightmapConfig {
    fn default() -> Self {
        Self {
            resolution: 64,
            samples_per_texel: 32,
            ao_radius: 5.0, // design-lint: 3D world-space raytraced contact-AO reach in meters.
            ao_strength: 0.85,
            bounce_strength: 0.85,
            intensity: 1.0,
            sun_bounce_intensity: 1.35,
            sky_intensity: 0.55,
            local_light_bounce: 0.85,
            denoise_passes: 2,
            hdr_scale: 4.0,
            padding: 1.5, // design-lint: 3D world-space lightmap volume margin in meters.
            seed: 2026,
        }
    }
}

/// Decoded lightmap sample evaluated at a world-space surface point and normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightmapSample {
    /// Linear RGB baked indirect diffuse irradiance (modulated by dominant direction lobe).
    pub irradiance: Vec3,
    /// Baked static ambient occlusion factor in `[0.0, 1.0]` (`1.0` = unoccluded).
    pub ao: f32,
    /// Unit dominant incoming bounce direction in world space.
    pub dominant_dir: Vec3,
    /// Directional concentration strength in `[0.0, 1.0]`.
    pub directionality: f32,
}

impl Default for LightmapSample {
    fn default() -> Self {
        Self {
            irradiance: Vec3::ZERO,
            ao: 1.0,
            dominant_dir: Vec3::Y,
            directionality: 0.0,
        }
    }
}

/// Diagnostic telemetry returned alongside a baked [`SceneLightmap`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LightmapBakeStats {
    /// Baked lightmap width in texels (along world X).
    pub width: u32,
    /// Baked lightmap height in texels (along world Z).
    pub height: u32,
    /// Total number of texels baked (`width * height`).
    pub texels_baked: u32,
    /// Total rays traced during baking (primary hemisphere rays + bounce shadow rays).
    pub rays_cast: u64,
    /// Number of oriented box occluders (`Cube`, `Plane`, `Cylinder`) extracted.
    pub occluder_boxes: u32,
    /// Number of analytic sphere/ellipsoid occluders (`Sphere`) extracted.
    pub occluder_spheres: u32,
    /// Number of triangle occluders (`Made` forms) extracted.
    pub occluder_triangles: u32,
    /// Number of translucent canopy occluders supplied.
    pub occluder_canopies: u32,
    /// Mean baked static AO across all texels (`[0.0, 1.0]`).
    pub mean_ao: f32,
    /// Minimum baked static AO across all texels (`[0.0, 1.0]`).
    pub min_ao: f32,
    /// Mean Rec. 709 luminance of baked indirect bounce irradiance across all texels.
    pub mean_bounce_luma: f32,
    /// Maximum Rec. 709 luminance of baked indirect bounce irradiance across all texels.
    pub max_bounce_luma: f32,
}

/// Baked world-space 2D static lightmap storing sqrt-HDR indirect diffuse irradiance,
/// static contact ambient occlusion, and dominant incoming bounce direction.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneLightmap {
    /// Lightmap texel width (world X axis).
    pub width: u32,
    /// Lightmap texel height (world Z axis).
    pub height: u32,
    /// World-space minimum corner of the baked volume.
    pub bounds_min: Vec3,
    /// World-space maximum corner of the baked volume.
    pub bounds_max: Vec3,
    /// Overall indirect irradiance multiplier (`>= 0.0`).
    pub intensity: f32,
    /// Baked static AO blend strength (`0.0..=1.0`).
    pub ao_strength: f32,
    /// Baked indirect bounce irradiance multiplier (`>= 0.0`).
    pub bounce_strength: f32,
    /// Peak linear irradiance representable by the sqrt-encoded RGB channels (`> 0.0`).
    pub hdr_scale: f32,
    /// Packed RGBA8 texels (`width * height * 4` bytes):
    /// RGB = `sqrt(clamp(irradiance / hdr_scale, 0, 1)) * 255`, A = `ao * 255`.
    pub irradiance_ao_rgba8: Vec<u8>,
    /// Packed RGBA8 texels (`width * height * 4` bytes):
    /// RGB = `(dominant_dir * 0.5 + 0.5) * 255`, A = `directionality * 255`.
    pub direction_rgba8: Vec<u8>,
}

impl SceneLightmap {
    /// Returns `true` when this lightmap has valid dimensions, finite positive XZ bounds,
    /// complete RGBA8 buffers, and non-zero AO or irradiance contribution.
    pub fn is_active(&self) -> bool {
        let Some(expected) = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|n| n.checked_mul(4))
        else {
            return false;
        };
        self.width >= 1
            && self.height >= 1
            && self.irradiance_ao_rgba8.len() == expected
            && self.direction_rgba8.len() == expected
            && self.bounds_min.is_finite()
            && self.bounds_max.is_finite()
            && self.bounds_max.x > self.bounds_min.x
            && self.bounds_max.z > self.bounds_min.z
            && self.intensity.is_finite()
            && self.intensity >= 0.0
            && self.ao_strength.is_finite()
            && self.ao_strength >= 0.0
            && self.bounce_strength.is_finite()
            && self.bounce_strength >= 0.0
            && self.hdr_scale.is_finite()
            && self.hdr_scale > 0.0
            && (self.intensity > 0.0 || self.ao_strength > 0.0)
    }

    /// Computes a fast deterministic 64-bit FNV-1a fingerprint over dimensions, bounds,
    /// shading parameters, and texel bytes so GPU uploads happen only on change.
    pub fn fingerprint(&self) -> u64 {
        let mut h = Fnv64::new();
        h.u32(self.width);
        h.u32(self.height);
        h.vec3(self.bounds_min);
        h.vec3(self.bounds_max);
        h.f32(self.intensity);
        h.f32(self.ao_strength);
        h.f32(self.bounce_strength);
        h.f32(self.hdr_scale);
        h.bytes(&self.irradiance_ao_rgba8);
        h.bytes(&self.direction_rgba8);
        h.finish()
    }

    /// Evaluates the baked lightmap at world position `world` and surface `normal` using
    /// bilinear texture filtering, sqrt-HDR decoding, dominant-direction lobe modulation,
    /// and smooth border fade.
    ///
    /// Matches `eval_scene_lightmap` in `lightmap.wgsl` identically.
    pub fn sample_cpu(&self, world: Vec3, normal: Vec3) -> LightmapSample {
        if !self.is_active() || !world.is_finite() {
            return LightmapSample::default();
        }
        let size = (self.bounds_max - self.bounds_min).max(Vec3::splat(1e-4));
        let uvw = (world - self.bounds_min) / size;
        let xz_weight = lm_edge_fade(uvw.x) * lm_edge_fade(uvw.z);
        let y_outside = (-uvw.y).max(uvw.y - 1.0).max(0.0);
        let y_weight = (-y_outside * DEFAULT_HEIGHT_FALLOFF).exp();
        let edge_weight = xz_weight * y_weight;
        if edge_weight <= 1e-4 {
            return LightmapSample::default();
        }

        let u = uvw.x.clamp(0.0, 1.0);
        let v = uvw.z.clamp(0.0, 1.0);
        let irrad_ao =
            sample_rgba8_bilinear(&self.irradiance_ao_rgba8, self.width, self.height, u, v);
        let dir_sample =
            sample_rgba8_bilinear(&self.direction_rgba8, self.width, self.height, u, v);

        let hdr_scale = self.hdr_scale.max(1e-4);
        let irrad_raw = Vec3::new(
            irrad_ao[0] * irrad_ao[0] * hdr_scale,
            irrad_ao[1] * irrad_ao[1] * hdr_scale,
            irrad_ao[2] * irrad_ao[2] * hdr_scale,
        );
        let sampled_ao = irrad_ao[3].clamp(0.0, 1.0);

        let raw_dir = Vec3::new(
            dir_sample[0] * 2.0 - 1.0,
            dir_sample[1] * 2.0 - 1.0,
            dir_sample[2] * 2.0 - 1.0,
        );
        let dom_dir = if raw_dir.length() > 1e-4 {
            raw_dir.normalize()
        } else {
            Vec3::Y
        };
        let dir_strength = dir_sample[3].clamp(0.0, 1.0);

        let n_unit = if normal.is_finite() && normal.length() > 1e-5 {
            normal.normalize()
        } else {
            Vec3::Y
        };
        let n_dot_d = n_unit.dot(dom_dir).max(0.0);
        let dir_lobe = 1.0 + (0.55 + 0.75 * n_dot_d - 1.0) * dir_strength;

        let bounce_strength = self.bounce_strength.max(0.0);
        let intensity = self.intensity.max(0.0);
        let ao_strength = self.ao_strength.clamp(0.0, 1.0);

        let irradiance = irrad_raw * dir_lobe * (bounce_strength * intensity * edge_weight);
        let roof_y = smoothstep_scalar(0.35, 0.72, uvw.y);
        let roof_n = smoothstep_scalar(0.35, 0.85, n_unit.y);
        let eff_ao = sampled_ao + (1.0 - sampled_ao) * (roof_y * roof_n);
        let ao = 1.0 + (eff_ao - 1.0) * (ao_strength * edge_weight);

        LightmapSample {
            irradiance,
            ao,
            dominant_dir: dom_dir,
            directionality: dir_strength * edge_weight,
        }
    }

    /// Samples raw decoded `(irradiance_linear, ao, dominant_dir, directionality)` at `(x, z)`
    /// without directional normal modulation or border fade (used for probe extraction).
    fn sample_raw_xz(&self, x: f32, z: f32) -> (Vec3, f32, Vec3, f32) {
        let span_x = (self.bounds_max.x - self.bounds_min.x).max(1e-4);
        let span_z = (self.bounds_max.z - self.bounds_min.z).max(1e-4);
        let u = ((x - self.bounds_min.x) / span_x).clamp(0.0, 1.0);
        let v = ((z - self.bounds_min.z) / span_z).clamp(0.0, 1.0);
        let irrad_ao =
            sample_rgba8_bilinear(&self.irradiance_ao_rgba8, self.width, self.height, u, v);
        let dir_sample =
            sample_rgba8_bilinear(&self.direction_rgba8, self.width, self.height, u, v);

        let hdr_scale = self.hdr_scale.max(1e-4);
        let irrad = Vec3::new(
            irrad_ao[0] * irrad_ao[0] * hdr_scale,
            irrad_ao[1] * irrad_ao[1] * hdr_scale,
            irrad_ao[2] * irrad_ao[2] * hdr_scale,
        ) * (self.bounce_strength.max(0.0) * self.intensity.max(0.0));
        let sampled_ao = irrad_ao[3].clamp(0.0, 1.0);
        let ao = 1.0 + (sampled_ao - 1.0) * self.ao_strength.clamp(0.0, 1.0);

        let raw_dir = Vec3::new(
            dir_sample[0] * 2.0 - 1.0,
            dir_sample[1] * 2.0 - 1.0,
            dir_sample[2] * 2.0 - 1.0,
        );
        let dom_dir = if raw_dir.length() > 1e-4 {
            raw_dir.normalize()
        } else {
            Vec3::Y
        };
        let directionality = dir_sample[3].clamp(0.0, 1.0);
        (irrad, ao, dom_dir, directionality)
    }

    /// Packs this lightmap's bounds and shading parameters into a 12-float buffer matching
    /// `SceneLightmapUniform` in `lightmap.wgsl`.
    pub fn pack_uniform(&self) -> [f32; LIGHTMAP_UNIFORM_FLOATS] {
        if !self.is_active() {
            return Self::disabled_uniform();
        }
        let size = (self.bounds_max - self.bounds_min).max(Vec3::splat(1e-4));
        let inv = Vec3::ONE / size;
        [
            self.bounds_min.x,
            self.bounds_min.y,
            self.bounds_min.z,
            1.0,
            inv.x,
            inv.y,
            inv.z,
            self.intensity.max(0.0),
            self.ao_strength.clamp(0.0, 1.0),
            self.bounce_strength.max(0.0),
            self.hdr_scale.max(1e-4),
            DEFAULT_HEIGHT_FALLOFF,
        ]
    }

    /// Returns the disabled `SceneLightmapUniform` payload (`bounds_min_active.w == 0.0`)
    /// so `eval_scene_lightmap` triggers its zero-fetch RNDR Fold fast-path.
    pub fn disabled_uniform() -> [f32; LIGHTMAP_UNIFORM_FLOATS] {
        [0.0; LIGHTMAP_UNIFORM_FLOATS]
    }
}

/// Bakes a static [`SceneLightmap`] (indirect diffuse irradiance, directional bounce,
/// and contact AO) for all opaque static geometry in `scene`.
pub fn bake_scene_lightmap(
    scene: &Scene3d,
    config: &LightmapConfig,
) -> (SceneLightmap, LightmapBakeStats) {
    bake_scene_lightmap_with_canopies(scene, &[], config)
}

/// Bakes a static [`SceneLightmap`] for `scene` while also including translucent-dappled
/// spherical tree canopy occluders `(center, radius, linear_foliage_rgb)` so dense tree
/// crowns bake soft contact occlusion and sunlit green bounce onto the forest floor.
pub fn bake_scene_lightmap_with_canopies(
    scene: &Scene3d,
    canopies: &[(Vec3, f32, [f32; 3])],
    config: &LightmapConfig,
) -> (SceneLightmap, LightmapBakeStats) {
    let res = config.resolution.clamp(8, 256);
    let samples = config.samples_per_texel.clamp(4, 256);
    let ao_radius = sanitize_pos(config.ao_radius, 5.0).max(0.1);
    let ao_strength = sanitize_unit(config.ao_strength, 0.85);
    let bounce_strength = sanitize_nonneg(config.bounce_strength, 0.85);
    let intensity = sanitize_nonneg(config.intensity, 1.0);
    let sun_bounce_intensity = sanitize_nonneg(config.sun_bounce_intensity, 1.35);
    let sky_intensity = sanitize_nonneg(config.sky_intensity, 0.55);
    let local_light_bounce = sanitize_nonneg(config.local_light_bounce, 0.85);
    let hdr_scale = sanitize_pos(config.hdr_scale, 4.0).max(0.05);
    let padding = sanitize_nonneg(config.padding, 1.5);
    let denoise_passes = config.denoise_passes.min(8);

    // 1. Extract static occluders and build unified BVH.
    let mut primitives = Vec::new();
    let mut stats = LightmapBakeStats {
        width: res,
        height: res,
        texels_baked: res * res,
        ..LightmapBakeStats::default()
    };

    for cube in &scene.cubes {
        if matches!(cube.shape, Shape::Bone) {
            continue;
        }
        if !cube.look.opacity.is_finite() || cube.look.opacity < 0.5 {
            continue;
        }
        if !cube.position.is_finite()
            || !cube.rotation.is_finite()
            || !cube.scale.is_finite()
            || cube.scale.min_element() <= 1e-5
        {
            continue;
        }

        let model = cube.model();
        let inv_model = model.inverse();
        if !inv_model.is_finite() {
            continue;
        }
        let normal_mat = Mat3::from_mat4(inv_model.transpose());
        let albedo = color_to_linear(cube.color);
        let glow = if cube.look.glow.is_finite() {
            cube.look.glow.max(0.0)
        } else {
            0.0
        };
        let emissive = if glow > 0.01 {
            albedo * (glow * EMISSIVE_GLOW_SCALE)
        } else {
            Vec3::ZERO
        };

        match &cube.shape {
            Shape::Bone => {}
            Shape::Cube | Shape::Cylinder => {
                let half = Vec3::splat(0.5);
                let (bmin, bmax) = obb_world_aabb(model, half);
                primitives.push(Primitive {
                    bounds_min: bmin,
                    bounds_max: bmax,
                    centroid: (bmin + bmax) * 0.5,
                    albedo,
                    emissive,
                    kind: PrimKind::Box {
                        inv_model,
                        normal_mat,
                        half,
                    },
                });
                stats.occluder_boxes += 1;
            }
            Shape::Plane => {
                let half = Vec3::new(0.5, 0.005, 0.5);
                let (bmin, bmax) = obb_world_aabb(model, half);
                primitives.push(Primitive {
                    bounds_min: bmin,
                    bounds_max: bmax,
                    centroid: (bmin + bmax) * 0.5,
                    albedo,
                    emissive,
                    kind: PrimKind::Box {
                        inv_model,
                        normal_mat,
                        half,
                    },
                });
                stats.occluder_boxes += 1;
            }
            Shape::Sphere => {
                let half = Vec3::splat(0.5);
                let (bmin, bmax) = obb_world_aabb(model, half);
                primitives.push(Primitive {
                    bounds_min: bmin,
                    bounds_max: bmax,
                    centroid: (bmin + bmax) * 0.5,
                    albedo,
                    emissive,
                    kind: PrimKind::Sphere {
                        inv_model,
                        normal_mat,
                    },
                });
                stats.occluder_spheres += 1;
            }
            Shape::Made(form) => {
                for [a, b, c] in form.mesh().triangles() {
                    let v0 = model.transform_point3(a);
                    let v1 = model.transform_point3(b);
                    let v2 = model.transform_point3(c);
                    let e1 = v1 - v0;
                    let e2 = v2 - v0;
                    let normal = e1.cross(e2).normalize_or_zero();
                    if normal.length_squared() < 0.5 {
                        continue;
                    }
                    let eps = Vec3::splat(1e-4);
                    let bmin = v0.min(v1).min(v2) - eps;
                    let bmax = v0.max(v1).max(v2) + eps;
                    primitives.push(Primitive {
                        bounds_min: bmin,
                        bounds_max: bmax,
                        centroid: (v0 + v1 + v2) * (1.0 / 3.0),
                        albedo,
                        emissive,
                        kind: PrimKind::Triangle { v0, e1, e2, normal },
                    });
                    stats.occluder_triangles += 1;
                }
            }
        }
    }

    for &(center, radius, linear_rgb) in canopies {
        if !center.is_finite() || !radius.is_finite() || radius <= 1e-4 {
            continue;
        }
        let albedo = Vec3::new(
            sanitize_nonneg(linear_rgb[0], 0.0),
            sanitize_nonneg(linear_rgb[1], 0.0),
            sanitize_nonneg(linear_rgb[2], 0.0),
        );
        let r_vec = Vec3::splat(radius);
        primitives.push(Primitive {
            bounds_min: center - r_vec,
            bounds_max: center + r_vec,
            centroid: center,
            albedo,
            emissive: Vec3::ZERO,
            kind: PrimKind::Canopy {
                center,
                radius,
                inv_2r: 0.5 / radius,
            },
        });
        stats.occluder_canopies += 1;
    }

    // 2. Compute world XZ and Y bounds from terrain + static occluders (+ padding).
    let (bounds_min, bounds_max) = compute_scene_bounds(scene, &primitives, padding);
    let bvh = Bvh::build(primitives);

    // 3. Pre-extract sun, sky dome, and local lights for inner-loop evaluation.
    let sun_dir = scene
        .light
        .toward
        .try_normalize()
        .unwrap_or_else(|| Vec3::new(-0.6, 0.9, 0.6).normalize());
    let sun_intensity = sanitize_nonneg(scene.light.intensity, 0.8);
    let sun_color = color_to_linear(scene.light.color) * sun_intensity;

    let sky_model = SkyModel::from_scene(scene, sky_intensity);
    let local_lights = extract_baked_lights(scene, local_light_bounce);

    // 4. Trace cosine-weighted hemisphere rays for every texel on the XZ grid.
    let texel_count = (res as usize) * (res as usize);
    let mut texels = vec![BakedTexel::default(); texel_count];
    let span_x = bounds_max.x - bounds_min.x;
    let span_z = bounds_max.z - bounds_min.z;
    let inv_res = 1.0 / res as f32;
    let inv_samples = 1.0 / samples as f32;
    let mut rays_cast: u64 = 0;

    for iz in 0..res as usize {
        let vz = (iz as f32 + 0.5) * inv_res;
        let wz = bounds_min.z + vz * span_z;
        let row = iz * res as usize;
        for ix in 0..res as usize {
            let ux = (ix as f32 + 0.5) * inv_res;
            let wx = bounds_min.x + ux * span_x;

            let (surface_y, surface_normal) = match &scene.terrain {
                Some(terrain) => (terrain.height_at(wx, wz), terrain.normal_at(wx, wz)),
                None => (0.0, Vec3::Y),
            };
            let world_pos = Vec3::new(wx, surface_y, wz);
            let ray_origin = world_pos + surface_normal * 0.05;
            let (tangent, bitangent) = orthonormal_basis(surface_normal);

            // Deterministic per-texel hash rotation to break banding into high-frequency noise.
            let h = hash_u32(ix as u32, iz as u32, config.seed);
            let phi_offset = ((h & 0xFFFF) as f32) * (TAU / 65_536.0);
            let u_jitter = (((h >> 16) & 0xFFFF) as f32) * (1.0 / 65_536.0);

            let mut irrad_sum = Vec3::ZERO;
            let mut occ_sum = 0.0_f32;
            let mut dir_sum = Vec3::ZERO;
            let mut luma_sum = 0.0_f32;

            for s in 0..samples {
                let u =
                    ((s as f32 + 0.5 + (u_jitter - 0.5) * 0.5) * inv_samples).clamp(0.001, 0.999);
                let sin_theta = u.sqrt();
                let cos_theta = (1.0 - u).max(0.0).sqrt();
                let phi = phi_offset + (s as f32) * GOLDEN_ANGLE;
                let (sin_phi, cos_phi) = phi.sin_cos();

                let ray_dir = (tangent * (sin_theta * cos_phi)
                    + surface_normal * cos_theta
                    + bitangent * (sin_theta * sin_phi))
                    .normalize_or(surface_normal);

                rays_cast += 1;
                let sample_radiance = if let Some(hit) =
                    bvh.trace_closest(ray_origin, ray_dir, 200.0)
                {
                    let dist_weight = (1.0 - (hit.t / ao_radius).clamp(0.0, 1.0)).powf(1.3);
                    if let Some((center, radius, chord_frac)) = hit.canopy {
                        // Translucent-dappled foliage canopy: soft contact occlusion +
                        // filtered sky bleed + sunlit green subsurface bounce.
                        let opacity = (0.35 + 0.55 * chord_frac).clamp(0.35, 0.90);
                        occ_sum += opacity * dist_weight;

                        let sky_bleed = sky_model.eval(ray_dir) * (1.0 - opacity);
                        let crown_probe = center + sun_dir * (radius + 0.05);
                        rays_cast += 1;
                        let crown_sun_vis = bvh.shadow_transmittance(crown_probe, sun_dir, 200.0);
                        let out_n = (hit.point - center).normalize_or(Vec3::Y);
                        let transmission = 0.45 + 0.55 * out_n.dot(sun_dir).max(0.0);
                        let sun_foliage = hit.albedo
                            * sun_color
                            * (crown_sun_vis * transmission * sun_bounce_intensity);
                        let sky_foliage = hit.albedo * (sky_model.average * 0.35);
                        let local_foliage =
                            eval_baked_lights(&local_lights, hit.point, hit.normal, hit.albedo);
                        sky_bleed + (sun_foliage + sky_foliage + local_foliage) * opacity
                    } else {
                        // Opaque static geometry hit: contact AO + 1-bounce sun color bleed
                        // + local light bounce + emissive glow.
                        occ_sum += dist_weight;

                        let mut bounce = hit.emissive + hit.albedo * (sky_model.average * 0.12);
                        let ndl = hit.normal.dot(sun_dir).max(0.0);
                        if ndl > 1e-4 && sun_color.max_element() > 1e-5 {
                            rays_cast += 1;
                            let shadow_origin = hit.point + hit.normal * 0.04;
                            let sun_vis = bvh.shadow_transmittance(shadow_origin, sun_dir, 200.0);
                            if sun_vis > 0.0 {
                                bounce +=
                                    hit.albedo * sun_color * (ndl * sun_vis * sun_bounce_intensity);
                            }
                        }
                        if !local_lights.is_empty() {
                            bounce +=
                                eval_baked_lights(&local_lights, hit.point, hit.normal, hit.albedo);
                        }
                        bounce
                    }
                } else {
                    // Unoccluded sky ray.
                    sky_model.eval(ray_dir)
                };

                irrad_sum += sample_radiance;
                let w = luma_rec709(sample_radiance);
                if w > 1e-6 {
                    dir_sum += ray_dir * w;
                    luma_sum += w;
                }
            }

            let irrad = (irrad_sum * inv_samples).max(Vec3::ZERO);
            let ao = (1.0 - occ_sum * inv_samples).clamp(0.0, 1.0);
            let (dominant_dir, directionality) = if luma_sum > 1e-6 {
                let mean_dir = dir_sum / luma_sum;
                let len = mean_dir.length();
                if len > 1e-4 {
                    (mean_dir / len, len.clamp(0.0, 1.0))
                } else {
                    (surface_normal, 0.0)
                }
            } else {
                (surface_normal, 0.0)
            };

            texels[row + ix] = BakedTexel {
                irradiance: irrad,
                ao,
                dominant_dir,
                directionality,
                height: surface_y,
                normal: surface_normal,
            };
        }
    }

    // 5. Edge-aware bilateral 3x3 spatial denoising.
    if denoise_passes > 0 {
        bilateral_denoise(&mut texels, res as usize, denoise_passes);
    }

    // 6. Encode into sqrt-HDR RGBA8 + direction RGBA8 and compute telemetry stats.
    let mut irradiance_ao_rgba8 = vec![0_u8; texel_count * 4];
    let mut direction_rgba8 = vec![0_u8; texel_count * 4];

    let mut ao_accum = 0.0_f64;
    let mut min_ao = 1.0_f32;
    let mut luma_accum = 0.0_f64;
    let mut max_luma = 0.0_f32;
    let inv_hdr = 1.0 / hdr_scale;

    let (irrad_pixels, _) = irradiance_ao_rgba8.as_chunks_mut::<4>();
    let (dir_pixels, _) = direction_rgba8.as_chunks_mut::<4>();

    for ((texel, irrad_px), dir_px) in texels
        .iter()
        .zip(irrad_pixels.iter_mut())
        .zip(dir_pixels.iter_mut())
    {
        let ao = texel.ao.clamp(0.0, 1.0);
        let irrad = texel.irradiance.max(Vec3::ZERO);
        let luma = luma_rec709(irrad);

        ao_accum += f64::from(ao);
        min_ao = min_ao.min(ao);
        luma_accum += f64::from(luma);
        max_luma = max_luma.max(luma);

        *irrad_px = [
            encode_u8((irrad.x * inv_hdr).clamp(0.0, 1.0).sqrt()),
            encode_u8((irrad.y * inv_hdr).clamp(0.0, 1.0).sqrt()),
            encode_u8((irrad.z * inv_hdr).clamp(0.0, 1.0).sqrt()),
            encode_u8(ao),
        ];

        let dir = texel.dominant_dir.normalize_or(Vec3::Y);
        *dir_px = [
            encode_u8(dir.x * 0.5 + 0.5),
            encode_u8(dir.y * 0.5 + 0.5),
            encode_u8(dir.z * 0.5 + 0.5),
            encode_u8(texel.directionality.clamp(0.0, 1.0)),
        ];
    }

    stats.rays_cast = rays_cast;
    stats.mean_ao = (ao_accum / texel_count as f64) as f32;
    stats.min_ao = min_ao;
    stats.mean_bounce_luma = (luma_accum / texel_count as f64) as f32;
    stats.max_bounce_luma = max_luma;

    let lightmap = SceneLightmap {
        width: res,
        height: res,
        bounds_min,
        bounds_max,
        intensity,
        ao_strength,
        bounce_strength,
        hdr_scale,
        irradiance_ao_rgba8,
        direction_rgba8,
    };

    (lightmap, stats)
}

/// Extracts a grid of up to [`MAX_LOCAL_PROBES`] (16) overlapping box [`LightProbe`]s
/// from a baked [`SceneLightmap`] at `surface_y + eye_height` so dynamic `Skin`
/// characters moving between sunlit plazas and shaded archways smoothly inherit matching
/// L0 + L1 indirect irradiance and directional bounce.
pub fn extract_character_probes(
    scene: &Scene3d,
    lightmap: &SceneLightmap,
    grid_xz: [u32; 2],
    eye_height: f32,
) -> Vec<LightProbe> {
    if !lightmap.is_active() || grid_xz[0] == 0 || grid_xz[1] == 0 {
        return Vec::new();
    }

    let mut nx = grid_xz[0].clamp(1, MAX_LOCAL_PROBES as u32);
    let mut nz = grid_xz[1].clamp(1, MAX_LOCAL_PROBES as u32);
    while (nx as usize) * (nz as usize) > MAX_LOCAL_PROBES {
        if nx >= nz {
            nx = nx.saturating_sub(1).max(1);
        } else {
            nz = nz.saturating_sub(1).max(1);
        }
    }

    let span_x = (lightmap.bounds_max.x - lightmap.bounds_min.x).max(0.1);
    let span_z = (lightmap.bounds_max.z - lightmap.bounds_min.z).max(0.1);
    let span_y = (lightmap.bounds_max.y - lightmap.bounds_min.y).max(2.0);
    let cell_x = span_x / nx as f32;
    let cell_z = span_z / nz as f32;
    let safe_eye = if eye_height.is_finite() {
        eye_height
    } else {
        1.4
    };

    // Overlapping box extents ensure smooth crossfades across cell boundaries.
    let half_x = (cell_x * 0.675).max(0.25);
    let half_z = (cell_z * 0.675).max(0.25);
    let half_y = (span_y * 0.5).max(safe_eye.abs() + 2.5).max(3.0);
    let half_extents = Vec3::new(half_x, half_y, half_z);
    let blend_distance = (cell_x.min(cell_z) * 0.35).clamp(0.05, half_extents.min_element());

    // Tight center-weighted 5-tap kernel preserves localized archway shadows while staying smooth.
    let tap_dx = cell_x * 0.08;
    let tap_dz = cell_z * 0.08;
    let taps: [(f32, f32, f32); 5] = [
        (0.0, 0.0, 0.60),
        (tap_dx, 0.0, 0.10),
        (-tap_dx, 0.0, 0.10),
        (0.0, tap_dz, 0.10),
        (0.0, -tap_dz, 0.10),
    ];

    let mut probes = Vec::with_capacity((nx * nz) as usize);
    for iz in 0..nz {
        let cz = lightmap.bounds_min.z + (iz as f32 + 0.5) * cell_z;
        for ix in 0..nx {
            let cx = lightmap.bounds_min.x + (ix as f32 + 0.5) * cell_x;
            let surface_y = scene
                .terrain
                .as_ref()
                .map_or(0.0, |terrain| terrain.height_at(cx, cz));
            let pos = Vec3::new(cx, surface_y + safe_eye, cz);

            let mut irrad_avg = Vec3::ZERO;
            let mut ao_avg = 0.0_f32;
            let mut dir_vec = Vec3::ZERO;
            for &(ox, oz, weight) in &taps {
                let (irrad, ao, dir, strength) = lightmap.sample_raw_xz(cx + ox, cz + oz);
                irrad_avg += irrad * weight;
                ao_avg += ao * weight;
                dir_vec += dir * (strength * weight);
            }

            let ao = ao_avg.clamp(0.0, 1.0);
            let directionality = dir_vec.length().clamp(0.0, 1.0);
            let dominant_dir = if directionality > 1e-4 {
                dir_vec / directionality
            } else {
                Vec3::Y
            };

            // L0 DC band modulated by baked AO; L1 directional band along dominant bounce.
            let c0 = (irrad_avg * ao).max(Vec3::ZERO);
            let l1_scale = directionality * 0.65;
            let c_x = c0 * (dominant_dir.x * l1_scale);
            let c_y = c0 * (dominant_dir.y * l1_scale);
            let c_z = c0 * (dominant_dir.z * l1_scale);

            let max_c = c0.max_element();
            let tint = if max_c > 1e-4 {
                Vec3::ONE.lerp(c0 / max_c, 0.45)
            } else {
                Vec3::ONE
            };

            probes.push(LightProbe {
                position: pos,
                half_extents,
                blend_distance,
                priority: -1,
                intensity: 1.0,
                sh_irradiance: [c0, c_x, c_y, c_z],
                specular_color: tint.to_array(),
                specular_intensity: 0.25 * ao,
                parallax_correct: false,
            });
        }
    }

    probes
}

// ---------------------------------------------------------------------------
// Internal geometry, BVH, lighting, denoising, and packing helpers
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct BakedTexel {
    irradiance: Vec3,
    ao: f32,
    dominant_dir: Vec3,
    directionality: f32,
    height: f32,
    normal: Vec3,
}

#[derive(Clone, Copy)]
enum PrimKind {
    Box {
        inv_model: Mat4,
        normal_mat: Mat3,
        half: Vec3,
    },
    Sphere {
        inv_model: Mat4,
        normal_mat: Mat3,
    },
    Triangle {
        v0: Vec3,
        e1: Vec3,
        e2: Vec3,
        normal: Vec3,
    },
    Canopy {
        center: Vec3,
        radius: f32,
        inv_2r: f32,
    },
}

#[derive(Clone, Copy)]
struct Primitive {
    bounds_min: Vec3,
    bounds_max: Vec3,
    centroid: Vec3,
    albedo: Vec3,
    emissive: Vec3,
    kind: PrimKind,
}

#[derive(Clone, Copy)]
struct RayHit {
    t: f32,
    point: Vec3,
    normal: Vec3,
    albedo: Vec3,
    emissive: Vec3,
    /// `Some((center, radius, chord_fraction))` when the hit primitive is a translucent canopy.
    canopy: Option<(Vec3, f32, f32)>,
}

#[derive(Clone, Copy)]
struct BvhNode {
    bounds_min: Vec3,
    bounds_max: Vec3,
    left_or_first: u32,
    right: u32,
    count: u32,
}

struct Bvh {
    nodes: Vec<BvhNode>,
    prims: Vec<Primitive>,
}

impl Bvh {
    fn build(mut prims: Vec<Primitive>) -> Self {
        if prims.is_empty() {
            return Self {
                nodes: Vec::new(),
                prims,
            };
        }
        let mut nodes = Vec::with_capacity(prims.len().min(4096) * 2);
        let len = prims.len();
        Self::build_node(&mut nodes, &mut prims, 0, len);
        Self { nodes, prims }
    }

    fn build_node(
        nodes: &mut Vec<BvhNode>,
        prims: &mut [Primitive],
        start: usize,
        end: usize,
    ) -> u32 {
        let mut bmin = Vec3::INFINITY;
        let mut bmax = Vec3::NEG_INFINITY;
        let mut cmin = Vec3::INFINITY;
        let mut cmax = Vec3::NEG_INFINITY;
        for prim in &prims[start..end] {
            bmin = bmin.min(prim.bounds_min);
            bmax = bmax.max(prim.bounds_max);
            cmin = cmin.min(prim.centroid);
            cmax = cmax.max(prim.centroid);
        }

        let node_idx = nodes.len() as u32;
        let count = end - start;
        let c_extent = cmax - cmin;
        if count <= BVH_LEAF_MAX || c_extent.max_element() <= 1e-6 {
            nodes.push(BvhNode {
                bounds_min: bmin,
                bounds_max: bmax,
                left_or_first: start as u32,
                right: 0,
                count: count as u32,
            });
            return node_idx;
        }

        let axis = if c_extent.x >= c_extent.y && c_extent.x >= c_extent.z {
            0
        } else if c_extent.y >= c_extent.z {
            1
        } else {
            2
        };

        let mid_rel = count / 2;
        prims[start..end].select_nth_unstable_by(mid_rel, |a, b| {
            a.centroid[axis].total_cmp(&b.centroid[axis])
        });
        let mid = start + mid_rel;

        // Reserve slot for this internal node before recursing.
        nodes.push(BvhNode {
            bounds_min: bmin,
            bounds_max: bmax,
            left_or_first: 0,
            right: 0,
            count: 0,
        });

        let left_idx = Self::build_node(nodes, prims, start, mid);
        let right_idx = Self::build_node(nodes, prims, mid, end);
        nodes[node_idx as usize].left_or_first = left_idx;
        nodes[node_idx as usize].right = right_idx;
        node_idx
    }

    fn trace_closest(&self, origin: Vec3, dir: Vec3, max_t: f32) -> Option<RayHit> {
        if self.nodes.is_empty() {
            return None;
        }
        let inv_dir = safe_inv_dir(dir);
        let mut best_t = max_t;
        let mut best_hit: Option<RayHit> = None;

        let mut stack = [0_u32; 64];
        let mut sp = 0_usize;
        if ray_aabb_hit(
            origin,
            inv_dir,
            self.nodes[0].bounds_min,
            self.nodes[0].bounds_max,
            best_t,
        )
        .is_some()
        {
            stack[0] = 0;
            sp = 1;
        }

        while sp > 0 {
            sp -= 1;
            let node = self.nodes[stack[sp] as usize];
            if node.count > 0 {
                let start = node.left_or_first as usize;
                let end = start + node.count as usize;
                for prim in &self.prims[start..end] {
                    if let Some(hit) = intersect_primitive(prim, origin, dir, best_t) {
                        if hit.t < best_t {
                            best_t = hit.t;
                            best_hit = Some(hit);
                        }
                    }
                }
            } else {
                let left = self.nodes[node.left_or_first as usize];
                let right = self.nodes[node.right as usize];
                let t_left =
                    ray_aabb_hit(origin, inv_dir, left.bounds_min, left.bounds_max, best_t);
                let t_right =
                    ray_aabb_hit(origin, inv_dir, right.bounds_min, right.bounds_max, best_t);

                match (t_left, t_right) {
                    (Some(tl), Some(tr)) => {
                        // Push farther child first so nearer child is popped and tested first.
                        let (first, second) = if tl <= tr {
                            (node.left_or_first, node.right)
                        } else {
                            (node.right, node.left_or_first)
                        };
                        if sp + 2 <= stack.len() {
                            stack[sp] = second;
                            stack[sp + 1] = first;
                            sp += 2;
                        }
                    }
                    (Some(_), None) => {
                        if sp < stack.len() {
                            stack[sp] = node.left_or_first;
                            sp += 1;
                        }
                    }
                    (None, Some(_)) => {
                        if sp < stack.len() {
                            stack[sp] = node.right;
                            sp += 1;
                        }
                    }
                    (None, None) => {}
                }
            }
        }

        best_hit
    }

    /// Computes `[0.0, 1.0]` direct sunlight transmittance along `(origin, dir)` up to `max_t`.
    /// Solid geometry returns `0.0` immediately; translucent canopies attenuate partially.
    fn shadow_transmittance(&self, origin: Vec3, dir: Vec3, max_t: f32) -> f32 {
        if self.nodes.is_empty() {
            return 1.0;
        }
        let inv_dir = safe_inv_dir(dir);
        let mut transmittance = 1.0_f32;
        let mut stack = [0_u32; 64];
        let mut sp = 0_usize;

        if ray_aabb_hit(
            origin,
            inv_dir,
            self.nodes[0].bounds_min,
            self.nodes[0].bounds_max,
            max_t,
        )
        .is_some()
        {
            stack[0] = 0;
            sp = 1;
        }

        while sp > 0 {
            sp -= 1;
            let node = self.nodes[stack[sp] as usize];
            if node.count > 0 {
                let start = node.left_or_first as usize;
                let end = start + node.count as usize;
                for prim in &self.prims[start..end] {
                    if let Some(hit) = intersect_primitive(prim, origin, dir, max_t) {
                        if hit.canopy.is_some() {
                            transmittance *= 0.32;
                            if transmittance < 0.05 {
                                return 0.0;
                            }
                        } else {
                            return 0.0;
                        }
                    }
                }
            } else {
                let left = self.nodes[node.left_or_first as usize];
                let right = self.nodes[node.right as usize];
                if ray_aabb_hit(origin, inv_dir, left.bounds_min, left.bounds_max, max_t).is_some()
                    && sp < stack.len()
                {
                    stack[sp] = node.left_or_first;
                    sp += 1;
                }
                if ray_aabb_hit(origin, inv_dir, right.bounds_min, right.bounds_max, max_t)
                    .is_some()
                    && sp < stack.len()
                {
                    stack[sp] = node.right;
                    sp += 1;
                }
            }
        }

        transmittance
    }
}

fn intersect_primitive(prim: &Primitive, origin: Vec3, dir: Vec3, max_t: f32) -> Option<RayHit> {
    const T_MIN: f32 = 1e-4;
    match prim.kind {
        PrimKind::Box {
            inv_model,
            normal_mat,
            half,
        } => {
            let lo = inv_model.transform_point3(origin);
            let ld = inv_model.transform_vector3(dir);
            let inv_ld = safe_inv_dir(ld);
            let t0 = (-half - lo) * inv_ld;
            let t1 = (half - lo) * inv_ld;
            let t_min = t0.min(t1);
            let t_max = t0.max(t1);
            let t_enter = t_min.max_element();
            let t_exit = t_max.min_element();

            if t_exit < t_enter.max(T_MIN) || t_enter >= max_t {
                return None;
            }
            if t_enter <= T_MIN {
                // Ray origin is inside the solid box (e.g. ground texel under a wall footprint).
                return Some(RayHit {
                    t: T_MIN,
                    point: origin + dir * T_MIN,
                    normal: -dir,
                    albedo: prim.albedo,
                    emissive: prim.emissive,
                    canopy: None,
                });
            }

            let p = lo + ld * t_enter;
            let norm_p = p.abs() / half;
            let local_n = if norm_p.x >= norm_p.y && norm_p.x >= norm_p.z {
                Vec3::new(p.x.signum(), 0.0, 0.0)
            } else if norm_p.y >= norm_p.z {
                Vec3::new(0.0, p.y.signum(), 0.0)
            } else {
                Vec3::new(0.0, 0.0, p.z.signum())
            };
            let mut world_n = normal_mat.mul_vec3(local_n).normalize_or(Vec3::Y);
            if world_n.dot(dir) > 0.0 {
                world_n = -world_n;
            }
            Some(RayHit {
                t: t_enter,
                point: origin + dir * t_enter,
                normal: world_n,
                albedo: prim.albedo,
                emissive: prim.emissive,
                canopy: None,
            })
        }
        PrimKind::Sphere {
            inv_model,
            normal_mat,
        } => {
            let lo = inv_model.transform_point3(origin);
            let ld = inv_model.transform_vector3(dir);
            let a = ld.length_squared();
            if a <= 1e-12 {
                return None;
            }
            let b = lo.dot(ld);
            let c = lo.length_squared() - 0.25;
            let disc = b * b - a * c;
            if disc < 0.0 {
                return None;
            }
            let sqrt_disc = disc.sqrt();
            let t_enter = (-b - sqrt_disc) / a;
            let t_exit = (-b + sqrt_disc) / a;
            if t_exit < T_MIN || t_enter >= max_t {
                return None;
            }
            if t_enter <= T_MIN {
                return Some(RayHit {
                    t: T_MIN,
                    point: origin + dir * T_MIN,
                    normal: -dir,
                    albedo: prim.albedo,
                    emissive: prim.emissive,
                    canopy: None,
                });
            }
            let local_hit = lo + ld * t_enter;
            let mut world_n = normal_mat.mul_vec3(local_hit).normalize_or(Vec3::Y);
            if world_n.dot(dir) > 0.0 {
                world_n = -world_n;
            }
            Some(RayHit {
                t: t_enter,
                point: origin + dir * t_enter,
                normal: world_n,
                albedo: prim.albedo,
                emissive: prim.emissive,
                canopy: None,
            })
        }
        PrimKind::Triangle { v0, e1, e2, normal } => {
            let h = dir.cross(e2);
            let det = e1.dot(h);
            if det.abs() <= 1e-8 {
                return None;
            }
            let inv_det = 1.0 / det;
            let s = origin - v0;
            let u = s.dot(h) * inv_det;
            if !(-1e-5..=1.0 + 1e-5).contains(&u) {
                return None;
            }
            let q = s.cross(e1);
            let v = dir.dot(q) * inv_det;
            if v < -1e-5 || u + v > 1.0 + 1e-5 {
                return None;
            }
            let t = e2.dot(q) * inv_det;
            if t <= T_MIN || t >= max_t {
                return None;
            }
            let hit_n = if normal.dot(dir) > 0.0 {
                -normal
            } else {
                normal
            };
            Some(RayHit {
                t,
                point: origin + dir * t,
                normal: hit_n,
                albedo: prim.albedo,
                emissive: prim.emissive,
                canopy: None,
            })
        }
        PrimKind::Canopy {
            center,
            radius,
            inv_2r,
        } => {
            let oc = origin - center;
            let b = oc.dot(dir);
            let c = oc.length_squared() - radius * radius;
            let disc = b * b - c;
            if disc < 0.0 {
                return None;
            }
            let sqrt_disc = disc.sqrt();
            let t_enter = -b - sqrt_disc;
            let t_exit = -b + sqrt_disc;
            if t_exit < T_MIN || t_enter >= max_t {
                return None;
            }
            let t_hit = t_enter.max(T_MIN);
            let chord_frac = ((t_exit - t_enter.max(0.0)) * inv_2r).clamp(0.15, 1.0);
            let point = origin + dir * t_hit;
            let mut hit_n = (point - center).normalize_or(Vec3::Y);
            if hit_n.dot(dir) > 0.0 {
                hit_n = -hit_n;
            }
            Some(RayHit {
                t: t_hit,
                point,
                normal: hit_n,
                albedo: prim.albedo,
                emissive: Vec3::ZERO,
                canopy: Some((center, radius, chord_frac)),
            })
        }
    }
}

fn safe_inv_dir(dir: Vec3) -> Vec3 {
    Vec3::new(
        if dir.x.abs() < 1e-12 {
            1e12_f32.copysign(dir.x)
        } else {
            1.0 / dir.x
        },
        if dir.y.abs() < 1e-12 {
            1e12_f32.copysign(dir.y)
        } else {
            1.0 / dir.y
        },
        if dir.z.abs() < 1e-12 {
            1e12_f32.copysign(dir.z)
        } else {
            1.0 / dir.z
        },
    )
}

fn ray_aabb_hit(origin: Vec3, inv_dir: Vec3, bmin: Vec3, bmax: Vec3, max_t: f32) -> Option<f32> {
    let t0 = (bmin - origin) * inv_dir;
    let t1 = (bmax - origin) * inv_dir;
    let t_min = t0.min(t1).max_element();
    let t_max = t0.max(t1).min_element();
    if t_max >= t_min.max(0.0) && t_min < max_t {
        Some(t_min.max(0.0))
    } else {
        None
    }
}

fn obb_world_aabb(model: Mat4, half: Vec3) -> (Vec3, Vec3) {
    let center = model.w_axis.truncate();
    let extent = model.x_axis.truncate().abs() * half.x
        + model.y_axis.truncate().abs() * half.y
        + model.z_axis.truncate().abs() * half.z;
    (center - extent, center + extent)
}

fn compute_scene_bounds(scene: &Scene3d, prims: &[Primitive], padding: f32) -> (Vec3, Vec3) {
    let mut bmin = Vec3::INFINITY;
    let mut bmax = Vec3::NEG_INFINITY;

    if let Some(terrain) = &scene.terrain {
        let size = if terrain.size.is_finite() && terrain.size > 1e-3 {
            terrain.size
        } else {
            1.0
        };
        let half = size * 0.5;
        let (mut min_y, mut max_y) = (f32::INFINITY, f32::NEG_INFINITY);
        if let Some(heights) = terrain.heights.as_deref() {
            for &h in heights {
                if h.is_finite() {
                    min_y = min_y.min(h);
                    max_y = max_y.max(h);
                }
            }
        } else {
            let sample_n = 16_usize;
            let inv = 1.0 / (sample_n - 1) as f32;
            for iz in 0..sample_n {
                let z = -half + (iz as f32 * inv) * size;
                for ix in 0..sample_n {
                    let x = -half + (ix as f32 * inv) * size;
                    let h = terrain.height_at(x, z);
                    if h.is_finite() {
                        min_y = min_y.min(h);
                        max_y = max_y.max(h);
                    }
                }
            }
        }
        if !min_y.is_finite() || !max_y.is_finite() {
            min_y = 0.0;
            max_y = 0.0;
        }
        bmin = bmin.min(Vec3::new(-half, min_y, -half));
        bmax = bmax.max(Vec3::new(half, max_y, half));
    }

    for prim in prims {
        bmin = bmin.min(prim.bounds_min);
        bmax = bmax.max(prim.bounds_max);
    }

    if !bmin.is_finite() || !bmax.is_finite() {
        bmin = Vec3::new(-8.0, 0.0, -8.0);
        bmax = Vec3::new(8.0, 6.0, 8.0);
    } else if scene.terrain.is_none() {
        // Ensure the y = 0 ground plane stays comfortably inside vertical bounds.
        bmin.y = bmin.y.min(0.0);
        bmax.y = bmax.y.max(0.0);
    }

    let pad_xz = padding.max(0.25);
    let pad_y_lo = padding.max(0.5);
    let pad_y_hi = padding.max(2.0);
    let out_min = Vec3::new(bmin.x - pad_xz, bmin.y - pad_y_lo, bmin.z - pad_xz);
    let out_max = Vec3::new(bmax.x + pad_xz, bmax.y + pad_y_hi, bmax.z + pad_xz);
    (out_min, out_max)
}

struct SkyModel {
    top: Vec3,
    horizon: Vec3,
    average: Vec3,
}

impl SkyModel {
    fn from_scene(scene: &Scene3d, sky_intensity: f32) -> Self {
        if let Some(sky) = &scene.sky {
            let top = color_to_linear(sky.top) * sky_intensity;
            let horizon = color_to_linear(sky.horizon) * sky_intensity;
            let average = horizon.lerp(top, 0.5);
            Self {
                top,
                horizon,
                average,
            }
        } else {
            let amb = sanitize_nonneg(scene.light.ambient, 0.25).max(0.15);
            let neutral = Vec3::splat(amb * sky_intensity);
            Self {
                top: neutral,
                horizon: neutral,
                average: neutral,
            }
        }
    }

    fn eval(&self, dir: Vec3) -> Vec3 {
        let t = dir.y.clamp(0.0, 1.0).powf(0.6);
        self.horizon.lerp(self.top, t)
    }
}

enum BakedLightKind {
    Point,
    Spot {
        direction: Vec3,
        cos_inner: f32,
        cos_outer: f32,
    },
    Area {
        normal: Vec3,
    },
}

struct BakedLight {
    position: Vec3,
    radiance: Vec3,
    range: f32,
    range_sq: f32,
    kind: BakedLightKind,
}

fn extract_baked_lights(scene: &Scene3d, bounce_scale: f32) -> Vec<BakedLight> {
    if bounce_scale <= 0.0 || scene.lights.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(scene.lights.len());
    for light in &scene.lights {
        if !light.position.is_finite()
            || !light.intensity.is_finite()
            || light.intensity <= 0.0
            || !light.range.is_finite()
            || light.range <= 0.0
        {
            continue;
        }
        let radiance = color_to_linear(light.color) * (light.intensity * bounce_scale);
        if radiance.max_element() <= 1e-6 {
            continue;
        }
        let kind = match light.kind {
            LocalLightKind::Point => BakedLightKind::Point,
            LocalLightKind::Spot {
                direction,
                inner_cone,
                outer_cone,
            } => {
                if !direction.is_finite() || !inner_cone.is_finite() || !outer_cone.is_finite() {
                    continue;
                }
                let dir = direction.try_normalize().unwrap_or(Vec3::NEG_Y);
                let inner = inner_cone.clamp(0.0, PI);
                let outer = outer_cone.clamp(inner, PI);
                BakedLightKind::Spot {
                    direction: dir,
                    cos_inner: inner.cos(),
                    cos_outer: outer.cos(),
                }
            }
            LocalLightKind::Area { right, up, .. } => {
                let r = right.try_normalize().unwrap_or(Vec3::X);
                let u = (up - r * up.dot(r))
                    .try_normalize()
                    .unwrap_or_else(|| r.any_orthonormal_vector());
                BakedLightKind::Area {
                    normal: r.cross(u).normalize_or(Vec3::NEG_Y),
                }
            }
        };
        out.push(BakedLight {
            position: light.position,
            radiance,
            range: light.range,
            range_sq: light.range * light.range,
            kind,
        });
    }
    out
}

fn eval_baked_lights(lights: &[BakedLight], hit_pos: Vec3, hit_normal: Vec3, albedo: Vec3) -> Vec3 {
    let mut sum = Vec3::ZERO;
    for light in lights {
        let to_light = light.position - hit_pos;
        let dist_sq = to_light.length_squared();
        if dist_sq >= light.range_sq {
            continue;
        }
        let dist = dist_sq.sqrt();
        let l_dir = if dist > 1e-5 {
            to_light / dist
        } else {
            hit_normal
        };
        let ndl = hit_normal.dot(l_dir).max(0.0);
        if ndl <= 1e-5 {
            continue;
        }

        let ratio = dist / light.range;
        let ratio2 = ratio * ratio;
        let window = (1.0 - ratio2 * ratio2).clamp(0.0, 1.0);
        let mut atten = (window * window) / (dist_sq + 1.0);

        match light.kind {
            BakedLightKind::Point => {}
            BakedLightKind::Spot {
                direction,
                cos_inner,
                cos_outer,
            } => {
                let cos_theta = (-l_dir).dot(direction);
                let span = cos_inner - cos_outer;
                let cone = if span <= 1e-5 {
                    if cos_theta >= cos_outer {
                        1.0
                    } else {
                        0.0
                    }
                } else {
                    let t = ((cos_theta - cos_outer) / span).clamp(0.0, 1.0);
                    let s = t * t * (3.0 - 2.0 * t);
                    s * s
                };
                atten *= cone;
            }
            BakedLightKind::Area { normal } => {
                let emit_cos = (-l_dir).dot(normal).max(0.0);
                atten *= emit_cos;
            }
        }

        if atten > 1e-6 {
            sum += albedo * light.radiance * (atten * ndl);
        }
    }
    sum
}

fn bilateral_denoise(texels: &mut [BakedTexel], res: usize, passes: u32) {
    let mut scratch = texels.to_vec();
    for _ in 0..passes {
        for iz in 0..res {
            let z_lo = iz.saturating_sub(1);
            let z_hi = (iz + 1).min(res - 1);
            for ix in 0..res {
                let x_lo = ix.saturating_sub(1);
                let x_hi = (ix + 1).min(res - 1);
                let center = texels[iz * res + ix];

                let mut irrad_sum = Vec3::ZERO;
                let mut ao_sum = 0.0_f32;
                let mut dir_sum = Vec3::ZERO;
                let mut w_sum = 0.0_f32;

                for nz in z_lo..=z_hi {
                    let dz = nz.abs_diff(iz);
                    let row = nz * res;
                    for nx in x_lo..=x_hi {
                        let dx = nx.abs_diff(ix);
                        let spatial_w = match dx + dz {
                            0 => 4.0_f32,
                            1 => 2.0_f32,
                            _ => 1.0_f32,
                        };
                        let nb = texels[row + nx];
                        let dh = (nb.height - center.height).abs();
                        let w_h = (-dh * dh * 2.0).exp();
                        let w_n = center.normal.dot(nb.normal).max(0.0).powi(4);
                        let dao = (nb.ao - center.ao).abs();
                        let w_ao = (-dao * dao * 12.0).exp();
                        let w = spatial_w * w_h * w_n * w_ao;

                        irrad_sum += nb.irradiance * w;
                        ao_sum += nb.ao * w;
                        dir_sum += nb.dominant_dir * (nb.directionality * w);
                        w_sum += w;
                    }
                }

                if w_sum > 1e-6 {
                    let inv_w = 1.0 / w_sum;
                    let mean_dir = dir_sum * inv_w;
                    let dir_len = mean_dir.length();
                    let (dom_dir, dir_strength) = if dir_len > 1e-4 {
                        (mean_dir / dir_len, dir_len.clamp(0.0, 1.0))
                    } else {
                        (center.normal, 0.0)
                    };
                    scratch[iz * res + ix] = BakedTexel {
                        irradiance: irrad_sum * inv_w,
                        ao: (ao_sum * inv_w).clamp(0.0, 1.0),
                        dominant_dir: dom_dir,
                        directionality: dir_strength,
                        height: center.height,
                        normal: center.normal,
                    };
                } else {
                    scratch[iz * res + ix] = center;
                }
            }
        }
        texels.copy_from_slice(&scratch);
    }
}

fn lm_edge_fade(u: f32) -> f32 {
    let d = u.min(1.0 - u);
    if d <= 0.0 {
        return 0.0;
    }
    let t = (d / LM_EDGE_MARGIN).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn smoothstep_scalar(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Hardware-matching bilinear RGBA8 sampler with `ClampToEdge` addressing and texel centers
/// at `(i + 0.5) / N`.
fn sample_rgba8_bilinear(data: &[u8], width: u32, height: u32, u: f32, v: f32) -> [f32; 4] {
    let w = width as usize;
    let h = height as usize;
    let fx = u.clamp(0.0, 1.0) * w as f32 - 0.5;
    let fz = v.clamp(0.0, 1.0) * h as f32 - 0.5;

    let (x0, x1, tx) = bilinear_axis(fx, w);
    let (z0, z1, tz) = bilinear_axis(fz, h);

    let p00 = read_rgba8_norm(data, z0 * w + x0);
    let p10 = read_rgba8_norm(data, z0 * w + x1);
    let p01 = read_rgba8_norm(data, z1 * w + x0);
    let p11 = read_rgba8_norm(data, z1 * w + x1);

    let mut out = [0.0_f32; 4];
    for ch in 0..4 {
        let top = p00[ch] + (p10[ch] - p00[ch]) * tx;
        let bot = p01[ch] + (p11[ch] - p01[ch]) * tx;
        out[ch] = top + (bot - top) * tz;
    }
    out
}

fn bilinear_axis(f: f32, size: usize) -> (usize, usize, f32) {
    if size <= 1 || f <= 0.0 {
        return (0, 0, 0.0);
    }
    let max_idx = (size - 1) as f32;
    if f >= max_idx {
        return (size - 1, size - 1, 0.0);
    }
    let i0 = f.floor() as usize;
    let i1 = (i0 + 1).min(size - 1);
    (i0, i1, f - i0 as f32)
}

fn read_rgba8_norm(data: &[u8], texel_idx: usize) -> [f32; 4] {
    let base = texel_idx * 4;
    let inv = 1.0 / 255.0;
    [
        f32::from(data[base]) * inv,
        f32::from(data[base + 1]) * inv,
        f32::from(data[base + 2]) * inv,
        f32::from(data[base + 3]) * inv,
    ]
}

fn encode_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8
}

fn orthonormal_basis(n: Vec3) -> (Vec3, Vec3) {
    let up = if n.y.abs() < 0.999 { Vec3::Y } else { Vec3::X };
    let tangent = up.cross(n).normalize_or(Vec3::X);
    let bitangent = n.cross(tangent).normalize_or(Vec3::Z);
    (tangent, bitangent)
}

fn hash_u32(x: u32, z: u32, seed: u32) -> u32 {
    let mut h = x
        .wrapping_mul(374_761_393)
        .wrapping_add(z.wrapping_mul(668_265_263))
        .wrapping_add(seed.wrapping_mul(2_246_822_519));
    h = (h ^ (h >> 13)).wrapping_mul(3_266_489_917);
    h ^ (h >> 16)
}

fn srgb_to_linear_channel(c: f32) -> f32 {
    let c = if c.is_finite() {
        c.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn color_to_linear(color: Color) -> Vec3 {
    Vec3::new(
        srgb_to_linear_channel(color.r),
        srgb_to_linear_channel(color.g),
        srgb_to_linear_channel(color.b),
    )
}

fn luma_rec709(rgb: Vec3) -> f32 {
    rgb.x * 0.2126 + rgb.y * 0.7152 + rgb.z * 0.0722
}

fn sanitize_pos(v: f32, fallback: f32) -> f32 {
    if v.is_finite() && v > 0.0 {
        v
    } else {
        fallback
    }
}

fn sanitize_nonneg(v: f32, fallback: f32) -> f32 {
    if v.is_finite() && v >= 0.0 {
        v
    } else {
        fallback
    }
}

fn sanitize_unit(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        fallback
    }
}

struct Fnv64(u64);

impl Fnv64 {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn bytes(&mut self, data: &[u8]) {
        for &b in data {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn u32(&mut self, value: u32) {
        self.bytes(&value.to_le_bytes());
    }

    fn f32(&mut self, value: f32) {
        let bits = if value == 0.0 {
            0.0_f32.to_bits()
        } else {
            value.to_bits()
        };
        self.u32(bits);
    }

    fn vec3(&mut self, v: Vec3) {
        self.f32(v.x);
        self.f32(v.y);
        self.f32(v.z);
    }

    fn finish(self) -> u64 {
        self.0
    }
}

// ---------------------------------------------------------------------------
// GPU residency container (`#[cfg(feature = "viewport")]`)
// ---------------------------------------------------------------------------

/// Cached GPU uniform buffer and 2D RGBA8 texture views for a [`SceneLightmap`].
///
/// Always provides valid texture views (1×1 neutral fallback textures when disabled)
/// and fingerprint-gated uploads so unchanged lightmaps incur zero GPU writes.
#[cfg(feature = "viewport")]
#[allow(dead_code)]
pub(crate) struct LightmapGpu {
    uniform_buffer: wgpu::Buffer,
    fallback_irrad_ao_tex: wgpu::Texture,
    fallback_irrad_ao_view: wgpu::TextureView,
    fallback_dir_tex: wgpu::Texture,
    fallback_dir_view: wgpu::TextureView,
    active_irrad_ao_tex: Option<wgpu::Texture>,
    active_irrad_ao_view: Option<wgpu::TextureView>,
    active_dir_tex: Option<wgpu::Texture>,
    active_dir_view: Option<wgpu::TextureView>,
    fingerprint: u64,
    active: bool,
    generation: u64,
}

#[cfg(feature = "viewport")]
#[allow(dead_code)]
impl LightmapGpu {
    /// Byte size of `SceneLightmapUniform` (`12 * 4 = 48` bytes).
    const UNIFORM_BYTES: u64 = (LIGHTMAP_UNIFORM_FLOATS * std::mem::size_of::<f32>()) as u64;

    /// Allocates the uniform buffer and 1×1 neutral fallback lightmap textures in the
    /// disabled state (`bounds_min_active.w == 0.0`).
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("motion-lightmap-uniform"),
            size: Self::UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let disabled_bytes = pack_uniform_bytes(&SceneLightmap::disabled_uniform());
        queue.write_buffer(&uniform_buffer, 0, &disabled_bytes);

        let (fallback_irrad_ao_tex, fallback_irrad_ao_view) =
            create_lightmap_texture(device, 1, 1, "motion-lightmap-fallback-irrad-ao");
        let (fallback_dir_tex, fallback_dir_view) =
            create_lightmap_texture(device, 1, 1, "motion-lightmap-fallback-dir");

        // Neutral fallback: zero irradiance + full AO (1.0); +Y direction + zero directionality.
        upload_lightmap_rgba8(queue, &fallback_irrad_ao_tex, 1, 1, &[0, 0, 0, 255]);
        upload_lightmap_rgba8(queue, &fallback_dir_tex, 1, 1, &[128, 255, 128, 0]);

        Self {
            uniform_buffer,
            fallback_irrad_ao_tex,
            fallback_irrad_ao_view,
            fallback_dir_tex,
            fallback_dir_view,
            active_irrad_ao_tex: None,
            active_irrad_ao_view: None,
            active_dir_tex: None,
            active_dir_view: None,
            fingerprint: 0,
            active: false,
            generation: 0,
        }
    }

    /// Synchronizes GPU uniform and textures with `lightmap` using fingerprint gating.
    ///
    /// Restores the disabled uniform and 1×1 fallback textures cleanly when switched back
    /// to `None` or an inactive lightmap.
    pub(crate) fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        lightmap: Option<&SceneLightmap>,
    ) {
        let Some(lm) = lightmap.filter(|lm| lm.is_active()) else {
            if self.active {
                let disabled_bytes = pack_uniform_bytes(&SceneLightmap::disabled_uniform());
                queue.write_buffer(&self.uniform_buffer, 0, &disabled_bytes);
                self.active_irrad_ao_tex = None;
                self.active_irrad_ao_view = None;
                self.active_dir_tex = None;
                self.active_dir_view = None;
                self.fingerprint = 0;
                self.active = false;
                self.generation = self.generation.wrapping_add(1);
            }
            return;
        };

        let fp = lm.fingerprint();
        if self.active && self.fingerprint == fp {
            return;
        }

        let uniform_bytes = pack_uniform_bytes(&lm.pack_uniform());
        queue.write_buffer(&self.uniform_buffer, 0, &uniform_bytes);

        let (irrad_tex, irrad_view) =
            create_lightmap_texture(device, lm.width, lm.height, "motion-lightmap-irrad-ao");
        let (dir_tex, dir_view) =
            create_lightmap_texture(device, lm.width, lm.height, "motion-lightmap-dir");
        upload_lightmap_rgba8(
            queue,
            &irrad_tex,
            lm.width,
            lm.height,
            &lm.irradiance_ao_rgba8,
        );
        upload_lightmap_rgba8(queue, &dir_tex, lm.width, lm.height, &lm.direction_rgba8);

        self.active_irrad_ao_tex = Some(irrad_tex);
        self.active_irrad_ao_view = Some(irrad_view);
        self.active_dir_tex = Some(dir_tex);
        self.active_dir_view = Some(dir_view);
        self.fingerprint = fp;
        self.active = true;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Uniform buffer bound at `@group(0) @binding(14)`.
    pub(crate) fn uniform(&self) -> &wgpu::Buffer {
        &self.uniform_buffer
    }

    /// Irradiance + AO texture view bound at `@group(0) @binding(15)`.
    pub(crate) fn irrad_ao_view(&self) -> &wgpu::TextureView {
        self.active_irrad_ao_view
            .as_ref()
            .unwrap_or(&self.fallback_irrad_ao_view)
    }

    /// Dominant bounce direction + directionality texture view bound at `@group(0) @binding(16)`.
    pub(crate) fn dir_view(&self) -> &wgpu::TextureView {
        self.active_dir_view
            .as_ref()
            .unwrap_or(&self.fallback_dir_view)
    }

    /// Monotonic counter incremented whenever the bound texture views change (for bind-group caching).
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether an active baked lightmap is currently uploaded.
    pub(crate) fn is_active(&self) -> bool {
        self.active
    }
}

#[cfg(feature = "viewport")]
fn pack_uniform_bytes(
    floats: &[f32; LIGHTMAP_UNIFORM_FLOATS],
) -> [u8; LIGHTMAP_UNIFORM_FLOATS * 4] {
    let mut bytes = [0_u8; LIGHTMAP_UNIFORM_FLOATS * 4];
    for (dst, &val) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(floats.iter()) {
        *dst = val.to_le_bytes();
    }
    bytes
}

#[cfg(feature = "viewport")]
fn create_lightmap_texture(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    label: &str,
) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor {
        label: Some(label),
        dimension: Some(wgpu::TextureViewDimension::D2),
        ..Default::default()
    });
    (tex, view)
}

#[cfg(feature = "viewport")]
fn upload_lightmap_rgba8(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    width: u32,
    height: u32,
    data: &[u8],
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Look, Sky, SkyKind};
    use crate::probes::eval_sh_l1;
    use crate::scene::{Cube, Light, LocalLight};

    #[test]
    fn disabled_uniform_and_fingerprint_sensitivity() {
        let disabled = SceneLightmap::disabled_uniform();
        assert_eq!(disabled.len(), LIGHTMAP_UNIFORM_FLOATS);
        assert_eq!(disabled[3], 0.0, "bounds_min_active.w must be 0.0");
        assert!(disabled.iter().all(|&v| v == 0.0));

        let scene = Scene3d::default();
        let cfg = LightmapConfig {
            resolution: 16,
            samples_per_texel: 8,
            ..LightmapConfig::default()
        };
        let (mut lm, _) = bake_scene_lightmap(&scene, &cfg);
        assert!(lm.is_active());
        let packed = lm.pack_uniform();
        assert_eq!(packed[3], 1.0);

        let base_fp = lm.fingerprint();
        assert_eq!(base_fp, lm.fingerprint());

        // Parameter change alters fingerprint.
        lm.intensity += 0.1;
        let fp_intensity = lm.fingerprint();
        assert_ne!(fp_intensity, base_fp);

        // Bounds change alters fingerprint.
        lm.bounds_max.x += 1.0;
        let fp_bounds = lm.fingerprint();
        assert_ne!(fp_bounds, fp_intensity);

        // Texel byte change alters fingerprint.
        lm.irradiance_ao_rgba8[0] = lm.irradiance_ao_rgba8[0].wrapping_add(1);
        let fp_irrad = lm.fingerprint();
        assert_ne!(fp_irrad, fp_bounds);

        lm.direction_rgba8[1] = lm.direction_rgba8[1].wrapping_add(1);
        let fp_dir = lm.fingerprint();
        assert_ne!(fp_dir, fp_irrad);
    }

    #[test]
    fn roof_overhang_produces_strictly_lower_baked_ao_than_open_ground() {
        let scene = Scene3d {
            sky: Some(Sky::new(SkyKind::Day)),
            cubes: vec![
                // Low roof overhang centered at (-4, 1.4, 0) covering 4x4m, leaving (+4, 0, 0) open sky.
                Cube {
                    shape: Shape::Cube,
                    position: Vec3::new(-4.0, 1.4, 0.0),
                    scale: Vec3::new(4.0, 0.35, 4.0),
                    color: Color::rgb(0.6, 0.6, 0.6), // design-lint: Test fixture roof slab.
                    ..Cube::default()
                },
                // Far marker cube so bounds comfortably span both occluded and open zones.
                Cube {
                    shape: Shape::Cube,
                    position: Vec3::new(8.0, 0.5, 0.0),
                    scale: Vec3::new(0.5, 1.0, 0.5),
                    ..Cube::default()
                },
            ],
            ..Scene3d::default()
        };

        let cfg = LightmapConfig {
            resolution: 32,
            samples_per_texel: 32,
            ao_radius: 5.0,
            denoise_passes: 1,
            ..LightmapConfig::default()
        };
        let (lm, stats) = bake_scene_lightmap(&scene, &cfg);
        assert_eq!(stats.occluder_boxes, 2);
        assert_eq!(stats.texels_baked, 32 * 32);
        assert!(stats.rays_cast >= 32 * 32 * 32);

        let under_roof = lm.sample_cpu(Vec3::new(-4.0, 0.0, 0.0), Vec3::Y);
        let open_ground = lm.sample_cpu(Vec3::new(3.0, 0.0, 0.0), Vec3::Y);
        assert!(
            under_roof.ao < open_ground.ao - 0.2,
            "expected strictly lower AO under roof ({}) than open ground ({})",
            under_roof.ao,
            open_ground.ao
        );
    }

    #[test]
    fn sunlit_red_wall_bleeds_warm_red_bounce_onto_adjacent_floor() {
        // Sun shines from (-X, +Y) directly onto the -X face of the red wall at x = +2.0.
        let scene = Scene3d {
            light: Light {
                toward: Vec3::new(-0.85, 0.52, 0.0).normalize(),
                color: Color::WHITE,
                intensity: 1.5,
                ambient: 0.15,
                ..Light::default()
            },
            cubes: vec![
                // Tall bright red-orange wall at x = +2.0 facing -X.
                Cube {
                    shape: Shape::Cube,
                    position: Vec3::new(2.0, 2.0, 0.0),
                    scale: Vec3::new(0.4, 4.0, 6.0),
                    color: Color::rgb(0.95, 0.18, 0.05), // design-lint: Test fixture sunlit terracotta wall.
                    ..Cube::default()
                },
                // Bounds anchor on the -X side so the floor sample sits well inside the interior.
                Cube {
                    shape: Shape::Cube,
                    position: Vec3::new(-6.0, 0.1, 0.0),
                    scale: Vec3::new(0.2, 0.2, 0.2),
                    ..Cube::default()
                },
            ],
            ..Scene3d::default()
        };

        let cfg = LightmapConfig {
            resolution: 32,
            samples_per_texel: 32,
            sky_intensity: 0.25,
            sun_bounce_intensity: 1.8,
            denoise_passes: 1,
            ..LightmapConfig::default()
        };
        let (lm, _) = bake_scene_lightmap(&scene, &cfg);

        // Adjacent floor point at x = 0.8 facing +X / +Y receives warm red bounce from the wall.
        let floor_sample = lm.sample_cpu(Vec3::new(0.8, 0.0, 0.0), Vec3::Y);
        assert!(
            floor_sample.irradiance.x > floor_sample.irradiance.z * 1.4,
            "expected warm red bounce (R > 1.4*B), got {:?}",
            floor_sample.irradiance
        );
    }

    #[test]
    fn tree_canopies_lower_ao_and_tint_indirect_bounce_green() {
        let scene = Scene3d {
            light: Light {
                toward: Vec3::new(0.2, 0.96, 0.2).normalize(),
                color: Color::WHITE,
                intensity: 1.4,
                ambient: 0.2,
                ..Light::default()
            },
            cubes: vec![
                // Anchor bounds over [-8, 8].
                Cube {
                    shape: Shape::Cube,
                    position: Vec3::new(7.0, 0.2, 0.0),
                    scale: Vec3::new(0.4, 0.4, 0.4),
                    ..Cube::default()
                },
                Cube {
                    shape: Shape::Cube,
                    position: Vec3::new(-7.0, 0.2, 0.0),
                    scale: Vec3::new(0.4, 0.4, 0.4),
                    ..Cube::default()
                },
            ],
            ..Scene3d::default()
        };

        // Lush green foliage canopy centered above (-2, 0, 0).
        let canopies = [(Vec3::new(-2.0, 2.2, 0.0), 2.0, [0.08, 0.55, 0.06])];
        let cfg = LightmapConfig {
            resolution: 32,
            samples_per_texel: 32,
            ao_radius: 5.5,
            sky_intensity: 0.35,
            sun_bounce_intensity: 1.6,
            denoise_passes: 1,
            ..LightmapConfig::default()
        };
        let (lm, stats) = bake_scene_lightmap_with_canopies(&scene, &canopies, &cfg);
        assert_eq!(stats.occluder_canopies, 1);

        let under_tree = lm.sample_cpu(Vec3::new(-2.0, 0.0, 0.0), Vec3::Y);
        let open_meadow = lm.sample_cpu(Vec3::new(3.5, 0.0, 0.0), Vec3::Y);

        assert!(
            under_tree.ao < open_meadow.ao - 0.12,
            "expected lower AO under canopy ({}) than open meadow ({})",
            under_tree.ao,
            open_meadow.ao
        );
        assert!(
            under_tree.irradiance.y > under_tree.irradiance.x
                && under_tree.irradiance.y > under_tree.irradiance.z,
            "expected green-tinted indirect bounce under canopy, got {:?}",
            under_tree.irradiance
        );
    }

    #[test]
    fn extract_character_probes_caps_at_max_and_tracks_plaza_vs_archway() {
        let scene = Scene3d {
            sky: Some(Sky::new(SkyKind::Day)),
            light: SkyKind::Day.light(),
            cubes: vec![
                // Dark enclosed archway covering the -X half (around x = -4, z = 0).
                Cube {
                    shape: Shape::Cube,
                    position: Vec3::new(-4.0, 1.5, 0.0),
                    scale: Vec3::new(4.5, 0.4, 4.5),
                    color: Color::rgb(0.2, 0.2, 0.22), // design-lint: Test fixture stone archway roof.
                    ..Cube::default()
                },
                Cube {
                    shape: Shape::Cube,
                    position: Vec3::new(-6.0, 0.75, 0.0),
                    scale: Vec3::new(0.4, 1.5, 4.5),
                    color: Color::rgb(0.2, 0.2, 0.22), // design-lint: Test fixture stone archway wall.
                    ..Cube::default()
                },
                Cube {
                    shape: Shape::Cube,
                    position: Vec3::new(-4.0, 0.75, -2.1),
                    scale: Vec3::new(4.5, 1.5, 0.4),
                    color: Color::rgb(0.2, 0.2, 0.22), // design-lint: Test fixture stone archway wall.
                    ..Cube::default()
                },
                // Warm marker on +X side so plaza stays bright and sunlit.
                Cube {
                    shape: Shape::Cube,
                    position: Vec3::new(7.0, 0.3, 0.0),
                    scale: Vec3::new(0.5, 0.6, 0.5),
                    color: Color::rgb(0.95, 0.85, 0.65), // design-lint: Test fixture sandstone plinth.
                    ..Cube::default()
                },
            ],
            ..Scene3d::default()
        };

        let cfg = LightmapConfig {
            resolution: 32,
            samples_per_texel: 32,
            ao_radius: 5.0,
            denoise_passes: 1,
            ..LightmapConfig::default()
        };
        let (lm, _) = bake_scene_lightmap(&scene, &cfg);

        // Requesting 6x6 must clamp to <= MAX_LOCAL_PROBES (16).
        let capped = extract_character_probes(&scene, &lm, [6, 6], 1.4);
        assert!(!capped.is_empty() && capped.len() <= MAX_LOCAL_PROBES);

        // 4x1 grid along X puts probes inside the occluded archway (-X) and open plaza (+X).
        let probes = extract_character_probes(&scene, &lm, [4, 1], 1.4);
        assert_eq!(probes.len(), 4);
        for probe in &probes {
            assert!(probe.position.is_finite());
            assert!(probe.half_extents.min_element() > 0.0);
            assert!(probe.sh_irradiance.iter().all(|v| v.is_finite()));
        }

        let archway_probe = probes
            .iter()
            .min_by(|a, b| {
                a.position
                    .distance_squared(Vec3::new(-4.0, 1.4, 0.0))
                    .total_cmp(&b.position.distance_squared(Vec3::new(-4.0, 1.4, 0.0)))
            })
            .expect("archway probe");
        let plaza_probe = probes
            .iter()
            .min_by(|a, b| {
                a.position
                    .distance_squared(Vec3::new(4.0, 1.4, 0.0))
                    .total_cmp(&b.position.distance_squared(Vec3::new(4.0, 1.4, 0.0)))
            })
            .expect("plaza probe");

        let archway_luma = luma_rec709(eval_sh_l1(&archway_probe.sh_irradiance, Vec3::Y));
        let plaza_luma = luma_rec709(eval_sh_l1(&plaza_probe.sh_irradiance, Vec3::Y));
        assert!(
            plaza_luma > archway_luma * 1.35,
            "expected brighter SH irradiance in open plaza ({plaza_luma}) than occluded archway ({archway_luma})"
        );
    }

    #[test]
    fn sample_cpu_matches_wgsl_sqrt_hdr_decode_directional_lobe_and_edge_fade() {
        let hdr_scale = 4.0_f32;
        let expected_irrad = Vec3::new(1.44, 0.64, 0.16);
        let expected_ao = 0.5_f32;
        let dom_dir = Vec3::new(0.6, 0.8, 0.0).normalize();
        let dir_strength = 0.8_f32;

        let enc_irrad = [
            encode_u8((expected_irrad.x / hdr_scale).sqrt()),
            encode_u8((expected_irrad.y / hdr_scale).sqrt()),
            encode_u8((expected_irrad.z / hdr_scale).sqrt()),
            encode_u8(expected_ao),
        ];
        let enc_dir = [
            encode_u8(dom_dir.x * 0.5 + 0.5),
            encode_u8(dom_dir.y * 0.5 + 0.5),
            encode_u8(dom_dir.z * 0.5 + 0.5),
            encode_u8(dir_strength),
        ];

        let res = 8_u32;
        let mut irrad_buf = Vec::with_capacity((res * res * 4) as usize);
        let mut dir_buf = Vec::with_capacity((res * res * 4) as usize);
        for _ in 0..(res * res) {
            irrad_buf.extend_from_slice(&enc_irrad);
            dir_buf.extend_from_slice(&enc_dir);
        }

        let lm = SceneLightmap {
            width: res,
            height: res,
            bounds_min: Vec3::new(-10.0, -2.0, -10.0),
            bounds_max: Vec3::new(10.0, 10.0, 10.0),
            intensity: 1.0,
            ao_strength: 0.8,
            bounce_strength: 1.0,
            hdr_scale,
            irradiance_ao_rgba8: irrad_buf,
            direction_rgba8: dir_buf,
        };

        // Center point (edge_weight == 1.0): aligned normal receives full directional boost,
        // opposite normal receives attenuated directional lobe.
        let aligned = lm.sample_cpu(Vec3::new(0.0, 0.0, 0.0), dom_dir);
        let opposite = lm.sample_cpu(Vec3::new(0.0, 0.0, 0.0), -dom_dir);

        // Exact WGSL formula: dir_lobe = mix(1.0, 0.55 + 0.75 * max(dot(n, dom_dir), 0.0), dir_strength).
        let q_dir_strength = f32::from(enc_dir[3]) / 255.0;
        let lobe_aligned = 1.0 + (0.55 + 0.75 - 1.0) * q_dir_strength;
        let lobe_opposite = 1.0 + (0.55 - 1.0) * q_dir_strength;
        let q_ao = f32::from(enc_irrad[3]) / 255.0;
        let expected_final_ao = 1.0 + (q_ao - 1.0) * lm.ao_strength;

        assert!((aligned.ao - expected_final_ao).abs() < 1e-4);
        assert!(
            (aligned.irradiance - expected_irrad * lobe_aligned).length() < 0.03,
            "aligned {:?} vs {:?}",
            aligned.irradiance,
            expected_irrad * lobe_aligned
        );
        assert!(
            (opposite.irradiance - expected_irrad * lobe_opposite).length() < 0.03,
            "opposite {:?} vs {:?}",
            opposite.irradiance,
            expected_irrad * lobe_opposite
        );
        assert!(aligned.irradiance.x > opposite.irradiance.x * 1.5);

        // Outside bounds -> clean zero irradiance and AO = 1.0.
        let outside = lm.sample_cpu(Vec3::new(25.0, 0.0, 0.0), Vec3::Y);
        assert_eq!(outside.irradiance, Vec3::ZERO);
        assert_eq!(outside.ao, 1.0);

        // Near border (u = 0.02, halfway through LM_EDGE_MARGIN = 0.04) -> smoothstep(0.5) = 0.5.
        let border_x = lm.bounds_min.x + 0.02 * (lm.bounds_max.x - lm.bounds_min.x);
        let border = lm.sample_cpu(Vec3::new(border_x, 0.0, 0.0), dom_dir);
        assert!((border.irradiance.x - aligned.irradiance.x * 0.5).abs() < 0.02);
        assert!((border.ao - (1.0 + (q_ao - 1.0) * lm.ao_strength * 0.5)).abs() < 1e-3);
    }

    #[test]
    fn local_lights_and_emissive_surfaces_contribute_indirect_bounce() {
        let scene = Scene3d {
            light: Light {
                intensity: 0.0,
                ambient: 0.0,
                ..Light::default()
            },
            cubes: vec![
                // Emissive cyan pillar and a wall illuminated by a local amber point light.
                Cube {
                    shape: Shape::Cube,
                    position: Vec3::new(-2.0, 1.5, 0.0),
                    scale: Vec3::new(1.0, 3.0, 3.0),
                    color: Color::rgb(0.1, 0.9, 0.95), // design-lint: Test fixture glowing crystal pillar.
                    look: Look {
                        glow: 0.8,
                        ..Look::default()
                    },
                    ..Cube::default()
                },
                Cube {
                    shape: Shape::Cube,
                    position: Vec3::new(3.0, 1.5, 0.0),
                    scale: Vec3::new(0.5, 3.0, 3.0),
                    color: Color::WHITE,
                    ..Cube::default()
                },
            ],
            lights: vec![LocalLight::point(
                Vec3::new(2.0, 1.5, 0.0),
                Color::rgb(1.0, 0.6, 0.1), // design-lint: Test fixture warm torch light.
                4.0,
                8.0,
            )],
            ..Scene3d::default()
        };

        let cfg = LightmapConfig {
            resolution: 24,
            samples_per_texel: 24,
            sky_intensity: 0.0,
            local_light_bounce: 1.0,
            denoise_passes: 1,
            ..LightmapConfig::default()
        };
        let (lm, _) = bake_scene_lightmap(&scene, &cfg);

        let near_glow = lm.sample_cpu(Vec3::new(-1.0, 0.0, 0.0), Vec3::Y);
        let near_torch_wall = lm.sample_cpu(Vec3::new(2.2, 0.0, 0.0), Vec3::Y);
        assert!(
            near_glow.irradiance.z > near_glow.irradiance.x * 2.0,
            "expected cyan glow bounce near emissive pillar, got {:?}",
            near_glow.irradiance
        );
        assert!(
            near_torch_wall.irradiance.x > near_torch_wall.irradiance.z * 2.0,
            "expected warm amber local-light bounce near lit wall, got {:?}",
            near_torch_wall.irradiance
        );
    }

    #[test]
    fn shape_extraction_filtering_terrain_and_64x64_speed_check() {
        use std::sync::Arc;
        use std::time::Instant;

        use crate::form::{Corner, Form, Make, Sketch};
        use crate::terrain::Terrain;

        let sketch = Sketch {
            outline: vec![
                Corner::sharp([-0.5, -0.5]),
                Corner::sharp([0.5, -0.5]),
                Corner::sharp([0.0, 0.6]),
            ],
            holes: Vec::new(),
            make: Make::Standing,
            thick: 0.4,
            soft: 0.0,
        };
        let prism = Arc::new(Form::new(sketch).expect("valid prism sketch"));

        let mut terrain = Terrain {
            size: 32.0,
            resolution: 16,
            height_scale: 1.5,
            ..Terrain::default()
        };
        terrain.ensure_heights();

        let mut cubes = vec![
            // Must be skipped: Bone.
            Cube {
                shape: Shape::Bone,
                position: Vec3::new(0.0, 1.0, 0.0),
                ..Cube::default()
            },
            // Must be skipped: transparent (opacity < 0.5).
            Cube {
                shape: Shape::Cube,
                position: Vec3::new(0.0, 1.5, 0.0),
                look: Look {
                    opacity: 0.3,
                    ..Look::default()
                },
                ..Cube::default()
            },
            // Included shapes: Cube, Cylinder, Plane, Sphere, Made.
            Cube {
                shape: Shape::Cylinder,
                position: Vec3::new(-4.0, 1.5, 2.0),
                scale: Vec3::new(1.2, 3.0, 1.2),
                ..Cube::default()
            },
            Cube {
                shape: Shape::Plane,
                position: Vec3::new(3.0, 2.0, -2.0),
                scale: Vec3::new(3.0, 1.0, 3.0),
                ..Cube::default()
            },
            Cube {
                shape: Shape::Sphere,
                position: Vec3::new(1.0, 1.5, 4.0),
                scale: Vec3::splat(2.0),
                ..Cube::default()
            },
            Cube {
                shape: Shape::Made(prism),
                position: Vec3::new(-2.0, 2.0, -3.0),
                scale: Vec3::splat(2.0),
                ..Cube::default()
            },
        ];
        // Add a realistic courtyard of 12 static architectural walls/pillars.
        for i in 0..12 {
            let angle = (i as f32 / 12.0) * TAU;
            cubes.push(Cube {
                shape: Shape::Cube,
                position: Vec3::new(angle.cos() * 9.0, 1.8, angle.sin() * 9.0),
                scale: Vec3::new(2.2, 3.6, 1.4),
                ..Cube::default()
            });
        }

        let scene = Scene3d {
            sky: Some(Sky::new(SkyKind::Day)),
            light: SkyKind::Day.light(),
            terrain: Some(terrain),
            cubes,
            lights: vec![LocalLight::point(
                Vec3::new(0.0, 3.0, 0.0),
                Color::WHITE,
                2.0,
                10.0,
            )],
            ..Scene3d::default()
        };
        let canopies = [
            (Vec3::new(-8.0, 4.0, -6.0), 2.5, [0.10, 0.48, 0.08]),
            (Vec3::new(8.0, 4.0, 6.0), 2.5, [0.10, 0.48, 0.08]),
            (Vec3::new(-8.0, 4.0, 6.0), 2.5, [0.10, 0.48, 0.08]),
            (Vec3::new(8.0, 4.0, -6.0), 2.5, [0.10, 0.48, 0.08]),
        ];

        let cfg = LightmapConfig::default(); // 64x64, 32 samples/texel, 2 denoise passes
        let start = Instant::now();
        let (lm, stats) = bake_scene_lightmap_with_canopies(&scene, &canopies, &cfg);
        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

        assert_eq!(stats.width, 64);
        assert_eq!(stats.height, 64);
        assert_eq!(stats.occluder_boxes, 14); // 12 walls + 1 cylinder + 1 plane
        assert_eq!(stats.occluder_spheres, 1);
        assert!(stats.occluder_triangles > 0);
        assert_eq!(stats.occluder_canopies, 4);
        assert!(lm.is_active());
        assert!(stats.min_ao < stats.mean_ao && stats.mean_ao <= 1.0);
        assert!(stats.max_bounce_luma >= stats.mean_bounce_luma && stats.mean_bounce_luma > 0.0);
        eprintln!(
            "64x64x32 bake completed in {elapsed_ms:.1} ms (rays={})",
            stats.rays_cast
        );
    }

    #[cfg(feature = "viewport")]
    #[test]
    fn lightmap_wgsl_parses_and_validates_standalone_and_combined() {
        use rndr_core::{App, EffectSlot, Layout, Size, Viewport as WindowArea};
        use rndr_render::{EffectContext, Exporter, GpuEffect, GpuEffects};
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };

        struct CheckShader(Arc<AtomicBool>);
        impl GpuEffect for CheckShader {
            fn draw(&mut self, cx: &mut EffectContext<'_>) {
                // 1. Validate standalone `lightmap.wgsl` calling `eval_scene_lightmap`.
                let standalone = concat!(
                    include_str!("lightmap.wgsl"),
                    r#"
@group(0) @binding(9) var test_lm_sampler: sampler;

@vertex
fn test_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i), 0.0, 0.0, 1.0);
}

@fragment
fn test_fs() -> @location(0) vec4<f32> {
    let lm = eval_scene_lightmap(
        vec3<f32>(0.0, 1.0, 0.0),
        vec3<f32>(0.0, 1.0, 0.0),
        test_lm_sampler,
    );
    return vec4<f32>(lm.irradiance, lm.ao * lm.weight);
}
"#
                );
                let _ = cx
                    .device
                    .create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some("lightmap-standalone-check"),
                        source: wgpu::ShaderSource::Wgsl(standalone.into()),
                    });

                // 2. Validate concatenation with all viewport WGSL modules for zero identifier
                //    or binding collisions.
                let combined = concat!(
                    include_str!("csm.wgsl"),
                    include_str!("tonemap.wgsl"),
                    include_str!("lights.wgsl"),
                    include_str!("lamps.wgsl"),
                    include_str!("probes.wgsl"),
                    include_str!("lightmap.wgsl"),
                    include_str!("viewport.wgsl"),
                    include_str!("sky.wgsl"),
                );
                let _ = cx
                    .device
                    .create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some("lightmap-combined-check"),
                        source: wgpu::ShaderSource::Wgsl(combined.into()),
                    });

                // 3. Exercise LightmapGpu lifecycle: new -> update(Some) -> cached -> update(None).
                let mut gpu_lm = LightmapGpu::new(cx.device, cx.queue);
                assert!(!gpu_lm.is_active());
                let (baked, _) = bake_scene_lightmap(
                    &Scene3d::default(),
                    &LightmapConfig {
                        resolution: 16,
                        samples_per_texel: 8,
                        ..LightmapConfig::default()
                    },
                );
                gpu_lm.update(cx.device, cx.queue, Some(&baked));
                assert!(gpu_lm.is_active());
                let gen1 = gpu_lm.generation();
                gpu_lm.update(cx.device, cx.queue, Some(&baked));
                assert_eq!(
                    gpu_lm.generation(),
                    gen1,
                    "unchanged fingerprint must not re-upload"
                );
                gpu_lm.update(cx.device, cx.queue, None);
                assert!(!gpu_lm.is_active());
                assert_ne!(gpu_lm.generation(), gen1);
                let _ = (gpu_lm.uniform(), gpu_lm.irrad_ao_view(), gpu_lm.dir_view());

                self.0.store(true, Ordering::SeqCst);
            }
        }

        let _gpu_guard = crate::test_gpu_lock();
        let mut gpu = match Exporter::new() {
            Ok(gpu) => gpu,
            Err(_) => return,
        };
        let validated = Arc::new(AtomicBool::new(false));
        let mut app = App::new();
        let world = app.world_mut();
        world.insert_resource(WindowArea::new(8.0, 8.0));
        let mut effects = GpuEffects::new();
        effects.insert(1, CheckShader(Arc::clone(&validated)));
        world.insert_resource(effects);
        world.spawn((
            Layout {
                width: Size::Fill,
                height: Size::Fill,
                ..Layout::column()
            },
            EffectSlot::new(1),
        ));
        app.update();
        let frame = rndr_paint::frame(&mut app);
        gpu.render_frame(Some(app.world()), &frame, 8, 8, 1.0)
            .expect("headless export should succeed");
        assert!(validated.load(Ordering::SeqCst));
    }
}
