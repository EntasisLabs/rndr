//! Procedural and sculptable heightfield terrain with wind-animated instanced foliage.

#[cfg(any(feature = "viewport", test))]
use std::f32::consts::TAU;

use glam::Vec3;
use rndr_core::Color;
#[cfg(feature = "viewport")]
use rndr_render::wgpu;
use serde::{Deserialize, Serialize};

/// Maximum grid resolution along each axis, keeping terrain vertex and index buffers
/// well within portable GPU buffer size limits.
pub const MAX_TERRAIN_RESOLUTION: u32 = 512;

/// Maximum number of foliage instances scattered across a single terrain patch.
#[cfg(any(feature = "viewport", test))]
const MAX_FOLIAGE_INSTANCES: usize = 12_000;

/// Linear PBR roughness values for the three terrain splat materials.
#[cfg(any(feature = "viewport", test))]
const GRASS_ROUGHNESS: f32 = 0.82;
#[cfg(any(feature = "viewport", test))]
const ROCK_ROUGHNESS: f32 = 0.90;
#[cfg(any(feature = "viewport", test))]
const SNOW_ROUGHNESS: f32 = 0.48;

/// Vertices per procedural foliage tuft (2 crossed 3-segment blades × 15 vertices).
#[cfg(feature = "viewport")]
pub(crate) const FOLIAGE_TUFT_VERTICES: u32 = 30;

/// Sixteen evenly distributed 2D unit gradient vectors for smooth lattice gradient noise.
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

/// Wind-animated instanced foliage scattered across a [`Terrain`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Foliage {
    /// Approximate instances per square world unit on eligible grass slopes.
    pub density: f32,
    /// Mean blade height in world units.
    pub blade_height: f32,
    /// Horizontal wind sway amplitude.
    pub wind_strength: f32,
    /// Animation phase in seconds for wind sway.
    pub wind_time: f32,
    /// Deterministic scatter seed.
    pub seed: u32,
    /// Colour at the base of each blade.
    #[serde(with = "crate::document::color")]
    pub color_base: Color,
    /// Colour at the sunlit tip of each blade.
    #[serde(with = "crate::document::color")]
    pub color_tip: Color,
}

impl Default for Foliage {
    fn default() -> Self {
        Self {
            density: 2.2,
            blade_height: 0.42,
            wind_strength: 0.16,
            wind_time: 0.0,
            seed: 1337,
            color_base: Color::rgb(0.14, 0.30, 0.12), // design-lint: Procedural foliage base preset.
            color_tip: Color::rgb(0.36, 0.58, 0.20),  // design-lint: Procedural foliage tip preset.
        }
    }
}

/// Procedural or sculpted heightfield terrain with altitude/slope material splatting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Terrain {
    /// World-space width and depth of the square terrain patch (centred at origin).
    pub size: f32,
    /// Grid resolution along each axis (clamped to `2..=MAX_TERRAIN_RESOLUTION`).
    pub resolution: u32,
    /// Peak height scale in world units for procedural generation.
    pub height_scale: f32,
    /// Deterministic noise seed for procedural generation.
    pub seed: u32,
    /// Number of fractal octaves (1..=8).
    pub octaves: u32,
    /// Base spatial frequency of procedural hills.
    pub frequency: f32,
    /// Low-slope vegetation colour.
    #[serde(with = "crate::document::color")]
    pub grass_color: Color,
    /// Steep-slope cliff rock colour.
    #[serde(with = "crate::document::color")]
    pub rock_color: Color,
    /// High-altitude snow cap colour.
    #[serde(with = "crate::document::color")]
    pub snow_color: Color,
    /// Altitude above which snow blends in.
    pub snow_height: f32,
    /// Surface slope threshold (`1.0 - normal.y`) where rock takes over from grass.
    pub rock_slope: f32,
    /// Optional explicit/sculpted height grid of length `resolution * resolution`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heights: Option<Vec<f32>>,
    /// Optional wind-animated instanced foliage scattered across grass slopes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foliage: Option<Foliage>,
    /// Optional production PBR terrain material stack (tiled layer maps, painted splat weights,
    /// height-based blending, and triplanar cliff projection). Boxed to keep `Terrain` compact
    /// inside undo-history enums; serializes identically to an unboxed stack and renders with the
    /// legacy vertex-color path when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub materials: Option<Box<crate::terrain_materials::TerrainMaterialStack>>,
}

impl Default for Terrain {
    fn default() -> Self {
        Self {
            size: 64.0,
            resolution: 64,
            height_scale: 6.5,
            seed: 42,
            octaves: 5,
            frequency: 0.055,
            grass_color: Color::rgb(0.24, 0.44, 0.20), // design-lint: Procedural terrain grass preset.
            rock_color: Color::rgb(0.38, 0.36, 0.35), // design-lint: Procedural terrain rock preset.
            snow_color: Color::rgb(0.92, 0.94, 0.98), // design-lint: Procedural terrain snow preset.
            snow_height: 4.2,
            rock_slope: 0.28,
            heights: None,
            foliage: None,
            materials: None,
        }
    }
}

/// Single vertex of a triangulated heightfield mesh (10 floats = 40 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg(any(feature = "viewport", test))]
pub(crate) struct TerrainVertex {
    /// World-space vertex position.
    pub position: [f32; 3],
    /// Smooth outward unit surface normal.
    pub normal: [f32; 3],
    /// Pre-blended linear RGB splat albedo.
    pub color: [f32; 3],
    /// Pre-blended PBR roughness in `[0, 1]`.
    pub roughness: f32,
}

/// Per-instance payload for wind-animated foliage tufts (16 floats = 64 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg(any(feature = "viewport", test))]
pub(crate) struct FoliageInstance {
    /// World-space base position `xyz` and tuft blade height scale `w`.
    pub position_scale: [f32; 4],
    /// Terrain surface normal `xyz` and deterministic yaw angle `w` in radians.
    pub normal_yaw: [f32; 4],
    /// Linear RGB base colour (`w = 1.0`).
    pub color_base: [f32; 4],
    /// Linear RGB sunlit tip colour (`w = 1.0`).
    pub color_tip: [f32; 4],
}

impl Terrain {
    /// Preset terrain for the interactive Studio viewport: meets the `y = 0` work
    /// floor cleanly around the origin so objects and the default orbit camera are
    /// never buried, rising smoothly into procedural hills around the perimeter.
    pub fn studio_default() -> Self {
        let mut terrain = Self {
            foliage: Some(Foliage::default()),
            ..Self::default()
        };
        terrain.ensure_heights();
        let res = terrain.effective_resolution();
        let size = terrain.effective_size();
        let half = size * 0.5;
        let inv_span = 1.0 / (res - 1) as f32;
        if let Some(heights) = terrain.heights.as_mut() {
            let min_h = heights.iter().copied().fold(f32::INFINITY, f32::min);
            let floor_shift = if min_h.is_finite() { min_h } else { 0.0 };
            for iz in 0..res {
                let z = -half + (iz as f32 * inv_span) * size;
                let row = iz * res;
                for ix in 0..res {
                    let x = -half + (ix as f32 * inv_span) * size;
                    let dist = x.hypot(z);
                    let blend = smoothstep(5.0, 16.0, dist);
                    let h = (heights[row + ix] - floor_shift).max(0.0);
                    heights[row + ix] = h * blend;
                }
            }
        }
        terrain
    }

    /// Attaches a production PBR [`crate::terrain_materials::TerrainMaterialStack`] to this terrain.
    pub fn with_materials(
        mut self,
        materials: crate::terrain_materials::TerrainMaterialStack,
    ) -> Self {
        self.materials = Some(Box::new(materials));
        self
    }

    /// Sanitised world-space patch extent (strictly positive and finite).
    fn effective_size(&self) -> f32 {
        if self.size.is_finite() && self.size > 1e-3 {
            self.size
        } else {
            1.0
        }
    }

    /// Sanitised grid resolution along each axis (`2..=MAX_TERRAIN_RESOLUTION`).
    fn effective_resolution(&self) -> usize {
        self.resolution.clamp(2, MAX_TERRAIN_RESOLUTION) as usize
    }

    /// Returns an existing square height grid and its side length, even if `self.resolution`
    /// was changed after sculpting.
    fn heights_grid(&self) -> Option<(&[f32], usize)> {
        let heights = self.heights.as_deref()?;
        let side = (heights.len() as f64).sqrt().round() as usize;
        (side >= 2 && side * side == heights.len()).then_some((heights, side))
    }

    /// Bilinearly samples a square `side × side` height grid at normalized `(u, v)` in `[0, 1]^2`.
    fn sample_grid_bilinear(heights: &[f32], side: usize, u: f32, v: f32) -> f32 {
        let fx = u.clamp(0.0, 1.0) * (side - 1) as f32;
        let fz = v.clamp(0.0, 1.0) * (side - 1) as f32;
        let x0 = (fx.floor() as usize).min(side - 2);
        let z0 = (fz.floor() as usize).min(side - 2);
        let tx = fx - x0 as f32;
        let tz = fz - z0 as f32;

        let row0 = z0 * side;
        let row1 = (z0 + 1) * side;
        let h00 = heights[row0 + x0];
        let h10 = heights[row0 + x0 + 1];
        let h01 = heights[row1 + x0];
        let h11 = heights[row1 + x0 + 1];

        let hx0 = h00 + (h10 - h00) * tx;
        let hx1 = h01 + (h11 - h01) * tx;
        hx0 + (hx1 - hx0) * tz
    }

    /// Updates [`Self::resolution`] (clamped to `2..=MAX_TERRAIN_RESOLUTION`), bilinearly
    /// resampling any existing sculpted [`Self::heights`] grid so edits are preserved.
    pub fn set_resolution(&mut self, resolution: u32) {
        self.resolution = resolution.clamp(2, MAX_TERRAIN_RESOLUTION);
        if self.heights.is_some() {
            self.ensure_heights();
        }
    }

    /// World-space AABB `(min, max)` covering the terrain patch, its full height range,
    /// and any attached foliage blade height.
    #[cfg(any(feature = "viewport", test))]
    pub(crate) fn bounds(&self) -> (Vec3, Vec3) {
        let size = self.effective_size();
        let half = size * 0.5;
        let (mut min_y, mut max_y) = (f32::INFINITY, f32::NEG_INFINITY);
        if let Some((grid, _)) = self.heights_grid() {
            for &h in grid {
                if h.is_finite() {
                    min_y = min_y.min(h);
                    max_y = max_y.max(h);
                }
            }
        } else {
            let sample_res = self.effective_resolution().min(32);
            let inv = 1.0 / (sample_res - 1) as f32;
            for iz in 0..sample_res {
                let z = -half + (iz as f32 * inv) * size;
                for ix in 0..sample_res {
                    let x = -half + (ix as f32 * inv) * size;
                    let h = self.sample_procedural(x, z);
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
        if let Some(foliage) = &self.foliage {
            if foliage.density.is_finite()
                && foliage.density > 0.0
                && foliage.blade_height.is_finite()
                && foliage.blade_height > 0.0
            {
                // Foliage tufts vary in scale up to ~1.35× `blade_height`.
                max_y += foliage.blade_height * 1.35;
            }
        }
        (
            Vec3::new(-half, min_y, -half),
            Vec3::new(half, max_y.max(min_y + 0.01), half),
        )
    }

    /// Evaluates deterministic 2D fractal gradient noise with subtle ridged detail at `(x, z)`.
    pub fn sample_procedural(&self, x: f32, z: f32) -> f32 {
        let octaves = self.octaves.clamp(1, 8);
        let base_freq = if self.frequency.is_finite() && self.frequency > 0.0 {
            self.frequency
        } else {
            0.055
        };

        let mut px = x * base_freq;
        let mut pz = z * base_freq;
        let mut fbm_sum = 0.0_f32;
        let mut fbm_amp = 1.0_f32;
        let mut fbm_norm = 0.0_f32;

        let mut ridge_sum = 0.0_f32;
        let mut ridge_amp = 1.0_f32;
        let mut ridge_norm = 0.0_f32;
        let mut ridge_weight = 1.0_f32;

        for oct in 0..octaves {
            let oct_seed = self.seed.wrapping_add(oct.wrapping_mul(1_013));
            let n = gradient_noise_2d(px, pz, oct_seed);
            fbm_sum += n * fbm_amp;
            fbm_norm += fbm_amp;

            let ridge = (1.0 - n.abs()).clamp(0.0, 1.0);
            let sharpened = ridge * ridge * ridge_weight;
            ridge_weight = (sharpened * 1.6).clamp(0.25, 1.0);
            ridge_sum += sharpened * ridge_amp;
            ridge_norm += ridge_amp;

            // Rotate each octave to prevent axis-aligned ridges while scaling by lacunarity.
            let next_x = (px * 0.8 - pz * 0.6) * 2.03 + 17.3;
            let next_z = (px * 0.6 + pz * 0.8) * 2.03 - 11.7;
            px = next_x;
            pz = next_z;
            fbm_amp *= 0.5;
            ridge_amp *= 0.48;
        }

        let fbm_val = if fbm_norm > 0.0 {
            (fbm_sum / fbm_norm).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let fbm_01 = (fbm_val * 0.65 + 0.5).clamp(0.0, 1.0);
        let ridge_01 = if ridge_norm > 0.0 {
            (ridge_sum / ridge_norm).clamp(0.0, 1.0)
        } else {
            0.0
        };

        let height_01 = (fbm_01 * 0.72 + ridge_01 * 0.28).clamp(0.0, 1.0);
        height_01 * self.height_scale
    }

    /// Materialises procedural heights into `self.heights` of length `resolution * resolution`.
    ///
    /// If `self.heights` already exists with the expected length, it is preserved untouched.
    /// If `self.heights` holds a square grid from a previous resolution, it is bilinearly
    /// resampled to the current resolution so sculpted edits are never discarded.
    pub fn ensure_heights(&mut self) {
        let res = self.effective_resolution();
        let expected = res * res;
        if self.heights.as_ref().is_some_and(|h| h.len() == expected) {
            return;
        }
        let inv_span = 1.0 / (res - 1) as f32;
        if let Some((old, old_res)) = self.heights_grid() {
            let mut grid = Vec::with_capacity(expected);
            for iz in 0..res {
                let v = iz as f32 * inv_span;
                for ix in 0..res {
                    let u = ix as f32 * inv_span;
                    grid.push(Self::sample_grid_bilinear(old, old_res, u, v));
                }
            }
            self.heights = Some(grid);
            return;
        }
        let size = self.effective_size();
        let half = size * 0.5;
        let mut grid = Vec::with_capacity(expected);
        for iz in 0..res {
            let z = -half + (iz as f32 * inv_span) * size;
            for ix in 0..res {
                let x = -half + (ix as f32 * inv_span) * size;
                grid.push(self.sample_procedural(x, z));
            }
        }
        self.heights = Some(grid);
    }

    /// Returns the world-space terrain height at `(x, z)`, clamped cleanly at patch borders.
    ///
    /// Performs bilinear interpolation over `self.heights` when present (even if `resolution`
    /// was changed after sculpting), otherwise evaluates procedural noise directly.
    pub fn height_at(&self, x: f32, z: f32) -> f32 {
        let size = self.effective_size();
        let half = size * 0.5;
        let cx = x.clamp(-half, half);
        let cz = z.clamp(-half, half);

        if let Some((heights, side)) = self.heights_grid() {
            let u = ((cx / size) + 0.5).clamp(0.0, 1.0);
            let v = ((cz / size) + 0.5).clamp(0.0, 1.0);
            Self::sample_grid_bilinear(heights, side, u, v)
        } else {
            self.sample_procedural(cx, cz)
        }
    }

    /// Computes a smooth upward-pointing (`y > 0`) finite-difference unit normal at `(x, z)`.
    pub fn normal_at(&self, x: f32, z: f32) -> Vec3 {
        let size = self.effective_size();
        let half = size * 0.5;
        let res = self.effective_resolution();
        let cell = size / (res - 1) as f32;
        let eps = (cell * 0.5).max(1e-3);

        let cx = x.clamp(-half, half);
        let cz = z.clamp(-half, half);
        let x_lo = (cx - eps).max(-half);
        let x_hi = (cx + eps).min(half);
        let z_lo = (cz - eps).max(-half);
        let z_hi = (cz + eps).min(half);

        let dx = (x_hi - x_lo).max(1e-5);
        let dz = (z_hi - z_lo).max(1e-5);
        let dh_dx = (self.height_at(x_hi, cz) - self.height_at(x_lo, cz)) / dx;
        let dh_dz = (self.height_at(cx, z_hi) - self.height_at(cx, z_lo)) / dz;
        Vec3::new(-dh_dx, 1.0, -dh_dz).normalize()
    }

    /// Raises (positive `delta`) or lowers (negative `delta`) heights within `brush_extent`
    /// using a smooth cubic falloff around `(center_x, center_z)`.
    pub fn sculpt_raise(&mut self, center_x: f32, center_z: f32, brush_extent: f32, delta: f32) {
        self.ensure_heights();
        if !brush_extent.is_finite() || brush_extent <= 0.0 || !delta.is_finite() || delta == 0.0 {
            return;
        }
        let res = self.effective_resolution();
        let size = self.effective_size();
        let half = size * 0.5;
        let inv_span = 1.0 / (res - 1) as f32;
        let Some(heights) = self.heights.as_mut() else {
            return;
        };

        for iz in 0..res {
            let wz = -half + (iz as f32 * inv_span) * size;
            let dz = wz - center_z;
            if dz.abs() >= brush_extent {
                continue;
            }
            let row = iz * res;
            for ix in 0..res {
                let wx = -half + (ix as f32 * inv_span) * size;
                let dist = (wx - center_x).hypot(dz);
                if dist < brush_extent {
                    let w = brush_falloff(dist / brush_extent);
                    heights[row + ix] += delta * w;
                }
            }
        }
    }

    /// Smooths heights within `brush_extent` around `(center_x, center_z)` using a 3×3
    /// neighbourhood average weighted by `strength` and smooth brush falloff.
    pub fn sculpt_smooth(
        &mut self,
        center_x: f32,
        center_z: f32,
        brush_extent: f32,
        strength: f32,
    ) {
        self.ensure_heights();
        if !brush_extent.is_finite() || brush_extent <= 0.0 || !strength.is_finite() {
            return;
        }
        let strength = strength.clamp(0.0, 1.0);
        if strength <= 0.0 {
            return;
        }
        let res = self.effective_resolution();
        let size = self.effective_size();
        let half = size * 0.5;
        let inv_span = 1.0 / (res - 1) as f32;
        let Some(heights) = self.heights.as_mut() else {
            return;
        };
        let snapshot = heights.clone();

        for iz in 0..res {
            let wz = -half + (iz as f32 * inv_span) * size;
            let dz = wz - center_z;
            if dz.abs() >= brush_extent {
                continue;
            }
            let row = iz * res;
            for ix in 0..res {
                let wx = -half + (ix as f32 * inv_span) * size;
                let dist = (wx - center_x).hypot(dz);
                if dist >= brush_extent {
                    continue;
                }
                let w = brush_falloff(dist / brush_extent);
                let mut sum = 0.0_f32;
                let mut count = 0.0_f32;
                let z_min = iz.saturating_sub(1);
                let z_max = (iz + 1).min(res - 1);
                let x_min = ix.saturating_sub(1);
                let x_max = (ix + 1).min(res - 1);
                for nz in z_min..=z_max {
                    let n_row = nz * res;
                    for nx in x_min..=x_max {
                        sum += snapshot[n_row + nx];
                        count += 1.0;
                    }
                }
                let avg = sum / count;
                let cur = snapshot[row + ix];
                heights[row + ix] = cur + (avg - cur) * (strength * w);
            }
        }
    }

    /// Flattens heights within `brush_extent` around `(center_x, center_z)` toward `target_y`.
    pub fn sculpt_flatten(
        &mut self,
        center_x: f32,
        center_z: f32,
        brush_extent: f32,
        target_y: f32,
        strength: f32,
    ) {
        self.ensure_heights();
        if !brush_extent.is_finite()
            || brush_extent <= 0.0
            || !target_y.is_finite()
            || !strength.is_finite()
        {
            return;
        }
        let strength = strength.clamp(0.0, 1.0);
        if strength <= 0.0 {
            return;
        }
        let res = self.effective_resolution();
        let size = self.effective_size();
        let half = size * 0.5;
        let inv_span = 1.0 / (res - 1) as f32;
        let Some(heights) = self.heights.as_mut() else {
            return;
        };

        for iz in 0..res {
            let wz = -half + (iz as f32 * inv_span) * size;
            let dz = wz - center_z;
            if dz.abs() >= brush_extent {
                continue;
            }
            let row = iz * res;
            for ix in 0..res {
                let wx = -half + (ix as f32 * inv_span) * size;
                let dist = (wx - center_x).hypot(dz);
                if dist < brush_extent {
                    let w = brush_falloff(dist / brush_extent);
                    let alpha = (strength * w).clamp(0.0, 1.0);
                    let cur = heights[row + ix];
                    heights[row + ix] = cur + (target_y - cur) * alpha;
                }
            }
        }
    }

    /// Computes normalised `[grass, rock, snow]` material splat weights summing to `1.0`
    /// from surface `height` and unit `normal`.
    pub fn splat_weights(&self, height: f32, normal: Vec3) -> [f32; 3] {
        let up_y = normal.normalize_or_zero().y.clamp(0.0, 1.0);
        let slope = (1.0 - up_y).clamp(0.0, 1.0);

        let rock_lo = (self.rock_slope - 0.10).max(0.0);
        let rock_hi = (self.rock_slope + 0.10).max(rock_lo + 1e-4);
        let rock_factor = smoothstep(rock_lo, rock_hi, slope);

        let snow_band = (self.height_scale.abs() * 0.12).max(0.35);
        let snow_alt = smoothstep(
            self.snow_height - snow_band,
            self.snow_height + snow_band,
            height,
        );
        // Steep cliffs shed snow so rock remains exposed on sheer walls.
        let snow = snow_alt * (1.0 - rock_factor * 0.85);
        let grass = (1.0 - rock_factor) * (1.0 - snow);
        let rock = rock_factor * (1.0 - snow * 0.25);

        let sum = grass + rock + snow;
        if sum > 1e-6 {
            [grass / sum, rock / sum, snow / sum]
        } else {
            [1.0, 0.0, 0.0]
        }
    }

    /// Builds an indexed CCW triangle mesh for the heightfield with pre-blended linear splat
    /// albedo and roughness.
    #[cfg(test)]
    pub(crate) fn build_mesh(&self) -> (Vec<TerrainVertex>, Vec<u32>) {
        self.build_mesh_capped(self.effective_resolution())
    }

    /// Builds an indexed CCW triangle mesh capped to at most `max_res` vertices per side.
    #[cfg(any(feature = "viewport", test))]
    pub(crate) fn build_mesh_capped(&self, max_res: usize) -> (Vec<TerrainVertex>, Vec<u32>) {
        let res = self.effective_resolution().min(max_res.max(2));
        let size = self.effective_size();
        let half = size * 0.5;
        let inv_span = 1.0 / (res - 1) as f32;

        let grass_lin = color_to_linear(self.grass_color);
        let rock_lin = color_to_linear(self.rock_color);
        let snow_lin = color_to_linear(self.snow_color);

        let grid_info = self.heights_grid();
        let mut vertices = Vec::with_capacity(res * res);

        for iz in 0..res {
            let v = iz as f32 * inv_span;
            let z = -half + v * size;
            let row = iz * res;
            for ix in 0..res {
                let u = ix as f32 * inv_span;
                let x = -half + u * size;
                let y = match grid_info {
                    Some((grid, side)) if side == res => grid[row + ix],
                    Some((grid, side)) => Self::sample_grid_bilinear(grid, side, u, v),
                    None => self.sample_procedural(x, z),
                };
                let normal = self.normal_at(x, z);
                let w = self.splat_weights(y, normal);
                let color = [
                    grass_lin[0] * w[0] + rock_lin[0] * w[1] + snow_lin[0] * w[2],
                    grass_lin[1] * w[0] + rock_lin[1] * w[1] + snow_lin[1] * w[2],
                    grass_lin[2] * w[0] + rock_lin[2] * w[1] + snow_lin[2] * w[2],
                ];
                let roughness =
                    GRASS_ROUGHNESS * w[0] + ROCK_ROUGHNESS * w[1] + SNOW_ROUGHNESS * w[2];
                vertices.push(TerrainVertex {
                    position: [x, y, z],
                    normal: normal.to_array(),
                    color,
                    roughness,
                });
            }
        }

        let quads = (res - 1) * (res - 1);
        let mut indices = Vec::with_capacity(quads * 6);
        let res_u32 = res as u32;
        for iz in 0..(res - 1) as u32 {
            let row0 = iz * res_u32;
            let row1 = (iz + 1) * res_u32;
            for ix in 0..(res - 1) as u32 {
                let i00 = row0 + ix;
                let i10 = i00 + 1;
                let i01 = row1 + ix;
                let i11 = i01 + 1;
                // Outward CCW winding yielding +Y surface normals in right-handed coordinates.
                indices.extend_from_slice(&[i00, i01, i10, i10, i01, i11]);
            }
        }

        (vertices, indices)
    }

    /// Deterministically scatters instanced foliage tufts over eligible grass slopes, snapped
    /// onto [`Self::height_at`] and [`Self::normal_at`].
    #[cfg(any(feature = "viewport", test))]
    pub(crate) fn scatter_foliage(&self) -> Vec<FoliageInstance> {
        let Some(foliage) = self.foliage.as_ref() else {
            return Vec::new();
        };
        if !foliage.density.is_finite()
            || foliage.density <= 0.0
            || !foliage.blade_height.is_finite()
            || foliage.blade_height <= 0.0
        {
            return Vec::new();
        }

        let size = self.effective_size();
        let half = size * 0.5;
        let desired = (size * size * foliage.density).round().max(1.0) as usize;
        let capped = desired.min(MAX_FOLIAGE_INSTANCES);
        let cells = (capped as f32).sqrt().floor().max(1.0) as u32;
        let inv_cells = 1.0 / cells as f32;

        let max_slope = self.rock_slope * 0.85;
        let max_height = self.snow_height * 0.92;
        let base_lin = color_to_linear(foliage.color_base);
        let tip_lin = color_to_linear(foliage.color_tip);

        let mut instances = Vec::with_capacity((cells * cells) as usize);
        for cz in 0..cells {
            for cx in 0..cells {
                let h0 = hash_u32(cx as i32, cz as i32, foliage.seed);
                let h1 = hash_u32(cx as i32, cz as i32, foliage.seed.wrapping_add(0x9e37_79b9));
                let h2 = hash_u32(cx as i32, cz as i32, foliage.seed.wrapping_add(0x7f4a_7c15));

                let jx = 0.05 + 0.90 * hash_to_unit_f32(h0);
                let jz = 0.05 + 0.90 * hash_to_unit_f32(h0.rotate_left(13));

                let x = -half + ((cx as f32 + jx) * inv_cells) * size;
                let z = -half + ((cz as f32 + jz) * inv_cells) * size;
                let y = self.height_at(x, z);
                if y > max_height {
                    continue;
                }
                let n = self.normal_at(x, z);
                let slope = 1.0 - n.y.clamp(0.0, 1.0);
                if slope > max_slope {
                    continue;
                }

                let height_jitter = 0.72 + 0.56 * hash_to_unit_f32(h1);
                let scale = foliage.blade_height * height_jitter;
                let yaw = hash_to_unit_f32(h1.rotate_left(17)) * TAU;
                let tint = 0.90 + 0.20 * hash_to_unit_f32(h2);

                instances.push(FoliageInstance {
                    position_scale: [x, y, z, scale],
                    normal_yaw: [n.x, n.y, n.z, yaw],
                    color_base: [
                        base_lin[0] * tint,
                        base_lin[1] * tint,
                        base_lin[2] * tint,
                        1.0,
                    ],
                    color_tip: [tip_lin[0] * tint, tip_lin[1] * tint, tip_lin[2] * tint, 1.0],
                });

                if instances.len() >= MAX_FOLIAGE_INSTANCES {
                    return instances;
                }
            }
        }

        instances
    }

    /// Deterministic fingerprint covering terrain mesh geometry and splat colours.
    #[cfg(feature = "viewport")]
    fn mesh_fingerprint(&self) -> u64 {
        let mut h = Fnv64::new();
        h.f32(self.size);
        h.u32(self.resolution);
        h.f32(self.height_scale);
        h.u32(self.seed);
        h.u32(self.octaves);
        h.f32(self.frequency);
        h.color(self.grass_color);
        h.color(self.rock_color);
        h.color(self.snow_color);
        h.f32(self.snow_height);
        h.f32(self.rock_slope);
        match self.heights.as_deref() {
            Some(grid) => {
                h.u32(1);
                h.u32(grid.len() as u32);
                for &v in grid {
                    h.f32(v);
                }
            }
            None => h.u32(0),
        }
        h.finish()
    }

    /// Deterministic fingerprint covering foliage scatter inputs (excludes animated wind phase).
    #[cfg(feature = "viewport")]
    fn foliage_fingerprint(&self, terrain_hash: u64) -> Option<u64> {
        let foliage = self.foliage.as_ref()?;
        let mut h = Fnv64::new();
        h.u64(terrain_hash);
        h.f32(foliage.density);
        h.f32(foliage.blade_height);
        h.u32(foliage.seed);
        h.color(foliage.color_base);
        h.color(foliage.color_tip);
        Some(h.finish())
    }
}

/// Smooth cubic Hermite falloff: `1.0` at `t = 0.0`, `0.0` at `t = 1.0`.
fn brush_falloff(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// Smooth cubic interpolation between `edge0` and `edge1`.
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let span = (edge1 - edge0).max(1e-6);
    let t = ((x - edge0) / span).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Quintic Perlin fade curve with zero first and second derivatives at endpoints.
fn quintic_fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Deterministic avalanche integer hash for 2D grid coordinates and a seed.
fn hash_u32(x: i32, z: i32, seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x27d4_eb2d)
        ^ (z as u32).wrapping_mul(0x1656_67b1)
        ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^ (h >> 16)
}

/// Maps a 32-bit hash uniformly onto `[0.0, 1.0)`.
#[cfg(any(feature = "viewport", test))]
fn hash_to_unit_f32(h: u32) -> f32 {
    ((h >> 8) as f32) * (1.0 / 16_777_216.0)
}

/// Smooth 2D lattice gradient noise in approximately `[-1.0, 1.0]`.
fn gradient_noise_2d(x: f32, z: f32, seed: u32) -> f32 {
    let x0 = x.floor() as i32;
    let z0 = z.floor() as i32;
    let fx = x - x0 as f32;
    let fz = z - z0 as f32;
    let u = quintic_fade(fx);
    let v = quintic_fade(fz);

    let dot_grad = |ix: i32, iz: i32, dx: f32, dz: f32| -> f32 {
        let g = GRADIENTS_2D[(hash_u32(ix, iz, seed) & 15) as usize];
        g[0] * dx + g[1] * dz
    };

    let n00 = dot_grad(x0, z0, fx, fz);
    let n10 = dot_grad(x0 + 1, z0, fx - 1.0, fz);
    let n01 = dot_grad(x0, z0 + 1, fx, fz - 1.0);
    let n11 = dot_grad(x0 + 1, z0 + 1, fx - 1.0, fz - 1.0);

    let nx0 = n00 + (n10 - n00) * u;
    let nx1 = n01 + (n11 - n01) * u;
    (nx0 + (nx1 - nx0) * v) * std::f32::consts::SQRT_2
}

/// Decodes a single sRGB channel into linear light.
#[cfg(any(feature = "viewport", test))]
fn srgb_to_linear_channel(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Converts an authored sRGB [`Color`] into linear RGB.
#[cfg(any(feature = "viewport", test))]
fn color_to_linear(color: Color) -> [f32; 3] {
    [
        srgb_to_linear_channel(color.r),
        srgb_to_linear_channel(color.g),
        srgb_to_linear_channel(color.b),
    ]
}

#[cfg(feature = "viewport")]
struct Fnv64(u64);

#[cfg(feature = "viewport")]
impl Fnv64 {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn u64(&mut self, value: u64) {
        for b in value.to_le_bytes() {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn u32(&mut self, value: u32) {
        self.u64(u64::from(value));
    }

    fn f32(&mut self, value: f32) {
        let bits = if value == 0.0 {
            0.0_f32.to_bits()
        } else {
            value.to_bits()
        };
        self.u32(bits);
    }

    fn color(&mut self, color: Color) {
        self.f32(color.r);
        self.f32(color.g);
        self.f32(color.b);
        self.f32(color.a);
    }

    fn finish(self) -> u64 {
        self.0
    }
}

#[cfg(feature = "viewport")]
fn terrain_vertices_bytes(vertices: &[TerrainVertex]) -> Vec<u8> {
    let mut out = Vec::with_capacity(std::mem::size_of_val(vertices));
    for v in vertices {
        for f in v.position {
            out.extend_from_slice(&f.to_le_bytes());
        }
        for f in v.normal {
            out.extend_from_slice(&f.to_le_bytes());
        }
        for f in v.color {
            out.extend_from_slice(&f.to_le_bytes());
        }
        out.extend_from_slice(&v.roughness.to_le_bytes());
    }
    out
}

#[cfg(feature = "viewport")]
fn indices_bytes(indices: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(std::mem::size_of_val(indices));
    for &idx in indices {
        out.extend_from_slice(&idx.to_le_bytes());
    }
    out
}

#[cfg(feature = "viewport")]
fn foliage_instances_bytes(instances: &[FoliageInstance]) -> Vec<u8> {
    let mut out = Vec::with_capacity(std::mem::size_of_val(instances));
    for inst in instances {
        for f in inst.position_scale {
            out.extend_from_slice(&f.to_le_bytes());
        }
        for f in inst.normal_yaw {
            out.extend_from_slice(&f.to_le_bytes());
        }
        for f in inst.color_base {
            out.extend_from_slice(&f.to_le_bytes());
        }
        for f in inst.color_tip {
            out.extend_from_slice(&f.to_le_bytes());
        }
    }
    out
}

/// Cached GPU buffers, material textures, and render pipelines for heightfield terrain and
/// instanced foliage.
#[cfg(feature = "viewport")]
pub(crate) struct TerrainGpu {
    terrain_legacy_shaded_pipeline: wgpu::RenderPipeline,
    terrain_shaded_pipeline: wgpu::RenderPipeline,
    terrain_depth_pipeline: wgpu::RenderPipeline,
    terrain_legacy_gbuf_pipeline: wgpu::RenderPipeline,
    terrain_gbuf_pipeline: wgpu::RenderPipeline,
    foliage_shaded_pipeline: wgpu::RenderPipeline,
    foliage_depth_pipeline: wgpu::RenderPipeline,
    foliage_gbuf_pipeline: wgpu::RenderPipeline,
    foliage_uniform: wgpu::Buffer,
    foliage_bind_group: wgpu::BindGroup,
    terrain_mat_layout: wgpu::BindGroupLayout,
    terrain_mat_uniform: wgpu::Buffer,
    terrain_mat_sampler: wgpu::Sampler,
    terrain_splat_sampler: wgpu::Sampler,
    fallback_albedo_rough_tex: wgpu::Texture,
    fallback_albedo_rough_view: wgpu::TextureView,
    fallback_normal_height_tex: wgpu::Texture,
    fallback_normal_height_view: wgpu::TextureView,
    fallback_splat_tex: wgpu::Texture,
    fallback_splat_view: wgpu::TextureView,
    fallback_uploaded: bool,
    active_albedo_rough_tex: Option<wgpu::Texture>,
    active_normal_height_tex: Option<wgpu::Texture>,
    active_splat_tex: Option<wgpu::Texture>,
    terrain_mat_bind_group: wgpu::BindGroup,
    vertex_buffer: Option<wgpu::Buffer>,
    vertex_capacity: u64,
    index_buffer: Option<wgpu::Buffer>,
    index_capacity: u64,
    index_count: u32,
    foliage_buffer: Option<wgpu::Buffer>,
    foliage_capacity: u64,
    foliage_count: u32,
    terrain_hash: Option<u64>,
    foliage_hash: Option<u64>,
    materials_hash: Option<Option<u64>>,
    materials_enabled: bool,
}

#[cfg(feature = "viewport")]
impl TerrainGpu {
    /// Depth buffer format shared with the viewport and CSM shadow maps.
    const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
    /// Normal/roughness and F0 G-buffer format for the 1x prepass.
    const GBUF_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
    /// Byte size of `FoliageUniform` (`vec4<f32>`).
    const FOLIAGE_UNIFORM_BYTES: u64 = 16;
    /// Byte size of `TerrainMaterialUniform` (10 × `vec4<f32>` = 160 bytes).
    const MATERIAL_UNIFORM_BYTES: u64 = 160;

    /// Creates terrain and foliage render pipelines compatible with `viewport.wgsl`'s bind groups.
    ///
    /// `shader_module` must include `csm.wgsl`, `tonemap.wgsl`, `viewport.wgsl`, `sky.wgsl`,
    /// and `terrain.wgsl`.
    pub(crate) fn new(
        device: &wgpu::Device,
        frame_layout: &wgpu::BindGroupLayout,
        pass_view_layout: &wgpu::BindGroupLayout,
        color_format: wgpu::TextureFormat,
        sample_count: u32,
        shader_module: &wgpu::ShaderModule,
    ) -> Self {
        let terrain_vertex_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<TerrainVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x3,
                1 => Float32x3,
                2 => Float32x3,
                3 => Float32,
            ],
        };
        let foliage_instance_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<FoliageInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x4,
                1 => Float32x4,
                2 => Float32x4,
                3 => Float32x4,
            ],
        };

        let foliage_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motion-foliage-uniform"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let foliage_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("motion-foliage-uniform"),
            size: Self::FOLIAGE_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let foliage_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("motion-foliage-uniform"),
            layout: &foliage_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: foliage_uniform.as_entire_binding(),
            }],
        });

        // Terrain PBR material bindings use @group(1) @binding(1..=6) to avoid module-scope
        // collision with `foliage_params` at @group(1) @binding(0).
        let float_filter = wgpu::TextureSampleType::Float { filterable: true };
        let terrain_mat_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("motion-terrain-materials"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: float_filter,
                            view_dimension: wgpu::TextureViewDimension::D2Array,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: float_filter,
                            view_dimension: wgpu::TextureViewDimension::D2Array,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 4,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: float_filter,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 5,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 6,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });

        let terrain_mat_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("motion-terrain-mat-uniform"),
            size: Self::MATERIAL_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let terrain_mat_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("motion-terrain-mat-sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 4,
            ..Default::default()
        });
        let terrain_splat_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("motion-terrain-splat-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let (fallback_albedo_rough_tex, fallback_albedo_rough_view) =
            create_terrain_layer_array_texture(device, 1, 1, "motion-terrain-fallback-albedo");
        let (fallback_normal_height_tex, fallback_normal_height_view) =
            create_terrain_layer_array_texture(device, 1, 1, "motion-terrain-fallback-normal");
        let (fallback_splat_tex, fallback_splat_view) =
            create_terrain_splat_texture(device, 1, "motion-terrain-fallback-splat");

        let terrain_mat_bind_group = create_terrain_mat_bind_group(
            device,
            &terrain_mat_layout,
            &terrain_mat_uniform,
            &fallback_albedo_rough_view,
            &fallback_normal_height_view,
            &fallback_splat_view,
            &terrain_mat_sampler,
            &terrain_splat_sampler,
        );

        let depth_state = wgpu::DepthStencilState {
            format: Self::DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        };
        let gbuf_targets = [
            Some(wgpu::ColorTargetState {
                format: Self::GBUF_FORMAT,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            }),
            Some(wgpu::ColorTargetState {
                format: Self::GBUF_FORMAT,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            }),
        ];

        let terrain_legacy_shaded_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("motion-terrain-legacy-shaded"),
                bind_group_layouts: &[Some(frame_layout)],
                immediate_size: 0,
            });
        let terrain_legacy_shaded_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("motion-terrain-legacy-shaded"),
                layout: Some(&terrain_legacy_shaded_layout),
                vertex: wgpu::VertexState {
                    module: shader_module,
                    entry_point: Some("terrain_vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(terrain_vertex_layout.clone())],
                },
                fragment: Some(wgpu::FragmentState {
                    module: shader_module,
                    entry_point: Some("terrain_legacy_fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: Some(depth_state.clone()),
                multisample: wgpu::MultisampleState {
                    count: sample_count,
                    ..Default::default()
                },
                multiview_mask: None,
                cache: None,
            });

        let terrain_shaded_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("motion-terrain-shaded"),
                bind_group_layouts: &[Some(frame_layout), Some(&terrain_mat_layout)],
                immediate_size: 0,
            });
        let terrain_shaded_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("motion-terrain-shaded"),
                layout: Some(&terrain_shaded_layout),
                vertex: wgpu::VertexState {
                    module: shader_module,
                    entry_point: Some("terrain_vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(terrain_vertex_layout.clone())],
                },
                fragment: Some(wgpu::FragmentState {
                    module: shader_module,
                    entry_point: Some("terrain_fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: Some(depth_state.clone()),
                multisample: wgpu::MultisampleState {
                    count: sample_count,
                    ..Default::default()
                },
                multiview_mask: None,
                cache: None,
            });

        let terrain_depth_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("motion-terrain-depth"),
            bind_group_layouts: &[Some(pass_view_layout)],
            immediate_size: 0,
        });
        let terrain_depth_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("motion-terrain-depth"),
                layout: Some(&terrain_depth_layout),
                vertex: wgpu::VertexState {
                    module: shader_module,
                    entry_point: Some("terrain_depth_vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(terrain_vertex_layout.clone())],
                },
                fragment: None,
                primitive: Default::default(),
                depth_stencil: Some(depth_state.clone()),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });

        let terrain_legacy_gbuf_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("motion-terrain-legacy-gbuf"),
                layout: Some(&terrain_depth_layout),
                vertex: wgpu::VertexState {
                    module: shader_module,
                    entry_point: Some("terrain_gbuf_vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(terrain_vertex_layout.clone())],
                },
                fragment: Some(wgpu::FragmentState {
                    module: shader_module,
                    entry_point: Some("terrain_legacy_gbuf_fs"),
                    compilation_options: Default::default(),
                    targets: &gbuf_targets,
                }),
                primitive: Default::default(),
                depth_stencil: Some(depth_state.clone()),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });

        let terrain_gbuf_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("motion-terrain-gbuf"),
            bind_group_layouts: &[Some(pass_view_layout), Some(&terrain_mat_layout)],
            immediate_size: 0,
        });
        let terrain_gbuf_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("motion-terrain-gbuf"),
                layout: Some(&terrain_gbuf_layout),
                vertex: wgpu::VertexState {
                    module: shader_module,
                    entry_point: Some("terrain_gbuf_vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(terrain_vertex_layout)],
                },
                fragment: Some(wgpu::FragmentState {
                    module: shader_module,
                    entry_point: Some("terrain_gbuf_fs"),
                    compilation_options: Default::default(),
                    targets: &gbuf_targets,
                }),
                primitive: Default::default(),
                depth_stencil: Some(depth_state.clone()),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });

        let foliage_shaded_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("motion-foliage-shaded"),
                bind_group_layouts: &[Some(frame_layout), Some(&foliage_layout)],
                immediate_size: 0,
            });
        let foliage_shaded_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("motion-foliage-shaded"),
                layout: Some(&foliage_shaded_layout),
                vertex: wgpu::VertexState {
                    module: shader_module,
                    entry_point: Some("foliage_vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(foliage_instance_layout.clone())],
                },
                fragment: Some(wgpu::FragmentState {
                    module: shader_module,
                    entry_point: Some("foliage_fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: Some(depth_state.clone()),
                multisample: wgpu::MultisampleState {
                    count: sample_count,
                    ..Default::default()
                },
                multiview_mask: None,
                cache: None,
            });

        let foliage_depth_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("motion-foliage-depth"),
            bind_group_layouts: &[Some(pass_view_layout), Some(&foliage_layout)],
            immediate_size: 0,
        });
        let foliage_depth_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("motion-foliage-depth"),
                layout: Some(&foliage_depth_layout),
                vertex: wgpu::VertexState {
                    module: shader_module,
                    entry_point: Some("foliage_depth_vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(foliage_instance_layout.clone())],
                },
                fragment: None,
                primitive: Default::default(),
                depth_stencil: Some(depth_state.clone()),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
        let foliage_gbuf_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("motion-foliage-gbuf"),
                layout: Some(&foliage_depth_layout),
                vertex: wgpu::VertexState {
                    module: shader_module,
                    entry_point: Some("foliage_gbuf_vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(foliage_instance_layout)],
                },
                fragment: Some(wgpu::FragmentState {
                    module: shader_module,
                    entry_point: Some("foliage_gbuf_fs"),
                    compilation_options: Default::default(),
                    targets: &gbuf_targets,
                }),
                primitive: Default::default(),
                depth_stencil: Some(depth_state),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });

        Self {
            terrain_legacy_shaded_pipeline,
            terrain_shaded_pipeline,
            terrain_depth_pipeline,
            terrain_legacy_gbuf_pipeline,
            terrain_gbuf_pipeline,
            foliage_shaded_pipeline,
            foliage_depth_pipeline,
            foliage_gbuf_pipeline,
            foliage_uniform,
            foliage_bind_group,
            terrain_mat_layout,
            terrain_mat_uniform,
            terrain_mat_sampler,
            terrain_splat_sampler,
            fallback_albedo_rough_tex,
            fallback_albedo_rough_view,
            fallback_normal_height_tex,
            fallback_normal_height_view,
            fallback_splat_tex,
            fallback_splat_view,
            fallback_uploaded: false,
            active_albedo_rough_tex: None,
            active_normal_height_tex: None,
            active_splat_tex: None,
            terrain_mat_bind_group,
            vertex_buffer: None,
            vertex_capacity: 0,
            index_buffer: None,
            index_capacity: 0,
            index_count: 0,
            foliage_buffer: None,
            foliage_capacity: 0,
            foliage_count: 0,
            terrain_hash: None,
            foliage_hash: None,
            materials_hash: None,
            materials_enabled: false,
        }
    }

    /// Rebuilds cached vertex/index/instance buffers and material textures only when `terrain`
    /// parameters, heights, or materials change, and updates the per-frame foliage wind uniform.
    pub(crate) fn update(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, terrain: &Terrain) {
        let mesh_hash = terrain.mesh_fingerprint();
        if self.terrain_hash != Some(mesh_hash) {
            let max_buf = device.limits().max_buffer_size;
            let v_stride = std::mem::size_of::<TerrainVertex>() as u64;
            let max_verts = (max_buf / v_stride).max(4);
            let max_res_v = (max_verts as f64).sqrt().floor() as usize;
            let max_cells = (max_buf / (6 * 4)).max(1);
            let max_res_i = (max_cells as f64).sqrt().floor() as usize + 1;
            let max_res = max_res_v
                .min(max_res_i)
                .clamp(2, MAX_TERRAIN_RESOLUTION as usize);
            let (vertices, indices) = terrain.build_mesh_capped(max_res);
            let v_bytes = terrain_vertices_bytes(&vertices);
            let i_bytes = indices_bytes(&indices);
            if !v_bytes.is_empty() && !i_bytes.is_empty() {
                upload_buffer(
                    device,
                    queue,
                    &mut self.vertex_buffer,
                    &mut self.vertex_capacity,
                    &v_bytes,
                    wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    "motion-terrain-vertices",
                );
                upload_buffer(
                    device,
                    queue,
                    &mut self.index_buffer,
                    &mut self.index_capacity,
                    &i_bytes,
                    wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                    "motion-terrain-indices",
                );
                self.index_count = indices.len() as u32;
            } else {
                self.index_count = 0;
            }
            self.terrain_hash = Some(mesh_hash);
        }

        let foliage_hash = terrain.foliage_fingerprint(mesh_hash);
        if self.foliage_hash != foliage_hash {
            if foliage_hash.is_some() {
                let instances = terrain.scatter_foliage();
                if !instances.is_empty() {
                    let f_bytes = foliage_instances_bytes(&instances);
                    upload_buffer(
                        device,
                        queue,
                        &mut self.foliage_buffer,
                        &mut self.foliage_capacity,
                        &f_bytes,
                        wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                        "motion-foliage-instances",
                    );
                    self.foliage_count = instances.len() as u32;
                } else {
                    self.foliage_count = 0;
                }
            } else {
                self.foliage_count = 0;
            }
            self.foliage_hash = foliage_hash;
        }

        if let Some(foliage) = terrain.foliage.as_ref() {
            let wind_data = [foliage.wind_time, foliage.wind_strength, 0.85, 0.526_782_7];
            let mut bytes = [0_u8; 16];
            for (i, val) in wind_data.iter().enumerate() {
                bytes[i * 4..(i + 1) * 4].copy_from_slice(&val.to_le_bytes());
            }
            queue.write_buffer(&self.foliage_uniform, 0, &bytes);
        }

        let terrain_size = terrain.effective_size();
        let mat_hash = terrain.materials.as_deref().map(|stack| {
            let mut h = Fnv64::new();
            h.u64(stack.fingerprint());
            h.f32(terrain_size);
            h.finish()
        });
        if self.materials_hash != Some(mat_hash) {
            self.sync_materials(device, queue, terrain.materials.as_deref(), terrain_size);
            self.materials_hash = Some(mat_hash);
        }
    }

    /// Uploads or disables the terrain PBR material textures, splat map, and uniform buffer.
    fn sync_materials(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        materials: Option<&crate::terrain_materials::TerrainMaterialStack>,
        terrain_size: f32,
    ) {
        if !self.fallback_uploaded {
            let neutral_ar = [128_u8, 128, 128, 220];
            let neutral_nh = [128_u8, 128, 255, 128];
            let neutral_splat = [255_u8, 0, 0, 0];
            for layer in 0..crate::terrain_materials::TERRAIN_LAYER_COUNT as u32 {
                upload_rgba8_slice(
                    queue,
                    &self.fallback_albedo_rough_tex,
                    0,
                    layer,
                    1,
                    &neutral_ar,
                );
                upload_rgba8_slice(
                    queue,
                    &self.fallback_normal_height_tex,
                    0,
                    layer,
                    1,
                    &neutral_nh,
                );
            }
            upload_rgba8_slice(queue, &self.fallback_splat_tex, 0, 0, 1, &neutral_splat);
            self.fallback_uploaded = true;
        }

        let Some(stack) = materials else {
            self.materials_enabled = false;
            let disabled = terrain_material_disabled_uniform_bytes(terrain_size);
            queue.write_buffer(&self.terrain_mat_uniform, 0, &disabled);
            if self.active_albedo_rough_tex.is_some() {
                self.active_albedo_rough_tex = None;
                self.active_normal_height_tex = None;
                self.active_splat_tex = None;
                self.terrain_mat_bind_group = create_terrain_mat_bind_group(
                    device,
                    &self.terrain_mat_layout,
                    &self.terrain_mat_uniform,
                    &self.fallback_albedo_rough_view,
                    &self.fallback_normal_height_view,
                    &self.fallback_splat_view,
                    &self.terrain_mat_sampler,
                    &self.terrain_splat_sampler,
                );
            }
            return;
        };

        let uniform_bytes = terrain_material_uniform_bytes(stack, terrain_size);
        queue.write_buffer(&self.terrain_mat_uniform, 0, &uniform_bytes);

        let tile_res = stack.effective_tile_resolution();
        let mip_count = tile_res.ilog2() + 1;
        let (albedo_tex, albedo_view) = create_terrain_layer_array_texture(
            device,
            tile_res,
            mip_count,
            "motion-terrain-albedo-rough",
        );
        let (normal_tex, normal_view) = create_terrain_layer_array_texture(
            device,
            tile_res,
            mip_count,
            "motion-terrain-normal-height",
        );

        for (layer_idx, layer) in stack.layers.iter().enumerate() {
            let resolved = layer.resolve_textures(tile_res);
            let mut ar_data = resolved.albedo_roughness_rgba;
            let mut nh_data = resolved.normal_height_rgba;
            let mut cur_res = tile_res;
            for mip in 0..mip_count {
                upload_rgba8_slice(queue, &albedo_tex, mip, layer_idx as u32, cur_res, &ar_data);
                upload_rgba8_slice(queue, &normal_tex, mip, layer_idx as u32, cur_res, &nh_data);
                if mip + 1 < mip_count {
                    let (next_ar, next_res) =
                        crate::terrain_materials::downsample_albedo_roughness_mip(
                            &ar_data, cur_res,
                        );
                    let (next_nh, _) =
                        crate::terrain_materials::downsample_normal_height_mip(&nh_data, cur_res);
                    ar_data = next_ar;
                    nh_data = next_nh;
                    cur_res = next_res;
                }
            }
        }

        let splat_res = stack.splat.resolution.clamp(4, 512);
        let expected_splat = (splat_res as usize) * (splat_res as usize) * 4;
        let fallback_splat_buf;
        let splat_bytes: &[u8] = if stack.splat.weights_rgba.len() == expected_splat {
            &stack.splat.weights_rgba
        } else {
            fallback_splat_buf =
                crate::terrain_materials::TerrainSplatMap::uniform(splat_res, [1.0, 0.0, 0.0, 0.0])
                    .weights_rgba;
            &fallback_splat_buf
        };
        let (splat_tex, splat_view) =
            create_terrain_splat_texture(device, splat_res, "motion-terrain-splat");
        upload_rgba8_slice(queue, &splat_tex, 0, 0, splat_res, splat_bytes);

        self.terrain_mat_bind_group = create_terrain_mat_bind_group(
            device,
            &self.terrain_mat_layout,
            &self.terrain_mat_uniform,
            &albedo_view,
            &normal_view,
            &splat_view,
            &self.terrain_mat_sampler,
            &self.terrain_splat_sampler,
        );
        self.active_albedo_rough_tex = Some(albedo_tex);
        self.active_normal_height_tex = Some(normal_tex);
        self.active_splat_tex = Some(splat_tex);
        self.materials_enabled = true;
    }

    /// Draws depth-only terrain and foliage into a CSM shadow cascade or 1x depth prepass.
    /// Differs when the ground does.
    pub(crate) fn looks(&self) -> u64 {
        self.terrain_hash.unwrap_or_default()
    }

    pub(crate) fn draw_depth<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        pass_view_bind_group: &'a wgpu::BindGroup,
    ) {
        if self.index_count > 0 {
            if let (Some(vb), Some(ib)) = (&self.vertex_buffer, &self.index_buffer) {
                pass.set_pipeline(&self.terrain_depth_pipeline);
                pass.set_bind_group(0, pass_view_bind_group, &[]);
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..self.index_count, 0, 0..1);
            }
        }
        if self.foliage_count > 0 {
            if let Some(fb) = &self.foliage_buffer {
                pass.set_pipeline(&self.foliage_depth_pipeline);
                pass.set_bind_group(0, pass_view_bind_group, &[]);
                pass.set_bind_group(1, &self.foliage_bind_group, &[]);
                pass.set_vertex_buffer(0, fb.slice(..));
                pass.draw(0..FOLIAGE_TUFT_VERTICES, 0..self.foliage_count);
            }
        }
    }

    /// Draws terrain and foliage normals, roughness, and F0 into a 1x G-buffer + depth prepass.
    pub(crate) fn draw_gbuf<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        pass_view_bind_group: &'a wgpu::BindGroup,
    ) {
        if self.index_count > 0 {
            if let (Some(vb), Some(ib)) = (&self.vertex_buffer, &self.index_buffer) {
                if self.materials_enabled {
                    pass.set_pipeline(&self.terrain_gbuf_pipeline);
                    pass.set_bind_group(0, pass_view_bind_group, &[]);
                    pass.set_bind_group(1, &self.terrain_mat_bind_group, &[]);
                } else {
                    pass.set_pipeline(&self.terrain_legacy_gbuf_pipeline);
                    pass.set_bind_group(0, pass_view_bind_group, &[]);
                }
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..self.index_count, 0, 0..1);
            }
        }
        if self.foliage_count > 0 {
            if let Some(fb) = &self.foliage_buffer {
                pass.set_pipeline(&self.foliage_gbuf_pipeline);
                pass.set_bind_group(0, pass_view_bind_group, &[]);
                pass.set_bind_group(1, &self.foliage_bind_group, &[]);
                pass.set_vertex_buffer(0, fb.slice(..));
                pass.draw(0..FOLIAGE_TUFT_VERTICES, 0..self.foliage_count);
            }
        }
    }

    /// Draws PBR-shaded terrain and wind-animated foliage into the main HDR colour pass.
    pub(crate) fn draw_shaded<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        frame_bind_group: &'a wgpu::BindGroup,
    ) {
        if self.index_count > 0 {
            if let (Some(vb), Some(ib)) = (&self.vertex_buffer, &self.index_buffer) {
                if self.materials_enabled {
                    pass.set_pipeline(&self.terrain_shaded_pipeline);
                    pass.set_bind_group(0, frame_bind_group, &[]);
                    pass.set_bind_group(1, &self.terrain_mat_bind_group, &[]);
                } else {
                    pass.set_pipeline(&self.terrain_legacy_shaded_pipeline);
                    pass.set_bind_group(0, frame_bind_group, &[]);
                }
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..self.index_count, 0, 0..1);
            }
        }
        if self.foliage_count > 0 {
            if let Some(fb) = &self.foliage_buffer {
                pass.set_pipeline(&self.foliage_shaded_pipeline);
                pass.set_bind_group(0, frame_bind_group, &[]);
                pass.set_bind_group(1, &self.foliage_bind_group, &[]);
                pass.set_vertex_buffer(0, fb.slice(..));
                pass.draw(0..FOLIAGE_TUFT_VERTICES, 0..self.foliage_count);
            }
        }
    }

    /// Byte stride of a single [`TerrainVertex`] in the terrain vertex buffer.
    pub(crate) const VERTEX_STRIDE: u64 = std::mem::size_of::<TerrainVertex>() as u64;

    /// Draws the static terrain heightfield mesh into the TAA velocity pass using `pipeline`.
    pub(crate) fn draw_velocity_with<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        pipeline: &'a wgpu::RenderPipeline,
        vel_frame: &'a wgpu::BindGroup,
    ) {
        if self.index_count > 0 {
            if let (Some(vb), Some(ib)) = (&self.vertex_buffer, &self.index_buffer) {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, vel_frame, &[]);
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..self.index_count, 0, 0..1);
            }
        }
    }

    /// Number of cached triangle indices for the terrain mesh.
    #[cfg(test)]
    pub(crate) fn index_count(&self) -> u32 {
        self.index_count
    }

    /// Number of cached foliage tuft instances.
    #[cfg(test)]
    pub(crate) fn foliage_count(&self) -> u32 {
        self.foliage_count
    }
}

#[cfg(feature = "viewport")]
fn create_terrain_layer_array_texture(
    device: &wgpu::Device,
    size: u32,
    mip_level_count: u32,
    label: &str,
) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: crate::terrain_materials::TERRAIN_LAYER_COUNT as u32,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor {
        label: Some(label),
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    (tex, view)
}

#[cfg(feature = "viewport")]
fn create_terrain_splat_texture(
    device: &wgpu::Device,
    size: u32,
    label: &str,
) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size,
            height: size,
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
#[allow(clippy::too_many_arguments)]
fn create_terrain_mat_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniform: &wgpu::Buffer,
    albedo_rough_view: &wgpu::TextureView,
    normal_height_view: &wgpu::TextureView,
    splat_view: &wgpu::TextureView,
    mat_sampler: &wgpu::Sampler,
    splat_sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("motion-terrain-materials"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 1,
                resource: uniform.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(albedo_rough_view),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(normal_height_view),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(splat_view),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::Sampler(mat_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: wgpu::BindingResource::Sampler(splat_sampler),
            },
        ],
    })
}

#[cfg(feature = "viewport")]
fn upload_rgba8_slice(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    mip_level: u32,
    layer: u32,
    size: u32,
    data: &[u8],
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level,
            origin: wgpu::Origin3d {
                x: 0,
                y: 0,
                z: layer,
            },
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size * 4),
            rows_per_image: Some(size),
        },
        wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
    );
}

#[cfg(feature = "viewport")]
fn terrain_material_disabled_uniform_bytes(terrain_size: f32) -> [u8; 160] {
    let mut floats = [0.0_f32; 40];
    floats[0] = 0.0;
    floats[1] = terrain_size.max(1e-3);
    floats[2] = 0.12;
    floats[3] = 4.0;
    pack_f32_array_40(&floats)
}

#[cfg(feature = "viewport")]
fn terrain_material_uniform_bytes(
    stack: &crate::terrain_materials::TerrainMaterialStack,
    terrain_size: f32,
) -> [u8; 160] {
    let blend_sharp = if stack.blend_sharpness.is_finite() {
        stack.blend_sharpness.clamp(0.01, 1.0)
    } else {
        0.12
    };
    let tri_sharp = if stack.triplanar_sharpness.is_finite() {
        stack.triplanar_sharpness.clamp(1.0, 12.0)
    } else {
        4.0
    };
    let cliff_start = if stack.cliff_slope_start.is_finite() {
        stack.cliff_slope_start.clamp(0.0, 0.99)
    } else {
        0.26
    };
    let cliff_end = if stack.cliff_slope_end.is_finite() {
        stack.cliff_slope_end.clamp(cliff_start + 1e-4, 1.0)
    } else {
        0.52_f32.max(cliff_start + 1e-4)
    };

    let parallax_scale = if stack.parallax_scale.is_finite() {
        stack.parallax_scale.clamp(0.0, 0.12)
    } else {
        0.0
    };
    let anti_tiling = if stack.anti_tiling.is_finite() {
        stack.anti_tiling.clamp(0.0, 1.0)
    } else {
        0.0
    };

    let mut floats = [0.0_f32; 40];
    // params0
    floats[0] = 1.0;
    floats[1] = terrain_size.max(1e-3);
    floats[2] = blend_sharp;
    floats[3] = tri_sharp;
    // params1
    floats[4] = cliff_start;
    floats[5] = cliff_end;
    floats[6] = parallax_scale;
    floats[7] = anti_tiling;

    for (i, layer) in stack.layers.iter().enumerate() {
        let scale = if layer.tile_scale.is_finite() && layer.tile_scale > 1e-4 {
            layer.tile_scale
        } else {
            layer.preset.default_tile_scale()
        };
        let n_str = if layer.normal_strength.is_finite() {
            layer.normal_strength.clamp(0.0, 2.0)
        } else {
            1.0
        };
        let r_scale = if layer.roughness_scale.is_finite() {
            layer.roughness_scale.clamp(0.04, 1.0)
        } else {
            1.0
        };
        let h_bias = if layer.height_bias.is_finite() {
            layer.height_bias.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        floats[8 + i] = scale;
        floats[12 + i] = n_str;
        floats[16 + i] = r_scale;
        floats[20 + i] = h_bias;
        let tint_base = 24 + i * 4;
        floats[tint_base] = if layer.tint[0].is_finite() {
            layer.tint[0].max(0.0)
        } else {
            1.0
        };
        floats[tint_base + 1] = if layer.tint[1].is_finite() {
            layer.tint[1].max(0.0)
        } else {
            1.0
        };
        floats[tint_base + 2] = if layer.tint[2].is_finite() {
            layer.tint[2].max(0.0)
        } else {
            1.0
        };
        floats[tint_base + 3] = 1.0;
    }

    pack_f32_array_40(&floats)
}

#[cfg(feature = "viewport")]
fn pack_f32_array_40(floats: &[f32; 40]) -> [u8; 160] {
    let mut bytes = [0_u8; 160];
    for (i, val) in floats.iter().enumerate() {
        bytes[i * 4..(i + 1) * 4].copy_from_slice(&val.to_le_bytes());
    }
    bytes
}

#[cfg(feature = "viewport")]
fn upload_buffer(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    slot: &mut Option<wgpu::Buffer>,
    capacity: &mut u64,
    data: &[u8],
    usage: wgpu::BufferUsages,
    label: &str,
) {
    let needed = (data.len() as u64).max(4);
    if slot.is_none() || *capacity < needed {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: needed,
            usage,
            mapped_at_creation: false,
        });
        *slot = Some(buffer);
        *capacity = needed;
    }
    if let Some(buffer) = slot.as_ref() {
        queue.write_buffer(buffer, 0, data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_heights_are_deterministic_and_seed_sensitive() {
        let a = Terrain {
            seed: 101,
            ..Terrain::default()
        };
        let b = Terrain {
            seed: 101,
            ..Terrain::default()
        };
        let c = Terrain {
            seed: 202,
            ..Terrain::default()
        };

        let mut any_diff = false;
        for iz in -3..=3 {
            for ix in -3..=3 {
                let x = ix as f32 * 4.5;
                let z = iz as f32 * 4.5;
                let ha = a.sample_procedural(x, z);
                let hb = b.sample_procedural(x, z);
                let hc = c.sample_procedural(x, z);
                assert_eq!(ha, hb, "same seed must be bitwise deterministic");
                if (ha - hc).abs() > 1e-4 {
                    any_diff = true;
                }
            }
        }
        assert!(any_diff, "different seeds must produce distinct heights");
    }

    #[test]
    fn height_at_and_normal_at_are_smooth_and_upward() {
        let mut terrain = Terrain {
            size: 32.0,
            resolution: 33,
            ..Terrain::default()
        };

        // Procedural queries stay finite, clamped at borders, and have upward unit normals.
        for iz in -4..=4 {
            for ix in -4..=4 {
                let x = ix as f32 * 5.0;
                let z = iz as f32 * 5.0;
                let h = terrain.height_at(x, z);
                assert!(h.is_finite());
                let n = terrain.normal_at(x, z);
                assert!(n.is_finite());
                assert!(
                    (n.length() - 1.0).abs() < 1e-4,
                    "normal must be unit length, got {}",
                    n.length()
                );
                assert!(n.y > 0.0, "normal must point upward, got {n:?}");
            }
        }

        // Border clamping returns identical heights outside the patch.
        assert_eq!(terrain.height_at(16.0, 0.0), terrain.height_at(500.0, 0.0));
        assert_eq!(
            terrain.height_at(-16.0, -16.0),
            terrain.height_at(-99.0, -99.0)
        );

        // Flat sculpted terrain has exact Vec3::Y normal everywhere.
        let res = terrain.resolution as usize;
        terrain.heights = Some(vec![2.5; res * res]);
        assert!((terrain.height_at(3.25, -7.1) - 2.5).abs() < 1e-5);
        for &(x, z) in &[(0.0, 0.0), (15.5, -15.5), (-16.0, 16.0)] {
            let n = terrain.normal_at(x, z);
            assert!(
                n.distance(Vec3::Y) < 1e-5,
                "flat terrain normal should be Vec3::Y, got {n:?}"
            );
        }
    }

    #[test]
    fn sculpt_raise_raises_center_and_leaves_corners_untouched() {
        let mut terrain = Terrain {
            size: 32.0,
            resolution: 33,
            ..Terrain::default()
        };
        terrain.ensure_heights();
        let before_center = terrain.height_at(0.0, 0.0);
        let before_corner = terrain.height_at(16.0, 16.0);

        terrain.sculpt_raise(0.0, 0.0, 6.0, 3.0);
        let after_center = terrain.height_at(0.0, 0.0);
        let after_corner = terrain.height_at(16.0, 16.0);

        assert!(
            (after_center - (before_center + 3.0)).abs() < 1e-4,
            "center should rise by full delta"
        );
        assert!(
            (after_corner - before_corner).abs() < 1e-6,
            "far corner must remain untouched"
        );

        // Negative delta lowers cleanly back down.
        terrain.sculpt_raise(0.0, 0.0, 6.0, -3.0);
        assert!(
            (terrain.height_at(0.0, 0.0) - before_center).abs() < 1e-4,
            "equal negative delta should restore original height"
        );
    }

    #[test]
    fn sculpt_flatten_drives_region_toward_target_height() {
        let mut terrain = Terrain {
            size: 32.0,
            resolution: 33,
            height_scale: 8.0,
            ..Terrain::default()
        };
        terrain.ensure_heights();
        let far_before = terrain.height_at(-16.0, -16.0);

        for _ in 0..8 {
            terrain.sculpt_flatten(0.0, 0.0, 6.0, 1.5, 0.85);
        }

        assert!(
            (terrain.height_at(0.0, 0.0) - 1.5).abs() < 1e-3,
            "center should converge to target height 1.5, got {}",
            terrain.height_at(0.0, 0.0)
        );
        assert!(
            (terrain.height_at(1.0, -1.0) - 1.5).abs() < 0.05,
            "nearby region should flatten toward 1.5"
        );
        assert!(
            (terrain.height_at(-16.0, -16.0) - far_before).abs() < 1e-6,
            "far corner must stay untouched"
        );
    }

    #[test]
    fn sculpt_smooth_reduces_spike_variance() {
        let mut terrain = Terrain {
            size: 16.0,
            resolution: 17,
            ..Terrain::default()
        };
        let res = terrain.resolution as usize;
        let mut grid = vec![0.0_f32; res * res];
        let mid = res / 2;
        grid[mid * res + mid] = 10.0;
        terrain.heights = Some(grid);

        let variance = |t: &Terrain| -> f32 {
            let h = t.heights.as_ref().unwrap();
            let mean = h.iter().sum::<f32>() / h.len() as f32;
            h.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / h.len() as f32
        };

        let var_before = variance(&terrain);
        let peak_before = terrain.height_at(0.0, 0.0);
        terrain.sculpt_smooth(0.0, 0.0, 4.0, 0.8);
        let var_after = variance(&terrain);
        let peak_after = terrain.height_at(0.0, 0.0);

        assert!(
            peak_after < peak_before,
            "spike height should drop after smoothing"
        );
        assert!(
            var_after < var_before * 0.5,
            "smoothing should significantly reduce spike variance: before={var_before}, after={var_after}"
        );
    }

    #[test]
    fn splat_weights_match_grass_rock_snow_regimes_and_sum_to_one() {
        let terrain = Terrain::default();

        // Low flat meadow -> grass-dominant.
        let grass_w = terrain.splat_weights(0.5, Vec3::Y);
        assert!((grass_w.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        assert!(grass_w[0] > 0.9, "expected grass dominant, got {grass_w:?}");

        // Steep low cliff -> rock-dominant.
        let cliff_n = Vec3::new(0.85, 0.52, 0.0).normalize();
        let rock_w = terrain.splat_weights(1.0, cliff_n);
        assert!((rock_w.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        assert!(rock_w[1] > 0.9, "expected rock dominant, got {rock_w:?}");

        // High gentle peak -> snow-dominant.
        let snow_w = terrain.splat_weights(terrain.snow_height + 2.0, Vec3::Y);
        assert!((snow_w.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        assert!(snow_w[2] > 0.9, "expected snow dominant, got {snow_w:?}");
    }

    #[test]
    fn build_mesh_produces_indexed_ccw_upward_triangles() {
        assert_eq!(std::mem::size_of::<TerrainVertex>(), 40);
        let terrain = Terrain {
            size: 16.0,
            resolution: 9,
            ..Terrain::default()
        };
        let (verts, indices) = terrain.build_mesh();
        assert_eq!(verts.len(), 9 * 9);
        assert_eq!(indices.len(), 8 * 8 * 6);

        for tri in indices.as_chunks::<3>().0 {
            let p0 = Vec3::from_array(verts[tri[0] as usize].position);
            let p1 = Vec3::from_array(verts[tri[1] as usize].position);
            let p2 = Vec3::from_array(verts[tri[2] as usize].position);
            let face_n = (p1 - p0).cross(p2 - p0);
            assert!(
                face_n.y > 0.0,
                "triangle winding must face +Y, got face normal {face_n:?}"
            );
        }
    }

    #[test]
    fn scatter_foliage_skips_cliffs_and_snow_and_snaps_to_height_at() {
        assert_eq!(std::mem::size_of::<FoliageInstance>(), 64);

        let mut terrain = Terrain {
            size: 32.0,
            resolution: 33,
            snow_height: 4.0,
            rock_slope: 0.25,
            foliage: Some(Foliage {
                density: 2.0,
                blade_height: 0.45,
                seed: 77,
                ..Foliage::default()
            }),
            ..Terrain::default()
        };
        // Construct a synthetic heightfield containing:
        // - flat low meadow (x < -4): eligible grass
        // - sheer cliff around x = 0..2: rock (skipped)
        // - high snow plateau (x > 4): snow (skipped)
        let res = terrain.resolution as usize;
        let half = terrain.size * 0.5;
        let mut grid = Vec::with_capacity(res * res);
        for iz in 0..res {
            let _z = -half + (iz as f32 / (res - 1) as f32) * terrain.size;
            for ix in 0..res {
                let x = -half + (ix as f32 / (res - 1) as f32) * terrain.size;
                let h = if x < -2.0 {
                    0.5
                } else if x < 2.0 {
                    0.5 + (x + 2.0) * 1.5
                } else {
                    6.5
                };
                grid.push(h);
            }
        }
        terrain.heights = Some(grid);

        let instances = terrain.scatter_foliage();
        assert!(
            !instances.is_empty(),
            "meadow region must produce foliage instances"
        );
        assert!(instances.len() <= MAX_FOLIAGE_INSTANCES);

        // Deterministic repeat call produces identical output.
        assert_eq!(instances, terrain.scatter_foliage());

        for inst in &instances {
            let [x, y, z, scale] = inst.position_scale;
            let expected_y = terrain.height_at(x, z);
            assert!(
                (y - expected_y).abs() < 1e-5,
                "instance y={y} must snap to height_at({x}, {z})={expected_y}"
            );
            assert!(
                y <= terrain.snow_height * 0.92 + 1e-4,
                "foliage must skip snow peaks (y={y})"
            );
            let n = terrain.normal_at(x, z);
            let slope = 1.0 - n.y;
            assert!(
                slope <= terrain.rock_slope * 0.85 + 1e-4,
                "foliage must skip steep cliffs (slope={slope})"
            );
            assert!(scale > 0.0);
        }
    }

    #[cfg(feature = "viewport")]
    #[test]
    fn combined_shader_and_terrain_gpu_pipelines_validate() {
        use std::sync::{Arc, Mutex};

        use rndr_core::{App, EffectSlot, Layout, Size, Viewport as WindowArea};
        use rndr_render::{EffectContext, Exporter, GpuEffect, GpuEffects};

        struct Probe {
            ran: Arc<Mutex<bool>>,
        }

        impl GpuEffect for Probe {
            fn draw(&mut self, cx: &mut EffectContext<'_>) {
                let device = cx.device;
                let queue = cx.queue;

                let source = concat!(
                    include_str!("csm.wgsl"),
                    include_str!("tonemap.wgsl"),
                    include_str!("lights.wgsl"),
                    include_str!("lamps.wgsl"),
                    include_str!("probes.wgsl"),
                    include_str!("lightmap.wgsl"),
                    include_str!("viewport.wgsl"),
                    include_str!("sky.wgsl"),
                    include_str!("terrain.wgsl"),
                );

                let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
                let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("motion-viewport-with-terrain-test"),
                    source: wgpu::ShaderSource::Wgsl(source.into()),
                });

                let uniform_vf = wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                };
                let pass_view_layout =
                    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                        label: Some("test-pass-view"),
                        entries: &[uniform_vf],
                    });

                let frag_entry = |binding, ty| wgpu::BindGroupLayoutEntry {
                    binding,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty,
                    count: None,
                };
                let float_f = wgpu::TextureSampleType::Float { filterable: true };
                let frame_layout =
                    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                        label: Some("test-shaded"),
                        entries: &[
                            uniform_vf,
                            frag_entry(
                                1,
                                wgpu::BindingType::Texture {
                                    sample_type: wgpu::TextureSampleType::Depth,
                                    view_dimension: wgpu::TextureViewDimension::D2Array,
                                    multisampled: false,
                                },
                            ),
                            frag_entry(
                                2,
                                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                            ),
                            frag_entry(
                                3,
                                wgpu::BindingType::Texture {
                                    sample_type: float_f,
                                    view_dimension: wgpu::TextureViewDimension::Cube,
                                    multisampled: false,
                                },
                            ),
                            frag_entry(
                                4,
                                wgpu::BindingType::Texture {
                                    sample_type: float_f,
                                    view_dimension: wgpu::TextureViewDimension::Cube,
                                    multisampled: false,
                                },
                            ),
                            frag_entry(
                                5,
                                wgpu::BindingType::Texture {
                                    sample_type: float_f,
                                    view_dimension: wgpu::TextureViewDimension::D2,
                                    multisampled: false,
                                },
                            ),
                            frag_entry(
                                6,
                                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                            ),
                            frag_entry(
                                7,
                                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                            ),
                            frag_entry(
                                8,
                                wgpu::BindingType::Texture {
                                    sample_type: float_f,
                                    view_dimension: wgpu::TextureViewDimension::D2,
                                    multisampled: false,
                                },
                            ),
                            frag_entry(
                                9,
                                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                            ),
                            frag_entry(
                                10,
                                wgpu::BindingType::Buffer {
                                    ty: wgpu::BufferBindingType::Uniform,
                                    has_dynamic_offset: false,
                                    min_binding_size: None,
                                },
                            ),
                            frag_entry(
                                11,
                                wgpu::BindingType::Texture {
                                    sample_type: wgpu::TextureSampleType::Depth,
                                    view_dimension: wgpu::TextureViewDimension::D2Array,
                                    multisampled: false,
                                },
                            ),
                            frag_entry(
                                12,
                                wgpu::BindingType::Buffer {
                                    ty: wgpu::BufferBindingType::Uniform,
                                    has_dynamic_offset: false,
                                    min_binding_size: None,
                                },
                            ),
                            frag_entry(
                                13,
                                wgpu::BindingType::Buffer {
                                    ty: wgpu::BufferBindingType::Uniform,
                                    has_dynamic_offset: false,
                                    min_binding_size: None,
                                },
                            ),
                            frag_entry(
                                14,
                                wgpu::BindingType::Buffer {
                                    ty: wgpu::BufferBindingType::Uniform,
                                    has_dynamic_offset: false,
                                    min_binding_size: None,
                                },
                            ),
                            frag_entry(
                                15,
                                wgpu::BindingType::Texture {
                                    sample_type: float_f,
                                    view_dimension: wgpu::TextureViewDimension::D2,
                                    multisampled: false,
                                },
                            ),
                            frag_entry(
                                16,
                                wgpu::BindingType::Texture {
                                    sample_type: float_f,
                                    view_dimension: wgpu::TextureViewDimension::D2,
                                    multisampled: false,
                                },
                            ),
                        ],
                    });

                let mut gpu = TerrainGpu::new(
                    device,
                    &frame_layout,
                    &pass_view_layout,
                    wgpu::TextureFormat::Rgba16Float,
                    1,
                    &module,
                );

                let mut terrain = Terrain {
                    size: 24.0,
                    resolution: 17,
                    foliage: Some(Foliage::default()),
                    ..Terrain::default()
                };
                gpu.update(device, queue, &terrain);
                assert_eq!(gpu.index_count(), 16 * 16 * 6);
                assert!(gpu.foliage_count() > 0);
                assert_eq!(gpu.materials_hash, Some(None));
                assert!(gpu.active_albedo_rough_tex.is_none());

                let mesh_hash_before = gpu.terrain_hash;
                let foliage_hash_before = gpu.foliage_hash;

                // Animating wind_time only updates the uniform buffer without invalidating caches.
                terrain.foliage.as_mut().unwrap().wind_time = 1.25;
                gpu.update(device, queue, &terrain);
                assert_eq!(gpu.terrain_hash, mesh_hash_before);
                assert_eq!(gpu.foliage_hash, foliage_hash_before);

                // Sculpting invalidates cached mesh & foliage buffers and rebuilds cleanly.
                terrain.sculpt_raise(0.0, 0.0, 4.0, 2.0);
                gpu.update(device, queue, &terrain);
                assert_ne!(gpu.terrain_hash, mesh_hash_before);

                // Enabling production PBR terrain materials uploads 4-layer mipmapped texture arrays
                // and splat texture cleanly, caches on repeat updates, and invalidates on edits.
                let mut mat_stack =
                    crate::terrain_materials::TerrainMaterialStack::crpg_coastal_village(32);
                mat_stack.tile_resolution = 32;
                mat_stack.splat.paint_polyline_road(
                    terrain.size,
                    &[[-8.0, 0.0], [8.0, 0.0]],
                    2.0,
                    1.5,
                    2,
                    1,
                );
                terrain.materials = Some(Box::new(mat_stack));
                gpu.update(device, queue, &terrain);
                let mat_hash_1 = gpu.materials_hash;
                assert!(matches!(mat_hash_1, Some(Some(_))));
                assert!(gpu.active_albedo_rough_tex.is_some());

                // Repeat update keeps cached material hash.
                gpu.update(device, queue, &terrain);
                assert_eq!(gpu.materials_hash, mat_hash_1);

                // Painting splat invalidates material hash and re-uploads cleanly.
                terrain.materials.as_mut().unwrap().splat.paint_circle(
                    terrain.size,
                    [0.0, 4.0],
                    3.0,
                    0.5,
                    1,
                    1.0,
                );
                gpu.update(device, queue, &terrain);
                assert_ne!(gpu.materials_hash, mat_hash_1);

                // Clearing materials returns to the lightweight 1x1 fallback and legacy shader path.
                terrain.materials = None;
                gpu.update(device, queue, &terrain);
                assert_eq!(gpu.materials_hash, Some(None));
                assert!(gpu.active_albedo_rough_tex.is_none());

                let validation_err = {
                    use std::future::Future;
                    use std::pin::pin;
                    use std::task::{Context, Poll, Waker};
                    let mut fut = pin!(scope.pop());
                    let mut cx = Context::from_waker(Waker::noop());
                    loop {
                        match fut.as_mut().poll(&mut cx) {
                            Poll::Ready(err) => break err,
                            Poll::Pending => {
                                let _ = device.poll(wgpu::PollType::Poll);
                                std::thread::yield_now();
                            }
                        }
                    }
                };
                assert!(
                    validation_err.is_none(),
                    "wgpu validation error in terrain shader/pipelines: {validation_err:?}"
                );
                *self.ran.lock().unwrap() = true;
            }
        }

        let ran = Arc::new(Mutex::new(false));
        let mut app = App::new();
        let world = app.world_mut();
        world.insert_resource(WindowArea::new(32.0, 32.0));
        let mut effects = GpuEffects::new();
        effects.insert(
            1,
            Probe {
                ran: Arc::clone(&ran),
            },
        );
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
        let _gpu_guard = crate::test_gpu_lock();
        let mut exporter = Exporter::new().expect("headless graphics adapter");
        exporter
            .render_frame(Some(app.world()), &frame, 32, 32, 1.0)
            .expect("render headless validation frame");
        assert!(
            *ran.lock().unwrap(),
            "terrain GPU validation effect must run"
        );
    }

    #[test]
    fn studio_default_terrain_meets_floor_at_origin_below_default_camera() {
        let terrain = Terrain::studio_default();
        let origin_y = terrain.height_at(0.0, 0.0);
        assert!(
            origin_y.abs() < 0.05,
            "studio terrain should meet y=0 at origin instead of burying scene: {origin_y}"
        );
        for (x, z) in [(0.0, 3.5), (3.0, 0.0), (-3.0, -3.0)] {
            let y = terrain.height_at(x, z);
            assert!(
                y < 0.5,
                "studio work area at ({x}, {z}) should stay well below default camera y=1.6, got {y}"
            );
        }
        // Surrounding hills still exist beyond the work pad.
        let (_, max_b) = terrain.bounds();
        assert!(
            max_b.y > 0.5,
            "studio terrain should still have hills around perimeter: {max_b:?}"
        );
    }

    #[test]
    fn resolution_cap_keeps_mesh_within_gpu_buffer_limits() {
        let terrain = Terrain {
            resolution: 4096,
            ..Terrain::default()
        };
        assert_eq!(
            terrain.effective_resolution(),
            MAX_TERRAIN_RESOLUTION as usize
        );
        let (verts, indices) = terrain.build_mesh();
        assert_eq!(
            verts.len(),
            (MAX_TERRAIN_RESOLUTION as usize) * (MAX_TERRAIN_RESOLUTION as usize)
        );
        assert!(std::mem::size_of_val(verts.as_slice()) < 32 * 1024 * 1024);
        assert!(std::mem::size_of_val(indices.as_slice()) < 32 * 1024 * 1024);
    }

    #[test]
    fn changing_resolution_resamples_and_preserves_sculpted_heights() {
        let mut terrain = Terrain {
            size: 32.0,
            resolution: 32,
            height_scale: 4.0,
            ..Terrain::default()
        };
        terrain.ensure_heights();
        let before_sculpt = terrain.height_at(0.0, 0.0);
        terrain.sculpt_raise(0.0, 0.0, 5.0, -3.0);
        let valley_before = terrain.height_at(0.0, 0.0);
        assert!(valley_before < before_sculpt - 2.0);

        // Direct field mutation must still sample the sculpted valley rather than procedural noise.
        terrain.resolution = 64;
        let valley_direct = terrain.height_at(0.0, 0.0);
        assert!(
            (valley_direct - valley_before).abs() < 0.05,
            "direct resolution change lost sculpted valley: {valley_before} -> {valley_direct}"
        );
        // Subsequent sculpt resamples the 32x32 grid to 64x64 instead of overwriting with noise.
        terrain.sculpt_raise(10.0, 10.0, 2.0, 1.0);
        assert_eq!(terrain.heights.as_ref().unwrap().len(), 64 * 64);
        let valley_after_sculpt = terrain.height_at(0.0, 0.0);
        assert!(
            (valley_after_sculpt - valley_before).abs() < 0.1,
            "sculpting after resolution change overwrote valley: {valley_before} -> {valley_after_sculpt}"
        );

        // Explicit `set_resolution` also resamples smoothly.
        terrain.set_resolution(48);
        assert_eq!(terrain.heights.as_ref().unwrap().len(), 48 * 48);
        assert!((terrain.height_at(0.0, 0.0) - valley_before).abs() < 0.15);
    }

    #[test]
    fn terrain_materials_default_is_none_and_serde_backward_compatible() {
        let default_terrain = Terrain::default();
        assert!(default_terrain.materials.is_none());
        let json = serde_json::to_string(&default_terrain).expect("serialize legacy Terrain");
        assert!(
            !json.contains("\"materials\""),
            "None materials should be omitted for backward-compatible JSON: {json}"
        );
        let parsed: Terrain = serde_json::from_str(&json).expect("deserialize legacy Terrain");
        assert_eq!(parsed, default_terrain);

        let pbr_terrain = Terrain::default().with_materials(
            crate::terrain_materials::TerrainMaterialStack::crpg_coastal_village(16),
        );
        let pbr_json = serde_json::to_string(&pbr_terrain).expect("serialize PBR Terrain");
        let pbr_parsed: Terrain = serde_json::from_str(&pbr_json).expect("deserialize PBR Terrain");
        assert_eq!(pbr_parsed, pbr_terrain);
    }

    #[cfg(feature = "viewport")]
    #[test]
    fn terrain_material_uniform_packs_pom_and_anti_tiling() {
        let unpack_f32 = |bytes: &[u8; 160], idx: usize| -> f32 {
            let off = idx * 4;
            f32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
        };

        let disabled = terrain_material_disabled_uniform_bytes(64.0);
        assert_eq!(unpack_f32(&disabled, 0), 0.0);
        assert_eq!(unpack_f32(&disabled, 6), 0.0);
        assert_eq!(unpack_f32(&disabled, 7), 0.0);

        let village = crate::terrain_materials::TerrainMaterialStack::crpg_coastal_village(16);
        let packed = terrain_material_uniform_bytes(&village, 64.0);
        assert_eq!(unpack_f32(&packed, 0), 1.0);
        assert!((unpack_f32(&packed, 6) - 0.045).abs() < 1e-6);
        assert!((unpack_f32(&packed, 7) - 0.85).abs() < 1e-6);

        let mut dirty = village;
        dirty.parallax_scale = f32::NAN;
        dirty.anti_tiling = 9.0;
        let sanitized = terrain_material_uniform_bytes(&dirty, 64.0);
        assert_eq!(unpack_f32(&sanitized, 6), 0.0);
        assert_eq!(unpack_f32(&sanitized, 7), 1.0);
    }
}
