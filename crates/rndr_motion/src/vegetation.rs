//! Multi-species procedural vegetation, biome scattering, RNDR Fold culling, and bounded residency.
//!
//! This module separates GPU-free biome authoring, mask painting, 3-LOD procedural species meshes,
//! deterministic Neyman-Scott chunk scattering, and canopy sphere extraction from the
//! `#[cfg(feature = "viewport")]` [`VegetationGpu`] renderer so headless tooling and lightmap
//! bakers share exact scatter coordinates with the live viewport.

use std::f32::consts::{PI, SQRT_2, TAU};

#[cfg(feature = "viewport")]
use std::collections::{HashMap, HashSet};

#[cfg(feature = "viewport")]
use glam::Mat4;
use glam::Vec3;
use rndr_core::Color;
#[cfg(feature = "viewport")]
use rndr_render::wgpu;
use serde::{Deserialize, Serialize};

use crate::terrain::Terrain;

/// Minimum allowed [`VegetationMask`] side length in texels.
const MIN_MASK_RESOLUTION: u32 = 2;
/// Maximum allowed [`VegetationMask`] side length in texels.
const MAX_MASK_RESOLUTION: u32 = 256;
/// Maximum candidate placements attempted per `(chunk, species)` batch to keep scatter bounded.
const MAX_CANDIDATES_PER_CHUNK_SPECIES: usize = 4_096;

/// Procedural biome vegetation species archetype.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VegetationSpeciesKind {
    /// Multi-blade fanned meadow grass tuft.
    GrassClump,
    /// Slender green stem topped with colourful blossom petals and a golden centre.
    Wildflower,
    /// Arching curved radial woodland fern fronds.
    Fern,
    /// Multi-lobe leafy shrub dome with woody twigs.
    Shrub,
    /// Tapered branching wooden trunk with tiered organic foliage canopy clusters.
    Tree,
    /// Ground-hugging scattered curled autumn leaves.
    DeadLeaves,
    /// Low organic domed moss cushion pads hugging the terrain normal.
    MossPatch,
}

impl VegetationSpeciesKind {
    /// All seven supported species archetypes in canonical index order.
    pub const ALL: [Self; 7] = [
        Self::GrassClump,
        Self::Wildflower,
        Self::Fern,
        Self::Shrub,
        Self::Tree,
        Self::DeadLeaves,
        Self::MossPatch,
    ];

    /// Zero-based canonical index (`0..7`) matching [`Self::ALL`].
    pub fn index(self) -> usize {
        match self {
            Self::GrassClump => 0,
            Self::Wildflower => 1,
            Self::Fern => 2,
            Self::Shrub => 3,
            Self::Tree => 4,
            Self::DeadLeaves => 5,
            Self::MossPatch => 6,
        }
    }
}

/// Discrete geometric level of detail for procedural vegetation meshes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VegetationLod {
    /// Highest geometric detail for foreground camera distances.
    Lod0,
    /// Medium geometric detail for midground distances.
    Lod1,
    /// Lightweight distant silhouette geometry.
    Lod2,
}

impl VegetationLod {
    /// All three LOD levels in descending detail order.
    pub const ALL: [Self; 3] = [Self::Lod0, Self::Lod1, Self::Lod2];

    /// Zero-based canonical index (`0..3`).
    pub fn index(self) -> usize {
        match self {
            Self::Lod0 => 0,
            Self::Lod1 => 1,
            Self::Lod2 => 2,
        }
    }
}

/// Authored world-space density and exclusion mask controlling vegetation placement over a terrain.
///
/// Covers `[-terrain_size * 0.5, +terrain_size * 0.5]` along both world `X` and `Z`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VegetationMask {
    /// Side length of the square mask grid in texels (clamped to `2..=256`).
    pub resolution: u32,
    /// Per-texel density multiplier (`0..=255`, where `255` = full scatter density).
    pub density: Vec<u8>,
    /// Per-texel exclusion mask (`0..=255`, where `255` = fully excluded, e.g. roads & clearings).
    pub exclusion: Vec<u8>,
}

impl Default for VegetationMask {
    fn default() -> Self {
        Self::uniform(64)
    }
}

impl VegetationMask {
    /// Creates a uniform mask with full density (`255`) and zero exclusion (`0`).
    pub fn uniform(resolution: u32) -> Self {
        let resolution = resolution.clamp(MIN_MASK_RESOLUTION, MAX_MASK_RESOLUTION);
        let len = (resolution as usize) * (resolution as usize);
        Self {
            resolution,
            density: vec![255; len],
            exclusion: vec![0; len],
        }
    }

    /// Ensures internal density and exclusion storage matches the clamped square resolution.
    fn ensure_storage(&mut self) -> usize {
        let res = self
            .resolution
            .clamp(MIN_MASK_RESOLUTION, MAX_MASK_RESOLUTION);
        self.resolution = res;
        let expected = (res as usize) * (res as usize);
        if self.density.len() != expected {
            self.density.resize(expected, 255);
        }
        if self.exclusion.len() != expected {
            self.exclusion.resize(expected, 0);
        }
        res as usize
    }

    /// Smoothly paints [`Self::density`] toward `target_density` (`0.0..=1.0`) inside a
    /// world-space circle centred at `center_xz` with outer radius `radius`.
    ///
    /// `falloff` in `0.0..=1.0` sets the soft outer transition fraction (`0.0` = crisp edge,
    /// `1.0` = smooth transition across the full radius).
    pub fn paint_density_circle(
        &mut self,
        terrain_size: f32,
        center_xz: [f32; 2],
        radius: f32,
        target_density: f32,
        falloff: f32,
    ) {
        if !terrain_size.is_finite()
            || terrain_size <= 1e-3
            || !radius.is_finite()
            || radius <= 0.0
            || !target_density.is_finite()
            || !center_xz[0].is_finite()
            || !center_xz[1].is_finite()
        {
            return;
        }
        let res = self.ensure_storage();
        let half = terrain_size * 0.5;
        let inv_res = 1.0 / res as f32;
        let target = target_density.clamp(0.0, 1.0);
        let falloff = if falloff.is_finite() {
            falloff.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let inner = radius * (1.0 - falloff);

        for iz in 0..res {
            let wz = -half + ((iz as f32 + 0.5) * inv_res) * terrain_size;
            let dz = wz - center_xz[1];
            if dz.abs() > radius {
                continue;
            }
            let row = iz * res;
            for ix in 0..res {
                let wx = -half + ((ix as f32 + 0.5) * inv_res) * terrain_size;
                let dist = (wx - center_xz[0]).hypot(dz);
                if dist >= radius {
                    continue;
                }
                let weight = if falloff <= 1e-4 || dist <= inner {
                    1.0
                } else {
                    1.0 - smoothstep(inner, radius, dist)
                };
                let cur = f32::from(self.density[row + ix]) / 255.0;
                let blended = cur + (target - cur) * weight;
                self.density[row + ix] = (blended.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }

    /// Raises [`Self::exclusion`] smoothly inside a world-space circle (e.g. a clearing, camp,
    /// or building footprint). Combines with existing exclusions using `max`.
    ///
    /// `falloff` in `0.0..=1.0` controls the soft outer transition fraction of `radius`.
    pub fn exclude_circle(
        &mut self,
        terrain_size: f32,
        center_xz: [f32; 2],
        radius: f32,
        falloff: f32,
    ) {
        if !terrain_size.is_finite()
            || terrain_size <= 1e-3
            || !radius.is_finite()
            || radius <= 0.0
            || !center_xz[0].is_finite()
            || !center_xz[1].is_finite()
        {
            return;
        }
        let res = self.ensure_storage();
        let half = terrain_size * 0.5;
        let inv_res = 1.0 / res as f32;
        let falloff = if falloff.is_finite() {
            falloff.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let inner = radius * (1.0 - falloff);

        for iz in 0..res {
            let wz = -half + ((iz as f32 + 0.5) * inv_res) * terrain_size;
            let dz = wz - center_xz[1];
            if dz.abs() > radius {
                continue;
            }
            let row = iz * res;
            for ix in 0..res {
                let wx = -half + ((ix as f32 + 0.5) * inv_res) * terrain_size;
                let dist = (wx - center_xz[0]).hypot(dz);
                if dist >= radius {
                    continue;
                }
                let excl = if falloff <= 1e-4 || dist <= inner {
                    1.0
                } else {
                    1.0 - smoothstep(inner, radius, dist)
                };
                let cur = f32::from(self.exclusion[row + ix]) / 255.0;
                self.exclusion[row + ix] = (cur.max(excl).clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }

    /// Raises [`Self::exclusion`] along a world-space polyline road with full exclusion inside
    /// `half_width` and a smooth fade to zero across `feather` world units beyond the road edge.
    pub fn exclude_polyline_road(
        &mut self,
        terrain_size: f32,
        points: &[[f32; 2]],
        half_width: f32,
        feather: f32,
    ) {
        if points.is_empty()
            || !terrain_size.is_finite()
            || terrain_size <= 1e-3
            || !half_width.is_finite()
            || !feather.is_finite()
        {
            return;
        }
        let hw = half_width.max(0.0);
        let fw = feather.max(0.0);
        let outer = hw + fw;
        if outer <= 1e-4 {
            return;
        }
        let res = self.ensure_storage();
        let half = terrain_size * 0.5;
        let inv_res = 1.0 / res as f32;

        for iz in 0..res {
            let wz = -half + ((iz as f32 + 0.5) * inv_res) * terrain_size;
            let row = iz * res;
            for ix in 0..res {
                let wx = -half + ((ix as f32 + 0.5) * inv_res) * terrain_size;
                let dist = distance_to_polyline([wx, wz], points);
                if dist >= outer {
                    continue;
                }
                let excl = if dist <= hw {
                    1.0
                } else if fw > 1e-4 {
                    1.0 - smoothstep(hw, outer, dist)
                } else {
                    0.0
                };
                let cur = f32::from(self.exclusion[row + ix]) / 255.0;
                self.exclusion[row + ix] = (cur.max(excl).clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }

    /// Bilinearly samples the normalized density multiplier in `[0.0, 1.0]` at world `(x, z)`.
    pub fn sample_density(&self, terrain_size: f32, x: f32, z: f32) -> f32 {
        self.sample_channel(&self.density, 1.0, terrain_size, x, z)
    }

    /// Bilinearly samples the normalized exclusion weight in `[0.0, 1.0]` at world `(x, z)`.
    pub fn sample_exclusion(&self, terrain_size: f32, x: f32, z: f32) -> f32 {
        self.sample_channel(&self.exclusion, 0.0, terrain_size, x, z)
    }

    fn sample_channel(
        &self,
        channel: &[u8],
        fallback: f32,
        terrain_size: f32,
        x: f32,
        z: f32,
    ) -> f32 {
        if !terrain_size.is_finite() || terrain_size <= 1e-3 || !x.is_finite() || !z.is_finite() {
            return fallback;
        }
        let side = (channel.len() as f64).sqrt().round() as usize;
        if side < 2 || side * side != channel.len() {
            return fallback;
        }
        let u = ((x / terrain_size) + 0.5).clamp(0.0, 1.0);
        let v = ((z / terrain_size) + 0.5).clamp(0.0, 1.0);
        // Align sampling with texel centres `(i + 0.5) / side` used during painting.
        let fx = (u * side as f32 - 0.5).clamp(0.0, (side - 1) as f32);
        let fz = (v * side as f32 - 0.5).clamp(0.0, (side - 1) as f32);
        let x0 = (fx.floor() as usize).min(side - 2);
        let z0 = (fz.floor() as usize).min(side - 2);
        let tx = fx - x0 as f32;
        let tz = fz - z0 as f32;

        let row0 = z0 * side;
        let row1 = (z0 + 1) * side;
        let s00 = f32::from(channel[row0 + x0]) / 255.0;
        let s10 = f32::from(channel[row0 + x0 + 1]) / 255.0;
        let s01 = f32::from(channel[row1 + x0]) / 255.0;
        let s11 = f32::from(channel[row1 + x0 + 1]) / 255.0;

        let sx0 = s00 + (s10 - s00) * tx;
        let sx1 = s01 + (s11 - s01) * tx;
        (sx0 + (sx1 - sx0) * tz).clamp(0.0, 1.0)
    }
}

/// Biome scattering and shading rule for a single vegetation species layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BiomeSpeciesRule {
    /// Procedural mesh archetype used for this rule.
    pub kind: VegetationSpeciesKind,
    /// Target candidate instances per 100 square world units (`10 × 10` world-unit area)
    /// before elevation, slope, and mask filtering.
    pub density: f32,
    /// Minimum uniform instance scale.
    pub min_scale: f32,
    /// Maximum uniform instance scale.
    pub max_scale: f32,
    /// Minimum world-space terrain height `y` eligible for placement.
    pub min_elevation: f32,
    /// Maximum world-space terrain height `y` eligible for placement.
    pub max_elevation: f32,
    /// Minimum surface slope (`1.0 - normal.y`) eligible for placement.
    pub min_slope: f32,
    /// Maximum surface slope (`1.0 - normal.y`) eligible for placement.
    pub max_slope: f32,
    /// World-space radius for Neyman-Scott cluster scatter (`0.0` disables clustering).
    pub cluster_radius: f32,
    /// Probability (`0.0..=1.0`) that a candidate spawns around a cluster centre rather than freely.
    pub cluster_strength: f32,
    /// Number of deterministic cluster centres generated per spatial chunk.
    pub cluster_count_per_chunk: u32,
    /// Whether [`VegetationMask::exclusion`] suppresses placement for this species.
    pub respect_exclusion: bool,
    /// Affinity (`0.0..=1.0`) toward previously placed [`VegetationSpeciesKind::Tree`] canopies,
    /// gathering dead leaves and shade-loving ferns naturally beneath trees.
    pub canopy_affinity: f32,
    /// Primary sRGB colour (base / bark / stem).
    #[serde(with = "crate::document::color")]
    pub color_primary: Color,
    /// Secondary sRGB colour (mid foliage / frond / blossom).
    #[serde(with = "crate::document::color")]
    pub color_secondary: Color,
    /// Accent sRGB colour (sunlit tip / petal highlight).
    #[serde(with = "crate::document::color")]
    pub color_accent: Color,
    /// Per-species backlit leaf subsurface transmission multiplier (`0.0..=1.0`).
    pub transmission: f32,
    /// Wind bend flexibility multiplier (`0.0..=1.5`).
    pub wind_flex: f32,
    /// Whether instances of this species are submitted to CSM & lamp shadow passes.
    pub casts_shadow: bool,
    /// Camera distance thresholds `[lod0_to_lod1, lod1_to_lod2]` in world units.
    pub lod_distances: [f32; 2],
}

/// Complete multi-species biome vegetation configuration attached to a terrain.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VegetationField {
    /// Deterministic master seed for chunk clustering and instance placement.
    pub seed: u32,
    /// Side length of each spatial scatter/culling chunk in world units (default `16.0`).
    pub chunk_size: f32,
    /// Horizontal world-space wind direction `[x, z]`.
    pub wind_direction: [f32; 2],
    /// Global wind displacement strength.
    pub wind_strength: f32,
    /// Current wind animation time in seconds (excluded from [`Self::fingerprint`]).
    pub wind_time: f32,
    /// Travelling wind gust wave frequency multiplier.
    pub wind_gust_frequency: f32,
    /// Global backlit leaf subsurface transmission intensity.
    pub transmission_strength: f32,
    /// Maximum number of chunks kept resident in GPU instance memory simultaneously.
    pub max_resident_chunks: u32,
    /// Maximum total vegetation instances kept resident in GPU instance memory simultaneously.
    pub max_resident_instances: u32,
    /// Authored world-space density and exclusion mask.
    pub mask: VegetationMask,
    /// Ordered list of biome species scatter rules.
    pub species: Vec<BiomeSpeciesRule>,
}

impl Default for VegetationField {
    fn default() -> Self {
        Self {
            seed: 1337,
            chunk_size: 16.0,
            wind_direction: [0.85, 0.526_782_7],
            wind_strength: 0.20,
            wind_time: 0.0,
            wind_gust_frequency: 0.55,
            transmission_strength: 0.70,
            max_resident_chunks: 64,
            max_resident_instances: 24_000,
            mask: VegetationMask::uniform(64),
            species: Vec::new(),
        }
    }
}

impl VegetationField {
    /// Sunlit coastal CRPG meadow preset featuring gnarled coastal trees, heather/bramble shrubs,
    /// arching woodland ferns, golden and coastal-lavender wildflowers, meadow grass clumps,
    /// autumn dead leaves gathered beneath tree canopies, and mossy ground cushions.
    pub fn crpg_coastal_meadow(terrain_size: f32, seed: u32) -> Self {
        let mask_res = if terrain_size.is_finite() && terrain_size > 1.0 {
            (terrain_size.round() as u32).clamp(32, 128)
        } else {
            64
        };
        Self {
            seed,
            chunk_size: 16.0,
            wind_direction: [0.86, 0.51],
            wind_strength: 0.22,
            wind_time: 0.0,
            wind_gust_frequency: 0.55,
            transmission_strength: 0.72,
            max_resident_chunks: 64,
            max_resident_instances: 24_000,
            mask: VegetationMask::uniform(mask_res),
            species: vec![
                BiomeSpeciesRule {
                    kind: VegetationSpeciesKind::Tree,
                    density: 1.5,
                    min_scale: 2.2,
                    max_scale: 3.7,
                    min_elevation: -0.25,
                    max_elevation: 11.5,
                    min_slope: 0.0,
                    max_slope: 0.22,
                    cluster_radius: 7.5, // design-lint: 3D world-space biome scatter radius.
                    cluster_strength: 0.55,
                    cluster_count_per_chunk: 2,
                    respect_exclusion: true,
                    canopy_affinity: 0.0,
                    color_primary: Color::rgb(0.32, 0.23, 0.16), // design-lint: Procedural coastal tree bark preset.
                    color_secondary: Color::rgb(0.24, 0.45, 0.16), // design-lint: Procedural coastal tree canopy preset.
                    color_accent: Color::rgb(0.52, 0.66, 0.20), // design-lint: Procedural sunlit canopy tip preset.
                    transmission: 0.74,
                    wind_flex: 0.34,
                    casts_shadow: true,
                    lod_distances: [24.0, 54.0],
                },
                BiomeSpeciesRule {
                    kind: VegetationSpeciesKind::Shrub,
                    density: 6.5,
                    min_scale: 0.78,
                    max_scale: 1.50,
                    min_elevation: -0.25,
                    max_elevation: 13.0,
                    min_slope: 0.0,
                    max_slope: 0.30,
                    cluster_radius: 3.8, // design-lint: 3D world-space biome scatter radius.
                    cluster_strength: 0.70,
                    cluster_count_per_chunk: 4,
                    respect_exclusion: true,
                    canopy_affinity: 0.28,
                    color_primary: Color::rgb(0.28, 0.20, 0.14), // design-lint: Procedural coastal shrub stem preset.
                    color_secondary: Color::rgb(0.19, 0.36, 0.17), // design-lint: Procedural coastal shrub foliage preset.
                    color_accent: Color::rgb(0.40, 0.54, 0.24), // design-lint: Procedural coastal heather tip preset.
                    transmission: 0.58,
                    wind_flex: 0.55,
                    casts_shadow: true,
                    lod_distances: [18.0, 42.0],
                },
                BiomeSpeciesRule {
                    kind: VegetationSpeciesKind::Fern,
                    density: 14.0,
                    min_scale: 0.62,
                    max_scale: 1.22,
                    min_elevation: -0.25,
                    max_elevation: 12.0,
                    min_slope: 0.0,
                    max_slope: 0.34,
                    cluster_radius: 2.8, // design-lint: 3D world-space biome scatter radius.
                    cluster_strength: 0.76,
                    cluster_count_per_chunk: 5,
                    respect_exclusion: true,
                    canopy_affinity: 0.62,
                    color_primary: Color::rgb(0.13, 0.28, 0.11), // design-lint: Procedural woodland fern base preset.
                    color_secondary: Color::rgb(0.22, 0.46, 0.16), // design-lint: Procedural woodland fern frond preset.
                    color_accent: Color::rgb(0.46, 0.66, 0.20), // design-lint: Procedural sunlit fern tip preset.
                    transmission: 0.84,
                    wind_flex: 0.88,
                    casts_shadow: true,
                    lod_distances: [16.0, 36.0],
                },
                BiomeSpeciesRule {
                    kind: VegetationSpeciesKind::Wildflower,
                    density: 19.0,
                    min_scale: 0.50,
                    max_scale: 0.92,
                    min_elevation: -0.20,
                    max_elevation: 11.0,
                    min_slope: 0.0,
                    max_slope: 0.26,
                    cluster_radius: 2.4, // design-lint: 3D world-space biome scatter radius.
                    cluster_strength: 0.82,
                    cluster_count_per_chunk: 5,
                    respect_exclusion: true,
                    canopy_affinity: 0.0,
                    color_primary: Color::rgb(0.18, 0.36, 0.14), // design-lint: Procedural wildflower stem preset.
                    color_secondary: Color::rgb(0.95, 0.80, 0.22), // design-lint: Procedural golden wildflower petal preset.
                    color_accent: Color::rgb(1.00, 0.94, 0.60), // design-lint: Procedural golden wildflower highlight preset.
                    transmission: 0.68,
                    wind_flex: 1.12,
                    casts_shadow: false,
                    lod_distances: [14.0, 30.0],
                },
                BiomeSpeciesRule {
                    kind: VegetationSpeciesKind::Wildflower,
                    density: 16.0,
                    min_scale: 0.48,
                    max_scale: 0.88,
                    min_elevation: -0.20,
                    max_elevation: 11.5,
                    min_slope: 0.0,
                    max_slope: 0.28,
                    cluster_radius: 2.6, // design-lint: 3D world-space biome scatter radius.
                    cluster_strength: 0.84,
                    cluster_count_per_chunk: 4,
                    respect_exclusion: true,
                    canopy_affinity: 0.0,
                    color_primary: Color::rgb(0.16, 0.34, 0.16), // design-lint: Procedural lavender stem preset.
                    color_secondary: Color::rgb(0.68, 0.56, 0.88), // design-lint: Procedural coastal lavender blossom preset.
                    color_accent: Color::rgb(0.96, 0.94, 0.90), // design-lint: Procedural white-lavender petal tip preset.
                    transmission: 0.64,
                    wind_flex: 1.05,
                    casts_shadow: false,
                    lod_distances: [14.0, 30.0],
                },
                BiomeSpeciesRule {
                    kind: VegetationSpeciesKind::Wildflower,
                    density: 9.0,
                    min_scale: 0.46,
                    max_scale: 0.82,
                    min_elevation: -0.18,
                    max_elevation: 10.5,
                    min_slope: 0.0,
                    max_slope: 0.26,
                    cluster_radius: 2.2, // design-lint: 3D world-space biome scatter radius.
                    cluster_strength: 0.86,
                    cluster_count_per_chunk: 3,
                    respect_exclusion: true,
                    canopy_affinity: 0.0,
                    color_primary: Color::rgb(0.16, 0.34, 0.14), // design-lint: Procedural poppy stem preset.
                    color_secondary: Color::rgb(0.92, 0.38, 0.24), // design-lint: Procedural coastal poppy blossom preset.
                    color_accent: Color::rgb(0.98, 0.95, 0.86), // design-lint: Procedural cream meadow daisy preset.
                    transmission: 0.66,
                    wind_flex: 1.08,
                    casts_shadow: false,
                    lod_distances: [14.0, 30.0],
                },
                BiomeSpeciesRule {
                    kind: VegetationSpeciesKind::GrassClump,
                    density: 170.0,
                    min_scale: 0.54,
                    max_scale: 1.08,
                    min_elevation: -0.25,
                    max_elevation: 13.5,
                    min_slope: 0.0,
                    max_slope: 0.32,
                    cluster_radius: 2.4, // design-lint: 3D world-space biome scatter radius.
                    cluster_strength: 0.35,
                    cluster_count_per_chunk: 6,
                    respect_exclusion: true,
                    canopy_affinity: 0.0,
                    color_primary: Color::rgb(0.17, 0.33, 0.11), // design-lint: Procedural meadow grass base preset.
                    color_secondary: Color::rgb(0.32, 0.52, 0.16), // design-lint: Procedural meadow grass blade preset.
                    color_accent: Color::rgb(0.62, 0.70, 0.22), // design-lint: Procedural meadow sunlit tip preset.
                    transmission: 0.78,
                    wind_flex: 1.20,
                    casts_shadow: false,
                    lod_distances: [15.0, 34.0],
                },
                BiomeSpeciesRule {
                    kind: VegetationSpeciesKind::DeadLeaves,
                    density: 16.0,
                    min_scale: 0.48,
                    max_scale: 0.95,
                    min_elevation: -0.25,
                    max_elevation: 12.0,
                    min_slope: 0.0,
                    max_slope: 0.28,
                    cluster_radius: 2.4, // design-lint: 3D world-space biome scatter radius.
                    cluster_strength: 0.74,
                    cluster_count_per_chunk: 4,
                    respect_exclusion: false,
                    canopy_affinity: 0.86,
                    color_primary: Color::rgb(0.36, 0.20, 0.10), // design-lint: Procedural autumn leaf litter base preset.
                    color_secondary: Color::rgb(0.58, 0.34, 0.13), // design-lint: Procedural autumn dry leaf preset.
                    color_accent: Color::rgb(0.74, 0.48, 0.18), // design-lint: Procedural sunlit copper leaf preset.
                    transmission: 0.16,
                    wind_flex: 0.12,
                    casts_shadow: false,
                    lod_distances: [14.0, 28.0],
                },
                BiomeSpeciesRule {
                    kind: VegetationSpeciesKind::MossPatch,
                    density: 11.0,
                    min_scale: 0.50,
                    max_scale: 1.15,
                    min_elevation: -0.25,
                    max_elevation: 14.0,
                    min_slope: 0.0,
                    max_slope: 0.42,
                    cluster_radius: 2.2, // design-lint: 3D world-space biome scatter radius.
                    cluster_strength: 0.72,
                    cluster_count_per_chunk: 5,
                    respect_exclusion: true,
                    canopy_affinity: 0.45,
                    color_primary: Color::rgb(0.11, 0.24, 0.09), // design-lint: Procedural damp moss base preset.
                    color_secondary: Color::rgb(0.20, 0.39, 0.14), // design-lint: Procedural velvety moss cushion preset.
                    color_accent: Color::rgb(0.39, 0.56, 0.19), // design-lint: Procedural bright moss crown preset.
                    transmission: 0.18,
                    wind_flex: 0.04,
                    casts_shadow: false,
                    lod_distances: [14.0, 30.0],
                },
            ],
        }
    }

    /// Returns `true` when at least one biome species rule is configured.
    pub fn is_active(&self) -> bool {
        !self.species.is_empty()
    }

    /// Structural fingerprint covering terrain geometry, scatter rules, mask texels, and seed.
    ///
    /// Runtime animation fields (`wind_time`, `wind_direction`, `wind_strength`,
    /// `wind_gust_frequency`, `transmission_strength`) and residency budgets are intentionally
    /// excluded so animating wind or tuning residency never triggers re-scattering or buffer
    /// re-uploads.
    pub fn fingerprint(&self, terrain: &Terrain) -> u64 {
        let mut h = Fnv64::new();
        // Terrain geometric inputs that affect height_at / normal_at / patch bounds.
        h.f32(terrain.size);
        h.u32(terrain.resolution);
        h.f32(terrain.height_scale);
        h.u32(terrain.seed);
        h.u32(terrain.octaves);
        h.f32(terrain.frequency);
        match terrain.heights.as_deref() {
            Some(grid) => {
                h.u32(1);
                h.u32(grid.len() as u32);
                for &v in grid {
                    h.f32(v);
                }
            }
            None => h.u32(0),
        }

        // Field scatter inputs.
        h.u32(self.seed);
        h.f32(self.chunk_size);
        h.u32(self.mask.resolution);
        h.bytes(&self.mask.density);
        h.bytes(&self.mask.exclusion);
        h.u32(self.species.len() as u32);
        for rule in &self.species {
            h.u32(rule.kind.index() as u32);
            h.f32(rule.density);
            h.f32(rule.min_scale);
            h.f32(rule.max_scale);
            h.f32(rule.min_elevation);
            h.f32(rule.max_elevation);
            h.f32(rule.min_slope);
            h.f32(rule.max_slope);
            h.f32(rule.cluster_radius);
            h.f32(rule.cluster_strength);
            h.u32(rule.cluster_count_per_chunk);
            h.u32(u32::from(rule.respect_exclusion));
            h.f32(rule.canopy_affinity);
            h.color(rule.color_primary);
            h.color(rule.color_secondary);
            h.color(rule.color_accent);
            h.f32(rule.transmission);
            h.f32(rule.wind_flex);
            h.u32(u32::from(rule.casts_shadow));
        }
        h.finish()
    }
}

/// Single vertex of a procedural vegetation mesh (15 floats = 60 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VegetationVertex {
    /// Local-space position (`+Y` up, base grounded near `y = 0`).
    pub position: [f32; 3],
    /// Local-space outward unit normal.
    pub normal: [f32; 3],
    /// Local-space linear RGB shading gradient (or authored linear bark/stem colour when
    /// `meta[1] <= 0.01`).
    pub color: [f32; 3],
    /// Per-vertex metadata `[wind_weight, transmission, canopy_ao]`.
    pub meta: [f32; 3],
    /// Card-local texture coordinates in `[0.0, 1.0]^2` for procedural alpha-cutout evaluation.
    pub uv: [f32; 2],
    /// Procedural foliage card kind (`0.0` = opaque wood/bark, `1.0` = grass tuft,
    /// `2.0` = leaf sprig, `3.0` = pinnate fern frond, `4.0` = wildflower stems & blossoms,
    /// `5.0` = fallen dead leaf / irregular moss micro-tuft).
    pub card_kind: f32,
}

/// Per-instance GPU payload for a single scattered vegetation placement (16 floats = 64 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VegetationInstance {
    /// World-space base position `xyz` and uniform scale `w`.
    pub position_scale: [f32; 4],
    /// Terrain surface normal `xyz` and deterministic yaw angle `w` in radians.
    pub normal_yaw: [f32; 4],
    /// Linear RGB tint (`rgb`) and per-instance transmission multiplier (`w`).
    pub color_tint_trans: [f32; 4],
    /// Animation metadata `[wind_phase, wind_flex, species_id, 0.0]`.
    pub phase_flex_meta: [f32; 4],
}

/// All scattered instances belonging to one [`BiomeSpeciesRule`] inside a [`VegetationChunk`].
#[derive(Clone, Debug)]
pub struct VegetationSpeciesBatch {
    /// Index into [`VegetationField::species`].
    pub species_index: usize,
    /// Procedural species mesh archetype.
    pub kind: VegetationSpeciesKind,
    /// Whether this batch submits to CSM and lamp shadow passes.
    pub casts_shadow: bool,
    /// World-space instance transforms and tints.
    pub instances: Vec<VegetationInstance>,
}

/// Spatial chunk of scattered vegetation with a tight world-space AABB for RNDR Fold culling.
#[derive(Clone, Debug)]
pub struct VegetationChunk {
    /// Chunk grid coordinate `[cx, cz]`.
    pub coord: [i32; 2],
    /// Tight world-space AABB minimum corner covering all instances and species mesh bounds.
    pub low: Vec3,
    /// Tight world-space AABB maximum corner covering all instances and species mesh bounds.
    pub high: Vec3,
    /// Per-species instance batches inside this chunk.
    pub batches: Vec<VegetationSpeciesBatch>,
}

impl VegetationChunk {
    /// Returns the total number of vegetation instances across all species batches in this chunk.
    pub fn total_instances(&self) -> usize {
        self.batches.iter().map(|b| b.instances.len()).sum()
    }
}

/// Per-frame RNDR Fold culling, LOD distribution, and GPU residency statistics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VegetationResidencyStats {
    /// Total populated vegetation chunks scattered across the terrain.
    pub total_chunks: u32,
    /// Number of chunks kept resident within budget this frame.
    pub resident_chunks: u32,
    /// Number of needed (`vis.any()`) chunks evicted/shed due to chunk or instance caps.
    pub evicted_chunks: u32,
    /// Number of resident chunks visible to the main camera frustum.
    pub visible_camera_chunks: u32,
    /// Number of resident chunks casting directional shadows into at least one active cascade.
    pub shadow_caster_chunks: u32,
    /// Total scattered instances across all chunks.
    pub total_instances: u32,
    /// Total instances currently resident within GPU budget.
    pub resident_instances: u32,
    /// Resident instance counts broken down by `[Lod0, Lod1, Lod2]`.
    pub lod_instance_counts: [u32; 3],
}

/// Indexed procedural mesh for a single `(species, LOD)` pair.
#[derive(Clone, Debug)]
pub struct SpeciesMesh {
    /// Mesh vertices in species-local space.
    pub vertices: Vec<VegetationVertex>,
    /// Triangle index list (`indices.len() % 3 == 0`).
    pub indices: Vec<u32>,
    /// Tight local-space AABB minimum corner.
    pub local_min: Vec3,
    /// Tight local-space AABB maximum corner.
    pub local_max: Vec3,
}

impl SpeciesMesh {
    /// Number of triangles in this mesh.
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
}

/// Complete static 3-LOD procedural mesh library covering all seven [`VegetationSpeciesKind`] variants.
#[derive(Clone, Debug)]
pub struct SpeciesMeshLibrary {
    /// Meshes indexed by `[kind.index()][lod.index()]`.
    pub meshes: [[SpeciesMesh; 3]; 7],
}

impl SpeciesMeshLibrary {
    /// Looks up the procedural mesh for `(kind, lod)`.
    pub fn get(&self, kind: VegetationSpeciesKind, lod: VegetationLod) -> &SpeciesMesh {
        &self.meshes[kind.index()][lod.index()]
    }
}

/// Builds the complete 7-species × 3-LOD procedural vegetation mesh library.
pub fn build_species_meshes() -> SpeciesMeshLibrary {
    let meshes = std::array::from_fn(|k| {
        let kind = VegetationSpeciesKind::ALL[k];
        std::array::from_fn(|l| build_single_species_mesh(kind, VegetationLod::ALL[l]))
    });
    SpeciesMeshLibrary { meshes }
}

/// Deterministically scatters all active biome rules across spatial chunks snapped onto `terrain`.
///
/// [`VegetationSpeciesKind::Tree`] rules are scattered first so subsequent rules with
/// [`BiomeSpeciesRule::canopy_affinity`] (`> 0.0`) naturally gather dead leaves, ferns, and moss
/// beneath placed tree crowns.
pub fn scatter_vegetation(terrain: &Terrain, field: &VegetationField) -> Vec<VegetationChunk> {
    if !field.is_active() {
        return Vec::new();
    }
    let terrain_size = terrain_effective_size(terrain);
    let half = terrain_size * 0.5;
    let chunk_size = if field.chunk_size.is_finite() && field.chunk_size >= 2.0 {
        field.chunk_size
    } else {
        16.0
    };
    let grid_side = (terrain_size / chunk_size).ceil().max(1.0) as i32;
    let chunk_count = (grid_side * grid_side) as usize;

    let library = build_species_meshes();
    let species_bounds: [(Vec3, Vec3); 7] = std::array::from_fn(|k| {
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for mesh in &library.meshes[k] {
            lo = lo.min(mesh.local_min);
            hi = hi.max(mesh.local_max);
        }
        (lo, hi)
    });

    let mut chunk_batches: Vec<Vec<VegetationSpeciesBatch>> =
        (0..chunk_count).map(|_| Vec::new()).collect();
    let mut tree_canopies: Vec<(Vec3, f32)> = Vec::new();

    // Pass 1: Trees first so understory species can query real placed canopy footprints.
    for (species_index, rule) in field.species.iter().enumerate() {
        if rule.kind != VegetationSpeciesKind::Tree {
            continue;
        }
        scatter_rule_across_chunks(
            terrain,
            field,
            rule,
            species_index,
            terrain_size,
            half,
            chunk_size,
            grid_side,
            &[],
            &mut chunk_batches,
            Some(&mut tree_canopies),
        );
    }

    // Pass 2: All non-tree species, respecting canopy_affinity against placed trees.
    for (species_index, rule) in field.species.iter().enumerate() {
        if rule.kind == VegetationSpeciesKind::Tree {
            continue;
        }
        scatter_rule_across_chunks(
            terrain,
            field,
            rule,
            species_index,
            terrain_size,
            half,
            chunk_size,
            grid_side,
            &tree_canopies,
            &mut chunk_batches,
            None,
        );
    }

    let mut chunks = Vec::new();
    for cz in 0..grid_side {
        for cx in 0..grid_side {
            let idx = (cz * grid_side + cx) as usize;
            let mut batches = std::mem::take(&mut chunk_batches[idx]);
            batches.retain(|b| !b.instances.is_empty());
            if batches.is_empty() {
                continue;
            }
            batches.sort_by_key(|b| b.species_index);

            let mut low = Vec3::splat(f32::INFINITY);
            let mut high = Vec3::splat(f32::NEG_INFINITY);
            for batch in &batches {
                let (local_min, local_max) = species_bounds[batch.kind.index()];
                let base_horiz = local_min
                    .x
                    .abs()
                    .max(local_max.x.abs())
                    .max(local_min.z.abs())
                    .max(local_max.z.abs())
                    * SQRT_2;
                for inst in &batch.instances {
                    let pos = Vec3::new(
                        inst.position_scale[0],
                        inst.position_scale[1],
                        inst.position_scale[2],
                    );
                    let scale = inst.position_scale[3].max(0.01);
                    let wind_flex = inst.phase_flex_meta[1].max(0.0);
                    let wind_slack = 0.35 * scale * wind_flex;
                    let horiz = base_horiz * scale + wind_slack;
                    let y_min = pos.y + local_min.y * scale - horiz * 0.25;
                    let y_max = pos.y + local_max.y * scale + horiz * 0.25;
                    low = low.min(Vec3::new(pos.x - horiz, y_min, pos.z - horiz));
                    high = high.max(Vec3::new(pos.x + horiz, y_max, pos.z + horiz));
                }
            }
            chunks.push(VegetationChunk {
                coord: [cx, cz],
                low,
                high,
                batches,
            });
        }
    }
    chunks
}

/// Extracts world-space tree canopy spheres `(center, radius, linear_bounce_rgb)` from scattered
/// chunks for baking canopy contact shadows and dappled green bounce into static scene lightmaps.
pub fn canopy_spheres(chunks: &[VegetationChunk]) -> Vec<(Vec3, f32, [f32; 3])> {
    let mut spheres = Vec::new();
    for chunk in chunks {
        for batch in &chunk.batches {
            if batch.kind != VegetationSpeciesKind::Tree {
                continue;
            }
            for inst in &batch.instances {
                let scale = inst.position_scale[3].max(0.01);
                let center = Vec3::new(
                    inst.position_scale[0],
                    inst.position_scale[1] + 1.28 * scale,
                    inst.position_scale[2],
                );
                let radius = 0.85 * scale; // design-lint: 3D world-space tree canopy sphere radius.
                let bounce_rgb = [
                    inst.color_tint_trans[0],
                    inst.color_tint_trans[1],
                    inst.color_tint_trans[2],
                ];
                spheres.push((center, radius, bounce_rgb));
            }
        }
    }
    spheres
}

// ---------------------------------------------------------------------------
// Scatter internals
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn scatter_rule_across_chunks(
    terrain: &Terrain,
    field: &VegetationField,
    rule: &BiomeSpeciesRule,
    species_index: usize,
    terrain_size: f32,
    half: f32,
    chunk_size: f32,
    grid_side: i32,
    tree_canopies: &[(Vec3, f32)],
    chunk_batches: &mut [Vec<VegetationSpeciesBatch>],
    mut record_trees: Option<&mut Vec<(Vec3, f32)>>,
) {
    if !rule.density.is_finite() || rule.density <= 0.0 {
        return;
    }
    let min_scale = if rule.min_scale.is_finite() && rule.min_scale > 0.0 {
        rule.min_scale
    } else {
        0.5
    };
    let max_scale = if rule.max_scale.is_finite() && rule.max_scale >= min_scale {
        rule.max_scale
    } else {
        min_scale
    };
    let cluster_radius = if rule.cluster_radius.is_finite() && rule.cluster_radius > 0.0 {
        rule.cluster_radius
    } else {
        0.0
    };
    let cluster_strength = if rule.cluster_strength.is_finite() {
        rule.cluster_strength.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let canopy_affinity = if rule.canopy_affinity.is_finite() {
        rule.canopy_affinity.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let transmission = if rule.transmission.is_finite() {
        rule.transmission.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let wind_flex = if rule.wind_flex.is_finite() {
        rule.wind_flex.clamp(0.0, 1.5)
    } else {
        0.5
    };

    let primary_lin = color_to_linear(rule.color_primary);
    let secondary_lin = color_to_linear(rule.color_secondary);
    let accent_lin = color_to_linear(rule.color_accent);

    let rule_seed = field
        .seed
        .wrapping_add((species_index as u32).wrapping_mul(0x9e37_79b9))
        .wrapping_add((rule.kind.index() as u32).wrapping_mul(0x85eb_ca6b));

    for cz in 0..grid_side {
        let z0 = -half + cz as f32 * chunk_size;
        let z1 = (z0 + chunk_size).min(half);
        let depth = z1 - z0;
        if depth <= 1e-3 {
            continue;
        }
        for cx in 0..grid_side {
            let x0 = -half + cx as f32 * chunk_size;
            let x1 = (x0 + chunk_size).min(half);
            let width = x1 - x0;
            if width <= 1e-3 {
                continue;
            }
            let area = width * depth;
            let candidates = ((area * (rule.density / 100.0)).round() as usize)
                .min(MAX_CANDIDATES_PER_CHUNK_SPECIES);
            if candidates == 0 {
                continue;
            }

            // Collect nearby trees whose canopy litter ring overlaps this chunk for canopy_affinity.
            let local_trees: Vec<(Vec3, f32)> =
                if canopy_affinity > 0.0 && !tree_canopies.is_empty() {
                    tree_canopies
                        .iter()
                        .copied()
                        .filter(|(c, r)| {
                            let reach = r * 1.4;
                            c.x >= x0 - reach
                                && c.x <= x1 + reach
                                && c.z >= z0 - reach
                                && c.z <= z1 + reach
                        })
                        .collect()
                } else {
                    Vec::new()
                };

            // Pre-generate deterministic Neyman-Scott cluster centres for this chunk.
            let cluster_count = if cluster_radius > 1e-3 && cluster_strength > 0.0 {
                rule.cluster_count_per_chunk.min(32) as usize
            } else {
                0
            };
            let mut clusters = Vec::with_capacity(cluster_count);
            for ci in 0..cluster_count {
                let hc = hash_4(cx, cz, ci as i32, rule_seed ^ 0x517c_c1b7);
                let px = x0 + hash_to_unit_f32(hc) * width;
                let pz = z0 + hash_to_unit_f32(hc.rotate_left(13)) * depth;
                clusters.push([px, pz]);
            }

            let mut instances = Vec::new();
            for i in 0..candidates {
                let h0 = hash_4(cx, cz, i as i32, rule_seed);
                let h1 = hash_4(cx, cz, i as i32, rule_seed.wrapping_add(0x7f4a_7c15));
                let h2 = hash_4(cx, cz, i as i32, rule_seed.wrapping_add(0x27d4_eb2d));
                let h3 = hash_4(cx, cz, i as i32, rule_seed.wrapping_add(0x1656_67b1));

                let u_canopy = hash_to_unit_f32(h0);
                let u_cluster = hash_to_unit_f32(h0.rotate_left(11));

                let (x, z) = if canopy_affinity > 0.0 && u_canopy < canopy_affinity {
                    if local_trees.is_empty() {
                        // High canopy-affinity species stay scarce in treeless open chunks.
                        if hash_to_unit_f32(h0.rotate_left(23)) < canopy_affinity * 0.90 {
                            continue;
                        }
                        (
                            x0 + hash_to_unit_f32(h1) * width,
                            z0 + hash_to_unit_f32(h1.rotate_left(15)) * depth,
                        )
                    } else {
                        let tree_idx = (h1 as usize) % local_trees.len();
                        let (tree_c, tree_r) = local_trees[tree_idx];
                        let ang = hash_to_unit_f32(h1.rotate_left(9)) * TAU;
                        let rad_u = hash_to_unit_f32(h1.rotate_left(19));
                        let rad = tree_r * (0.18 + 1.18 * rad_u.sqrt());
                        let px = tree_c.x + ang.cos() * rad;
                        let pz = tree_c.z + ang.sin() * rad;
                        if px < x0 || px > x1 || pz < z0 || pz > z1 {
                            continue;
                        }
                        (px, pz)
                    }
                } else if !clusters.is_empty() && u_cluster < cluster_strength {
                    let c_idx = (h1 as usize) % clusters.len();
                    let center = clusters[c_idx];
                    let ang = hash_to_unit_f32(h1.rotate_left(9)) * TAU;
                    let r0 = hash_to_unit_f32(h1.rotate_left(19));
                    let r1 = hash_to_unit_f32(h2);
                    // Bell-shaped radial falloff clusters tightly near the centre with soft fringes.
                    let rad = cluster_radius * r0.sqrt() * (0.35 + 0.65 * r1);
                    let px = (center[0] + ang.cos() * rad).clamp(x0, x1);
                    let pz = (center[1] + ang.sin() * rad).clamp(z0, z1);
                    (px, pz)
                } else {
                    (
                        x0 + hash_to_unit_f32(h1) * width,
                        z0 + hash_to_unit_f32(h1.rotate_left(15)) * depth,
                    )
                };

                let y = terrain.height_at(x, z);
                if !y.is_finite() || y < rule.min_elevation || y > rule.max_elevation {
                    continue;
                }
                let n = terrain.normal_at(x, z);
                let slope = (1.0 - n.y.clamp(0.0, 1.0)).clamp(0.0, 1.0);
                if slope < rule.min_slope || slope > rule.max_slope {
                    continue;
                }

                let mask_density = field.mask.sample_density(terrain_size, x, z);
                let mask_excl = if rule.respect_exclusion {
                    field.mask.sample_exclusion(terrain_size, x, z)
                } else {
                    0.0
                };
                let keep_prob = (mask_density * (1.0 - mask_excl)).clamp(0.0, 1.0);
                if keep_prob <= 1e-4 || hash_to_unit_f32(h2.rotate_left(11)) >= keep_prob {
                    continue;
                }

                let scale =
                    min_scale + (max_scale - min_scale) * hash_to_unit_f32(h2.rotate_left(21));
                let yaw = hash_to_unit_f32(h3) * TAU;
                let wind_phase = hash_to_unit_f32(h3.rotate_left(13)) * TAU;

                let u_tint = hash_to_unit_f32(h3.rotate_left(23));
                let jitter = 0.88 + 0.24 * hash_to_unit_f32(h0.rotate_left(17));
                let tint = blend_species_tint(
                    rule.kind,
                    primary_lin,
                    secondary_lin,
                    accent_lin,
                    u_tint,
                    jitter,
                );

                if let Some(trees) = record_trees.as_deref_mut() {
                    trees.push((Vec3::new(x, y + 1.28 * scale, z), 0.85 * scale));
                }

                instances.push(VegetationInstance {
                    position_scale: [x, y, z, scale],
                    normal_yaw: [n.x, n.y, n.z, yaw],
                    color_tint_trans: [tint[0], tint[1], tint[2], transmission],
                    phase_flex_meta: [wind_phase, wind_flex, rule.kind.index() as f32, 0.0],
                });
            }

            if !instances.is_empty() {
                let chunk_idx = (cz * grid_side + cx) as usize;
                chunk_batches[chunk_idx].push(VegetationSpeciesBatch {
                    species_index,
                    kind: rule.kind,
                    casts_shadow: rule.casts_shadow,
                    instances,
                });
            }
        }
    }
}

fn blend_species_tint(
    kind: VegetationSpeciesKind,
    primary: [f32; 3],
    secondary: [f32; 3],
    accent: [f32; 3],
    u: f32,
    brightness: f32,
) -> [f32; 3] {
    let (a, b, t) = match kind {
        // Trees & wildflowers keep vivid canopy/petal hues from secondary -> accent.
        VegetationSpeciesKind::Tree | VegetationSpeciesKind::Wildflower => {
            (secondary, accent, 0.15 + 0.50 * u)
        }
        // Ground cover blends subtly with primary for organic mottled depth.
        _ => {
            let mid = [
                primary[0] * 0.18 + secondary[0] * 0.82,
                primary[1] * 0.18 + secondary[1] * 0.82,
                primary[2] * 0.18 + secondary[2] * 0.82,
            ];
            (mid, accent, 0.12 + 0.42 * u)
        }
    };
    [
        ((a[0] + (b[0] - a[0]) * t) * brightness).max(0.0),
        ((a[1] + (b[1] - a[1]) * t) * brightness).max(0.0),
        ((a[2] + (b[2] - a[2]) * t) * brightness).max(0.0),
    ]
}

// ---------------------------------------------------------------------------
// RNDR Fold Culling, LOD Selection & Bounded Residency Planning
// ---------------------------------------------------------------------------

/// Planned draw batch inside a resident chunk with its camera-distance LOD selected.
#[cfg(feature = "viewport")]
#[derive(Clone, Debug)]
pub(crate) struct PlannedVegetationBatch {
    /// Index into `VegetationChunk::batches` and the chunk's resident buffer vector.
    pub batch_index: usize,
    /// Procedural mesh archetype.
    pub kind: VegetationSpeciesKind,
    /// Distance-selected LOD for this frame.
    pub lod: VegetationLod,
    /// Whether this batch participates in shadow passes.
    pub casts_shadow: bool,
    /// Instance count to draw.
    pub instance_count: u32,
}

/// Planned resident chunk for the current frame with RNDR Fold visibility flags.
#[cfg(feature = "viewport")]
#[derive(Clone, Debug)]
pub(crate) struct PlannedVegetationChunk {
    /// Index into the scattered `Vec<VegetationChunk>`.
    pub chunk_index: usize,
    /// Camera and CSM cascade visibility from [`crate::rndr_fold::Views::block`].
    pub vis: crate::rndr_fold::Visibility,
    /// Batches to submit for this chunk.
    pub batches: Vec<PlannedVegetationBatch>,
}

/// Complete per-frame culling, LOD, and residency plan for [`VegetationGpu`].
#[cfg(feature = "viewport")]
#[derive(Clone, Debug, Default)]
pub(crate) struct VegetationFramePlan {
    /// Chunks admitted into GPU residency this frame, ordered by priority.
    pub resident: Vec<PlannedVegetationChunk>,
    /// Frame culling, LOD, and residency metrics.
    pub stats: VegetationResidencyStats,
}

/// Selects a [`VegetationLod`] from `distance` to chunk centre and `[lod0_to_lod1, lod1_to_lod2]`.
#[cfg(feature = "viewport")]
fn select_lod(distance: f32, lod_distances: [f32; 2]) -> VegetationLod {
    let d0 = if lod_distances[0].is_finite() && lod_distances[0] > 0.0 {
        lod_distances[0]
    } else {
        16.0
    };
    let d1 = if lod_distances[1].is_finite() && lod_distances[1] >= d0 {
        lod_distances[1]
    } else {
        d0 * 2.2
    };
    if distance < d0 {
        VegetationLod::Lod0
    } else if distance < d1 {
        VegetationLod::Lod1
    } else {
        VegetationLod::Lod2
    }
}

/// Classifies every [`VegetationChunk`] through RNDR Fold [`Views::block`], selects per-species
/// LODs from distance to `camera_pos`, and enforces [`VegetationField::max_resident_chunks`] and
/// [`VegetationField::max_resident_instances`].
#[cfg(feature = "viewport")]
pub(crate) fn plan_vegetation_frame(
    chunks: &[VegetationChunk],
    field: &VegetationField,
    views: &crate::rndr_fold::Views,
    camera_pos: Vec3,
) -> VegetationFramePlan {
    let total_chunks = chunks.len() as u32;
    let total_instances: u32 = chunks.iter().map(|c| c.total_instances() as u32).sum();
    let mut stats = VegetationResidencyStats {
        total_chunks,
        total_instances,
        ..Default::default()
    };
    if chunks.is_empty() {
        return VegetationFramePlan {
            resident: Vec::new(),
            stats,
        };
    }

    struct Candidate {
        chunk_index: usize,
        vis: crate::rndr_fold::Visibility,
        distance: f32,
        casts_any_cascade: bool,
    }

    let mut candidates = Vec::new();
    for (chunk_index, chunk) in chunks.iter().enumerate() {
        let vis = views.block(Mat4::IDENTITY, chunk.low, chunk.high);
        if !vis.any() {
            continue;
        }
        let has_shadow_caster = chunk
            .batches
            .iter()
            .any(|b| b.casts_shadow && !b.instances.is_empty());
        let casts_any_cascade =
            has_shadow_caster && (0..crate::shadow::CASCADE_COUNT).any(|layer| vis.casts(layer));
        if !vis.camera && !casts_any_cascade {
            continue;
        }
        let center = (chunk.low + chunk.high) * 0.5;
        let distance = center.distance(camera_pos);
        candidates.push(Candidate {
            chunk_index,
            vis,
            distance,
            casts_any_cascade,
        });
    }

    // Prioritize camera-visible chunks over shadow-only chunks, then nearest distance first.
    candidates.sort_by(|a, b| {
        b.vis
            .camera
            .cmp(&a.vis.camera)
            .then_with(|| a.distance.total_cmp(&b.distance))
            .then_with(|| a.chunk_index.cmp(&b.chunk_index))
    });

    let max_chunks = field.max_resident_chunks as usize;
    let max_instances = field.max_resident_instances as usize;
    let mut resident = Vec::with_capacity(candidates.len().min(max_chunks));

    for cand in candidates {
        let chunk = &chunks[cand.chunk_index];
        let chunk_inst = chunk.total_instances();
        if resident.len() >= max_chunks
            || (stats.resident_instances as usize) + chunk_inst > max_instances
        {
            stats.evicted_chunks += 1;
            continue;
        }

        let mut planned_batches = Vec::with_capacity(chunk.batches.len());
        for (batch_index, batch) in chunk.batches.iter().enumerate() {
            if batch.instances.is_empty() {
                continue;
            }
            let lod_dist = field
                .species
                .get(batch.species_index)
                .map_or([16.0, 38.0], |r| r.lod_distances);
            let lod = select_lod(cand.distance, lod_dist);
            let count = batch.instances.len() as u32;
            stats.lod_instance_counts[lod.index()] += count;
            planned_batches.push(PlannedVegetationBatch {
                batch_index,
                kind: batch.kind,
                lod,
                casts_shadow: batch.casts_shadow,
                instance_count: count,
            });
        }

        stats.resident_chunks += 1;
        stats.resident_instances += chunk_inst as u32;
        if cand.vis.camera {
            stats.visible_camera_chunks += 1;
        }
        if cand.casts_any_cascade {
            stats.shadow_caster_chunks += 1;
        }
        resident.push(PlannedVegetationChunk {
            chunk_index: cand.chunk_index,
            vis: cand.vis,
            batches: planned_batches,
        });
    }

    VegetationFramePlan { resident, stats }
}

// ---------------------------------------------------------------------------
// GPU Renderer (`#[cfg(feature = "viewport")]`)
// ---------------------------------------------------------------------------

#[cfg(feature = "viewport")]
#[derive(Clone, Copy, Debug)]
struct MeshRange {
    first_index: u32,
    index_count: u32,
    base_vertex: i32,
}

/// Cached GPU pipelines, static 3-LOD species mesh library, and bounded resident chunk buffers.
#[cfg(feature = "viewport")]
pub(crate) struct VegetationGpu {
    shaded_pipeline: wgpu::RenderPipeline,
    shadow_pipeline: wgpu::RenderPipeline,
    gbuf_pipeline: wgpu::RenderPipeline,
    uniform_buffer: wgpu::Buffer,
    uniform_bind: wgpu::BindGroup,
    mesh_vertices: wgpu::Buffer,
    mesh_indices: wgpu::Buffer,
    mesh_ranges: [[MeshRange; 3]; 7],
    field_hash: Option<u64>,
    chunks: Vec<VegetationChunk>,
    resident_buffers: HashMap<usize, Vec<Option<wgpu::Buffer>>>,
    plan: VegetationFramePlan,
}

#[cfg(feature = "viewport")]
impl VegetationGpu {
    /// Depth buffer format shared with the viewport and CSM shadow maps.
    const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
    /// Normal/roughness and F0 G-buffer format for the 1x prepass.
    const GBUF_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
    /// Byte size of `VegParams` (`2 × vec4<f32>` = 32 bytes).
    const UNIFORM_BYTES: u64 = 32;

    /// Builds vegetation render pipelines and uploads the static 7-species × 3-LOD mesh library once.
    ///
    /// `shader` must include `vegetation.wgsl` concatenated after `viewport.wgsl` and `terrain.wgsl`.
    pub(crate) fn new(
        device: &wgpu::Device,
        shaded_layout: &wgpu::BindGroupLayout,
        frame_layout: &wgpu::BindGroupLayout,
        format: wgpu::TextureFormat,
        samples: u32,
        shader: &wgpu::ShaderModule,
    ) -> Self {
        let vertex_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<VegetationVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x3,
                1 => Float32x3,
                2 => Float32x3,
                3 => Float32x3,
                8 => Float32x2,
                9 => Float32,
            ],
        };
        let instance_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<VegetationInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                4 => Float32x4,
                5 => Float32x4,
                6 => Float32x4,
                7 => Float32x4,
            ],
        };

        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motion-vegetation-uniform"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 7,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("motion-vegetation-uniform"),
            size: Self::UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("motion-vegetation-uniform"),
            layout: &uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 7,
                resource: uniform_buffer.as_entire_binding(),
            }],
        });

        let double_sided = wgpu::PrimitiveState {
            cull_mode: None,
            ..Default::default()
        };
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

        let shaded_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("motion-vegetation-shaded"),
            bind_group_layouts: &[Some(shaded_layout), Some(&uniform_layout)],
            immediate_size: 0,
        });
        let shaded_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("motion-vegetation-shaded"),
            layout: Some(&shaded_pipe_layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vegetation_vs"),
                compilation_options: Default::default(),
                buffers: &[Some(vertex_layout.clone()), Some(instance_layout.clone())],
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("vegetation_fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: double_sided,
            depth_stencil: Some(depth_state.clone()),
            multisample: wgpu::MultisampleState {
                count: samples,
                ..Default::default()
            },
            multiview_mask: None,
            cache: None,
        });

        let pass_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("motion-vegetation-pass"),
            bind_group_layouts: &[Some(frame_layout), Some(&uniform_layout)],
            immediate_size: 0,
        });
        let shadow_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("motion-vegetation-shadow"),
            layout: Some(&pass_pipe_layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vegetation_shadow_vs"),
                compilation_options: Default::default(),
                buffers: &[Some(vertex_layout.clone()), Some(instance_layout.clone())],
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("vegetation_shadow_fs"),
                compilation_options: Default::default(),
                targets: &[],
            }),
            primitive: double_sided,
            depth_stencil: Some(depth_state.clone()),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let gbuf_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("motion-vegetation-gbuf"),
            layout: Some(&pass_pipe_layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vegetation_gbuf_vs"),
                compilation_options: Default::default(),
                buffers: &[Some(vertex_layout), Some(instance_layout)],
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("vegetation_gbuf_fs"),
                compilation_options: Default::default(),
                targets: &gbuf_targets,
            }),
            primitive: double_sided,
            depth_stencil: Some(depth_state),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        // Pack all 7 × 3 procedural species meshes into one shared static vertex + index buffer.
        let library = build_species_meshes();
        let mut all_vertices = Vec::new();
        let mut all_indices = Vec::new();
        let mut mesh_ranges = [[MeshRange {
            first_index: 0,
            index_count: 0,
            base_vertex: 0,
        }; 3]; 7];
        for (k, species_lods) in library.meshes.iter().enumerate() {
            for (l, mesh) in species_lods.iter().enumerate() {
                let base_vertex = all_vertices.len() as i32;
                let first_index = all_indices.len() as u32;
                all_vertices.extend_from_slice(&mesh.vertices);
                all_indices.extend_from_slice(&mesh.indices);
                mesh_ranges[k][l] = MeshRange {
                    first_index,
                    index_count: mesh.indices.len() as u32,
                    base_vertex,
                };
            }
        }
        let v_bytes = vertices_bytes(&all_vertices);
        let i_bytes = indices_bytes(&all_indices);
        let mesh_vertices = create_static_buffer(
            device,
            "motion-vegetation-meshes-v",
            &v_bytes,
            wgpu::BufferUsages::VERTEX,
        );
        let mesh_indices = create_static_buffer(
            device,
            "motion-vegetation-meshes-i",
            &i_bytes,
            wgpu::BufferUsages::INDEX,
        );

        Self {
            shaded_pipeline,
            shadow_pipeline,
            gbuf_pipeline,
            uniform_buffer,
            uniform_bind,
            mesh_vertices,
            mesh_indices,
            mesh_ranges,
            field_hash: None,
            chunks: Vec::new(),
            resident_buffers: HashMap::new(),
            plan: VegetationFramePlan::default(),
        }
    }

    /// Updates wind uniforms, re-scatters only when [`VegetationField::fingerprint`] changes,
    /// runs RNDR Fold culling & LOD planning, uploads newly admitted chunks, and evicts dropped
    /// chunk GPU buffers so residency stays strictly within budget.
    pub(crate) fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        terrain: &Terrain,
        field: &VegetationField,
        views: &crate::rndr_fold::Views,
        camera_pos: Vec3,
    ) {
        let dir_x = field.wind_direction[0];
        let dir_z = field.wind_direction[1];
        let dir_len = dir_x.hypot(dir_z);
        let (wx, wz) = if dir_len.is_finite() && dir_len > 1e-4 {
            (dir_x / dir_len, dir_z / dir_len)
        } else {
            (0.85, 0.526_782_7)
        };
        let wind_str = if field.wind_strength.is_finite() {
            field.wind_strength.max(0.0)
        } else {
            0.0
        };
        let wind_time = if field.wind_time.is_finite() {
            field.wind_time
        } else {
            0.0
        };
        let gust_freq = if field.wind_gust_frequency.is_finite() {
            field.wind_gust_frequency.max(0.05)
        } else {
            0.5
        };
        let trans_str = if field.transmission_strength.is_finite() {
            field.transmission_strength.max(0.0)
        } else {
            0.0
        };
        let params = [wx, wz, wind_str, wind_time, gust_freq, trans_str, 0.0, 0.0];
        let mut uniform_bytes = [0_u8; 32];
        for (i, val) in params.iter().enumerate() {
            uniform_bytes[i * 4..(i + 1) * 4].copy_from_slice(&val.to_le_bytes());
        }
        queue.write_buffer(&self.uniform_buffer, 0, &uniform_bytes);

        let fp = field.fingerprint(terrain);
        if self.field_hash != Some(fp) {
            self.chunks = scatter_vegetation(terrain, field);
            self.resident_buffers.clear();
            self.field_hash = Some(fp);
        }

        let plan = plan_vegetation_frame(&self.chunks, field, views, camera_pos);
        let resident_set: HashSet<usize> = plan.resident.iter().map(|c| c.chunk_index).collect();
        // Evict GPU buffers for any chunks that left the residency budget this frame.
        self.resident_buffers
            .retain(|chunk_idx, _| resident_set.contains(chunk_idx));

        for planned in &plan.resident {
            self.resident_buffers
                .entry(planned.chunk_index)
                .or_insert_with(|| {
                    upload_chunk_batches(device, queue, &self.chunks[planned.chunk_index])
                });
        }
        self.plan = plan;
    }

    /// Returns the most recent frame's culling, LOD, and residency statistics.
    pub(crate) fn stats(&self) -> VegetationResidencyStats {
        self.plan.stats
    }

    /// Draws shadow-casting species for resident chunks intersecting `cascade_layer` (or all
    /// resident shadow-casting chunks when `cascade_layer` is `None`).
    pub(crate) fn draw_shadow(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        view_bind: &wgpu::BindGroup,
        cascade_layer: Option<usize>,
    ) {
        if self.plan.resident.is_empty() {
            return;
        }
        pass.set_pipeline(&self.shadow_pipeline);
        pass.set_bind_group(0, view_bind, &[]);
        pass.set_bind_group(1, &self.uniform_bind, &[]);
        pass.set_vertex_buffer(0, self.mesh_vertices.slice(..));
        pass.set_index_buffer(self.mesh_indices.slice(..), wgpu::IndexFormat::Uint32);

        for planned in &self.plan.resident {
            if cascade_layer.is_some_and(|layer| !planned.vis.casts(layer)) {
                continue;
            }
            let Some(buffers) = self.resident_buffers.get(&planned.chunk_index) else {
                continue;
            };
            for batch in &planned.batches {
                if !batch.casts_shadow || batch.instance_count == 0 {
                    continue;
                }
                let Some(Some(inst_buf)) = buffers.get(batch.batch_index) else {
                    continue;
                };
                let range = self.mesh_ranges[batch.kind.index()][batch.lod.index()];
                pass.set_vertex_buffer(1, inst_buf.slice(..));
                pass.draw_indexed(
                    range.first_index..range.first_index + range.index_count,
                    range.base_vertex,
                    0..batch.instance_count,
                );
            }
        }
    }

    /// Draws camera-visible resident vegetation chunks into the 1x normal/roughness/F0 G-buffer.
    pub(crate) fn draw_gbuf(&self, pass: &mut wgpu::RenderPass<'_>, cam_bind: &wgpu::BindGroup) {
        if self.plan.resident.is_empty() {
            return;
        }
        pass.set_pipeline(&self.gbuf_pipeline);
        pass.set_bind_group(0, cam_bind, &[]);
        pass.set_bind_group(1, &self.uniform_bind, &[]);
        pass.set_vertex_buffer(0, self.mesh_vertices.slice(..));
        pass.set_index_buffer(self.mesh_indices.slice(..), wgpu::IndexFormat::Uint32);
        self.draw_camera_chunks(pass);
    }

    /// Draws camera-visible resident vegetation chunks into the main HDR PBR pass.
    pub(crate) fn draw_shaded(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        shaded_bind: &wgpu::BindGroup,
    ) {
        if self.plan.resident.is_empty() {
            return;
        }
        pass.set_pipeline(&self.shaded_pipeline);
        pass.set_bind_group(0, shaded_bind, &[]);
        pass.set_bind_group(1, &self.uniform_bind, &[]);
        pass.set_vertex_buffer(0, self.mesh_vertices.slice(..));
        pass.set_index_buffer(self.mesh_indices.slice(..), wgpu::IndexFormat::Uint32);
        self.draw_camera_chunks(pass);
    }

    fn draw_camera_chunks(&self, pass: &mut wgpu::RenderPass<'_>) {
        for planned in &self.plan.resident {
            if !planned.vis.camera {
                continue;
            }
            let Some(buffers) = self.resident_buffers.get(&planned.chunk_index) else {
                continue;
            };
            for batch in &planned.batches {
                if batch.instance_count == 0 {
                    continue;
                }
                let Some(Some(inst_buf)) = buffers.get(batch.batch_index) else {
                    continue;
                };
                let range = self.mesh_ranges[batch.kind.index()][batch.lod.index()];
                pass.set_vertex_buffer(1, inst_buf.slice(..));
                pass.draw_indexed(
                    range.first_index..range.first_index + range.index_count,
                    range.base_vertex,
                    0..batch.instance_count,
                );
            }
        }
    }
}

#[cfg(feature = "viewport")]
fn create_static_buffer(
    device: &wgpu::Device,
    label: &str,
    data: &[u8],
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    let size = (data.len().max(4) as u64).next_multiple_of(4);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage,
        mapped_at_creation: true,
    });
    let mut padded = vec![0u8; size as usize];
    padded[..data.len()].copy_from_slice(data);
    {
        let mut mapped = buffer
            .slice(..)
            .get_mapped_range_mut()
            .expect("mapped_at_creation buffer must be mappable");
        mapped.copy_from_slice(&padded);
    }
    buffer.unmap();
    buffer
}

#[cfg(feature = "viewport")]
fn upload_chunk_batches(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    chunk: &VegetationChunk,
) -> Vec<Option<wgpu::Buffer>> {
    chunk
        .batches
        .iter()
        .map(|batch| {
            if batch.instances.is_empty() {
                return None;
            }
            let data = instances_bytes(&batch.instances);
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("motion-vegetation-instances"),
                size: (data.len() as u64).max(4),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&buffer, 0, &data);
            Some(buffer)
        })
        .collect()
}

#[cfg(feature = "viewport")]
fn vertices_bytes(vertices: &[VegetationVertex]) -> Vec<u8> {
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
        for f in v.meta {
            out.extend_from_slice(&f.to_le_bytes());
        }
        for f in v.uv {
            out.extend_from_slice(&f.to_le_bytes());
        }
        out.extend_from_slice(&v.card_kind.to_le_bytes());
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
fn instances_bytes(instances: &[VegetationInstance]) -> Vec<u8> {
    let mut out = Vec::with_capacity(std::mem::size_of_val(instances));
    for inst in instances {
        for f in inst.position_scale {
            out.extend_from_slice(&f.to_le_bytes());
        }
        for f in inst.normal_yaw {
            out.extend_from_slice(&f.to_le_bytes());
        }
        for f in inst.color_tint_trans {
            out.extend_from_slice(&f.to_le_bytes());
        }
        for f in inst.phase_flex_meta {
            out.extend_from_slice(&f.to_le_bytes());
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Procedural 3-LOD Species Mesh Builders (Alpha-Cutout Cards & L-System Trees)
// ---------------------------------------------------------------------------

/// Procedural foliage card kind encoded in [`VegetationVertex::card_kind`].
const CARD_WOOD: f32 = 0.0;
const CARD_GRASS: f32 = 1.0;
const CARD_LEAF_SPRIG: f32 = 2.0;
const CARD_FERN_FROND: f32 = 3.0;
const CARD_WILDFLOWER: f32 = 4.0;
const CARD_GROUND_LEAF: f32 = 5.0;

struct BranchAnchor {
    pos: Vec3,
    dir: Vec3,
    wind: f32,
    is_tip: bool,
}

struct MeshBuilder {
    vertices: Vec<VegetationVertex>,
    indices: Vec<u32>,
}

impl MeshBuilder {
    fn new() -> Self {
        Self {
            vertices: Vec::new(),
            indices: Vec::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_vertex(
        &mut self,
        pos: Vec3,
        norm: Vec3,
        color: [f32; 3],
        wind_weight: f32,
        transmission: f32,
        canopy_ao: f32,
        uv: [f32; 2],
        card_kind: f32,
    ) -> u32 {
        let n = norm.normalize_or_zero();
        let n = if n.length_squared() < 1e-6 {
            Vec3::Y
        } else {
            n
        };
        let idx = self.vertices.len() as u32;
        self.vertices.push(VegetationVertex {
            position: pos.to_array(),
            normal: n.to_array(),
            color,
            meta: [
                wind_weight.clamp(0.0, 1.0),
                transmission.clamp(0.0, 1.0),
                canopy_ao.clamp(0.25, 1.0),
            ],
            uv,
            card_kind,
        });
        idx
    }

    fn push_quad(&mut self, a: u32, b: u32, c: u32, d: u32) {
        self.indices.extend_from_slice(&[a, b, c, a, c, d]);
    }

    /// Adds a tapered cylindrical wood/bark segment between `p0` and `p1` with seamless cylindrical UVs.
    #[allow(clippy::too_many_arguments)]
    fn add_tapered_limb(
        &mut self,
        p0: Vec3,
        p1: Vec3,
        r0: f32,
        r1: f32,
        sides: usize,
        bark_color: [f32; 3],
        wind0: f32,
        wind1: f32,
        ao0: f32,
        ao1: f32,
    ) {
        let seg = p1 - p0;
        let len = seg.length();
        let axis = seg.normalize_or_zero();
        let axis = if axis.length_squared() < 1e-6 {
            Vec3::Y
        } else {
            axis
        };
        let ref_v = if axis.x.abs() > 0.9 { Vec3::Z } else { Vec3::X };
        let right = axis.cross(ref_v).normalize();
        let fwd = right.cross(axis).normalize();
        let v_top = (len * 2.4).max(0.25);

        let base_start = self.vertices.len() as u32;
        let top_col = [
            bark_color[0] * 1.12,
            bark_color[1] * 1.10,
            bark_color[2] * 1.08,
        ];
        // Emit `sides + 1` ring vertices so cylindrical UV `u` wraps cleanly from 0.0 to 1.0.
        for i in 0..=sides {
            let u = i as f32 / sides as f32;
            let ang = u * TAU;
            let radial = right * ang.cos() + fwd * ang.sin();
            self.push_vertex(
                p0 + radial * r0,
                radial,
                bark_color,
                wind0,
                0.0,
                ao0,
                [u, 0.0],
                CARD_WOOD,
            );
            self.push_vertex(
                p1 + radial * r1,
                radial,
                top_col,
                wind1,
                0.0,
                ao1,
                [u, v_top],
                CARD_WOOD,
            );
        }
        for i in 0..sides {
            let b0 = base_start + (i * 2) as u32;
            let t0 = b0 + 1;
            let b1 = base_start + ((i + 1) * 2) as u32;
            let t1 = b1 + 1;
            self.push_quad(b0, b1, t1, t0);
        }
    }

    /// Adds a single or gently V-folded alpha-cutout leaf-sprig card (`card_kind = 2.0`) with
    /// interior-to-outer canopy AO gradient and spherical canopy normal blending.
    #[allow(clippy::too_many_arguments)]
    fn add_leaf_sprig_card(
        &mut self,
        anchor: Vec3,
        right: Vec3,
        up: Vec3,
        half_w: f32,
        height: f32,
        crown_center: Vec3,
        crown_radii: Vec3,
        wind_base: f32,
        transmission: f32,
        folded: bool,
    ) {
        let r_axis = right.normalize_or_zero();
        let u_axis = up.normalize_or_zero();
        let card_n = r_axis.cross(u_axis).normalize_or_zero();
        let card_n = if card_n.length_squared() < 1e-6 {
            Vec3::Y
        } else {
            card_n
        };

        let sample_vert = |b: &mut MeshBuilder, pos: Vec3, uv: [f32; 2], tip_t: f32| -> u32 {
            let rel = Vec3::new(
                (pos.x - crown_center.x) / crown_radii.x.max(0.1),
                (pos.y - crown_center.y) / crown_radii.y.max(0.1),
                (pos.z - crown_center.z) / crown_radii.z.max(0.1),
            );
            let shell = rel.length().clamp(0.0, 1.25);
            let up_t = ((pos.y - (crown_center.y - crown_radii.y * 0.85))
                / (crown_radii.y * 1.85).max(0.1))
            .clamp(0.0, 1.0);
            let sun_t = (0.45 * shell.min(1.0) + 0.55 * up_t).clamp(0.0, 1.0);
            let ao = (0.34 + 0.34 * shell.min(1.0) + 0.36 * up_t).clamp(0.32, 1.0);
            let color = lerp_rgb([0.62, 0.72, 0.58], [1.20, 1.18, 0.86], sun_t);
            let outward =
                (pos - crown_center + Vec3::Y * (crown_radii.y * 0.42)).normalize_or_zero();
            let norm = (card_n * 0.32 + outward * 0.68).normalize();
            let wind = (wind_base + 0.24 * tip_t + 0.12 * up_t).clamp(0.18, 0.98);
            let trans = transmission * (0.72 + 0.28 * sun_t);
            b.push_vertex(pos, norm, color, wind, trans, ao, uv, CARD_LEAF_SPRIG)
        };

        let base_c = anchor - u_axis * (height * 0.14);
        let tip_c = anchor + u_axis * (height * 0.86);

        if folded {
            let fold = card_n * (-half_w * 0.22);
            let bl = sample_vert(self, base_c - r_axis * half_w + fold, [0.0, 0.0], 0.10);
            let bm = sample_vert(self, base_c, [0.5, 0.0], 0.0);
            let br = sample_vert(self, base_c + r_axis * half_w + fold, [1.0, 0.0], 0.10);
            let tl = sample_vert(self, tip_c - r_axis * half_w + fold, [0.0, 1.0], 1.0);
            let tm = sample_vert(self, tip_c, [0.5, 1.0], 0.92);
            let tr = sample_vert(self, tip_c + r_axis * half_w + fold, [1.0, 1.0], 1.0);
            self.push_quad(bl, bm, tm, tl);
            self.push_quad(bm, br, tr, tm);
        } else {
            let bl = sample_vert(self, base_c - r_axis * half_w, [0.0, 0.0], 0.0);
            let br = sample_vert(self, base_c + r_axis * half_w, [1.0, 0.0], 0.0);
            let tr = sample_vert(self, tip_c + r_axis * half_w, [1.0, 1.0], 1.0);
            let tl = sample_vert(self, tip_c - r_axis * half_w, [0.0, 1.0], 1.0);
            self.push_quad(bl, br, tr, tl);
        }
    }

    /// Adds a curved/arching alpha-cutout card strip spanning `u in [0, 1]` and `v in [0, 1]`.
    #[allow(clippy::too_many_arguments)]
    fn add_arched_card(
        &mut self,
        origin: Vec3,
        yaw: f32,
        half_w: f32,
        reach_linear: f32,
        reach_quad: f32,
        rise: f32,
        droop: f32,
        edge_cup: f32,
        segments: usize,
        base_color: [f32; 3],
        tip_color: [f32; 3],
        wind_base: f32,
        wind_tip: f32,
        trans_base: f32,
        trans_tip: f32,
        ao_base: f32,
        ao_tip: f32,
        normal_up_bias: f32,
        card_kind: f32,
    ) {
        let dir = Vec3::new(yaw.cos(), 0.0, yaw.sin());
        let side = Vec3::new(-dir.z, 0.0, dir.x);
        let segs = segments.max(1);

        let mut prev_l = 0_u32;
        let mut prev_r = 0_u32;
        for s in 0..=segs {
            let t = s as f32 / segs as f32;
            let reach = reach_linear * t + reach_quad * t * t;
            let y = origin.y + rise * t - droop * t * t;
            let center = Vec3::new(origin.x + dir.x * reach, y, origin.z + dir.z * reach);

            // Tangent along arch gives a natural outward normal blended softly toward +Y.
            let d_reach = reach_linear + 2.0 * reach_quad * t;
            let d_y = rise - 2.0 * droop * t;
            let tangent = (dir * d_reach + Vec3::Y * d_y).normalize_or_zero();
            let raw_n = side.cross(tangent).normalize_or_zero();
            let face_n = if raw_n.y < 0.0 { -raw_n } else { raw_n };
            let norm = (face_n * (1.0 - normal_up_bias) + Vec3::Y * normal_up_bias).normalize();

            let col = lerp_rgb(base_color, tip_color, t);
            let wind = wind_base + (wind_tip - wind_base) * t * t;
            let trans = trans_base + (trans_tip - trans_base) * t;
            let ao = ao_base + (ao_tip - ao_base) * t;
            let cup_y = edge_cup * (t * (1.0 - 0.3 * t));

            let vl = self.push_vertex(
                center - side * half_w + Vec3::Y * cup_y,
                (norm - side * 0.16).normalize(),
                col,
                wind,
                trans,
                ao,
                [0.0, t],
                card_kind,
            );
            let vr = self.push_vertex(
                center + side * half_w + Vec3::Y * cup_y,
                (norm + side * 0.16).normalize(),
                col,
                wind,
                trans,
                ao,
                [1.0, t],
                card_kind,
            );
            if s > 0 {
                self.push_quad(prev_l, prev_r, vr, vl);
            }
            prev_l = vl;
            prev_r = vr;
        }
    }

    fn finish(self) -> SpeciesMesh {
        let mut local_min = Vec3::splat(f32::INFINITY);
        let mut local_max = Vec3::splat(f32::NEG_INFINITY);
        for v in &self.vertices {
            let p = Vec3::from_array(v.position);
            local_min = local_min.min(p);
            local_max = local_max.max(p);
        }
        if !local_min.x.is_finite() {
            local_min = Vec3::ZERO;
            local_max = Vec3::ZERO;
        }
        SpeciesMesh {
            vertices: self.vertices,
            indices: self.indices,
            local_min,
            local_max,
        }
    }
}

/// Deterministically grows a recursive L-system crooked limb and records foliage attachment anchors.
#[allow(clippy::too_many_arguments)]
fn emit_lsystem_branch(
    b: &mut MeshBuilder,
    depth: u32,
    max_depth: u32,
    origin: Vec3,
    dir: Vec3,
    len: f32,
    r0: f32,
    r1: f32,
    sides: usize,
    bark: [f32; 3],
    wind0: f32,
    seed: u32,
    anchors: &mut Vec<BranchAnchor>,
) {
    let d0 = dir.normalize_or_zero();
    let d0 = if d0.length_squared() < 1e-6 {
        Vec3::Y
    } else {
        d0
    };
    let wind1 = (wind0 + 0.12 + 0.05 * depth as f32).clamp(0.0, 0.55);
    let ao0 = (0.64 + 0.08 * depth as f32).min(0.86);
    let ao1 = (ao0 + 0.08).min(0.92);

    let tip = if depth == 0 && sides >= 5 {
        // Two-segment crooked primary bough with an organic upward-curving elbow.
        let h = hash_4(seed as i32, depth as i32, 11, 0x51a7_3d19);
        let jx = (hash_to_unit_f32(h) - 0.5) * 0.24;
        let jz = (hash_to_unit_f32(h.rotate_left(11)) - 0.5) * 0.24;
        let mid_dir = (d0 + Vec3::new(jx, 0.12, jz)).normalize();
        let mid = origin + mid_dir * (len * 0.52);
        let r_mid = r0 * 0.52 + r1 * 0.48;
        let w_mid = 0.5 * (wind0 + wind1);
        b.add_tapered_limb(
            origin,
            mid,
            r0,
            r_mid,
            sides,
            bark,
            wind0,
            w_mid,
            ao0,
            ao0 + 0.04,
        );

        let end_dir = (d0 + Vec3::new(-jx * 0.6, 0.28, -jz * 0.6)).normalize();
        let end = mid + end_dir * (len * 0.50);
        b.add_tapered_limb(
            mid,
            end,
            r_mid,
            r1,
            sides.saturating_sub(1).max(4),
            bark,
            w_mid,
            wind1,
            ao0 + 0.04,
            ao1,
        );
        anchors.push(BranchAnchor {
            pos: mid,
            dir: mid_dir,
            wind: w_mid,
            is_tip: false,
        });
        end
    } else {
        let end = origin + d0 * len;
        b.add_tapered_limb(origin, end, r0, r1, sides, bark, wind0, wind1, ao0, ao1);
        end
    };

    anchors.push(BranchAnchor {
        pos: tip,
        dir: d0,
        wind: wind1,
        is_tip: depth >= max_depth,
    });

    if depth >= max_depth {
        return;
    }

    // Build orthonormal basis around branch axis for deterministic L-system forking.
    let ref_v = if d0.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
    let side_a = d0.cross(ref_v).normalize();
    let side_b = d0.cross(side_a).normalize();
    let forks: usize = if seed.is_multiple_of(2) { 3 } else { 2 };

    for fi in 0..forks {
        let fh = hash_4(seed as i32, depth as i32, fi as i32 + 3, 0x9e37_79b9);
        let az = (fi as f32 / forks as f32) * TAU + (hash_to_unit_f32(fh) - 0.5) * 0.65 + 0.4;
        let spread = 0.44 + 0.24 * hash_to_unit_f32(fh.rotate_left(9));
        let lift = 0.22 + 0.20 * hash_to_unit_f32(fh.rotate_left(19));
        let child_dir =
            (d0 + (side_a * az.cos() + side_b * az.sin()) * spread + Vec3::Y * lift).normalize();
        let child_len = len * (0.64 + 0.14 * hash_to_unit_f32(fh.rotate_left(13)));
        let child_r0 = (r1 * 0.92).max(0.018);
        let child_r1 = (r1 * 0.46).max(0.011);
        let child_sides = sides.saturating_sub(1).max(3);
        let fork_origin = origin.lerp(tip, 0.78 + 0.22 * (fi as f32 / forks as f32));
        emit_lsystem_branch(
            b,
            depth + 1,
            max_depth,
            fork_origin,
            child_dir,
            child_len,
            child_r0,
            child_r1,
            child_sides,
            bark,
            wind1,
            seed.wrapping_mul(17).wrapping_add(fi as u32 + 5),
            anchors,
        );
    }
}

fn build_single_species_mesh(kind: VegetationSpeciesKind, lod: VegetationLod) -> SpeciesMesh {
    match kind {
        VegetationSpeciesKind::Tree => build_tree_mesh(lod),
        VegetationSpeciesKind::Shrub => build_shrub_mesh(lod),
        VegetationSpeciesKind::Fern => build_fern_mesh(lod),
        VegetationSpeciesKind::Wildflower => build_wildflower_mesh(lod),
        VegetationSpeciesKind::GrassClump => build_grass_mesh(lod),
        VegetationSpeciesKind::DeadLeaves => build_dead_leaves_mesh(lod),
        VegetationSpeciesKind::MossPatch => build_moss_mesh(lod),
    }
}

fn build_tree_mesh(lod: VegetationLod) -> SpeciesMesh {
    let mut b = MeshBuilder::new();
    // Linear weathered coastal oak bark colour (`card_kind = 0.0` triggers procedural bark grain).
    let bark = [0.16, 0.095, 0.055];
    let crown_center = Vec3::new(0.0, 1.32, 0.0);
    let crown_radii = Vec3::new(0.80, 0.56, 0.80);

    match lod {
        VegetationLod::Lod0 => {
            // Flared buttress root collar hugging the terrain so trunks stay anchored on slopes.
            for ri in 0..4 {
                let ang = (ri as f32 / 4.0) * TAU + 0.38;
                let root_out = Vec3::new(ang.cos() * 0.23, -0.06, ang.sin() * 0.23);
                let root_top = Vec3::new(ang.cos() * 0.06, 0.19, ang.sin() * 0.06);
                b.add_tapered_limb(
                    root_out, root_top, 0.052, 0.038, 4, bark, 0.0, 0.02, 0.46, 0.62,
                );
            }
            // Three-section gnarled curving trunk.
            b.add_tapered_limb(
                Vec3::new(0.0, -0.06, 0.0),
                Vec3::new(0.035, 0.30, -0.02),
                0.145,
                0.102,
                7,
                bark,
                0.0,
                0.04,
                0.52,
                0.68,
            );
            b.add_tapered_limb(
                Vec3::new(0.035, 0.29, -0.02),
                Vec3::new(-0.025, 0.64, 0.03),
                0.102,
                0.078,
                6,
                bark,
                0.04,
                0.09,
                0.68,
                0.76,
            );
            b.add_tapered_limb(
                Vec3::new(-0.025, 0.63, 0.03),
                Vec3::new(0.015, 0.94, 0.00),
                0.078,
                0.052,
                6,
                bark,
                0.09,
                0.15,
                0.76,
                0.84,
            );

            // Recursive L-system primary boughs + forked secondary limbs.
            let mut anchors = Vec::new();
            let primary_specs = [
                (
                    Vec3::new(-0.01, 0.66, 0.02),
                    Vec3::new(0.74, 0.62, 0.26),
                    0.56,
                    0.052,
                    0.024,
                    11_u32,
                ),
                (
                    Vec3::new(-0.02, 0.72, 0.02),
                    Vec3::new(-0.66, 0.65, 0.38),
                    0.58,
                    0.050,
                    0.024,
                    22_u32,
                ),
                (
                    Vec3::new(0.00, 0.68, 0.00),
                    Vec3::new(-0.18, 0.60, -0.78),
                    0.54,
                    0.048,
                    0.023,
                    33_u32,
                ),
                (
                    Vec3::new(0.01, 0.80, -0.01),
                    Vec3::new(0.46, 0.72, -0.52),
                    0.50,
                    0.044,
                    0.022,
                    44_u32,
                ),
                (
                    Vec3::new(0.015, 0.91, 0.00),
                    Vec3::new(-0.08, 0.96, 0.14),
                    0.46,
                    0.044,
                    0.020,
                    55_u32,
                ),
            ];
            for (orig, dir, len, r0, r1, seed) in primary_specs {
                emit_lsystem_branch(
                    &mut b,
                    0,
                    1,
                    orig,
                    dir,
                    len,
                    r0,
                    r1,
                    5,
                    bark,
                    0.12,
                    seed,
                    &mut anchors,
                );
            }

            // Clothe every L-system branch tip and fork in outward-angled & crossed
            // alpha-cutout leaf-sprig cards (`card_kind = 2.0`, 36 cards total at Lod0).
            let mut card_idx = 0_u32;
            for anchor in &anchors {
                let outward = (anchor.pos - crown_center).normalize_or_zero();
                let outward = if outward.length_squared() < 1e-4 {
                    Vec3::Y
                } else {
                    outward
                };
                let horiz = Vec3::new(outward.x, 0.0, outward.z).normalize_or_zero();
                let horiz = if horiz.length_squared() < 1e-4 {
                    Vec3::X
                } else {
                    horiz
                };
                let tang = Vec3::new(-horiz.z, 0.0, horiz.x);

                // Card A: Broad sky-facing canopy cap card tilted 32°–48° for lush isometric coverage
                // and dappled leaf-shaped ground shadows.
                let cap_up = (outward * 0.52 + anchor.dir * 0.30 + Vec3::Y * 0.38).normalize();
                let cap_right = cap_up.cross(tang).normalize_or_zero();
                let cap_right = if cap_right.length_squared() < 1e-4 {
                    tang
                } else {
                    cap_right
                };
                let sz = if anchor.is_tip { 0.34 } else { 0.30 };
                let h = if anchor.is_tip { 0.58 } else { 0.52 };
                b.add_leaf_sprig_card(
                    anchor.pos - anchor.dir * 0.08 + outward * 0.03,
                    cap_right,
                    cap_up,
                    sz,
                    h,
                    crown_center,
                    crown_radii,
                    anchor.wind + 0.22,
                    0.92,
                    true,
                );
                card_idx += 1;

                // Card B: Crossed steeper hanging/side sprig card for full side silhouette & rim glow.
                if anchor.is_tip || card_idx.is_multiple_of(2) {
                    let yaw_off = 0.85 + 0.45 * ((card_idx % 3) as f32 - 1.0);
                    let side_r = (tang * yaw_off.cos() + horiz * yaw_off.sin()).normalize();
                    let side_up = (Vec3::Y * 0.72 + outward * 0.36 - side_r * 0.14).normalize();
                    let side_r = side_up.cross(outward).normalize_or_zero();
                    let side_r = if side_r.length_squared() < 1e-4 {
                        tang
                    } else {
                        side_r
                    };
                    b.add_leaf_sprig_card(
                        anchor.pos - anchor.dir * 0.06 - Vec3::Y * 0.06,
                        side_r,
                        side_up,
                        sz * 0.96,
                        h * 0.96,
                        crown_center,
                        crown_radii,
                        anchor.wind + 0.26,
                        0.90,
                        true,
                    );
                    card_idx += 1;
                }
            }
        }
        VegetationLod::Lod1 => {
            // Simplified 2-segment gnarled trunk + 4 primary boughs.
            b.add_tapered_limb(
                Vec3::new(0.0, -0.06, 0.0),
                Vec3::new(0.02, 0.48, -0.01),
                0.14,
                0.088,
                5,
                bark,
                0.0,
                0.07,
                0.55,
                0.72,
            );
            b.add_tapered_limb(
                Vec3::new(0.02, 0.47, -0.01),
                Vec3::new(0.0, 0.94, 0.01),
                0.088,
                0.048,
                5,
                bark,
                0.07,
                0.14,
                0.72,
                0.84,
            );
            let mut anchors = Vec::new();
            let boughs = [
                (
                    Vec3::new(0.0, 0.66, 0.01),
                    Vec3::new(0.72, 0.62, 0.24),
                    0.54,
                    11_u32,
                ),
                (
                    Vec3::new(-0.01, 0.70, 0.01),
                    Vec3::new(-0.66, 0.64, 0.36),
                    0.54,
                    22_u32,
                ),
                (
                    Vec3::new(0.0, 0.68, 0.0),
                    Vec3::new(-0.16, 0.62, -0.76),
                    0.52,
                    33_u32,
                ),
                (
                    Vec3::new(0.01, 0.78, -0.01),
                    Vec3::new(0.42, 0.74, -0.48),
                    0.48,
                    44_u32,
                ),
                (
                    Vec3::new(0.0, 0.90, 0.0),
                    Vec3::new(0.0, 0.98, 0.08),
                    0.42,
                    55_u32,
                ),
            ];
            for (orig, dir, len, seed) in boughs {
                emit_lsystem_branch(
                    &mut b,
                    0,
                    0,
                    orig,
                    dir,
                    len,
                    0.048,
                    0.022,
                    4,
                    bark,
                    0.12,
                    seed,
                    &mut anchors,
                );
            }
            // 16 slightly larger single-quad leaf-sprig cards preserving exact crown density & shadows.
            for (i, anchor) in anchors.iter().enumerate() {
                let outward = (anchor.pos - crown_center).normalize_or_zero();
                let horiz = Vec3::new(outward.x, 0.0, outward.z).normalize_or_zero();
                let horiz = if horiz.length_squared() < 1e-4 {
                    Vec3::X
                } else {
                    horiz
                };
                let tang = Vec3::new(-horiz.z, 0.0, horiz.x);
                for sub in 0..3 {
                    let a = (sub as f32 / 3.0) * TAU + i as f32 * 0.7;
                    let r = (tang * a.cos() + horiz * a.sin()).normalize();
                    let u =
                        (Vec3::Y * 0.68 + outward * 0.45 + (horiz * a.cos()) * 0.25).normalize();
                    let off = Vec3::new(a.cos() * 0.14, (sub as f32 - 1.0) * 0.10, a.sin() * 0.14);
                    b.add_leaf_sprig_card(
                        anchor.pos + off,
                        r,
                        u,
                        0.36,
                        0.66,
                        crown_center,
                        crown_radii,
                        anchor.wind + 0.26,
                        0.88,
                        false,
                    );
                }
            }
            // Crown cap card.
            b.add_leaf_sprig_card(
                Vec3::new(0.0, 1.56, 0.0),
                Vec3::X,
                Vec3::new(0.0, 0.76, 0.65).normalize(),
                0.42,
                0.72,
                crown_center,
                crown_radii,
                0.68,
                0.90,
                false,
            );
        }
        VegetationLod::Lod2 => {
            // Distant silhouette: tapered trunk + 3 stub boughs + 7 broad alpha-cutout leaf-sprig cards.
            b.add_tapered_limb(
                Vec3::new(0.0, -0.06, 0.0),
                Vec3::new(0.0, 0.96, 0.0),
                0.135,
                0.052,
                4,
                bark,
                0.0,
                0.14,
                0.58,
                0.82,
            );
            for i in 0..3 {
                let ang = (i as f32 / 3.0) * TAU + 0.45;
                let tip = Vec3::new(ang.cos() * 0.36, 1.06, ang.sin() * 0.36);
                b.add_tapered_limb(
                    Vec3::new(0.0, 0.72, 0.0),
                    tip,
                    0.044,
                    0.020,
                    3,
                    bark,
                    0.10,
                    0.22,
                    0.74,
                    0.84,
                );
            }
            // 3 crossed vertical sprig cards + 4 angled outer canopy-cap cards (7 cards = 14 tris).
            for card in 0..3 {
                let ang = (card as f32 / 3.0) * PI;
                let r = Vec3::new(ang.cos(), 0.0, ang.sin());
                b.add_leaf_sprig_card(
                    Vec3::new(0.0, 1.12, 0.0),
                    r,
                    Vec3::Y,
                    0.62,
                    0.84,
                    crown_center,
                    crown_radii,
                    0.56,
                    0.86,
                    false,
                );
            }
            for card in 0..4 {
                let ang = (card as f32 / 4.0) * TAU + 0.4;
                let out = Vec3::new(ang.cos(), 0.0, ang.sin());
                let r = Vec3::new(-out.z, 0.0, out.x);
                let u = (out * 0.65 + Vec3::Y * 0.76).normalize();
                b.add_leaf_sprig_card(
                    Vec3::new(out.x * 0.28, 1.24, out.z * 0.28),
                    r,
                    u,
                    0.48,
                    0.72,
                    crown_center,
                    crown_radii,
                    0.62,
                    0.88,
                    false,
                );
            }
        }
    }
    b.finish()
}

fn build_shrub_mesh(lod: VegetationLod) -> SpeciesMesh {
    let mut b = MeshBuilder::new();
    let twig = [0.15, 0.09, 0.05];
    let crown_center = Vec3::new(0.0, 0.34, 0.0);
    let crown_radii = Vec3::new(0.52, 0.38, 0.52);

    match lod {
        VegetationLod::Lod0 => {
            // Four branching woody stems + three fine upper forks (`card_kind = 0.0`).
            for i in 0..4 {
                let ang = (i as f32 / 4.0) * TAU + 0.35;
                let tip = Vec3::new(
                    ang.cos() * 0.26,
                    0.30 + 0.05 * (i % 2) as f32,
                    ang.sin() * 0.26,
                );
                b.add_tapered_limb(
                    Vec3::new(0.0, -0.03, 0.0),
                    tip,
                    0.030,
                    0.013,
                    4,
                    twig,
                    0.0,
                    0.18,
                    0.52,
                    0.74,
                );
                if i < 3 {
                    let sub_ang = ang + 0.55;
                    let sub_tip = tip + Vec3::new(sub_ang.cos() * 0.16, 0.16, sub_ang.sin() * 0.16);
                    b.add_tapered_limb(tip, sub_tip, 0.013, 0.007, 3, twig, 0.18, 0.32, 0.74, 0.84);
                }
            }
            // 14 layered radial & upward-tilted alpha-cutout leaf-sprig cards (`card_kind = 2.0`).
            for i in 0..8 {
                let ang = (i as f32 / 8.0) * TAU + 0.2;
                let out = Vec3::new(ang.cos(), 0.0, ang.sin());
                let right = Vec3::new(-out.z, 0.0, out.x);
                let up = (out * 0.58 + Vec3::Y * 0.81).normalize();
                b.add_leaf_sprig_card(
                    Vec3::new(out.x * 0.16, 0.18 + 0.05 * (i % 2) as f32, out.z * 0.16),
                    right,
                    up,
                    0.26,
                    0.44,
                    crown_center,
                    crown_radii,
                    0.34,
                    0.80,
                    false,
                );
            }
            for i in 0..6 {
                let ang = (i as f32 / 6.0) * TAU + 0.65;
                let out = Vec3::new(ang.cos(), 0.0, ang.sin());
                let right = Vec3::new(-out.z, 0.0, out.x);
                let up = (out * 0.34 + Vec3::Y * 0.94).normalize();
                b.add_leaf_sprig_card(
                    Vec3::new(out.x * 0.09, 0.32 + 0.04 * (i % 2) as f32, out.z * 0.09),
                    right,
                    up,
                    0.24,
                    0.42,
                    crown_center,
                    crown_radii,
                    0.48,
                    0.84,
                    false,
                );
            }
        }
        VegetationLod::Lod1 => {
            for i in 0..3 {
                let ang = (i as f32 / 3.0) * TAU + 0.4;
                let tip = Vec3::new(ang.cos() * 0.22, 0.28, ang.sin() * 0.22);
                b.add_tapered_limb(
                    Vec3::new(0.0, -0.02, 0.0),
                    tip,
                    0.028,
                    0.012,
                    3,
                    twig,
                    0.0,
                    0.18,
                    0.55,
                    0.74,
                );
            }
            for i in 0..8 {
                let ang = (i as f32 / 8.0) * TAU + 0.3;
                let out = Vec3::new(ang.cos(), 0.0, ang.sin());
                let right = Vec3::new(-out.z, 0.0, out.x);
                let up = (out * 0.48 + Vec3::Y * 0.88).normalize();
                b.add_leaf_sprig_card(
                    Vec3::new(out.x * 0.14, 0.22, out.z * 0.14),
                    right,
                    up,
                    0.30,
                    0.50,
                    crown_center,
                    crown_radii,
                    0.40,
                    0.78,
                    false,
                );
            }
        }
        VegetationLod::Lod2 => {
            for i in 0..4 {
                let ang = (i as f32 / 4.0) * PI + 0.2;
                let right = Vec3::new(ang.cos(), 0.0, ang.sin());
                let up = (Vec3::Y * 0.92 + Vec3::new(-right.z, 0.0, right.x) * 0.38).normalize();
                b.add_leaf_sprig_card(
                    Vec3::new(0.0, 0.16, 0.0),
                    right,
                    up,
                    0.44,
                    0.64,
                    crown_center,
                    crown_radii,
                    0.44,
                    0.76,
                    false,
                );
            }
        }
    }
    b.finish()
}

fn build_fern_mesh(lod: VegetationLod) -> SpeciesMesh {
    let mut b = MeshBuilder::new();
    let (fronds, segs) = match lod {
        VegetationLod::Lod0 => (7_usize, 3_usize),
        VegetationLod::Lod1 => (4, 2),
        VegetationLod::Lod2 => (2, 1),
    };
    for i in 0..fronds {
        let ang = (i as f32 / fronds as f32) * TAU + (i % 2) as f32 * 0.18;
        let inner = i % 2 == 1 && fronds >= 5;
        let len = if inner {
            0.48
        } else {
            0.66 + 0.06 * (i % 3) as f32
        };
        let half_w = if inner { 0.15 } else { 0.20 };
        let rise = if inner {
            0.46
        } else {
            0.42 + 0.05 * (i % 2) as f32
        };
        let drop = if inner {
            0.16
        } else {
            0.25 + 0.03 * (i % 3) as f32
        };
        b.add_arched_card(
            Vec3::new(0.0, -0.01, 0.0),
            ang,
            half_w,
            len,
            0.0,
            rise,
            drop,
            0.032,
            segs,
            [0.64, 0.72, 0.56],
            [1.18, 1.22, 0.86],
            0.0,
            0.96,
            0.48,
            0.96,
            0.50,
            1.0,
            0.58,
            CARD_FERN_FROND,
        );
    }
    b.finish()
}

fn build_wildflower_mesh(lod: VegetationLod) -> SpeciesMesh {
    let mut b = MeshBuilder::new();
    let base_col = [0.82, 0.86, 0.80];
    let tip_col = [1.14, 1.14, 1.10];

    match lod {
        VegetationLod::Lod0 => {
            // Three crossed gently arched wildflower cards (`card_kind = 4.0`).
            for i in 0..3 {
                let ang = (i as f32 / 3.0) * PI + 0.25;
                let off = Vec3::new(ang.cos() * 0.04, -0.01, ang.sin() * 0.04);
                let h = 0.54 + 0.07 * (i % 2) as f32;
                b.add_arched_card(
                    off,
                    ang,
                    0.24,
                    0.04,
                    0.09,
                    h,
                    0.05,
                    0.0,
                    2,
                    base_col,
                    tip_col,
                    0.0,
                    1.0,
                    0.35,
                    0.92,
                    0.56,
                    1.0,
                    0.78,
                    CARD_WILDFLOWER,
                );
            }
            // One gently upward-tilted blossom crown card so blooms read richly from steep isometric views.
            b.add_arched_card(
                Vec3::new(0.0, 0.14, 0.0),
                1.1,
                0.23,
                0.28,
                0.0,
                0.38,
                0.04,
                0.0,
                1,
                base_col,
                tip_col,
                0.32,
                1.0,
                0.48,
                0.95,
                0.74,
                1.0,
                0.88,
                CARD_WILDFLOWER,
            );
        }
        VegetationLod::Lod1 => {
            for i in 0..3 {
                let ang = (i as f32 / 3.0) * PI + 0.2;
                b.add_arched_card(
                    Vec3::new(0.0, -0.01, 0.0),
                    ang,
                    0.25,
                    0.06,
                    0.0,
                    0.56,
                    0.0,
                    0.0,
                    1,
                    base_col,
                    tip_col,
                    0.0,
                    1.0,
                    0.35,
                    0.90,
                    0.58,
                    1.0,
                    0.80,
                    CARD_WILDFLOWER,
                );
            }
        }
        VegetationLod::Lod2 => {
            for i in 0..2 {
                let ang = (i as f32 / 2.0) * PI + 0.35;
                b.add_arched_card(
                    Vec3::new(0.0, -0.01, 0.0),
                    ang,
                    0.26,
                    0.05,
                    0.0,
                    0.54,
                    0.0,
                    0.0,
                    1,
                    base_col,
                    tip_col,
                    0.0,
                    1.0,
                    0.35,
                    0.88,
                    0.60,
                    1.0,
                    0.82,
                    CARD_WILDFLOWER,
                );
            }
        }
    }
    b.finish()
}

fn build_grass_mesh(lod: VegetationLod) -> SpeciesMesh {
    let mut b = MeshBuilder::new();
    let base_col = [0.60, 0.68, 0.52];
    let tip_col = [1.22, 1.20, 0.86];

    match lod {
        VegetationLod::Lod0 => {
            // 4-plane star + 1 offset cross of arched multi-blade grass tuft cards (`card_kind = 1.0`).
            for i in 0..4 {
                let ang = (i as f32 / 4.0) * PI + 0.16 * (i % 2) as f32;
                let off = Vec3::new(ang.cos() * 0.05, -0.015, ang.sin() * 0.05);
                let h = 0.56 + 0.10 * ((i * 2 + 1) % 3) as f32 * 0.5;
                b.add_arched_card(
                    off, ang, 0.36, 0.05, 0.14, h, 0.09, 0.0, 2, base_col, tip_col, 0.0, 1.0, 0.42,
                    0.92, 0.52, 1.0, 0.72, CARD_GRASS,
                );
            }
            // Inner crossed card tilted subtly opposite for dense tuft core without blocky edges.
            b.add_arched_card(
                Vec3::new(-0.04, -0.015, 0.03),
                2.35,
                0.33,
                0.04,
                0.12,
                0.52,
                0.08,
                0.0,
                2,
                base_col,
                tip_col,
                0.0,
                1.0,
                0.42,
                0.90,
                0.54,
                1.0,
                0.74,
                CARD_GRASS,
            );
        }
        VegetationLod::Lod1 => {
            // 3-plane star grass tuft cards.
            for i in 0..3 {
                let ang = (i as f32 / 3.0) * PI + 0.22;
                b.add_arched_card(
                    Vec3::new(0.0, -0.015, 0.0),
                    ang,
                    0.38,
                    0.08,
                    0.0,
                    0.58,
                    0.0,
                    0.0,
                    1,
                    base_col,
                    tip_col,
                    0.0,
                    1.0,
                    0.42,
                    0.90,
                    0.54,
                    1.0,
                    0.74,
                    CARD_GRASS,
                );
            }
        }
        VegetationLod::Lod2 => {
            // 2-plane crossed grass tuft cards.
            for i in 0..2 {
                let ang = (i as f32 / 2.0) * PI + 0.35;
                b.add_arched_card(
                    Vec3::new(0.0, -0.015, 0.0),
                    ang,
                    0.38,
                    0.06,
                    0.0,
                    0.56,
                    0.0,
                    0.0,
                    1,
                    base_col,
                    tip_col,
                    0.0,
                    1.0,
                    0.42,
                    0.88,
                    0.56,
                    1.0,
                    0.76,
                    CARD_GRASS,
                );
            }
        }
    }
    b.finish()
}

fn build_dead_leaves_mesh(lod: VegetationLod) -> SpeciesMesh {
    let mut b = MeshBuilder::new();
    let (count, segs) = match lod {
        VegetationLod::Lod0 => (7_usize, 2_usize),
        VegetationLod::Lod1 => (4, 1),
        VegetationLod::Lod2 => (2, 1),
    };

    for i in 0..count {
        let ang = (i as f32 / count as f32) * TAU + 0.41 * i as f32;
        let radial = 0.06 + 0.26 * ((i as f32 + 0.5) / count as f32);
        let leaf_yaw = ang * 1.65 + 0.55;
        let len = 0.20 + 0.04 * (i % 2) as f32;
        let half_w = 0.095 + 0.018 * (i % 3) as f32;
        let origin = Vec3::new(
            ang.cos() * radial - leaf_yaw.cos() * (len * 0.5),
            0.018 + 0.012 * (i % 3) as f32,
            ang.sin() * radial - leaf_yaw.sin() * (len * 0.5),
        );
        let shade = 0.78 + 0.30 * ((i * 5) % 4) as f32 / 3.0;
        let base_col = [shade * 0.90, shade * 0.85, shade * 0.78];
        let tip_col = [shade * 1.10, shade * 1.04, shade * 0.92];
        let ao = 0.74 + 0.18 * (i % 2) as f32;
        b.add_arched_card(
            origin,
            leaf_yaw,
            half_w,
            len,
            0.0,
            0.048,
            0.036,
            0.022,
            segs,
            base_col,
            tip_col,
            0.08,
            0.22,
            0.20,
            0.28,
            ao * 0.90,
            ao,
            0.90,
            CARD_GROUND_LEAF,
        );
    }
    b.finish()
}

fn build_moss_mesh(lod: VegetationLod) -> SpeciesMesh {
    let mut b = MeshBuilder::new();
    let (count, segs) = match lod {
        VegetationLod::Lod0 => (6_usize, 2_usize),
        VegetationLod::Lod1 => (4, 1),
        VegetationLod::Lod2 => (2, 1),
    };

    for i in 0..count {
        let ang = (i as f32 / count as f32) * TAU + 0.33 * (i % 3) as f32;
        let len = if lod == VegetationLod::Lod2 {
            0.64
        } else {
            0.44 + 0.08 * (i % 2) as f32
        };
        let half_w = if lod == VegetationLod::Lod2 {
            0.34
        } else {
            0.24 + 0.04 * (i % 3) as f32
        };
        let origin = Vec3::new(
            -ang.cos() * (len * 0.32),
            0.012 + 0.010 * (i % 2) as f32,
            -ang.sin() * (len * 0.32),
        );
        b.add_arched_card(
            origin,
            ang,
            half_w,
            len,
            0.0,
            0.14,
            0.13,
            -0.018,
            segs,
            [0.72, 0.80, 0.62],
            [1.14, 1.18, 0.90],
            0.0,
            0.05,
            0.18,
            0.24,
            0.62,
            0.98,
            0.92,
            CARD_GROUND_LEAF,
        );
    }
    b.finish()
}

// ---------------------------------------------------------------------------
// Math, Hashing, Colour & Polyline Utilities
// ---------------------------------------------------------------------------

fn terrain_effective_size(terrain: &Terrain) -> f32 {
    if terrain.size.is_finite() && terrain.size > 1e-3 {
        terrain.size
    } else {
        1.0
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let span = (edge1 - edge0).max(1e-6);
    let t = ((x - edge0) / span).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp_rgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn distance_to_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let abx = b[0] - a[0];
    let abz = b[1] - a[1];
    let len_sq = abx * abx + abz * abz;
    if len_sq <= 1e-8 {
        return (p[0] - a[0]).hypot(p[1] - a[1]);
    }
    let t = (((p[0] - a[0]) * abx + (p[1] - a[1]) * abz) / len_sq).clamp(0.0, 1.0);
    let cx = a[0] + abx * t;
    let cz = a[1] + abz * t;
    (p[0] - cx).hypot(p[1] - cz)
}

fn distance_to_polyline(p: [f32; 2], points: &[[f32; 2]]) -> f32 {
    if points.is_empty() {
        return f32::INFINITY;
    }
    if points.len() == 1 {
        return (p[0] - points[0][0]).hypot(p[1] - points[0][1]);
    }
    let mut best = f32::INFINITY;
    for pair in points.windows(2) {
        best = best.min(distance_to_segment(p, pair[0], pair[1]));
    }
    best
}

fn hash_4(a: i32, b: i32, c: i32, seed: u32) -> u32 {
    let mut h = (a as u32).wrapping_mul(0x27d4_eb2d)
        ^ (b as u32).wrapping_mul(0x1656_67b1)
        ^ (c as u32).wrapping_mul(0x9e37_79b9)
        ^ seed.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 15;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^ (h >> 16)
}

fn hash_to_unit_f32(h: u32) -> f32 {
    ((h >> 8) as f32) * (1.0 / 16_777_216.0)
}

fn srgb_to_linear_channel(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn color_to_linear(color: Color) -> [f32; 3] {
    [
        srgb_to_linear_channel(color.r),
        srgb_to_linear_channel(color.g),
        srgb_to_linear_channel(color.b),
    ]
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

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_species_and_lods_build_valid_decreasing_meshes() {
        let lib = build_species_meshes();
        assert_eq!(std::mem::size_of::<VegetationVertex>(), 60);
        assert_eq!(std::mem::size_of::<VegetationInstance>(), 64);

        for kind in VegetationSpeciesKind::ALL {
            let mut prev_tris = usize::MAX;
            for lod in VegetationLod::ALL {
                let mesh = lib.get(kind, lod);
                assert!(
                    !mesh.vertices.is_empty(),
                    "{kind:?} {lod:?} must have vertices"
                );
                assert!(
                    !mesh.indices.is_empty() && mesh.indices.len().is_multiple_of(3),
                    "{kind:?} {lod:?} must have valid triangle indices"
                );
                let v_len = mesh.vertices.len() as u32;
                for &idx in &mesh.indices {
                    assert!(idx < v_len, "{kind:?} {lod:?} index out of bounds");
                }
                for v in &mesh.vertices {
                    for f in v
                        .position
                        .into_iter()
                        .chain(v.normal)
                        .chain(v.color)
                        .chain(v.meta)
                        .chain(v.uv)
                        .chain([v.card_kind])
                    {
                        assert!(f.is_finite(), "{kind:?} {lod:?} vertex must be finite");
                    }
                    assert!(
                        (0.0..=5.0).contains(&v.card_kind),
                        "{kind:?} {lod:?} card_kind out of range: {}",
                        v.card_kind
                    );
                    let n_len = Vec3::from_array(v.normal).length();
                    assert!(
                        (n_len - 1.0).abs() < 1e-3,
                        "{kind:?} {lod:?} normal must be unit length, got {n_len}"
                    );
                }
                let tris = mesh.triangle_count();
                assert!(tris > 0, "{kind:?} {lod:?} must have triangles");
                if lod == VegetationLod::Lod1 {
                    assert!(
                        tris < prev_tris,
                        "{kind:?} Lod1 ({tris}) must have fewer tris than Lod0 ({prev_tris})"
                    );
                } else if lod == VegetationLod::Lod2 {
                    assert!(
                        tris < prev_tris,
                        "{kind:?} Lod2 ({tris}) must have fewer tris than Lod1 ({prev_tris})"
                    );
                }
                prev_tris = tris;
            }
        }

        // Verify L-system Tree Lod0 has both solid wood/bark and dense alpha-cutout leaf-sprig cards.
        let tree_lod0 = lib.get(VegetationSpeciesKind::Tree, VegetationLod::Lod0);
        let wood_verts = tree_lod0
            .vertices
            .iter()
            .filter(|v| (v.card_kind - CARD_WOOD).abs() < 0.1)
            .count();
        let leaf_verts = tree_lod0
            .vertices
            .iter()
            .filter(|v| (v.card_kind - CARD_LEAF_SPRIG).abs() < 0.1)
            .count();
        assert!(
            wood_verts >= 60,
            "Tree Lod0 must contain branching wood trunk/limbs"
        );
        // Each folded leaf-sprig card has 6 vertices; >= 28 cards means >= 168 vertices.
        assert!(
            leaf_verts >= 168,
            "Tree Lod0 must contain at least 28 alpha-cutout leaf-sprig cards (got {leaf_verts} verts)"
        );

        // Verify species card_kind assignments on Lod0.
        assert!(lib
            .get(VegetationSpeciesKind::GrassClump, VegetationLod::Lod0)
            .vertices
            .iter()
            .all(|v| (v.card_kind - CARD_GRASS).abs() < 0.1));
        assert!(lib
            .get(VegetationSpeciesKind::Fern, VegetationLod::Lod0)
            .vertices
            .iter()
            .all(|v| (v.card_kind - CARD_FERN_FROND).abs() < 0.1));
        assert!(lib
            .get(VegetationSpeciesKind::Wildflower, VegetationLod::Lod0)
            .vertices
            .iter()
            .all(|v| (v.card_kind - CARD_WILDFLOWER).abs() < 0.1));
        assert!(lib
            .get(VegetationSpeciesKind::DeadLeaves, VegetationLod::Lod0)
            .vertices
            .iter()
            .all(|v| (v.card_kind - CARD_GROUND_LEAF).abs() < 0.1));
        assert!(lib
            .get(VegetationSpeciesKind::MossPatch, VegetationLod::Lod0)
            .vertices
            .iter()
            .all(|v| (v.card_kind - CARD_GROUND_LEAF).abs() < 0.1));
    }

    #[test]
    fn vegetation_mask_density_and_polyline_road_exclusion() {
        let mut mask = VegetationMask::uniform(64);
        assert!((mask.sample_density(48.0, 0.0, 0.0) - 1.0).abs() < 1e-4);
        assert!(mask.sample_exclusion(48.0, 0.0, 0.0) < 1e-4);

        mask.paint_density_circle(48.0, [10.0, 10.0], 6.0, 0.2, 0.5);
        assert!(
            mask.sample_density(48.0, 10.0, 10.0) < 0.25,
            "painted density circle centre should drop near target"
        );
        assert!(
            mask.sample_density(48.0, -14.0, -14.0) > 0.95,
            "far outside circle should stay full density"
        );

        mask.exclude_polyline_road(48.0, &[[-20.0, 0.0], [20.0, 0.0]], 2.5, 1.5);
        assert!(
            mask.sample_exclusion(48.0, 0.0, 0.0) > 0.95,
            "road centreline must be fully excluded"
        );
        let verge = mask.sample_exclusion(48.0, 0.0, 3.3);
        assert!(
            verge > 0.05 && verge < 0.95,
            "road feather verge should blend smoothly, got {verge}"
        );
        assert!(
            mask.sample_exclusion(48.0, 0.0, 8.0) < 0.05,
            "meadow outside road verge must stay unexcluded"
        );
    }

    #[test]
    fn scatter_is_deterministic_respects_masks_and_gathers_dead_leaves_near_trees() {
        let terrain = Terrain {
            size: 48.0,
            resolution: 33,
            height_scale: 2.0,
            seed: 77,
            ..Terrain::default()
        };
        let mut field = VegetationField::crpg_coastal_meadow(terrain.size, 9001);
        field
            .mask
            .exclude_polyline_road(terrain.size, &[[-24.0, 0.0], [24.0, 0.0]], 3.0, 1.0);

        let fp_t0 = field.fingerprint(&terrain);
        field.wind_time = 12.5;
        let fp_t1 = field.fingerprint(&terrain);
        assert_eq!(
            fp_t0, fp_t1,
            "animating wind_time must not invalidate structural fingerprint"
        );

        let chunks_a = scatter_vegetation(&terrain, &field);
        let chunks_b = scatter_vegetation(&terrain, &field);
        assert!(!chunks_a.is_empty());
        assert_eq!(chunks_a.len(), chunks_b.len());
        for (a, b) in chunks_a.iter().zip(chunks_b.iter()) {
            assert_eq!(a.coord, b.coord);
            assert_eq!(a.total_instances(), b.total_instances());
        }

        let trees = canopy_spheres(&chunks_a);
        assert!(!trees.is_empty(), "coastal meadow must scatter trees");

        let mut total_leaves = 0_usize;
        let mut leaves_near_tree = 0_usize;
        for chunk in &chunks_a {
            for batch in &chunk.batches {
                let rule = &field.species[batch.species_index];
                for inst in &batch.instances {
                    let x = inst.position_scale[0];
                    let y = inst.position_scale[1];
                    let z = inst.position_scale[2];
                    assert!(
                        y >= rule.min_elevation - 1e-4 && y <= rule.max_elevation + 1e-4,
                        "instance elevation outside rule bounds"
                    );
                    if rule.respect_exclusion {
                        assert!(
                            z.abs() > 2.2,
                            "excluded road centre must not contain {kind:?} at ({x}, {z})",
                            kind = batch.kind
                        );
                    }
                    if batch.kind == VegetationSpeciesKind::DeadLeaves {
                        total_leaves += 1;
                        let near = trees.iter().any(|(c, r, _)| {
                            let d = (x - c.x).hypot(z - c.z);
                            d <= r * 2.2
                        });
                        if near {
                            leaves_near_tree += 1;
                        }
                    }
                }
            }
        }
        assert!(total_leaves > 0, "coastal meadow must scatter dead leaves");
        let ratio = leaves_near_tree as f32 / total_leaves as f32;
        assert!(
            ratio >= 0.65,
            "canopy_affinity should gather dead leaves near trees (got {leaves_near_tree}/{total_leaves} = {ratio:.2})"
        );
    }

    #[cfg(feature = "viewport")]
    #[test]
    fn rndr_fold_keeps_off_camera_tree_shadow_caster_and_enforces_residency_and_lods() {
        use crate::rndr_fold::Views;
        use crate::shadow::{Cascade, CascadeSet, CASCADE_COUNT};

        // Camera frustum covers [-1, 1] in X/Y and [0, 1] in Z (identity VP).
        // Shadow cascade 0 covers X in [9, 11], Y in [-1, 5], Z in [-1, 1] (an off-camera tree!).
        let shadow_mat = Mat4::orthographic_rh(-2.0, 2.0, -2.0, 6.0, -2.0, 2.0)
            * Mat4::from_translation(Vec3::new(-10.0, 0.0, 0.0));
        let empty_cascade = Cascade {
            matrix: Mat4::from_translation(Vec3::new(500.0, 500.0, 500.0)),
            texel: 0.1,
            slope: 1.0,
            apart: 0.001,
            split_depth: 10.0,
        };
        let mut cascades = [empty_cascade; CASCADE_COUNT];
        cascades[0].matrix = shadow_mat;
        let csm = CascadeSet {
            cascades,
            resolution: 512,
            active: 1,
        };
        let views = Views::new(Mat4::IDENTITY, Some(&csm));

        let make_tree_inst = |x: f32, z: f32| VegetationInstance {
            position_scale: [x, 0.0, z, 2.5],
            normal_yaw: [0.0, 1.0, 0.0, 0.0],
            color_tint_trans: [0.2, 0.4, 0.15, 0.7],
            phase_flex_meta: [0.0, 0.3, VegetationSpeciesKind::Tree.index() as f32, 0.0],
        };

        let off_camera_tree_chunk = VegetationChunk {
            coord: [1, 0],
            low: Vec3::new(9.2, 0.0, -0.5),
            high: Vec3::new(10.8, 4.0, 0.5),
            batches: vec![VegetationSpeciesBatch {
                species_index: 0,
                kind: VegetationSpeciesKind::Tree,
                casts_shadow: true,
                instances: vec![make_tree_inst(10.0, 0.0); 4],
            }],
        };
        let mut field = VegetationField::crpg_coastal_meadow(48.0, 1);
        let plan = plan_vegetation_frame(
            &[off_camera_tree_chunk],
            &field,
            &views,
            Vec3::new(0.0, 1.0, 0.5),
        );
        assert_eq!(plan.resident.len(), 1);
        assert!(!plan.resident[0].vis.camera);
        assert!(plan.resident[0].vis.casts(0));
        assert_eq!(plan.stats.visible_camera_chunks, 0);
        assert_eq!(plan.stats.shadow_caster_chunks, 1);

        // Residency budget + LOD distribution across near (Lod0), mid (Lod1), and far (Lod2) chunks.
        let wide_cam = Mat4::orthographic_rh(-100.0, 100.0, -20.0, 20.0, -100.0, 100.0);
        let wide_views = Views::new(wide_cam, None);
        field.species[0].lod_distances = [15.0, 35.0];
        field.max_resident_chunks = 3;
        field.max_resident_instances = 24;

        let chunks: Vec<VegetationChunk> = [5.0_f32, 22.0, 48.0, 72.0]
            .into_iter()
            .enumerate()
            .map(|(i, x)| VegetationChunk {
                coord: [i as i32, 0],
                low: Vec3::new(x - 1.0, 0.0, -1.0),
                high: Vec3::new(x + 1.0, 3.0, 1.0),
                batches: vec![VegetationSpeciesBatch {
                    species_index: 0,
                    kind: VegetationSpeciesKind::Tree,
                    casts_shadow: true,
                    instances: vec![make_tree_inst(x, 0.0); 5],
                }],
            })
            .collect();

        let budgeted = plan_vegetation_frame(&chunks, &field, &wide_views, Vec3::ZERO);
        assert_eq!(budgeted.stats.total_chunks, 4);
        assert_eq!(budgeted.stats.resident_chunks, 3);
        assert_eq!(budgeted.stats.evicted_chunks, 1);
        assert_eq!(budgeted.stats.resident_instances, 15);
        assert_eq!(
            budgeted.stats.lod_instance_counts,
            [5, 5, 5],
            "chunks at distances 5, 22, 48 should populate Lod0, Lod1, and Lod2 respectively"
        );
    }
}
