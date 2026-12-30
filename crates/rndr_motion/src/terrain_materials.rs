//! Production terrain PBR material layers, height-based blending, and painted splat maps.
//!
//! This module is completely GPU-free so terrain material stacks, splat painting,
//! height-blending maths, and seamless tileable procedural PBR texture synthesis
//! work identically in headless/CPU tooling and in the GPU viewport.

use std::f32::consts::{SQRT_2, TAU};

use glam::Vec3;
use serde::{Deserialize, Serialize};

/// Number of terrain material layers blended by a [`TerrainMaterialStack`].
///
/// By convention:
/// - Layer 0: primary ground cover (e.g. mossy grass)
/// - Layer 1: secondary soil/shore cover (e.g. sandy dirt or beach sand)
/// - Layer 2: authored paths & masonry (e.g. cobblestone road)
/// - Layer 3: steep-slope triplanar rock (e.g. stratified coastal cliff rock)
pub const TERRAIN_LAYER_COUNT: usize = 4;

/// Default side length in texels for synthesized seamless tileable layer textures.
pub const DEFAULT_TERRAIN_TILE_SIZE: u32 = 128;

/// Minimum allowed tile texture side length.
const MIN_TILE_RESOLUTION: u32 = 16;

/// Maximum allowed tile texture side length.
const MAX_TILE_RESOLUTION: u32 = 1024;

/// Minimum allowed splat map side length.
const MIN_SPLAT_RESOLUTION: u32 = 4;

/// Maximum allowed splat map side length.
const MAX_SPLAT_RESOLUTION: u32 = 512;

/// Sixteen evenly distributed 2D unit gradient vectors for periodic lattice gradient noise.
const GRADIENTS_2D: [[f32; 2]; 16] = [
    [1.0, 0.0],
    [0.923_879_5, 0.382_683_43],
    [0.707_106_77, 0.707_106_77],
    [0.382_683_43, 0.923_879_5],
    [0.0, 1.0],
    [-0.382_683_43, 0.923_879_5],
    [-0.707_106_77, 0.707_106_77],
    [-0.923_879_5, 0.382_683_43],
    [-1.0, 0.0],
    [-0.923_879_5, -0.382_683_43],
    [-0.707_106_77, -0.707_106_77],
    [-0.382_683_43, -0.923_879_5],
    [0.0, -1.0],
    [0.382_683_43, -0.923_879_5],
    [0.707_106_77, -0.707_106_77],
    [0.923_879_5, -0.382_683_43],
];

/// Built-in procedural PBR material presets for terrain layers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TerrainLayerPreset {
    /// Earthy olive-sage and sunlit moss meadow with fine blade-clump micro-normals
    /// and subtle dry-earth patches.
    MossyGrass,
    /// Gritty compacted warm ochre-tan earth with tiny scattered pebbles and
    /// subtle wheel/foot-wear micro-ruts.
    SandyDirt,
    /// Weathered medieval running-bond Ashlar granite flagstones with raised chiseled
    /// stone faces (`0.62..0.96`) and deep recessed soil/moss mortar joints (`0.04..0.18`).
    Cobblestone,
    /// Sharp fractured angular coastal limestone and shale strata with stepped
    /// horizontal bedding cracks and angular joint fractures for triplanar cliffs.
    StratifiedCliffRock,
    /// Fine warm coastal beach sand with shell flecks and gentle wave ripples.
    BeachSand,
}

impl TerrainLayerPreset {
    /// Default human-readable name for this preset.
    pub fn default_name(self) -> &'static str {
        match self {
            Self::MossyGrass => "Mossy Grass",
            Self::SandyDirt => "Sandy Dirt",
            Self::Cobblestone => "Cobblestone",
            Self::StratifiedCliffRock => "Stratified Cliff Rock",
            Self::BeachSand => "Beach Sand",
        }
    }

    /// Default world-space texture repeat frequency (tiles per meter).
    pub fn default_tile_scale(self) -> f32 {
        match self {
            Self::MossyGrass => 0.22,
            Self::SandyDirt => 0.26,
            Self::Cobblestone => 0.35,
            Self::StratifiedCliffRock => 0.20,
            Self::BeachSand => 0.24,
        }
    }

    /// Stable discriminant tag for deterministic hashing.
    fn tag(self) -> u32 {
        match self {
            Self::MossyGrass => 1,
            Self::SandyDirt => 2,
            Self::Cobblestone => 3,
            Self::StratifiedCliffRock => 4,
            Self::BeachSand => 5,
        }
    }
}

/// Packed tileable PBR texture maps for a single terrain material layer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerrainLayerTextures {
    /// Side length in texels of the square tileable maps.
    pub resolution: u32,
    /// RGBA8 albedo + roughness buffer (`resolution * resolution * 4` bytes):
    /// RGB = sRGB albedo, A = linear PBR roughness in `[0, 255]`.
    pub albedo_roughness_rgba: Vec<u8>,
    /// RGBA8 tangent normal + cavity AO + height buffer (`resolution * resolution * 4` bytes):
    /// R = tangent normal X (`n.x * 0.5 + 0.5`), G = tangent normal Y (`n.y * 0.5 + 0.5`),
    /// B = cavity ambient occlusion (`[0, 255]`), A = normalized height (`[0, 255]`).
    pub normal_height_rgba: Vec<u8>,
}

impl TerrainLayerTextures {
    /// Synthesizes truly seamless periodic tileable PBR maps (albedo, roughness,
    /// finite-difference tangent-space normal, cavity AO, and height) for `preset`.
    pub fn synthesize(preset: TerrainLayerPreset, resolution: u32) -> Self {
        let res = resolution.clamp(MIN_TILE_RESOLUTION, MAX_TILE_RESOLUTION) as usize;
        let texel_count = res * res;
        let mut heights = vec![0.0_f32; texel_count];
        let mut albedo_roughness_rgba = vec![0_u8; texel_count * 4];
        let mut ao_bias = vec![1.0_f32; texel_count];

        let inv_res = 1.0 / res as f32;
        for iy in 0..res {
            let v = iy as f32 * inv_res;
            let row = iy * res;
            for ix in 0..res {
                let u = ix as f32 * inv_res;
                let idx = row + ix;
                let sample = match preset {
                    TerrainLayerPreset::MossyGrass => eval_mossy_grass(u, v),
                    TerrainLayerPreset::SandyDirt => eval_sandy_dirt(u, v),
                    TerrainLayerPreset::Cobblestone => eval_cobblestone(u, v),
                    TerrainLayerPreset::StratifiedCliffRock => eval_stratified_cliff_rock(u, v),
                    TerrainLayerPreset::BeachSand => eval_beach_sand(u, v),
                };
                heights[idx] = sample.height.clamp(0.0, 1.0);
                ao_bias[idx] = sample.ao_bias.clamp(0.25, 1.0);
                let base = idx * 4;
                albedo_roughness_rgba[base] = to_u8(sample.albedo[0]);
                albedo_roughness_rgba[base + 1] = to_u8(sample.albedo[1]);
                albedo_roughness_rgba[base + 2] = to_u8(sample.albedo[2]);
                albedo_roughness_rgba[base + 3] = to_u8(sample.roughness);
            }
        }

        // Relief strength scales with resolution so physical slope stays invariant across tile sizes.
        let base_relief = match preset {
            TerrainLayerPreset::MossyGrass => 3.4,
            TerrainLayerPreset::SandyDirt => 3.0,
            TerrainLayerPreset::Cobblestone => 6.0,
            TerrainLayerPreset::StratifiedCliffRock => 5.8,
            TerrainLayerPreset::BeachSand => 2.6,
        };
        let relief = base_relief * (res as f32 / DEFAULT_TERRAIN_TILE_SIZE as f32);

        let mut normal_height_rgba = vec![0_u8; texel_count * 4];
        for iy in 0..res {
            let ym = (iy + res - 1) % res;
            let yp = (iy + 1) % res;
            for ix in 0..res {
                let xm = (ix + res - 1) % res;
                let xp = (ix + 1) % res;

                let h_tl = heights[ym * res + xm];
                let h_tc = heights[ym * res + ix];
                let h_tr = heights[ym * res + xp];
                let h_ml = heights[iy * res + xm];
                let h_mc = heights[iy * res + ix];
                let h_mr = heights[iy * res + xp];
                let h_bl = heights[yp * res + xm];
                let h_bc = heights[yp * res + ix];
                let h_br = heights[yp * res + xp];

                // Periodic 3x3 Sobel gradients for smooth, seam-free tangent normals.
                let dh_du = (h_tr + 2.0 * h_mr + h_br - h_tl - 2.0 * h_ml - h_bl) * 0.125;
                let dh_dv = (h_bl + 2.0 * h_bc + h_br - h_tl - 2.0 * h_tc - h_tr) * 0.125;
                let n = Vec3::new(-dh_du * relief, -dh_dv * relief, 1.0).normalize();

                // Cavity AO from local concavity combined with preset crevice bias.
                let avg = (h_tl + h_tc + h_tr + h_ml + h_mr + h_bl + h_bc + h_br) * 0.125;
                let concavity = (avg - h_mc).max(0.0);
                let local_ao = (1.0 - concavity * 2.2).clamp(0.45, 1.0);
                let ao = (local_ao * ao_bias[iy * res + ix]).clamp(0.25, 1.0);

                let base = (iy * res + ix) * 4;
                normal_height_rgba[base] = to_u8(n.x * 0.5 + 0.5);
                normal_height_rgba[base + 1] = to_u8(n.y * 0.5 + 0.5);
                normal_height_rgba[base + 2] = to_u8(ao);
                normal_height_rgba[base + 3] = to_u8(h_mc);
            }
        }

        Self {
            resolution: res as u32,
            albedo_roughness_rgba,
            normal_height_rgba,
        }
    }

    /// Returns true if both RGBA8 buffers match `resolution * resolution * 4`.
    pub fn is_valid(&self) -> bool {
        let Some(expected) = (self.resolution as usize)
            .checked_mul(self.resolution as usize)
            .and_then(|n| n.checked_mul(4))
        else {
            return false;
        };
        self.resolution >= 1
            && self.albedo_roughness_rgba.len() == expected
            && self.normal_height_rgba.len() == expected
    }

    /// Bilinearly resamples valid tileable textures onto `target_resolution` (wrapping seamlessly).
    #[cfg(any(feature = "viewport", test))]
    pub(crate) fn resized(&self, target_resolution: u32) -> Self {
        let dst_res = target_resolution.clamp(MIN_TILE_RESOLUTION, MAX_TILE_RESOLUTION) as usize;
        if self.resolution as usize == dst_res && self.is_valid() {
            return self.clone();
        }
        let src_res = self.resolution.max(1) as usize;
        let expected = src_res * src_res * 4;
        if self.albedo_roughness_rgba.len() != expected || self.normal_height_rgba.len() != expected
        {
            return Self::synthesize(TerrainLayerPreset::SandyDirt, dst_res as u32);
        }

        let mut albedo_roughness_rgba = vec![0_u8; dst_res * dst_res * 4];
        let mut normal_height_rgba = vec![0_u8; dst_res * dst_res * 4];
        let scale = src_res as f32 / dst_res as f32;

        for dy in 0..dst_res {
            let fy = (dy as f32 + 0.5) * scale - 0.5;
            let y0 = (fy.floor() as isize).rem_euclid(src_res as isize) as usize;
            let y1 = (y0 + 1) % src_res;
            let ty = fy - fy.floor();
            for dx in 0..dst_res {
                let fx = (dx as f32 + 0.5) * scale - 0.5;
                let x0 = (fx.floor() as isize).rem_euclid(src_res as isize) as usize;
                let x1 = (x0 + 1) % src_res;
                let tx = fx - fx.floor();

                let ar = sample_rgba_bilinear_wrap(
                    &self.albedo_roughness_rgba,
                    src_res,
                    x0,
                    x1,
                    y0,
                    y1,
                    tx,
                    ty,
                );
                let nh = sample_rgba_bilinear_wrap(
                    &self.normal_height_rgba,
                    src_res,
                    x0,
                    x1,
                    y0,
                    y1,
                    tx,
                    ty,
                );
                let nx = nh[0] * 2.0 - 1.0;
                let ny = nh[1] * 2.0 - 1.0;
                let nz = (1.0 - nx * nx - ny * ny).max(0.04).sqrt();
                let n = Vec3::new(nx, ny, nz).normalize();

                let dst = (dy * dst_res + dx) * 4;
                albedo_roughness_rgba[dst] = to_u8(ar[0]);
                albedo_roughness_rgba[dst + 1] = to_u8(ar[1]);
                albedo_roughness_rgba[dst + 2] = to_u8(ar[2]);
                albedo_roughness_rgba[dst + 3] = to_u8(ar[3]);

                normal_height_rgba[dst] = to_u8(n.x * 0.5 + 0.5);
                normal_height_rgba[dst + 1] = to_u8(n.y * 0.5 + 0.5);
                normal_height_rgba[dst + 2] = to_u8(nh[2]);
                normal_height_rgba[dst + 3] = to_u8(nh[3]);
            }
        }

        Self {
            resolution: dst_res as u32,
            albedo_roughness_rgba,
            normal_height_rgba,
        }
    }
}

/// Configuration for a single PBR terrain material layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerrainMaterialLayer {
    /// Human-readable layer name (e.g. `"Mossy Grass"`, `"Cobblestone"`).
    pub name: String,
    /// Procedural PBR preset used when [`Self::custom_textures`] is `None`.
    pub preset: TerrainLayerPreset,
    /// World-space texture repeats per meter (e.g. `0.35` for cobblestone, `0.22` for grass).
    pub tile_scale: f32,
    /// Tangent-space normal map intensity in `0.0..=2.0` (default `1.0`).
    pub normal_strength: f32,
    /// Linear roughness multiplier clamped to `0.04..=1.0` (default `1.0`).
    pub roughness_scale: f32,
    /// Additive height offset in `-1.0..=1.0` for height-based blending (default `0.0`).
    pub height_bias: f32,
    /// Linear RGB albedo multiplier (default `[1.0, 1.0, 1.0]`).
    pub tint: [f32; 3],
    /// Optional explicit baked/authored RGBA8 tileable maps overriding [`Self::preset`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_textures: Option<TerrainLayerTextures>,
}

impl TerrainMaterialLayer {
    /// Creates a material layer with tasteful defaults for `preset`.
    pub fn from_preset(preset: TerrainLayerPreset) -> Self {
        Self {
            name: preset.default_name().to_string(),
            preset,
            tile_scale: preset.default_tile_scale(),
            normal_strength: match preset {
                TerrainLayerPreset::Cobblestone | TerrainLayerPreset::StratifiedCliffRock => 1.15,
                _ => 1.0,
            },
            roughness_scale: 1.0,
            height_bias: match preset {
                TerrainLayerPreset::Cobblestone => 0.04,
                _ => 0.0,
            },
            tint: [1.0, 1.0, 1.0],
            custom_textures: None,
        }
    }

    /// Resolves this layer's textures at `resolution`, resizing custom textures if supplied
    /// or synthesizing from [`Self::preset`].
    #[cfg(any(feature = "viewport", test))]
    pub(crate) fn resolve_textures(&self, resolution: u32) -> TerrainLayerTextures {
        if let Some(custom) = &self.custom_textures {
            if custom.is_valid() {
                return custom.resized(resolution);
            }
        }
        TerrainLayerTextures::synthesize(self.preset, resolution)
    }
}

/// Painted RGBA8 splat weight map covering a square terrain patch.
///
/// Each texel stores normalized 4-layer weights `(R, G, B, A)` corresponding to layers `0..4`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerrainSplatMap {
    /// Side length in texels of the square splat map (clamped to `4..=512`).
    pub resolution: u32,
    /// Tightly packed RGBA8 weights of length `resolution * resolution * 4`.
    pub weights_rgba: Vec<u8>,
}

impl TerrainSplatMap {
    /// Creates a uniform splat map filled with normalized `weights`.
    pub fn uniform(resolution: u32, weights: [f32; 4]) -> Self {
        let res = resolution.clamp(MIN_SPLAT_RESOLUTION, MAX_SPLAT_RESOLUTION);
        let px = encode_splat_rgba(weights);
        let count = (res as usize) * (res as usize);
        let mut weights_rgba = Vec::with_capacity(count * 4);
        for _ in 0..count {
            weights_rgba.extend_from_slice(&px);
        }
        Self {
            resolution: res,
            weights_rgba,
        }
    }

    /// Generates an automatic splat map from a [`crate::terrain::Terrain`]'s elevation and slope.
    ///
    /// Places grass (layer 0) on flat mid/high ground, dirt/sand (layer 1) along low elevations
    /// and gentle banks, leaves cobblestone (layer 2) clear for authored paths, and assigns
    /// cliff rock (layer 3) to steep slopes.
    pub fn from_terrain_rules(terrain: &crate::terrain::Terrain, resolution: u32) -> Self {
        let res = resolution.clamp(MIN_SPLAT_RESOLUTION, MAX_SPLAT_RESOLUTION) as usize;
        let size = if terrain.size.is_finite() && terrain.size > 1e-3 {
            terrain.size
        } else {
            1.0
        };
        let half = size * 0.5;
        let inv_res = 1.0 / res as f32;

        // First pass: capture heights and normals to determine the terrain's elevation band.
        let mut samples = Vec::with_capacity(res * res);
        let mut min_h = f32::INFINITY;
        let mut max_h = f32::NEG_INFINITY;
        for iz in 0..res {
            let v = (iz as f32 + 0.5) * inv_res;
            let wz = -half + v * size;
            for ix in 0..res {
                let u = (ix as f32 + 0.5) * inv_res;
                let wx = -half + u * size;
                let h = terrain.height_at(wx, wz);
                let n = terrain.normal_at(wx, wz);
                if h.is_finite() {
                    min_h = min_h.min(h);
                    max_h = max_h.max(h);
                }
                samples.push((wx, wz, h, n));
            }
        }
        if !min_h.is_finite() || !max_h.is_finite() {
            min_h = 0.0;
            max_h = 0.0;
        }
        let span = (max_h - min_h).max(0.0);
        let shore_hi = if span > 0.25 {
            min_h + (span * 0.22).max(0.35)
        } else {
            min_h - 1.0
        };
        let shore_lo = min_h + (span * 0.05);

        let rock_lo = (terrain.rock_slope - 0.08).clamp(0.05, 0.90);
        let rock_hi = (terrain.rock_slope + 0.14).clamp(rock_lo + 0.05, 0.98);

        let mut weights_rgba = Vec::with_capacity(res * res * 4);
        for (wx, wz, h, n) in samples {
            let slope = (1.0 - n.normalize_or_zero().y.clamp(0.0, 1.0)).clamp(0.0, 1.0);
            let cliff_w = smoothstep(rock_lo, rock_hi, slope);

            // Low-elevation shoreline/valley floor favours sandy dirt or beach sand.
            let low_w = if span > 0.25 {
                1.0 - smoothstep(shore_lo, shore_hi, h)
            } else {
                0.0
            };

            // Subtle natural soil patchiness on moderate slopes so meadows stay organic.
            let patch = periodic_fbm(
                (wx / size + 0.5).rem_euclid(1.0),
                (wz / size + 0.5).rem_euclid(1.0),
                4,
                4,
                3,
                terrain.seed.wrapping_add(4_099),
            );
            let bank_dirt = smoothstep(rock_lo * 0.45, rock_lo * 0.95, slope) * 0.35
                + smoothstep(0.58, 0.85, patch) * 0.18;

            let dirt_raw = (low_w * 0.92 + bank_dirt).clamp(0.0, 1.0) * (1.0 - cliff_w);
            let grass_raw = (1.0 - cliff_w) * (1.0 - dirt_raw);
            let px = encode_splat_rgba([grass_raw, dirt_raw, 0.0, cliff_w]);
            weights_rgba.extend_from_slice(&px);
        }

        Self {
            resolution: res as u32,
            weights_rgba,
        }
    }

    /// Sanitises internal storage so `weights_rgba` always matches `resolution * resolution * 4`.
    fn ensure_storage(&mut self) -> usize {
        self.resolution = self
            .resolution
            .clamp(MIN_SPLAT_RESOLUTION, MAX_SPLAT_RESOLUTION);
        let res = self.resolution as usize;
        let expected = res * res * 4;
        if self.weights_rgba.len() != expected {
            let uniform = Self::uniform(self.resolution, [1.0, 0.0, 0.0, 0.0]);
            self.weights_rgba = uniform.weights_rgba;
        }
        res
    }

    /// Smoothly paints `layer` (`0..4`) inside a world-space circle while renormalizing RGBA.
    ///
    /// `falloff` in `0.0..=1.0` controls the soft outer transition fraction (`0.0` = hard edge,
    /// `1.0` = smooth falloff from the center all the way to the rim).
    pub fn paint_circle(
        &mut self,
        world_size: f32,
        center_xz: [f32; 2],
        radius: f32,
        falloff: f32,
        layer: usize,
        strength: f32,
    ) {
        if layer >= TERRAIN_LAYER_COUNT
            || !world_size.is_finite()
            || world_size <= 1e-3
            || !radius.is_finite()
            || radius <= 0.0
            || !strength.is_finite()
            || strength <= 0.0
            || !center_xz[0].is_finite()
            || !center_xz[1].is_finite()
        {
            return;
        }
        let res = self.ensure_storage();
        let half = world_size * 0.5;
        let inv_res = 1.0 / res as f32;
        let falloff = if falloff.is_finite() {
            falloff.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let strength = strength.clamp(0.0, 1.0);
        let inner = radius * (1.0 - falloff);

        let (chunks, _) = self.weights_rgba.as_chunks_mut::<4>();
        for iz in 0..res {
            let wz = -half + ((iz as f32 + 0.5) * inv_res) * world_size;
            let dz = wz - center_xz[1];
            if dz.abs() > radius {
                continue;
            }
            let row = iz * res;
            for ix in 0..res {
                let wx = -half + ((ix as f32 + 0.5) * inv_res) * world_size;
                let dist = (wx - center_xz[0]).hypot(dz);
                if dist >= radius {
                    continue;
                }
                let mask = if falloff <= 1e-4 || dist <= inner {
                    1.0
                } else {
                    1.0 - smoothstep(inner, radius, dist)
                };
                let alpha = (mask * strength).clamp(0.0, 1.0);
                let px = &mut chunks[row + ix];
                let mut cur = decode_splat_rgba(*px);
                for (i, w) in cur.iter_mut().enumerate() {
                    let target = if i == layer { 1.0 } else { 0.0 };
                    *w = *w * (1.0 - alpha) + target * alpha;
                }
                *px = encode_splat_rgba(cur);
            }
        }
    }

    /// Paints a polyline road using `road_layer` along the center and `dirt_layer` along soft
    /// shoulders so height-based blending lets dirt creep cleanly between edge cobblestones.
    pub fn paint_polyline_road(
        &mut self,
        world_size: f32,
        points_xz: &[[f32; 2]],
        road_half_width: f32,
        dirt_border_width: f32,
        road_layer: usize,
        dirt_layer: usize,
    ) {
        if points_xz.is_empty()
            || road_layer >= TERRAIN_LAYER_COUNT
            || dirt_layer >= TERRAIN_LAYER_COUNT
            || !world_size.is_finite()
            || world_size <= 1e-3
            || !road_half_width.is_finite()
            || !dirt_border_width.is_finite()
        {
            return;
        }
        let road_hw = road_half_width.max(0.0);
        let dirt_w = dirt_border_width.max(0.0);
        let outer = road_hw + dirt_w;
        if outer <= 1e-4 {
            return;
        }

        let res = self.ensure_storage();
        let half = world_size * 0.5;
        let inv_res = 1.0 / res as f32;
        let (chunks, _) = self.weights_rgba.as_chunks_mut::<4>();

        for iz in 0..res {
            let wz = -half + ((iz as f32 + 0.5) * inv_res) * world_size;
            let row = iz * res;
            for ix in 0..res {
                let wx = -half + ((ix as f32 + 0.5) * inv_res) * world_size;
                let dist = distance_to_polyline([wx, wz], points_xz);
                if dist >= outer {
                    continue;
                }

                // Cobblestone core fades gently across the road margin so cobble and dirt overlap
                // around 0.45/0.55 at the shoulders, letting dirt fill the mortar crevices first.
                let cobble_inner = road_hw * 0.65;
                let cobble_outer = (road_hw + dirt_w * 0.35).max(cobble_inner + 1e-4);
                let road_w = if road_hw > 1e-4 {
                    1.0 - smoothstep(cobble_inner, cobble_outer, dist)
                } else {
                    0.0
                };

                // Overall road+shoulder coverage reaches 1.0 inside the road and fades to 0 at `outer`.
                let shoulder_start = road_hw + dirt_w * 0.20;
                let coverage = if dirt_w > 1e-4 {
                    1.0 - smoothstep(shoulder_start, outer, dist)
                } else {
                    road_w
                };

                let px = &mut chunks[row + ix];
                let bg = decode_splat_rgba(*px);

                // Even in the road center, leave a subtle dust trace in `dirt_layer` (when distinct)
                // so deep mortar joints pick up faint earthy warmth while caps stay 100% stone.
                let mut stamp = [0.0_f32; 4];
                if road_layer == dirt_layer {
                    stamp[road_layer] = 1.0;
                } else {
                    let cobble_share = road_w * 0.90;
                    let dirt_share = (1.0 - cobble_share).max(0.0);
                    stamp[road_layer] = cobble_share;
                    stamp[dirt_layer] = dirt_share;
                }

                let mut mixed = [0.0_f32; 4];
                for i in 0..TERRAIN_LAYER_COUNT {
                    mixed[i] = bg[i] * (1.0 - coverage) + stamp[i] * coverage;
                }
                *px = encode_splat_rgba(mixed);
            }
        }
    }

    /// Bilinearly samples normalized 4-layer splat weights at `(u, v)` in `[0, 1]^2`.
    ///
    /// Matches GPU `ClampToEdge` + `FilterMode::Linear` texel-center addressing.
    pub fn sample_weights(&self, u: f32, v: f32) -> [f32; 4] {
        let res = self.resolution as usize;
        let expected = res.saturating_mul(res).saturating_mul(4);
        if res == 0 || self.weights_rgba.len() != expected {
            return [1.0, 0.0, 0.0, 0.0];
        }
        let u = if u.is_finite() {
            u.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let v = if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        };

        let fx = u * res as f32 - 0.5;
        let fy = v * res as f32 - 0.5;
        let x0 = (fx.floor() as isize).clamp(0, (res - 1) as isize) as usize;
        let x1 = (x0 + 1).min(res - 1);
        let y0 = (fy.floor() as isize).clamp(0, (res - 1) as isize) as usize;
        let y1 = (y0 + 1).min(res - 1);
        let tx = (fx - fx.floor()).clamp(0.0, 1.0);
        let ty = (fy - fy.floor()).clamp(0.0, 1.0);
        // Clamp fractional interpolant at borders where x0 == x1 or y0 == y1.
        let tx = if x0 == x1 { 0.0 } else { tx };
        let ty = if y0 == y1 { 0.0 } else { ty };

        let (chunks, _) = self.weights_rgba.as_chunks::<4>();
        let c00 = decode_splat_rgba(chunks[y0 * res + x0]);
        let c10 = decode_splat_rgba(chunks[y0 * res + x1]);
        let c01 = decode_splat_rgba(chunks[y1 * res + x0]);
        let c11 = decode_splat_rgba(chunks[y1 * res + x1]);

        let mut out = [0.0_f32; 4];
        for i in 0..4 {
            let hx0 = c00[i] + (c10[i] - c00[i]) * tx;
            let hx1 = c01[i] + (c11[i] - c01[i]) * tx;
            out[i] = hx0 + (hx1 - hx0) * ty;
        }
        normalize_weights4(out)
    }
}

/// Complete production PBR terrain material configuration: 4 tiled layers, a painted RGBA
/// splat map, height-based blending controls, triplanar cliff projection, optional
/// Parallax Occlusion Mapping (POM), and stochastic anti-tiling.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerrainMaterialStack {
    /// Four material layers: `[Grass, Dirt/Sand, Cobblestone/Path, Cliff Rock]`.
    pub layers: [TerrainMaterialLayer; TERRAIN_LAYER_COUNT],
    /// Per-texel RGBA splat weight map across the terrain patch.
    pub splat: TerrainSplatMap,
    /// Height-based blend transition width (`0.01..=1.0`, default `0.12`).
    /// Smaller values create sharper transitions where dirt/moss fills cobblestone crevices.
    pub blend_sharpness: f32,
    /// Surface slope (`1.0 - normal.y`) where triplanar cliff rock begins blending in (default `0.26`).
    pub cliff_slope_start: f32,
    /// Surface slope (`1.0 - normal.y`) where triplanar cliff rock reaches full weight (default `0.52`).
    pub cliff_slope_end: f32,
    /// Exponent controlling triplanar YZ/XZ/XY axis projection sharpness (`1.0..=12.0`, default `4.0`).
    pub triplanar_sharpness: f32,
    /// Resolution in texels of synthesized layer textures (`16..=1024`, default `128`).
    pub tile_resolution: u32,
    /// Parallax Occlusion Mapping displacement depth scale in UV units (`0.0..=0.12`).
    ///
    /// Defaults to `0.0` (disabled) on [`TerrainMaterialStack::default`] for backwards
    /// compatibility and `0.045` on [`TerrainMaterialStack::crpg_coastal_village`].
    #[serde(default)]
    pub parallax_scale: f32,
    /// Stochastic hex-grid anti-tiling strength (`0.0..=1.0`).
    ///
    /// Defaults to `0.0` (standard periodic tiling) on [`TerrainMaterialStack::default`]
    /// for backwards compatibility and `0.85` on [`TerrainMaterialStack::crpg_coastal_village`].
    #[serde(default)]
    pub anti_tiling: f32,
}

impl Default for TerrainMaterialStack {
    fn default() -> Self {
        Self {
            parallax_scale: 0.0,
            anti_tiling: 0.0,
            ..Self::crpg_coastal_village(64)
        }
    }
}

impl TerrainMaterialStack {
    /// CRPG coastal village preset (`[MossyGrass, SandyDirt, Cobblestone, StratifiedCliffRock]`).
    pub fn crpg_coastal_village(resolution: u32) -> Self {
        Self {
            layers: [
                TerrainMaterialLayer::from_preset(TerrainLayerPreset::MossyGrass),
                TerrainMaterialLayer::from_preset(TerrainLayerPreset::SandyDirt),
                TerrainMaterialLayer::from_preset(TerrainLayerPreset::Cobblestone),
                TerrainMaterialLayer::from_preset(TerrainLayerPreset::StratifiedCliffRock),
            ],
            splat: TerrainSplatMap::uniform(resolution, [1.0, 0.0, 0.0, 0.0]),
            blend_sharpness: 0.12,
            cliff_slope_start: 0.26,
            cliff_slope_end: 0.52,
            triplanar_sharpness: 4.0,
            tile_resolution: DEFAULT_TERRAIN_TILE_SIZE,
            parallax_scale: 0.045,
            anti_tiling: 0.85,
        }
    }

    /// Coastal beach cove preset (`[MossyGrass, BeachSand, Cobblestone, StratifiedCliffRock]`).
    pub fn coastal_beach_cove(resolution: u32) -> Self {
        Self {
            layers: [
                TerrainMaterialLayer::from_preset(TerrainLayerPreset::MossyGrass),
                TerrainMaterialLayer::from_preset(TerrainLayerPreset::BeachSand),
                TerrainMaterialLayer::from_preset(TerrainLayerPreset::Cobblestone),
                TerrainMaterialLayer::from_preset(TerrainLayerPreset::StratifiedCliffRock),
            ],
            splat: TerrainSplatMap::uniform(resolution, [1.0, 0.0, 0.0, 0.0]),
            blend_sharpness: 0.12,
            cliff_slope_start: 0.26,
            cliff_slope_end: 0.52,
            triplanar_sharpness: 4.0,
            tile_resolution: DEFAULT_TERRAIN_TILE_SIZE,
            parallax_scale: 0.035,
            anti_tiling: 0.85,
        }
    }

    /// Sanitised tile resolution clamped to `16..=1024`.
    pub fn effective_tile_resolution(&self) -> u32 {
        self.tile_resolution
            .clamp(MIN_TILE_RESOLUTION, MAX_TILE_RESOLUTION)
    }

    /// Evaluates normalized height-blended layer weights at splat coordinates `(u, v)` in
    /// `[0, 1]^2` for per-layer surface `heights`.
    pub fn blend_weights(&self, u: f32, v: f32, heights: [f32; 4]) -> [f32; 4] {
        height_blend_weights(
            self.splat.sample_weights(u, v),
            heights,
            self.blend_sharpness,
        )
    }

    /// Evaluates normalized triplanar `[x, y, z]` projection weights and automatic steep-slope
    /// cliff blend factor in `[0, 1]` for a world-space surface `normal`.
    pub fn cliff_triplanar_weights(&self, normal: Vec3) -> ([f32; 3], f32) {
        let n = normal.normalize_or_zero();
        let slope = (1.0 - n.y.clamp(0.0, 1.0)).clamp(0.0, 1.0);
        let start = if self.cliff_slope_start.is_finite() {
            self.cliff_slope_start.clamp(0.0, 0.99)
        } else {
            0.26
        };
        let end = if self.cliff_slope_end.is_finite() {
            self.cliff_slope_end.clamp(start + 1e-4, 1.0)
        } else {
            0.52_f32.max(start + 1e-4)
        };
        let cliff_factor = smoothstep(start, end, slope);
        (
            triplanar_axis_weights(n, self.triplanar_sharpness),
            cliff_factor,
        )
    }

    /// Deterministic 64-bit hash covering all layer parameters, custom texture payloads,
    /// splat weights, POM/anti-tiling parameters, and blend/triplanar settings so GPU
    /// uploads occur only on actual edits.
    pub fn fingerprint(&self) -> u64 {
        let mut h = Fnv64::new();
        h.u32(self.effective_tile_resolution());
        h.f32(self.blend_sharpness);
        h.f32(self.cliff_slope_start);
        h.f32(self.cliff_slope_end);
        h.f32(self.triplanar_sharpness);
        h.f32(self.parallax_scale);
        h.f32(self.anti_tiling);

        for layer in &self.layers {
            h.u32(layer.preset.tag());
            h.f32(layer.tile_scale);
            h.f32(layer.normal_strength);
            h.f32(layer.roughness_scale);
            h.f32(layer.height_bias);
            for c in layer.tint {
                h.f32(c);
            }
            match &layer.custom_textures {
                Some(tex) => {
                    h.u32(1);
                    h.u32(tex.resolution);
                    h.u32(tex.albedo_roughness_rgba.len() as u32);
                    h.bytes(&tex.albedo_roughness_rgba);
                    h.u32(tex.normal_height_rgba.len() as u32);
                    h.bytes(&tex.normal_height_rgba);
                }
                None => h.u32(0),
            }
        }

        h.u32(self.splat.resolution);
        h.u32(self.splat.weights_rgba.len() as u32);
        h.bytes(&self.splat.weights_rgba);
        h.finish()
    }
}

/// Computes normalized height-based terrain blend weights from raw `splat` weights,
/// per-layer surface `heights` (in `[0, 1]`), and blend transition `sharpness` (`0.01..=1.0`).
///
/// Layers with zero splat weight never bleed in regardless of height, while overlapping layers
/// resolve cleanly by surface relief (so low mortar joints between cobblestones fill with dirt
/// or moss while raised stone caps stay pure cobblestone).
pub fn height_blend_weights(splat: [f32; 4], heights: [f32; 4], sharpness: f32) -> [f32; 4] {
    let mut w = [0.0_f32; 4];
    let mut w_sum = 0.0_f32;
    for i in 0..4 {
        let v = if splat[i].is_finite() {
            splat[i].max(0.0)
        } else {
            0.0
        };
        w[i] = v;
        w_sum += v;
    }
    if w_sum <= 1e-6 {
        return [1.0, 0.0, 0.0, 0.0];
    }
    for v in &mut w {
        *v /= w_sum;
    }

    let s = if sharpness.is_finite() {
        sharpness.clamp(0.01, 1.0)
    } else {
        0.12
    };

    let mut score = [0.0_f32; 4];
    let mut max_score = f32::NEG_INFINITY;
    for i in 0..4 {
        let h = if heights[i].is_finite() {
            heights[i].clamp(0.0, 1.0)
        } else {
            0.0
        };
        let gate = (w[i] * 6.0).clamp(0.0, 1.0);
        score[i] = w[i] + h * gate;
        max_score = max_score.max(score[i]);
    }

    let floor_v = max_score - s;
    let mut blended = [0.0_f32; 4];
    let mut sum = 0.0_f32;
    for i in 0..4 {
        let present = (w[i] * 100.0).clamp(0.0, 1.0);
        blended[i] = (score[i] - floor_v).max(0.0) * present;
        sum += blended[i];
    }
    if sum <= 1e-6 {
        return w;
    }
    for v in &mut blended {
        *v /= sum;
    }
    blended
}

/// Computes normalized triplanar axis weights `[wx, wy, wz]` summing to `1.0` from a surface
/// `normal` and projection exponent `sharpness` (`1.0..=12.0`).
pub fn triplanar_axis_weights(normal: Vec3, sharpness: f32) -> [f32; 3] {
    let n = normal.normalize_or_zero();
    let p = if sharpness.is_finite() {
        sharpness.clamp(1.0, 12.0)
    } else {
        4.0
    };
    let wx = n.x.abs().powf(p);
    let wy = n.y.abs().powf(p);
    let wz = n.z.abs().powf(p);
    let sum = wx + wy + wz;
    if sum > 1e-6 {
        [wx / sum, wy / sum, wz / sum]
    } else {
        [0.0, 1.0, 0.0]
    }
}

/// Internal per-texel material evaluation before finite-difference normal derivation.
struct LayerTexel {
    albedo: [f32; 3],
    roughness: f32,
    height: f32,
    ao_bias: f32,
}

/// Evaluates seamless earthy olive-sage & sunlit moss meadow with fine multi-octave
/// blade-clump micro-normals, subtle dry-earth patches, and natural roughness variation.
fn eval_mossy_grass(u: f32, v: f32) -> LayerTexel {
    let macro_var = periodic_fbm_pow2(u, v, 4, 4, 2, 101);
    let clump = periodic_fbm_pow2(u, v, 8, 8, 3, 211);
    // Crossed anisotropic grass blade clusters + high-frequency blade grit for 512px sharpness.
    let blade_a = periodic_fbm_pow2(u, v, 32, 16, 2, 307);
    let blade_b = periodic_fbm_pow2(u, v, 16, 32, 2, 409);
    let fine = periodic_fbm_pow2(u, v, 64, 64, 1, 521);

    let blade_peak = blade_a.max(blade_b);
    let tuft = (clump * 0.46 + blade_peak * 0.40 + fine * 0.14).clamp(0.0, 1.0);
    // Subtle dry-earth depressions where meadow thins out between moss clumps.
    let earth_mask = (1.0 - smoothstep(0.18, 0.42, clump)) * smoothstep(0.45, 0.82, macro_var);
    let height =
        (0.20 + tuft * 0.66 + (macro_var - 0.5) * 0.06 - earth_mask * 0.12).clamp(0.16, 0.92);

    // Grounded photogrammetry meadow palette (earthy olive-sage rather than flat neon green).
    let shadow_moss = [0.15, 0.21, 0.10];
    let olive_sage = [0.27, 0.35, 0.16];
    let sunlit_moss = [0.42, 0.47, 0.21];
    let dry_thatch = [0.43, 0.39, 0.22];
    let dry_earth = [0.33, 0.27, 0.18];

    let base = if tuft < 0.54 {
        lerp_rgb(shadow_moss, olive_sage, tuft / 0.54)
    } else {
        lerp_rgb(olive_sage, sunlit_moss, (tuft - 0.54) / 0.46)
    };
    let thatch_mix = smoothstep(0.60, 0.90, macro_var) * 0.26 * (0.4 + 0.6 * blade_peak);
    let grass_col = lerp_rgb(base, dry_thatch, thatch_mix);
    let albedo = lerp_rgb(grass_col, dry_earth, earth_mask * 0.65);

    // Sunlit waxy moss blades sit slightly smoother; dry straw & exposed earth stay matte.
    let roughness = (0.76 + (1.0 - blade_peak) * 0.10 + thatch_mix * 0.14 + earth_mask * 0.09)
        .clamp(0.74, 0.94);
    let ao_bias = (0.58 + tuft * 0.42 - earth_mask * 0.08).clamp(0.50, 1.0);

    LayerTexel {
        albedo,
        roughness,
        height,
        ao_bias,
    }
}

/// Evaluates seamless gritty compacted ochre earth with tiny scattered stone pebbles
/// and subtle wheel/foot-wear micro-ruts.
fn eval_sandy_dirt(u: f32, v: f32) -> LayerTexel {
    let warp_x = (periodic_fbm_pow2(u, v, 4, 4, 2, 601) - 0.5) * 0.075;
    let warp_y = (periodic_fbm_pow2(u, v, 4, 4, 2, 613) - 0.5) * 0.075;
    let wu = wrap01(u + warp_x);
    let wv = wrap01(v + warp_y);

    // Subtle wheel/foot-wear longitudinal micro-ruts blended with broad compacted undulations.
    let ruts = periodic_fbm_pow2(wu, wv, 4, 8, 2, 641);
    let wear_groove = periodic_fbm_pow2(wu, wv, 8, 16, 2, 673);
    let grit = periodic_fbm_pow2(u, v, 16, 16, 2, 709);
    let fine_grit = periodic_fbm_pow2(u, v, 64, 64, 1, 733);

    // Two scales of scattered tiny stones/pebbles using fast single-pass jittered grids.
    let (peb_d1, peb_hash) = periodic_jitter_point_pow2(u, v, 16, 16, 0.56, 761);
    let peb_sel = smoothstep(0.50, 0.84, hash_to_unit_f32(peb_hash));
    let peb_mask = (1.0 - smoothstep(0.11, 0.27, peb_d1)) * peb_sel;

    let (gravel_d1, gravel_hash) = periodic_jitter_point_pow2(u, v, 32, 32, 0.62, 797);
    let gravel_sel = smoothstep(0.62, 0.90, hash_to_unit_f32(gravel_hash));
    let gravel_mask = (1.0 - smoothstep(0.12, 0.28, gravel_d1)) * gravel_sel;
    let stone_mask = peb_mask.max(gravel_mask * 0.72);

    // Kept in low-mid height (0.15..0.60) so dirt fills cobblestone mortar joints cleanly
    // while staying strictly below raised flagstone faces (0.62..0.96).
    let height = (0.18
        + ruts * 0.16
        + wear_groove * 0.08
        + grit * 0.08
        + (fine_grit - 0.5) * 0.035
        + peb_mask * 0.13
        + gravel_mask * 0.06)
        .clamp(0.15, 0.60);

    let damp_loam = [0.33, 0.25, 0.17];
    let ochre_earth = [0.50, 0.40, 0.28];
    let dry_dust = [0.61, 0.52, 0.38];
    let stone_var = hash_to_unit_f32(peb_hash.rotate_left(13));
    let pebble_col = lerp_rgb([0.45, 0.43, 0.40], [0.62, 0.57, 0.49], stone_var);

    let earth = lerp_rgb(
        damp_loam,
        ochre_earth,
        (ruts * 0.58 + wear_groove * 0.24 + grit * 0.18).clamp(0.0, 1.0),
    );
    let earth = lerp_rgb(
        earth,
        dry_dust,
        (smoothstep(0.54, 0.88, grit) * 0.40 + smoothstep(0.65, 0.92, fine_grit) * 0.15)
            .clamp(0.0, 0.55),
    );
    let albedo = lerp_rgb(earth, pebble_col, stone_mask * 0.80);
    let roughness = (0.95 - stone_mask * 0.14 - grit * 0.04).clamp(0.78, 0.96);
    let ao_bias = (0.70 + (height - 0.15) * 0.65 - peb_mask * 0.04).clamp(0.58, 1.0);

    LayerTexel {
        albedo,
        roughness,
        height,
        ao_bias,
    }
}

/// Evaluates seamless weathered medieval running-bond Ashlar rectangular granite flagstones
/// and pavers: staggered courses with organic jitter, chiseled beveled stone edges, per-stone
/// warm-grey/cool-slate/buff colour variation, multi-octave micro-pitted granite grain, and
/// dark ochre soil & moss packed deep inside recessed mortar joints (`0.04..0.18`) beneath
/// proud stone faces (`0.62..0.96`).
fn eval_cobblestone(u: f32, v: f32) -> LayerTexel {
    // 8 periodic Ashlar courses with slightly varied stone heights summing strictly to 1.0.
    const COURSE_EDGES: [f32; 9] = [0.0, 0.125, 0.240, 0.375, 0.495, 0.625, 0.740, 0.875, 1.0];
    const COLS: i32 = 5;

    // Subtle organic periodic edge warp gives hand-laid medieval masonry silhouettes.
    let warp_u = (periodic_fbm_pow2(u, v, 4, 4, 2, 811) - 0.5) * 0.020;
    let warp_v = (periodic_fbm_pow2(u, v, 4, 4, 2, 823) - 0.5) * 0.020;
    let wu = wrap01(u + warp_u);
    let wv = wrap01(v + warp_v);

    // Locate course index `ry` in `0..8`.
    let mut ry = ((wv * 8.0) as usize).min(7);
    while ry > 0 && wv < COURSE_EDGES[ry] {
        ry -= 1;
    }
    while ry < 7 && wv >= COURSE_EDGES[ry + 1] {
        ry += 1;
    }
    let y_lo = COURSE_EDGES[ry];
    let y_hi = COURSE_EDGES[ry + 1];
    let row_h = y_hi - y_lo;

    // Running-bond stagger + per-course organic offset.
    let row_hash = hash_u32(ry as i32, 31, 829);
    let row_shift =
        if (ry & 1) == 1 { 0.5 } else { 0.0 } + (hash_to_unit_f32(row_hash) - 0.5) * 0.36;
    let col_pos = wrap01(wu - row_shift / COLS as f32) * COLS as f32;

    // Jittered vertical stone joints create varied short setts and long rectangular flagstones.
    let joint_x = |c: i32| -> f32 {
        let cw = c.rem_euclid(COLS);
        let jh = hash_u32(cw, ry as i32, 853);
        c as f32 + (hash_to_unit_f32(jh) - 0.5) * 0.34
    };
    let base_c = (col_pos as i32).min(COLS - 1);
    let j_cur = joint_x(base_c);
    let j_next = joint_x(base_c + 1);
    let (stone_c, x_left, x_right) = if col_pos < j_cur {
        (base_c - 1, joint_x(base_c - 1), j_cur)
    } else if col_pos >= j_next {
        (base_c + 1, j_next, joint_x(base_c + 2))
    } else {
        (base_c, j_cur, j_next)
    };
    let stone_cx = stone_c.rem_euclid(COLS);
    let stone_hash = hash_u32(stone_cx, ry as i32, 877);

    // Express stone box half-extents and local offset in uniform course-height units.
    let scale_u = 8.0 / COLS as f32;
    let scale_v = 8.0;
    let hx = 0.5 * (x_right - x_left) * scale_u;
    let hy = 0.5 * row_h * scale_v;
    let lx = (col_pos - 0.5 * (x_left + x_right)) * scale_u;
    let ly = (wv - 0.5 * (y_lo + y_hi)) * scale_v;

    // Chiseled rounded-rectangle SDF (positive inward from flagstone perimeter).
    let corner_r = 0.12_f32.min(hx * 0.42).min(hy * 0.42);
    let qx = lx.abs() - (hx - corner_r);
    let qy = ly.abs() - (hy - corner_r);
    let sdf = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - corner_r;

    // Irregular hand-chiseled edge chipping along stone shoulders.
    let edge_chip = (periodic_fbm_pow2(u, v, 16, 16, 2, 881) - 0.5) * 0.058;
    let edge = (-sdf + edge_chip).max(0.0);

    // Crisp chiseled beveled shoulder separating recessed mortar seams from raised flagstone faces.
    let mortar_edge = 0.036;
    let bevel_end = 0.115;
    let stone_mask = smoothstep(mortar_edge, bevel_end, edge);

    let h0 = hash_to_unit_f32(stone_hash);
    let h1 = hash_to_unit_f32(stone_hash.rotate_left(11));
    let h2 = hash_to_unit_f32(stone_hash.rotate_left(23));
    let h3 = hash_to_unit_f32(stone_hash.rotate_left(7));

    // Multi-octave micro-pitted granite grain normals.
    let macro_granite = periodic_fbm_pow2(u, v, 8, 8, 2, 907);
    let micro_grain = periodic_fbm_pow2(u, v, 32, 32, 2, 919);
    let granite_pit_raw = periodic_fbm_pow2(u, v, 64, 64, 1, 941);
    let pitting = smoothstep(0.64, 0.90, granite_pit_raw);
    let moss_patch = periodic_fbm_pow2(u, v, 4, 4, 2, 967);

    // Recessed soil/moss mortar joints sit deep in 0.04..0.18; stone faces sit proud in 0.62..0.96.
    let mortar_h = (0.045 + micro_grain * 0.105 + moss_patch * 0.025).clamp(0.04, 0.18);
    let norm_lx = lx / hx.max(0.1);
    let norm_ly = ly / hy.max(0.1);
    let tilt = (h1 - 0.5) * 0.075 * norm_lx + (h2 - 0.5) * 0.075 * norm_ly;
    let crown = 1.0 - (norm_lx * norm_lx * 0.035 + norm_ly * norm_ly * 0.045);
    let cap_h =
        (0.69 + h0 * 0.20 + tilt + (macro_granite - 0.5) * 0.045 + (micro_grain - 0.5) * 0.035
            - pitting * 0.038)
            * crown;
    let cap_h = cap_h.clamp(0.62, 0.96);
    let height = mortar_h + (cap_h - mortar_h) * stone_mask;

    // Dark ochre soil & creeping moss packed inside recessed mortar joints.
    let dark_soil = [0.21, 0.18, 0.13];
    let damp_ochre = [0.29, 0.24, 0.16];
    let crevice_moss = [0.19, 0.26, 0.12];
    let soil_col = lerp_rgb(dark_soil, damp_ochre, micro_grain);
    let mortar_col = lerp_rgb(
        soil_col,
        crevice_moss,
        smoothstep(0.44, 0.76, moss_patch) * 0.75,
    );

    // Harmonious weathered medieval granite palette matching sunlit stone courtyards:
    // cool slate, weathered ashlar grey, warm grey-limestone, and subtle buff highlights.
    let weathered_slate = [0.38, 0.39, 0.41];
    let cool_granite = [0.46, 0.47, 0.48];
    let warm_ashlar = [0.53, 0.51, 0.47];
    let sunlit_buff = [0.58, 0.54, 0.48];

    let stone_base = if h0 < 0.28 {
        lerp_rgb(weathered_slate, cool_granite, h0 / 0.28)
    } else if h0 < 0.68 {
        lerp_rgb(cool_granite, warm_ashlar, (h0 - 0.28) / 0.40)
    } else {
        lerp_rgb(warm_ashlar, sunlit_buff, (h0 - 0.68) / 0.32)
    };
    let bevel_highlight = smoothstep(mortar_edge, bevel_end, edge)
        * (1.0 - smoothstep(bevel_end, bevel_end + 0.10, edge));
    let stone_lit = lerp_rgb(
        stone_base,
        [0.67, 0.65, 0.61],
        (bevel_highlight * 0.22 + (micro_grain - 0.48).max(0.0) * 0.22).clamp(0.0, 0.42),
    );
    // Subtle dark mineral pitting & edge weathering.
    let stone_col = lerp_rgb(
        stone_lit,
        [0.25, 0.25, 0.24],
        (pitting * 0.30 + (1.0 - macro_granite) * 0.10).clamp(0.0, 0.38),
    );
    let albedo = lerp_rgb(mortar_col, stone_col, stone_mask);

    // Worn granite faces vary smoothly in 0.55..0.88; soil/moss joints stay matte.
    let stone_rough = (0.57 + (1.0 - h3) * 0.18 + pitting * 0.10 + (1.0 - macro_granite) * 0.06)
        .clamp(0.55, 0.88);
    let mortar_rough = (0.90 + micro_grain * 0.06).clamp(0.88, 0.96);
    let roughness = mortar_rough + (stone_rough - mortar_rough) * stone_mask;
    let ao_bias = (0.30 + stone_mask * 0.70 - pitting * 0.08 * stone_mask).clamp(0.28, 1.0);

    LayerTexel {
        albedo,
        roughness,
        height,
        ao_bias,
    }
}

/// Evaluates seamless sharp fractured angular coastal limestone & shale strata with
/// stepped horizontal bedding cracks, organic ridged angular fractures, fine
/// mineral grit micro-normals, crevice AO darkening, and warm buff/slate banding.
fn eval_stratified_cliff_rock(u: f32, v: f32) -> LayerTexel {
    // Unequal organic sedimentary bedding shelves along V (maps to world Y on cliff walls).
    const STRATA_EDGES: [f32; 6] = [0.0, 0.21, 0.36, 0.61, 0.77, 1.0];

    let strata_warp = (periodic_fbm_pow2(u, v, 2, 2, 2, 1021) - 0.5) * 0.18
        + (periodic_fbm_pow2(u, v, 4, 4, 2, 1063) - 0.5) * 0.055;
    let sv = wrap01(v + strata_warp);

    let mut bi = ((sv * 5.0) as usize).min(4);
    while bi > 0 && sv < STRATA_EDGES[bi] {
        bi -= 1;
    }
    while bi < 4 && sv >= STRATA_EDGES[bi + 1] {
        bi += 1;
    }
    let bed_lo = STRATA_EDGES[bi];
    let bed_hi = STRATA_EDGES[bi + 1];
    let bed_frac = (sv - bed_lo) / (bed_hi - bed_lo).max(1e-4);
    let bed_hash = hash_u32(bi as i32, 19, 1103);
    let band_h = hash_to_unit_f32(bed_hash);

    // Multi-scale fractured limestone chip & angular facet relief.
    let warp_u = (periodic_fbm_pow2(u, v, 4, 4, 2, 1129) - 0.5) * 0.14;
    let warp_v = (periodic_fbm_pow2(u, v, 4, 4, 2, 1141) - 0.5) * 0.10;
    let fu = wrap01(u + warp_u);
    let fv = wrap01(v + warp_v);

    let chip = periodic_fbm_pow2(fu, fv, 16, 16, 2, 1217);
    let fine_grit = periodic_fbm_pow2(u, v, 64, 64, 1, 1277);

    // Crisp jagged horizontal bedding fissures (non-uniform width so ledges look natural).
    let bed_jagged = (chip - 0.5) * 0.095;
    let bed_crack_w = 0.055 + 0.045 * periodic_fbm_pow2(u, v, 8, 4, 1, 1153);
    let strata_crack = smoothstep(0.01, bed_crack_w, bed_frac + bed_jagged)
        * (1.0 - smoothstep(1.0 - bed_crack_w * 0.85, 0.99, bed_frac + bed_jagged));

    // Irregular angular ridged fissures (no regular brick grid — true organic limestone cleavage!).
    let ridge_a = (periodic_fbm_pow2(fu, fv, 4, 4, 3, 1163) - 0.5).abs() * 2.0;
    let ridge_b =
        (periodic_fbm_pow2(wrap01(u + v), wrap01(v - u), 4, 4, 2, 1187) - 0.5).abs() * 2.0;
    let fissure_a = smoothstep(0.035, 0.18, ridge_a);
    let fissure_b = 0.35 + 0.65 * smoothstep(0.025, 0.15, ridge_b);
    let angular_crack = fissure_a.min(fissure_b);

    // Stepped angular rock facets from ridged domain-warped elevation.
    let facet_a = 1.0 - (periodic_fbm_pow2(fu, fv, 8, 8, 2, 1229) - 0.5).abs() * 2.0;
    let shale_lam = ((sv * 18.0 + chip * 0.45) * TAU).sin() * 0.5 + 0.5;
    let crack_mask = (strata_crack * (0.32 + 0.68 * angular_crack)).clamp(0.0, 1.0);

    let shelf_step = (0.32
        + band_h * 0.22
        + facet_a * 0.22
        + chip * 0.15
        + shale_lam * 0.05
        + (fine_grit - 0.5) * 0.05)
        .clamp(0.22, 0.96);
    let height = (0.06 + shelf_step * crack_mask * 0.90).clamp(0.06, 0.96);

    // Coastal limestone & weathered shale palette: warm buff, cool weathered slate, pale edges.
    let crevice_col = [0.15, 0.14, 0.13];
    let cool_shale = [0.36, 0.38, 0.40];
    let warm_limestone = [0.52, 0.47, 0.39];
    let pale_ledge = [0.64, 0.60, 0.52];

    let mineral_mix = (band_h * 0.55 + facet_a * 0.45).clamp(0.0, 1.0);
    let band_col = lerp_rgb(cool_shale, warm_limestone, mineral_mix);
    let ledge_top = smoothstep(0.68, 0.94, bed_frac) * strata_crack;
    let rock_col = lerp_rgb(
        band_col,
        pale_ledge,
        (smoothstep(0.56, 0.88, facet_a) * 0.36
            + ledge_top * 0.22
            + (fine_grit - 0.55).max(0.0) * 0.14)
            .clamp(0.0, 0.52),
    );
    let albedo = lerp_rgb(crevice_col, rock_col, crack_mask);
    let roughness =
        (0.94 - crack_mask * 0.15 - (facet_a - 0.5) * 0.07 - ledge_top * 0.04).clamp(0.72, 0.94);
    let ao_bias = (0.28 + crack_mask * 0.72).clamp(0.26, 1.0);

    LayerTexel {
        albedo,
        roughness,
        height,
        ao_bias,
    }
}

/// Evaluates seamless fine coastal beach sand with shell flecks and gentle wave ripples.
fn eval_beach_sand(u: f32, v: f32) -> LayerTexel {
    let warp = (periodic_fbm_pow2(u, v, 2, 2, 2, 1321) - 0.5) * 0.52;
    let dune = periodic_fbm_pow2(u, v, 4, 4, 2, 1361);
    // Gentle asymmetric coastal wind/wave ripples blended with broad dune contour.
    let phase = (v * 4.0 + u * 1.0 + warp) * TAU;
    let ripple = (phase.sin() * 0.5 + 0.5) * 0.70 + ((phase * 2.0 - 0.55).sin() * 0.5 + 0.5) * 0.30;
    let grain = periodic_fbm_pow2(u, v, 32, 32, 2, 1381);
    let fine_sparkle = periodic_fbm_pow2(u, v, 64, 64, 1, 1423);

    // Scattered tiny shell flecks and rare dark basalt mineral grains.
    let (shell_d1, shell_hash) = periodic_jitter_point_pow2(u, v, 32, 32, 0.70, 1451);
    let shell_pick = hash_to_unit_f32(shell_hash);
    let shell_mask = (1.0 - smoothstep(0.06, 0.16, shell_d1)) * smoothstep(0.72, 0.92, shell_pick);
    let dark_speck =
        (1.0 - smoothstep(0.05, 0.14, shell_d1)) * (1.0 - smoothstep(0.04, 0.14, shell_pick));

    let height = (0.26
        + dune * 0.18
        + ripple * 0.09
        + grain * 0.07
        + (fine_sparkle - 0.5) * 0.025
        + shell_mask * 0.03)
        .clamp(0.18, 0.66);

    let trough_col = [0.68, 0.60, 0.47];
    let crest_col = [0.79, 0.72, 0.58];
    let damp_patch = [0.62, 0.54, 0.42];
    let shell_col = [0.90, 0.87, 0.79];
    let basalt_col = [0.38, 0.35, 0.30];

    let sand_base = lerp_rgb(
        trough_col,
        crest_col,
        (dune * 0.64 + ripple * 0.36).clamp(0.0, 1.0),
    );
    let sand = lerp_rgb(sand_base, damp_patch, (1.0 - dune) * 0.24);
    let sand = lerp_rgb(
        sand,
        shell_col,
        (shell_mask * 0.75 + smoothstep(0.76, 0.95, fine_sparkle) * 0.18).clamp(0.0, 0.85),
    );
    let albedo = lerp_rgb(sand, basalt_col, dark_speck * 0.45);
    let roughness = (0.90
        - ripple * 0.04
        - dune * 0.04
        - shell_mask * 0.08
        - smoothstep(0.78, 0.95, fine_sparkle) * 0.04)
        .clamp(0.76, 0.92);
    let ao_bias = (0.91 + ripple * 0.06 + dune * 0.03).clamp(0.86, 1.0);

    LayerTexel {
        albedo,
        roughness,
        height,
        ao_bias,
    }
}

/// Wraps a coordinate strictly into `[0.0, 1.0)` without integer division.
#[inline(always)]
fn wrap01(x: f32) -> f32 {
    let f = x - x.floor();
    if f >= 1.0 {
        0.0
    } else {
        f
    }
}

/// Fast single-pass periodic jittered feature-point lookup on a power-of-two cell grid.
/// Returns `(distance_to_closest_feature, feature_cell_hash)`.
#[inline]
fn periodic_jitter_point_pow2(
    u: f32,
    v: f32,
    cells_x: u32,
    cells_y: u32,
    jitter: f32,
    seed: u32,
) -> (f32, u32) {
    let mask_x = cells_x - 1;
    let mask_y = cells_y - 1;
    let px = wrap01(u) * cells_x as f32;
    let py = wrap01(v) * cells_y as f32;
    let bx = px as i32;
    let by = py as i32;
    let fx = px - bx as f32;
    let fy = py - by as f32;

    let mut min_d2 = f32::INFINITY;
    let mut best_hash = 0_u32;
    for oy in -1..=1_i32 {
        let cy = ((by + oy) as u32 & mask_y) as i32;
        for ox in -1..=1_i32 {
            let cx = ((bx + ox) as u32 & mask_x) as i32;
            let h = hash_u32(cx, cy, seed);
            let jx = (hash_to_unit_f32(h) - 0.5) * jitter;
            let jy = (hash_to_unit_f32(h.rotate_left(15)) - 0.5) * jitter;
            let rx = ox as f32 + 0.5 + jx - fx;
            let ry = oy as f32 + 0.5 + jy - fy;
            let d2 = rx * rx + ry * ry;
            if d2 < min_d2 {
                min_d2 = d2;
                best_hash = h;
            }
        }
    }
    (min_d2.sqrt(), best_hash)
}

/// Fast seamless periodic 2D lattice gradient noise in `[-1.0, 1.0]` for power-of-two periods.
#[inline]
fn periodic_gradient_noise_pow2(u: f32, v: f32, period_x: u32, period_y: u32, seed: u32) -> f32 {
    let mask_x = period_x - 1;
    let mask_y = period_y - 1;
    let px = u * period_x as f32;
    let py = v * period_y as f32;
    let ix = px as u32;
    let iy = py as u32;
    let x0 = ix & mask_x;
    let x1 = (x0 + 1) & mask_x;
    let y0 = iy & mask_y;
    let y1 = (y0 + 1) & mask_y;
    let fx = px - ix as f32;
    let fy = py - iy as f32;
    let sx = quintic_fade(fx);
    let sy = quintic_fade(fy);

    let g00 = GRADIENTS_2D[(hash_u32(x0 as i32, y0 as i32, seed) & 15) as usize];
    let g10 = GRADIENTS_2D[(hash_u32(x1 as i32, y0 as i32, seed) & 15) as usize];
    let g01 = GRADIENTS_2D[(hash_u32(x0 as i32, y1 as i32, seed) & 15) as usize];
    let g11 = GRADIENTS_2D[(hash_u32(x1 as i32, y1 as i32, seed) & 15) as usize];

    let n00 = g00[0] * fx + g00[1] * fy;
    let n10 = g10[0] * (fx - 1.0) + g10[1] * fy;
    let n01 = g01[0] * fx + g01[1] * (fy - 1.0);
    let n11 = g11[0] * (fx - 1.0) + g11[1] * (fy - 1.0);

    let nx0 = n00 + (n10 - n00) * sx;
    let nx1 = n01 + (n11 - n01) * sx;
    ((nx0 + (nx1 - nx0) * sy) * SQRT_2).clamp(-1.0, 1.0)
}

/// Fast seamless periodic 2D fBm mapped onto `[0.0, 1.0]` for power-of-two base periods.
#[inline]
fn periodic_fbm_pow2(u: f32, v: f32, base_px: u32, base_py: u32, octaves: u32, seed: u32) -> f32 {
    let wu = wrap01(u);
    let wv = wrap01(v);
    let mut sum = 0.0_f32;
    let mut amp = 1.0_f32;
    let mut norm = 0.0_f32;
    let mut px = base_px.max(1);
    let mut py = base_py.max(1);
    for oct in 0..octaves.clamp(1, 6) {
        let oct_seed = seed.wrapping_add(oct.wrapping_mul(1_307));
        sum += periodic_gradient_noise_pow2(wu, wv, px, py, oct_seed) * amp;
        norm += amp;
        amp *= 0.5;
        px = px.saturating_mul(2);
        py = py.saturating_mul(2);
    }
    if norm > 0.0 {
        ((sum / norm) * 0.5 + 0.5).clamp(0.0, 1.0)
    } else {
        0.5
    }
}

/// Seamless periodic 2D lattice gradient noise in `[-1.0, 1.0]` for arbitrary periods.
fn periodic_gradient_noise(u: f32, v: f32, period_x: i32, period_y: i32, seed: u32) -> f32 {
    let px = wrap01(u) * period_x as f32;
    let py = wrap01(v) * period_y as f32;
    let x0 = (px as i32).min(period_x - 1);
    let y0 = (py as i32).min(period_y - 1);
    let x1 = if x0 + 1 < period_x { x0 + 1 } else { 0 };
    let y1 = if y0 + 1 < period_y { y0 + 1 } else { 0 };
    let fx = px - x0 as f32;
    let fy = py - y0 as f32;
    let sx = quintic_fade(fx);
    let sy = quintic_fade(fy);

    let g00 = GRADIENTS_2D[(hash_u32(x0, y0, seed) & 15) as usize];
    let g10 = GRADIENTS_2D[(hash_u32(x1, y0, seed) & 15) as usize];
    let g01 = GRADIENTS_2D[(hash_u32(x0, y1, seed) & 15) as usize];
    let g11 = GRADIENTS_2D[(hash_u32(x1, y1, seed) & 15) as usize];

    let n00 = g00[0] * fx + g00[1] * fy;
    let n10 = g10[0] * (fx - 1.0) + g10[1] * fy;
    let n01 = g01[0] * fx + g01[1] * (fy - 1.0);
    let n11 = g11[0] * (fx - 1.0) + g11[1] * (fy - 1.0);

    let nx0 = n00 + (n10 - n00) * sx;
    let nx1 = n01 + (n11 - n01) * sx;
    ((nx0 + (nx1 - nx0) * sy) * SQRT_2).clamp(-1.0, 1.0)
}

/// Seamless periodic 2D fBm mapped onto `[0.0, 1.0]`.
fn periodic_fbm(u: f32, v: f32, base_px: i32, base_py: i32, octaves: u32, seed: u32) -> f32 {
    let mut sum = 0.0_f32;
    let mut amp = 1.0_f32;
    let mut norm = 0.0_f32;
    let mut px = base_px.max(1);
    let mut py = base_py.max(1);
    for oct in 0..octaves.clamp(1, 6) {
        let oct_seed = seed.wrapping_add(oct.wrapping_mul(1_307));
        sum += periodic_gradient_noise(u, v, px, py, oct_seed) * amp;
        norm += amp;
        amp *= 0.5;
        px = px.saturating_mul(2);
        py = py.saturating_mul(2);
    }
    if norm > 0.0 {
        ((sum / norm) * 0.5 + 0.5).clamp(0.0, 1.0)
    } else {
        0.5
    }
}

/// Minimum Euclidean distance from `p` to a polyline of 2D vertices.
fn distance_to_polyline(p: [f32; 2], points: &[[f32; 2]]) -> f32 {
    if points.len() == 1 {
        return (p[0] - points[0][0]).hypot(p[1] - points[0][1]);
    }
    let mut best = f32::INFINITY;
    for pair in points.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let abx = b[0] - a[0];
        let abz = b[1] - a[1];
        let len_sq = abx * abx + abz * abz;
        let t = if len_sq > 1e-8 {
            (((p[0] - a[0]) * abx + (p[1] - a[1]) * abz) / len_sq).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let cx = a[0] + abx * t;
        let cz = a[1] + abz * t;
        best = best.min((p[0] - cx).hypot(p[1] - cz));
    }
    best
}

/// Quintic Perlin fade curve with zero first and second derivatives at endpoints.
fn quintic_fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Smooth cubic Hermite interpolation between `edge0` and `edge1`.
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let span = (edge1 - edge0).max(1e-6);
    let t = ((x - edge0) / span).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Linearly interpolates two RGB triples.
fn lerp_rgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// Converts a `[0, 1]` scalar to an RGBA8 byte.
fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Normalizes 4 non-negative weights to sum to `1.0` (fallback `[1, 0, 0, 0]`).
fn normalize_weights4(weights: [f32; 4]) -> [f32; 4] {
    let mut w = [0.0_f32; 4];
    let mut sum = 0.0_f32;
    for i in 0..4 {
        let v = if weights[i].is_finite() {
            weights[i].max(0.0)
        } else {
            0.0
        };
        w[i] = v;
        sum += v;
    }
    if sum <= 1e-6 {
        return [1.0, 0.0, 0.0, 0.0];
    }
    for v in &mut w {
        *v /= sum;
    }
    w
}

/// Quantizes 4 normalized splat weights to RGBA8 bytes that sum cleanly to `255`.
fn encode_splat_rgba(weights: [f32; 4]) -> [u8; 4] {
    let w = normalize_weights4(weights);
    let mut scaled = [0.0_f32; 4];
    let mut floors = [0_u16; 4];
    let mut sum: u16 = 0;
    for i in 0..4 {
        scaled[i] = w[i] * 255.0;
        floors[i] = scaled[i].floor() as u16;
        sum += floors[i];
    }
    // Distribute remaining 1..=3 units to the channels with the largest fractional parts.
    let mut remainder = 255_u16.saturating_sub(sum);
    let mut used = [false; 4];
    while remainder > 0 {
        let mut best_idx = 0;
        let mut best_frac = -1.0_f32;
        for i in 0..4 {
            if used[i] {
                continue;
            }
            let frac = scaled[i] - floors[i] as f32;
            if frac > best_frac {
                best_frac = frac;
                best_idx = i;
            }
        }
        floors[best_idx] += 1;
        used[best_idx] = true;
        remainder -= 1;
    }
    [
        floors[0] as u8,
        floors[1] as u8,
        floors[2] as u8,
        floors[3] as u8,
    ]
}

/// Decodes an RGBA8 splat texel back into normalized `[f32; 4]` weights.
fn decode_splat_rgba(px: [u8; 4]) -> [f32; 4] {
    normalize_weights4([
        f32::from(px[0]) / 255.0,
        f32::from(px[1]) / 255.0,
        f32::from(px[2]) / 255.0,
        f32::from(px[3]) / 255.0,
    ])
}

/// Bilinearly samples a tightly packed RGBA8 texture using pre-wrapped corner coordinates.
#[cfg(any(feature = "viewport", test))]
#[allow(clippy::too_many_arguments)]
fn sample_rgba_bilinear_wrap(
    rgba: &[u8],
    res: usize,
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
    tx: f32,
    ty: f32,
) -> [f32; 4] {
    let (chunks, _) = rgba.as_chunks::<4>();
    let c00 = chunks[y0 * res + x0];
    let c10 = chunks[y0 * res + x1];
    let c01 = chunks[y1 * res + x0];
    let c11 = chunks[y1 * res + x1];
    let mut out = [0.0_f32; 4];
    for i in 0..4 {
        let v00 = f32::from(c00[i]) / 255.0;
        let v10 = f32::from(c10[i]) / 255.0;
        let v01 = f32::from(c01[i]) / 255.0;
        let v11 = f32::from(c11[i]) / 255.0;
        let hx0 = v00 + (v10 - v00) * tx;
        let hx1 = v01 + (v11 - v01) * tx;
        out[i] = hx0 + (hx1 - hx0) * ty;
    }
    out
}

/// Downsamples an RGBA8 albedo+roughness mip level by 2× (sRGB-aware RGB, linear A).
#[cfg(feature = "viewport")]
pub(crate) fn downsample_albedo_roughness_mip(src: &[u8], src_res: u32) -> (Vec<u8>, u32) {
    let dst_res = (src_res / 2).max(1) as usize;
    let sres = src_res as usize;
    let (chunks, _) = src.as_chunks::<4>();
    let mut dst = vec![0_u8; dst_res * dst_res * 4];
    let (dst_chunks, _) = dst.as_chunks_mut::<4>();

    for dy in 0..dst_res {
        let sy0 = (dy * 2) % sres;
        let sy1 = (sy0 + 1) % sres;
        for dx in 0..dst_res {
            let sx0 = (dx * 2) % sres;
            let sx1 = (sx0 + 1) % sres;
            let samples = [
                chunks[sy0 * sres + sx0],
                chunks[sy0 * sres + sx1],
                chunks[sy1 * sres + sx0],
                chunks[sy1 * sres + sx1],
            ];
            let mut lin = [0.0_f32; 3];
            let mut rough = 0.0_f32;
            for px in samples {
                for c in 0..3 {
                    lin[c] += srgb_to_linear(f32::from(px[c]) / 255.0);
                }
                rough += f32::from(px[3]) / 255.0;
            }
            dst_chunks[dy * dst_res + dx] = [
                to_u8(linear_to_srgb(lin[0] * 0.25)),
                to_u8(linear_to_srgb(lin[1] * 0.25)),
                to_u8(linear_to_srgb(lin[2] * 0.25)),
                to_u8(rough * 0.25),
            ];
        }
    }
    (dst, dst_res as u32)
}

/// Downsamples an RGBA8 normal+AO+height mip level by 2× (renormalizing tangent normals).
#[cfg(feature = "viewport")]
pub(crate) fn downsample_normal_height_mip(src: &[u8], src_res: u32) -> (Vec<u8>, u32) {
    let dst_res = (src_res / 2).max(1) as usize;
    let sres = src_res as usize;
    let (chunks, _) = src.as_chunks::<4>();
    let mut dst = vec![0_u8; dst_res * dst_res * 4];
    let (dst_chunks, _) = dst.as_chunks_mut::<4>();

    for dy in 0..dst_res {
        let sy0 = (dy * 2) % sres;
        let sy1 = (sy0 + 1) % sres;
        for dx in 0..dst_res {
            let sx0 = (dx * 2) % sres;
            let sx1 = (sx0 + 1) % sres;
            let samples = [
                chunks[sy0 * sres + sx0],
                chunks[sy0 * sres + sx1],
                chunks[sy1 * sres + sx0],
                chunks[sy1 * sres + sx1],
            ];
            let mut n_sum = Vec3::ZERO;
            let mut ao_sum = 0.0_f32;
            let mut h_sum = 0.0_f32;
            for px in samples {
                let nx = (f32::from(px[0]) / 255.0) * 2.0 - 1.0;
                let ny = (f32::from(px[1]) / 255.0) * 2.0 - 1.0;
                let nz = (1.0 - nx * nx - ny * ny).max(0.04).sqrt();
                n_sum += Vec3::new(nx, ny, nz);
                ao_sum += f32::from(px[2]) / 255.0;
                h_sum += f32::from(px[3]) / 255.0;
            }
            let n = n_sum.normalize_or_zero();
            let n = if n.length_squared() > 1e-4 {
                n
            } else {
                Vec3::Z
            };
            dst_chunks[dy * dst_res + dx] = [
                to_u8(n.x * 0.5 + 0.5),
                to_u8(n.y * 0.5 + 0.5),
                to_u8(ao_sum * 0.25),
                to_u8(h_sum * 0.25),
            ];
        }
    }
    (dst, dst_res as u32)
}

#[cfg(feature = "viewport")]
fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(feature = "viewport")]
fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Deterministic avalanche integer hash for 2D grid coordinates and a seed.
fn hash_u32(x: i32, y: i32, seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x27d4_eb2d)
        ^ (y as u32).wrapping_mul(0x1656_67b1)
        ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^ (h >> 16)
}

/// Maps a 32-bit hash uniformly onto `[0.0, 1.0)`.
fn hash_to_unit_f32(h: u32) -> f32 {
    ((h >> 8) as f32) * (1.0 / 16_777_216.0)
}

/// Minimal deterministic FNV-1a 64-bit hasher for material cache invalidation.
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

    fn finish(self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain::Terrain;

    #[test]
    fn height_blend_keeps_cobblestone_caps_and_fills_mortar_with_dirt() {
        // Road margin: 45% sandy dirt, 55% cobblestone; grass & cliff unpainted (0%).
        let splat = [0.0, 0.45, 0.55, 0.0];
        let sharpness = 0.12;

        // On a raised stone cap (cobble height = 0.85, dirt height = 0.35), cobblestone dominates.
        let cap_w = height_blend_weights(splat, [0.95, 0.35, 0.85, 0.95], sharpness);
        assert!((cap_w.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        assert_eq!(cap_w[0], 0.0, "unpainted grass must never bleed in");
        assert_eq!(cap_w[3], 0.0, "unpainted cliff must never bleed in");
        assert!(
            cap_w[2] > 0.99,
            "stone cap must resolve to cobblestone, got {cap_w:?}"
        );

        // In a deep mortar crevice (cobble height = 0.10, dirt height = 0.38), dirt fills the grout!
        let mortar_w = height_blend_weights(splat, [0.95, 0.38, 0.10, 0.95], sharpness);
        assert!((mortar_w.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        assert_eq!(mortar_w[0], 0.0, "unpainted grass must never bleed in");
        assert!(
            mortar_w[1] > 0.99,
            "mortar crevice must resolve to dirt, got {mortar_w:?}"
        );

        // Pure single-layer splat never leaks other layers even at max sharpness.
        let pure = height_blend_weights([1.0, 0.0, 0.0, 0.0], [0.05, 0.95, 0.95, 0.95], 1.0);
        assert_eq!(pure, [1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn triplanar_axis_weights_normalize_and_sharpen_dominant_axis() {
        let up = triplanar_axis_weights(Vec3::Y, 4.0);
        assert!((up[1] - 1.0).abs() < 1e-5);
        assert!(up[0].abs() < 1e-5 && up[2].abs() < 1e-5);

        let cliff_x = triplanar_axis_weights(Vec3::new(0.95, 0.31, 0.0).normalize(), 4.0);
        assert!((cliff_x.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        assert!(
            cliff_x[0] > 0.95,
            "steep X-facing cliff should project mostly along YZ plane, got {cliff_x:?}"
        );

        // Higher sharpness concentrates weight further on the dominant axis.
        let diag = Vec3::new(0.8, 0.6, 0.0).normalize();
        let soft = triplanar_axis_weights(diag, 1.0);
        let crisp = triplanar_axis_weights(diag, 8.0);
        assert!(crisp[0] > soft[0]);
        assert!((crisp.iter().sum::<f32>() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn synthesized_presets_are_valid_seamless_and_distinct() {
        let presets = [
            TerrainLayerPreset::MossyGrass,
            TerrainLayerPreset::SandyDirt,
            TerrainLayerPreset::Cobblestone,
            TerrainLayerPreset::StratifiedCliffRock,
            TerrainLayerPreset::BeachSand,
        ];

        for preset in presets {
            let tex = TerrainLayerTextures::synthesize(preset, 64);
            assert!(tex.is_valid(), "{preset:?} textures must be valid");
            assert_eq!(tex.resolution, 64);
            assert_eq!(tex.albedo_roughness_rgba.len(), 64 * 64 * 4);
            assert_eq!(tex.normal_height_rgba.len(), 64 * 64 * 4);

            // Deterministic repeat generation matches byte-for-byte.
            assert_eq!(tex, TerrainLayerTextures::synthesize(preset, 64));

            // Seamless wrap check: left/right and top/bottom seams must match interior neighbor
            // gradients (no step discontinuity at tile edges).
            let res = tex.resolution as usize;
            let mut h_seam_diff = 0.0_f32;
            let mut v_seam_diff = 0.0_f32;
            let mut h_interior_diff = 0.0_f32;
            let mut v_interior_diff = 0.0_f32;
            for i in 0..res {
                let left = f32::from(tex.normal_height_rgba[(i * res) * 4 + 3]) / 255.0;
                let right = f32::from(tex.normal_height_rgba[(i * res + res - 1) * 4 + 3]) / 255.0;
                h_seam_diff += (left - right).abs();

                let top = f32::from(tex.normal_height_rgba[i * 4 + 3]) / 255.0;
                let bottom =
                    f32::from(tex.normal_height_rgba[((res - 1) * res + i) * 4 + 3]) / 255.0;
                v_seam_diff += (top - bottom).abs();

                let mid = res / 2;
                let hm0 = f32::from(tex.normal_height_rgba[(i * res + mid - 1) * 4 + 3]) / 255.0;
                let hm1 = f32::from(tex.normal_height_rgba[(i * res + mid) * 4 + 3]) / 255.0;
                h_interior_diff += (hm1 - hm0).abs();

                let vm0 = f32::from(tex.normal_height_rgba[((mid - 1) * res + i) * 4 + 3]) / 255.0;
                let vm1 = f32::from(tex.normal_height_rgba[(mid * res + i) * 4 + 3]) / 255.0;
                v_interior_diff += (vm1 - vm0).abs();
            }
            let mean_h_seam = h_seam_diff / res as f32;
            let mean_v_seam = v_seam_diff / res as f32;
            let mean_h_int = h_interior_diff / res as f32;
            let mean_v_int = v_interior_diff / res as f32;
            assert!(
                mean_h_seam <= mean_h_int * 2.5 + 0.05 && mean_v_seam <= mean_v_int * 2.5 + 0.05,
                "{preset:?} seams must stay continuous relative to interior gradients \
                 (h_seam={mean_h_seam}, h_int={mean_h_int}, v_seam={mean_v_seam}, v_int={mean_v_int})"
            );

            // Exact mathematical periodicity: f(u + 1, v) == f(u, v) and f(u, v + 1) == f(u, v).
            for sample_i in 0..8 {
                let u = sample_i as f32 * 0.13 + 0.02;
                let v = sample_i as f32 * 0.11 + 0.05;
                let eval = |su: f32, sv: f32| match preset {
                    TerrainLayerPreset::MossyGrass => eval_mossy_grass(su, sv),
                    TerrainLayerPreset::SandyDirt => eval_sandy_dirt(su, sv),
                    TerrainLayerPreset::Cobblestone => eval_cobblestone(su, sv),
                    TerrainLayerPreset::StratifiedCliffRock => eval_stratified_cliff_rock(su, sv),
                    TerrainLayerPreset::BeachSand => eval_beach_sand(su, sv),
                };
                let base = eval(u, v);
                let shift_u = eval(u + 1.0, v);
                let shift_v = eval(u, v + 1.0);
                assert!(
                    (base.height - shift_u.height).abs() < 1e-4
                        && (base.height - shift_v.height).abs() < 1e-4,
                    "{preset:?} must be strictly 1-periodic in height"
                );
            }
        }

        // Cobblestone specifically has both deep mortar crevices (<= 0.20) and proud stone caps (>= 0.65).
        let cobble = TerrainLayerTextures::synthesize(TerrainLayerPreset::Cobblestone, 128);
        let (nh_chunks, _) = cobble.normal_height_rgba.as_chunks::<4>();
        let mut min_h = 1.0_f32;
        let mut max_h = 0.0_f32;
        let mut mortar_count = 0_usize;
        let mut cap_count = 0_usize;
        for px in nh_chunks {
            let h = f32::from(px[3]) / 255.0;
            min_h = min_h.min(h);
            max_h = max_h.max(h);
            if h <= 0.22 {
                mortar_count += 1;
            }
            if h >= 0.65 {
                cap_count += 1;
            }
        }
        assert!(
            min_h <= 0.20 && max_h >= 0.72,
            "cobblestone height range should span deep mortar to raised caps: min={min_h}, max={max_h}"
        );
        assert!(
            mortar_count > 100 && cap_count > 1000,
            "cobblestone should have both mortar crevices ({mortar_count}) and raised stone caps ({cap_count})"
        );
    }

    #[test]
    fn splat_paint_circle_and_polyline_road_preserve_normalization() {
        let mut splat = TerrainSplatMap::uniform(64, [1.0, 0.0, 0.0, 0.0]);
        assert!((splat.sample_weights(0.5, 0.5)[0] - 1.0).abs() < 1e-4);

        // Paint a cobblestone plaza at origin.
        splat.paint_circle(64.0, [0.0, 0.0], 6.0, 0.5, 2, 1.0);
        let center = splat.sample_weights(0.5, 0.5);
        assert!((center.iter().sum::<f32>() - 1.0).abs() < 1e-4);
        assert!(
            center[2] > 0.95,
            "circle center should be cobblestone, got {center:?}"
        );
        let corner = splat.sample_weights(0.02, 0.02);
        assert!(
            corner[0] > 0.95,
            "far corner should remain grass, got {corner:?}"
        );

        // Paint a road with dirt shoulders along z = 0 from x = -20 to +20.
        let mut road_splat = TerrainSplatMap::uniform(64, [1.0, 0.0, 0.0, 0.0]);
        road_splat.paint_polyline_road(64.0, &[[-20.0, 0.0], [20.0, 0.0]], 2.5, 2.0, 2, 1);

        let road_center = road_splat.sample_weights(0.5, 0.5);
        assert!(
            road_center[2] > 0.80,
            "road centerline should be cobblestone-dominant, got {road_center:?}"
        );
        // Shoulder (~3.3m off centerline: v = 0.5 + 3.3 / 64.0) should carry dirt shoulder.
        let shoulder = road_splat.sample_weights(0.5, 0.5 + 3.3 / 64.0);
        assert!(
            shoulder[1] > 0.35,
            "road shoulder should blend sandy dirt, got {shoulder:?}"
        );
        // Far off-road stays grass.
        let meadow = road_splat.sample_weights(0.5, 0.9);
        assert!(
            meadow[0] > 0.95,
            "off-road meadow should remain grass, got {meadow:?}"
        );

        // Every texel stays normalized (sum of RGBA == 255).
        let (chunks, _) = road_splat.weights_rgba.as_chunks::<4>();
        for px in chunks {
            let sum: u16 = px.iter().map(|&b| u16::from(b)).sum();
            assert_eq!(sum, 255, "splat texel must sum to 255, got {px:?}");
        }
    }

    #[test]
    fn splat_from_terrain_rules_assigns_grass_dirt_and_cliff_rock() {
        let mut terrain = Terrain {
            size: 32.0,
            resolution: 33,
            rock_slope: 0.25,
            ..Terrain::default()
        };
        let res = terrain.resolution as usize;
        let half = terrain.size * 0.5;
        let mut grid = Vec::with_capacity(res * res);
        for _iz in 0..res {
            for ix in 0..res {
                let x = -half + (ix as f32 / (res - 1) as f32) * terrain.size;
                let h = if x < -4.0 {
                    0.0
                } else if x < 0.0 {
                    (x + 4.0) * 1.5
                } else {
                    6.0
                };
                grid.push(h);
            }
        }
        terrain.heights = Some(grid);

        let splat = TerrainSplatMap::from_terrain_rules(&terrain, 32);
        let low_shore = splat.sample_weights(0.1, 0.5);
        let cliff_wall = splat.sample_weights((-2.0 / 32.0) + 0.5, 0.5);
        let high_meadow = splat.sample_weights(0.85, 0.5);

        assert!(
            low_shore[1] > 0.65,
            "low elevation shore should be dirt/sand, got {low_shore:?}"
        );
        assert!(
            cliff_wall[3] > 0.85,
            "steep cliff wall should be rock layer 3, got {cliff_wall:?}"
        );
        assert!(
            high_meadow[0] > 0.70,
            "flat upper meadow should be grass layer 0, got {high_meadow:?}"
        );
    }

    #[test]
    fn material_stack_fingerprint_detects_edits_and_roundtrips_json() {
        let mut stack = TerrainMaterialStack::crpg_coastal_village(32);
        let fp0 = stack.fingerprint();
        assert_eq!(fp0, stack.fingerprint());

        stack.splat.paint_circle(64.0, [0.0, 0.0], 4.0, 0.5, 2, 1.0);
        let fp1 = stack.fingerprint();
        assert_ne!(fp0, fp1, "painting splat must change fingerprint");

        stack.blend_sharpness = 0.25;
        let fp2 = stack.fingerprint();
        assert_ne!(fp1, fp2, "changing blend sharpness must change fingerprint");

        let json = serde_json::to_string(&stack).expect("serialize TerrainMaterialStack");
        let back: TerrainMaterialStack =
            serde_json::from_str(&json).expect("deserialize TerrainMaterialStack");
        assert_eq!(stack, back);
        assert_eq!(back.fingerprint(), fp2);

        let cove = TerrainMaterialStack::coastal_beach_cove(32);
        assert_eq!(cove.layers[1].preset, TerrainLayerPreset::BeachSand);
    }

    #[test]
    fn resized_custom_textures_preserve_validity_and_unit_normals() {
        let src = TerrainLayerTextures::synthesize(TerrainLayerPreset::Cobblestone, 32);
        let up = src.resized(64);
        assert!(up.is_valid());
        assert_eq!(up.resolution, 64);
        let (nh, _) = up.normal_height_rgba.as_chunks::<4>();
        for px in nh {
            let nx = (f32::from(px[0]) / 255.0) * 2.0 - 1.0;
            let ny = (f32::from(px[1]) / 255.0) * 2.0 - 1.0;
            assert!(
                nx * nx + ny * ny <= 1.02,
                "resampled normal XY length must stay <= 1: ({nx}, {ny})"
            );
        }
    }

    #[test]
    fn high_res_512_synthesis_and_max_tile_resolution_1024() {
        let mut stack = TerrainMaterialStack::crpg_coastal_village(32);
        stack.tile_resolution = 512;
        assert_eq!(stack.effective_tile_resolution(), 512);
        stack.tile_resolution = 1024;
        assert_eq!(stack.effective_tile_resolution(), 1024);
        stack.tile_resolution = 4096;
        assert_eq!(stack.effective_tile_resolution(), 1024);

        let cobble = TerrainLayerTextures::synthesize(TerrainLayerPreset::Cobblestone, 512);
        assert!(cobble.is_valid());
        assert_eq!(cobble.resolution, 512);
        assert_eq!(cobble.albedo_roughness_rgba.len(), 512 * 512 * 4);
        assert_eq!(cobble.normal_height_rgba.len(), 512 * 512 * 4);

        let (nh_chunks, _) = cobble.normal_height_rgba.as_chunks::<4>();
        let (ar_chunks, _) = cobble.albedo_roughness_rgba.as_chunks::<4>();
        let mut mortar_count = 0_usize;
        let mut cap_count = 0_usize;
        let mut min_rough = 1.0_f32;
        let mut max_rough = 0.0_f32;
        for (nh, ar) in nh_chunks.iter().zip(ar_chunks.iter()) {
            let h = f32::from(nh[3]) / 255.0;
            let r = f32::from(ar[3]) / 255.0;
            if h <= 0.18 {
                mortar_count += 1;
            }
            if h >= 0.62 {
                cap_count += 1;
                min_rough = min_rough.min(r);
                max_rough = max_rough.max(r);
            }
        }
        assert!(
            mortar_count > 10_000 && cap_count > 120_000,
            "512px ashlar cobblestone must have crisp mortar joints ({mortar_count}) and proud faces ({cap_count})"
        );
        assert!(
            min_rough >= 0.54 && max_rough <= 0.90 && (max_rough - min_rough) > 0.12,
            "stone faces must span realistic granite roughness variation: [{min_rough}, {max_rough}]"
        );
    }

    #[test]
    fn pom_and_anti_tiling_defaults_presets_fingerprint_and_serde_compat() {
        let def = TerrainMaterialStack::default();
        assert_eq!(def.parallax_scale, 0.0);
        assert_eq!(def.anti_tiling, 0.0);

        let village = TerrainMaterialStack::crpg_coastal_village(64);
        assert!((village.parallax_scale - 0.045).abs() < 1e-6);
        assert!((village.anti_tiling - 0.85).abs() < 1e-6);

        let mut edited = village.clone();
        let fp0 = edited.fingerprint();
        edited.parallax_scale = 0.08;
        let fp1 = edited.fingerprint();
        assert_ne!(fp0, fp1, "changing parallax_scale must change fingerprint");
        edited.anti_tiling = 0.25;
        let fp2 = edited.fingerprint();
        assert_ne!(fp1, fp2, "changing anti_tiling must change fingerprint");

        // Legacy JSON missing `parallax_scale` and `anti_tiling` must deserialize cleanly to 0.0.
        let mut legacy_val = serde_json::to_value(&village).expect("to_value");
        let obj = legacy_val.as_object_mut().expect("JSON object");
        obj.remove("parallax_scale");
        obj.remove("anti_tiling");
        let parsed: TerrainMaterialStack =
            serde_json::from_value(legacy_val).expect("deserialize legacy TerrainMaterialStack");
        assert_eq!(parsed.parallax_scale, 0.0);
        assert_eq!(parsed.anti_tiling, 0.0);
    }
}
