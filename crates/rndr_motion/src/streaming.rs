//! Deterministic spatial world streaming, hysteresis cell residency, seamless
//! multi-tile terrain chunks, and distance-driven HLOD/LOD management.

use std::collections::{BTreeMap, BTreeSet};
use std::mem::size_of;

use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::scene::Shape;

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

/// Integer grid coordinates of a square streaming cell in the world XZ plane.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub struct CellCoord {
    /// Grid index along the world X axis.
    pub x: i32,
    /// Grid index along the world Z axis.
    pub z: i32,
}

impl CellCoord {
    /// Creates a cell coordinate at `(x, z)`.
    pub const fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }

    /// Maps a world-space position onto its enclosing grid cell using Euclidean floor
    /// division so negative coordinates partition cleanly without an origin seam.
    pub fn from_world_pos(pos: Vec3, cell_size: f32) -> Self {
        if !pos.x.is_finite() || !pos.z.is_finite() || !cell_size.is_finite() || cell_size <= 0.0 {
            return Self::new(0, 0);
        }
        let size = cell_size as f64;
        let x = (pos.x as f64 / size).floor() as i32;
        let z = (pos.z as f64 / size).floor() as i32;
        Self { x, z }
    }

    /// Returns the world-space minimum XZ corner `(x * cell_size, 0, z * cell_size)` of this cell.
    pub fn world_origin(self, cell_size: f32) -> Vec3 {
        let size = cell_size as f64;
        Vec3::new(
            (self.x as f64 * size) as f32,
            0.0,
            (self.z as f64 * size) as f32,
        )
    }

    /// Returns the world-space XZ center of this cell at `y = 0`.
    pub fn world_center(self, cell_size: f32) -> Vec3 {
        let size = cell_size as f64;
        Vec3::new(
            ((self.x as f64 + 0.5) * size) as f32,
            0.0,
            ((self.z as f64 + 0.5) * size) as f32,
        )
    }

    /// Returns the world-space `(min, max)` XZ corners of this cell at `y = 0`.
    pub fn world_bounds(self, cell_size: f32) -> (Vec3, Vec3) {
        let size = cell_size as f64;
        let min = Vec3::new(
            (self.x as f64 * size) as f32,
            0.0,
            (self.z as f64 * size) as f32,
        );
        let max = Vec3::new(
            ((self.x as i64 + 1) as f64 * size) as f32,
            0.0,
            ((self.z as i64 + 1) as f64 * size) as f32,
        );
        (min, max)
    }

    /// Returns the Chebyshev (`L_infinity`) grid distance `max(|dx|, |dz|)` to `other`.
    pub fn chebyshev_distance(self, other: Self) -> i32 {
        let dx = (self.x as i64 - other.x as i64).abs();
        let dz = (self.z as i64 - other.z as i64).abs();
        dx.max(dz).min(i32::MAX as i64) as i32
    }

    /// Returns the exact Euclidean distance in the XZ plane from `pos` to this cell's
    /// axis-aligned bounding rectangle (`0.0` when `pos` lies inside or on the cell boundary).
    pub fn distance_to_point_xz(self, pos: Vec3, cell_size: f32) -> f32 {
        let (min, max) = self.world_bounds(cell_size);
        let dx = if pos.x < min.x {
            min.x - pos.x
        } else if pos.x > max.x {
            pos.x - max.x
        } else {
            0.0
        };
        let dz = if pos.z < min.z {
            min.z - pos.z
        } else if pos.z > max.z {
            pos.z - max.z
        } else {
            0.0
        };
        dx.hypot(dz)
    }
}

/// Residency lifecycle state of a world streaming cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CellState {
    /// Cell is not present in either active residency or the prefetch cache.
    #[default]
    Unloaded,
    /// Cell has been pre-generated into the prefetch cache ahead of activation.
    Prefetching,
    /// Cell is live and resident in the active world.
    Active,
    /// Cell has exceeded the unload hysteresis distance and is queued for amortized eviction.
    Evicting,
}

/// Hard resource and per-frame amortization budgets enforced by [`WorldStreamer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamBudget {
    /// Maximum number of resident cells permitted simultaneously.
    pub max_active_cells: usize,
    /// Maximum aggregate triangle count across all resident cells.
    pub max_triangles: usize,
    /// Maximum aggregate estimated memory footprint in bytes across all resident cells.
    pub max_memory_bytes: usize,
    /// Maximum number of cells promoted to active in a single update tick.
    pub max_loads_per_frame: usize,
    /// Maximum number of resident cells evicted in a single update tick.
    pub max_unloads_per_frame: usize,
}

impl Default for StreamBudget {
    fn default() -> Self {
        Self {
            max_active_cells: 25,
            max_triangles: 250_000,
            max_memory_bytes: 128 * 1024 * 1024,
            max_loads_per_frame: 2,
            max_unloads_per_frame: 2,
        }
    }
}

/// Spatial rings, hysteresis margins, velocity lookahead, LOD thresholds, and budgets
/// governing [`WorldStreamer`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StreamConfig {
    /// Edge length of each square world cell in world units.
    pub cell_size: f32,
    /// XZ distance from focus point within which cells are activated.
    pub active_ring_distance: f32,
    /// XZ distance from lookahead focus point within which cells are prefetched.
    pub prefetch_ring_distance: f32,
    /// XZ distance beyond which active cells become eligible for eviction.
    /// Must be strictly greater than [`Self::prefetch_ring_distance`] to prevent boundary thrashing.
    pub unload_hysteresis_distance: f32,
    /// XZ distance from focus point at which distant cells switch to coarse [`HlodProxy`] meshes.
    pub hlod_switch_distance: f32,
    /// Strictly ascending distance thresholds for per-prop LOD selection.
    pub lod_distances: Vec<f32>,
    /// Lookahead horizon in seconds applied to focus velocity when prefetching cells.
    pub velocity_lookahead_seconds: f32,
    /// Strict residency and per-frame amortization budgets.
    pub budget: StreamBudget,
}

impl Default for StreamConfig {
    fn default() -> Self {
        Self {
            cell_size: 32.0,
            active_ring_distance: 48.0,
            prefetch_ring_distance: 80.0,
            unload_hysteresis_distance: 104.0,
            hlod_switch_distance: 72.0,
            lod_distances: vec![20.0, 45.0, 80.0],
            velocity_lookahead_seconds: 1.25,
            budget: StreamBudget::default(),
        }
    }
}

impl StreamConfig {
    /// Validates all spatial thresholds, hysteresis ordering, LOD thresholds, and budgets.
    pub fn validate(&self) -> Result<(), String> {
        if !self.cell_size.is_finite() || self.cell_size <= 0.0 {
            return Err("cell_size must be finite and greater than 0".to_string());
        }
        if !self.active_ring_distance.is_finite() || self.active_ring_distance < 0.0 {
            return Err("active_ring_distance must be finite and non-negative".to_string());
        }
        if !self.prefetch_ring_distance.is_finite()
            || self.prefetch_ring_distance < self.active_ring_distance
        {
            return Err(
                "prefetch_ring_distance must be finite and >= active_ring_distance".to_string(),
            );
        }
        if !self.unload_hysteresis_distance.is_finite()
            || self.unload_hysteresis_distance <= self.prefetch_ring_distance
        {
            return Err(
                "unload_hysteresis_distance must be finite and strictly > prefetch_ring_distance"
                    .to_string(),
            );
        }
        if !self.hlod_switch_distance.is_finite() || self.hlod_switch_distance < 0.0 {
            return Err("hlod_switch_distance must be finite and non-negative".to_string());
        }
        if !self.velocity_lookahead_seconds.is_finite() || self.velocity_lookahead_seconds < 0.0 {
            return Err("velocity_lookahead_seconds must be finite and non-negative".to_string());
        }
        let mut prev = 0.0_f32;
        for (idx, &d) in self.lod_distances.iter().enumerate() {
            if !d.is_finite() || d <= prev {
                return Err(format!(
                    "lod_distances[{idx}] ({d}) must be finite and strictly ascending above {prev}"
                ));
            }
            prev = d;
        }
        if self.budget.max_active_cells == 0 {
            return Err("budget.max_active_cells must be at least 1".to_string());
        }
        if self.budget.max_triangles == 0 {
            return Err("budget.max_triangles must be at least 1".to_string());
        }
        if self.budget.max_memory_bytes == 0 {
            return Err("budget.max_memory_bytes must be at least 1".to_string());
        }
        if self.budget.max_loads_per_frame == 0 {
            return Err("budget.max_loads_per_frame must be at least 1".to_string());
        }
        if self.budget.max_unloads_per_frame == 0 {
            return Err("budget.max_unloads_per_frame must be at least 1".to_string());
        }
        Ok(())
    }
}

/// Parameters controlling procedural multi-tile terrain synthesis.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerrainTileConfig {
    /// World-space width and depth of each square terrain tile.
    pub cell_size: f32,
    /// Number of quad subdivisions along each edge (`(subdivisions + 1)^2` height samples).
    pub subdivisions: u32,
    /// Peak height amplitude in world units.
    pub height_scale: f32,
    /// Base spatial frequency of the continuous world-space height function.
    pub frequency: f32,
    /// Deterministic noise seed.
    pub seed: u32,
    /// Number of fractal octaves (`1..=8`).
    pub octaves: u32,
}

impl Default for TerrainTileConfig {
    fn default() -> Self {
        Self {
            cell_size: 32.0,
            subdivisions: 16,
            height_scale: 6.5,
            frequency: 0.035,
            seed: 1337,
            octaves: 4,
        }
    }
}

/// Evaluates the deterministic continuous world-space fBm + ridged-mountain height function
/// at `(world_x, world_z)` for `config`.
pub fn sample_procedural_height(world_x: f32, world_z: f32, config: &TerrainTileConfig) -> f32 {
    if !world_x.is_finite() || !world_z.is_finite() {
        return 0.0;
    }
    let octaves = config.octaves.clamp(1, 8);
    let base_freq = if config.frequency.is_finite() && config.frequency > 0.0 {
        config.frequency
    } else {
        0.035
    };
    let height_scale = if config.height_scale.is_finite() {
        config.height_scale
    } else {
        0.0
    };

    let mut px = world_x * base_freq;
    let mut pz = world_z * base_freq;
    let mut fbm_sum = 0.0_f32;
    let mut fbm_amp = 1.0_f32;
    let mut fbm_norm = 0.0_f32;

    let mut ridge_sum = 0.0_f32;
    let mut ridge_amp = 1.0_f32;
    let mut ridge_norm = 0.0_f32;
    let mut ridge_weight = 1.0_f32;

    for oct in 0..octaves {
        let oct_seed = config.seed.wrapping_add(oct.wrapping_mul(1_013));
        let n = gradient_noise_2d(px, pz, oct_seed);
        fbm_sum += n * fbm_amp;
        fbm_norm += fbm_amp;

        let ridge = (1.0 - n.abs()).clamp(0.0, 1.0);
        let sharpened = ridge * ridge * ridge_weight;
        ridge_weight = (sharpened * 1.6).clamp(0.25, 1.0);
        ridge_sum += sharpened * ridge_amp;
        ridge_norm += ridge_amp;

        // Rotate each octave to avoid axis-aligned ridges while advancing by lacunarity.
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

    let height_01 = (fbm_01 * 0.70 + ridge_01 * 0.30).clamp(0.0, 1.0);
    height_01 * height_scale
}

/// Seamless heightfield terrain chunk covering a single [`CellCoord`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerrainTile {
    /// Grid cell coordinates of this terrain tile.
    pub coord: CellCoord,
    /// World-space width and depth of this tile.
    pub cell_size: f32,
    /// Number of quad subdivisions along each edge.
    pub subdivisions: u32,
    /// Row-major grid of `(subdivisions + 1) * (subdivisions + 1)` world-space height samples.
    pub heights: Vec<f32>,
}

impl TerrainTile {
    /// Generates a deterministic procedural terrain tile for `coord` by evaluating
    /// [`sample_procedural_height`] at exact integer world grid coordinates
    /// `(coord.x * subdivisions + ix, coord.z * subdivisions + iz)`, guaranteeing bit-identical
    /// heights along all shared tile seams.
    pub fn generate_procedural(coord: CellCoord, config: &TerrainTileConfig) -> Self {
        let cell_size = if config.cell_size.is_finite() && config.cell_size > 1e-3 {
            config.cell_size
        } else {
            32.0
        };
        let subdivisions = config.subdivisions.max(1);
        let n = subdivisions as i64;
        let side = subdivisions as usize + 1;
        let mut heights = Vec::with_capacity(side * side);

        let base_gx = (coord.x as i64) * n;
        let base_gz = (coord.z as i64) * n;
        let size_f64 = cell_size as f64;
        let n_f64 = n as f64;

        for iz in 0..side {
            let gz = base_gz + iz as i64;
            let world_z = (gz as f64 * size_f64 / n_f64) as f32;
            for ix in 0..side {
                let gx = base_gx + ix as i64;
                let world_x = (gx as f64 * size_f64 / n_f64) as f32;
                heights.push(sample_procedural_height(world_x, world_z, config));
            }
        }

        Self {
            coord,
            cell_size,
            subdivisions,
            heights,
        }
    }

    /// Bilinearly samples the terrain height at `(world_x, world_z)` if the point lies within
    /// this tile's closed XZ bounds `[origin.x, origin.x + cell_size] × [origin.z, origin.z + cell_size]`.
    pub fn height_at(&self, world_x: f32, world_z: f32) -> Option<f32> {
        if !world_x.is_finite()
            || !world_z.is_finite()
            || !self.cell_size.is_finite()
            || self.cell_size <= 0.0
            || self.subdivisions == 0
        {
            return None;
        }
        let side = self.subdivisions as usize + 1;
        if self.heights.len() != side * side {
            return None;
        }
        let (min, max) = self.coord.world_bounds(self.cell_size);
        if world_x < min.x || world_x > max.x || world_z < min.z || world_z > max.z {
            return None;
        }

        let u = ((world_x as f64 - min.x as f64) / self.cell_size as f64).clamp(0.0, 1.0) as f32;
        let v = ((world_z as f64 - min.z as f64) / self.cell_size as f64).clamp(0.0, 1.0) as f32;

        let fx = u * self.subdivisions as f32;
        let fz = v * self.subdivisions as f32;
        let x0 = (fx.floor() as usize).min(side - 2);
        let z0 = (fz.floor() as usize).min(side - 2);
        let tx = (fx - x0 as f32).clamp(0.0, 1.0);
        let tz = (fz - z0 as f32).clamp(0.0, 1.0);

        let row0 = z0 * side;
        let row1 = (z0 + 1) * side;
        let h00 = self.heights[row0 + x0];
        let h10 = self.heights[row0 + x0 + 1];
        let h01 = self.heights[row1 + x0];
        let h11 = self.heights[row1 + x0 + 1];

        let hx0 = h00 + (h10 - h00) * tx;
        let hx1 = h01 + (h11 - h01) * tx;
        Some(hx0 + (hx1 - hx0) * tz)
    }

    /// Computes a smooth upward-pointing (`y > 0`) central-difference unit surface normal at
    /// `(world_x, world_z)` if the point lies within this tile's XZ bounds.
    pub fn normal_at(&self, world_x: f32, world_z: f32) -> Option<Vec3> {
        let _ = self.height_at(world_x, world_z)?;
        let (min, max) = self.coord.world_bounds(self.cell_size);
        let step = self.cell_size / self.subdivisions.max(1) as f32;
        let eps = (step * 0.5).max(1e-3);

        let x_lo = (world_x - eps).max(min.x);
        let x_hi = (world_x + eps).min(max.x);
        let z_lo = (world_z - eps).max(min.z);
        let z_hi = (world_z + eps).min(max.z);

        let dx = (x_hi - x_lo).max(1e-5);
        let dz = (z_hi - z_lo).max(1e-5);

        let h_x_lo = self.height_at(x_lo, world_z)?;
        let h_x_hi = self.height_at(x_hi, world_z)?;
        let h_z_lo = self.height_at(world_x, z_lo)?;
        let h_z_hi = self.height_at(world_x, z_hi)?;

        let dh_dx = (h_x_hi - h_x_lo) / dx;
        let dh_dz = (h_z_hi - h_z_lo) / dz;
        Some(Vec3::new(-dh_dx, 1.0, -dh_dz).normalize())
    }

    /// Builds a right-handed CCW upward-facing triangle mesh `(vertices, triangles)` suitable
    /// for both rendering and physics terrain collider construction.
    pub fn to_triangle_mesh(&self) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let subdivisions = self.subdivisions.max(1);
        let side = subdivisions as usize + 1;
        if self.heights.len() != side * side {
            return (Vec::new(), Vec::new());
        }

        let n = subdivisions as i64;
        let base_gx = (self.coord.x as i64) * n;
        let base_gz = (self.coord.z as i64) * n;
        let size_f64 = self.cell_size as f64;
        let n_f64 = n as f64;

        let mut vertices = Vec::with_capacity(side * side);
        for iz in 0..side {
            let gz = base_gz + iz as i64;
            let world_z = (gz as f64 * size_f64 / n_f64) as f32;
            let row = iz * side;
            for ix in 0..side {
                let gx = base_gx + ix as i64;
                let world_x = (gx as f64 * size_f64 / n_f64) as f32;
                let y = self.heights[row + ix];
                vertices.push(Vec3::new(world_x, y, world_z));
            }
        }

        let quads = (subdivisions as usize) * (subdivisions as usize);
        let mut triangles = Vec::with_capacity(quads * 2);
        let side_u32 = side as u32;
        for iz in 0..subdivisions {
            let row0 = iz * side_u32;
            let row1 = (iz + 1) * side_u32;
            for ix in 0..subdivisions {
                let i00 = row0 + ix;
                let i10 = i00 + 1;
                let i01 = row1 + ix;
                let i11 = i01 + 1;
                // Outward CCW winding yielding +Y normals in right-handed coordinates.
                triangles.push([i00, i01, i10]);
                triangles.push([i10, i01, i11]);
            }
        }

        (vertices, triangles)
    }

    /// Returns the number of triangles in this tile's triangulated mesh.
    pub fn triangle_count(&self) -> usize {
        let n = self.subdivisions as usize;
        2 * n * n
    }

    /// Returns the estimated resident memory footprint of this tile in bytes
    /// (heightfield samples plus vertex/index mesh buffers).
    pub fn memory_bytes(&self) -> usize {
        let sample_bytes = self.heights.len() * size_of::<f32>();
        let vertex_bytes = self.heights.len() * size_of::<Vec3>();
        let index_bytes = self.triangle_count() * size_of::<[u32; 3]>();
        size_of::<Self>() + sample_bytes + vertex_bytes + index_bytes
    }
}

/// Geometry and memory budget descriptor for a single level of detail of a [`StreamedProp`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamLodSpec {
    /// Triangle count rendered at this LOD.
    pub triangle_count: usize,
    /// Estimated memory footprint in bytes for this LOD asset.
    pub memory_bytes: usize,
    /// Asset identifier or mesh key associated with this LOD.
    pub asset_key: String,
}

/// Streamed world prop instance placed within a cell, carrying transform, physics flags,
/// and an ordered LOD chain.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StreamedProp {
    /// Globally unique deterministic identifier for this prop.
    pub id: u64,
    /// Human-readable prop label for inspection and diagnostics.
    pub name: String,
    /// World-space center position of the prop.
    pub position: Vec3,
    /// World-space orientation quaternion.
    pub rotation: Quat,
    /// World-space scale along each local axis.
    pub scale: Vec3,
    /// Conservative bounding half-extent used for culling and collision sizing.
    pub bounding_extent: f32,
    /// Linear RGB surface tint (`[r, g, b]` in `0.0..=1.0`).
    pub color_rgb: [f32; 3],
    /// Primitive or procedural shape representing this prop.
    pub shape: Shape,
    /// Whether gameplay and physics treat this prop as destructible.
    pub is_destructible: bool,
    /// Whether physics spawns a collider for this prop when active.
    pub has_collider: bool,
    /// Ordered LOD chain from highest detail (`lod = 0`) to coarsest detail.
    pub lods: Vec<StreamLodSpec>,
}

/// Coarse hierarchical level-of-detail (HLOD) proxy summarizing a distant world cell.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HlodProxy {
    /// Grid cell summarized by this proxy.
    pub cell: CellCoord,
    /// World-space center of the proxy volume.
    pub center: Vec3,
    /// World-space half-extents of the proxy volume.
    pub half_extents: Vec3,
    /// Representative linear RGB tint of the cell.
    pub color_rgb: [f32; 3],
    /// Triangle count of the coarse proxy mesh.
    pub triangle_count: usize,
    /// Estimated memory footprint in bytes of the coarse proxy mesh.
    pub memory_bytes: usize,
}

/// Complete streamable payload for a single world cell.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldCellContent {
    /// Spatial grid coordinate of this cell.
    pub coord: CellCoord,
    /// Optional heightfield terrain tile covering this cell.
    pub terrain: Option<TerrainTile>,
    /// Props residing in this cell.
    pub props: Vec<StreamedProp>,
    /// Optional coarse HLOD proxy rendered when the cell is distant.
    pub hlod_proxy: Option<HlodProxy>,
    /// Aggregate estimated triangle count of this cell when active.
    pub estimated_triangles: usize,
    /// Aggregate estimated memory footprint in bytes of this cell when active.
    pub estimated_memory_bytes: usize,
}

/// Deterministic source of [`WorldCellContent`] for [`WorldStreamer`].
pub trait WorldCellGenerator {
    /// Generates the terrain, props, HLOD proxy, and resource estimates for `coord`.
    fn generate_cell(&self, coord: CellCoord, config: &StreamConfig) -> WorldCellContent;
}

/// Deterministic procedural [`WorldCellGenerator`] producing seamless terrain tiles,
/// terrain-snapped rocks/pillars/crates/ruins, and a coarse HLOD proxy for every cell.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProceduralWorldGenerator {
    /// Configuration for procedural terrain tile generation.
    pub terrain_config: TerrainTileConfig,
    /// Number of procedural props generated inside each cell.
    pub props_per_cell: usize,
}

impl Default for ProceduralWorldGenerator {
    fn default() -> Self {
        Self {
            terrain_config: TerrainTileConfig::default(),
            props_per_cell: 6,
        }
    }
}

impl WorldCellGenerator for ProceduralWorldGenerator {
    fn generate_cell(&self, coord: CellCoord, config: &StreamConfig) -> WorldCellContent {
        let mut tile_cfg = self.terrain_config;
        tile_cfg.cell_size = config.cell_size;
        let terrain = TerrainTile::generate_procedural(coord, &tile_cfg);

        let origin = coord.world_origin(config.cell_size);
        let mut props = Vec::with_capacity(self.props_per_cell);
        let mut prop_tris = 0usize;
        let mut prop_mem = 0usize;

        let mut min_y = terrain
            .heights
            .iter()
            .copied()
            .fold(f32::INFINITY, f32::min);
        let mut max_y = terrain
            .heights
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max);
        if !min_y.is_finite() || !max_y.is_finite() {
            min_y = 0.0;
            max_y = 0.0;
        }

        let mut color_accum = [0.28_f32, 0.44_f32, 0.24_f32];
        let mut color_samples = 1.0_f32;

        for idx in 0..self.props_per_cell {
            let h0 = hash_cell_prop(tile_cfg.seed, coord.x, coord.z, idx as u32, 0);
            let h1 = hash_cell_prop(tile_cfg.seed, coord.x, coord.z, idx as u32, 1);
            let h2 = hash_cell_prop(tile_cfg.seed, coord.x, coord.z, idx as u32, 2);
            let h3 = hash_cell_prop(tile_cfg.seed, coord.x, coord.z, idx as u32, 3);

            // Keep props strictly inside the cell interior so they do not straddle seams.
            let u = 0.08 + hash_to_unit_f32(h0) * 0.84;
            let v = 0.08 + hash_to_unit_f32(h1) * 0.84;
            let wx = origin.x + u * config.cell_size;
            let wz = origin.z + v * config.cell_size;
            let ground_y = terrain.height_at(wx, wz).unwrap_or(0.0);
            let normal = terrain.normal_at(wx, wz).unwrap_or(Vec3::Y);

            let archetype = (h2 & 3) as usize;
            let size_jitter = 0.75 + hash_to_unit_f32(h2.rotate_right(8)) * 0.65;
            let yaw = hash_to_unit_f32(h3) * std::f32::consts::TAU;

            let (kind_name, shape, scale, color_rgb, is_destructible, lods) = match archetype {
                0 => (
                    "rock",
                    Shape::Sphere,
                    Vec3::new(1.5 * size_jitter, 1.05 * size_jitter, 1.35 * size_jitter),
                    [0.42, 0.40, 0.38],
                    false,
                    vec![
                        StreamLodSpec {
                            triangle_count: 240,
                            memory_bytes: 12_288,
                            asset_key: "proc/rock_lod0".to_string(),
                        },
                        StreamLodSpec {
                            triangle_count: 96,
                            memory_bytes: 5_120,
                            asset_key: "proc/rock_lod1".to_string(),
                        },
                        StreamLodSpec {
                            triangle_count: 24,
                            memory_bytes: 1_536,
                            asset_key: "proc/rock_lod2".to_string(),
                        },
                    ],
                ),
                1 => (
                    "pillar",
                    Shape::Cylinder,
                    Vec3::new(0.85 * size_jitter, 3.2 * size_jitter, 0.85 * size_jitter),
                    [0.64, 0.60, 0.54],
                    false,
                    vec![
                        StreamLodSpec {
                            triangle_count: 192,
                            memory_bytes: 9_728,
                            asset_key: "proc/pillar_lod0".to_string(),
                        },
                        StreamLodSpec {
                            triangle_count: 72,
                            memory_bytes: 4_096,
                            asset_key: "proc/pillar_lod1".to_string(),
                        },
                        StreamLodSpec {
                            triangle_count: 24,
                            memory_bytes: 1_536,
                            asset_key: "proc/pillar_lod2".to_string(),
                        },
                    ],
                ),
                2 => (
                    "crate",
                    Shape::Cube,
                    Vec3::splat(1.1 * size_jitter),
                    [0.58, 0.42, 0.24],
                    true,
                    vec![
                        StreamLodSpec {
                            triangle_count: 64,
                            memory_bytes: 4_096,
                            asset_key: "proc/crate_lod0".to_string(),
                        },
                        StreamLodSpec {
                            triangle_count: 24,
                            memory_bytes: 1_792,
                            asset_key: "proc/crate_lod1".to_string(),
                        },
                        StreamLodSpec {
                            triangle_count: 12,
                            memory_bytes: 1_024,
                            asset_key: "proc/crate_lod2".to_string(),
                        },
                    ],
                ),
                _ => (
                    "ruin",
                    Shape::Cube,
                    Vec3::new(2.4 * size_jitter, 1.9 * size_jitter, 0.9 * size_jitter),
                    [0.56, 0.52, 0.46],
                    true,
                    vec![
                        StreamLodSpec {
                            triangle_count: 180,
                            memory_bytes: 9_216,
                            asset_key: "proc/ruin_lod0".to_string(),
                        },
                        StreamLodSpec {
                            triangle_count: 68,
                            memory_bytes: 3_584,
                            asset_key: "proc/ruin_lod1".to_string(),
                        },
                        StreamLodSpec {
                            triangle_count: 20,
                            memory_bytes: 1_280,
                            asset_key: "proc/ruin_lod2".to_string(),
                        },
                    ],
                ),
            };

            let tilt = if archetype == 0 {
                Quat::from_rotation_arc(Vec3::Y, normal)
            } else {
                Quat::IDENTITY
            };
            let rotation = (tilt * Quat::from_rotation_y(yaw)).normalize();
            let position = Vec3::new(wx, ground_y + scale.y * 0.45, wz);
            let bounding_extent = scale.length() * 0.5;

            max_y = max_y.max(position.y + scale.y * 0.5);
            color_accum[0] += color_rgb[0];
            color_accum[1] += color_rgb[1];
            color_accum[2] += color_rgb[2];
            color_samples += 1.0;

            if let Some(lod0) = lods.first() {
                prop_tris += lod0.triangle_count;
                prop_mem += lod0.memory_bytes;
            }

            props.push(StreamedProp {
                id: stable_prop_id(coord, idx as u32),
                name: format!("{kind_name}_{}_{}_{idx}", coord.x, coord.z),
                position,
                rotation,
                scale,
                bounding_extent,
                color_rgb,
                shape,
                is_destructible,
                has_collider: true,
                lods,
            });
        }

        let center_xz = coord.world_center(config.cell_size);
        let half_y = ((max_y - min_y) * 0.5).max(0.5);
        let hlod_proxy = HlodProxy {
            cell: coord,
            center: Vec3::new(center_xz.x, (min_y + max_y) * 0.5, center_xz.z),
            half_extents: Vec3::new(config.cell_size * 0.5, half_y, config.cell_size * 0.5),
            color_rgb: [
                color_accum[0] / color_samples,
                color_accum[1] / color_samples,
                color_accum[2] / color_samples,
            ],
            triangle_count: 12,
            memory_bytes: 512,
        };

        let estimated_triangles = terrain.triangle_count() + prop_tris;
        let estimated_memory_bytes =
            terrain.memory_bytes() + prop_mem + size_of::<WorldCellContent>();

        WorldCellContent {
            coord,
            terrain: Some(terrain),
            props,
            hlod_proxy: Some(hlod_proxy),
            estimated_triangles,
            estimated_memory_bytes,
        }
    }
}

/// Records a change in selected LOD index for a single [`StreamedProp`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LodTransition {
    /// Stable globally unique identifier of the prop.
    pub prop_id: u64,
    /// Cell containing the prop.
    pub cell: CellCoord,
    /// Previous LOD index, or `None` when the prop first became tracked.
    pub prev_lod: Option<usize>,
    /// Newly selected LOD index (`0` is highest detail).
    pub new_lod: usize,
}

/// Deterministic delta emitted by [`WorldStreamer::update`] describing every residency,
/// prefetch, HLOD, and per-prop LOD transition during that tick.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamDiff {
    /// Cells newly promoted to [`CellState::Active`].
    pub loaded_cells: Vec<CellCoord>,
    /// Cells newly evicted to [`CellState::Unloaded`].
    pub unloaded_cells: Vec<CellCoord>,
    /// Cells newly generated into the [`CellState::Prefetching`] cache.
    pub prefetched_cells: Vec<CellCoord>,
    /// Distant cells whose coarse [`HlodProxy`] became active.
    pub hlod_activated: Vec<CellCoord>,
    /// Cells whose coarse [`HlodProxy`] was deactivated.
    pub hlod_deactivated: Vec<CellCoord>,
    /// Per-prop LOD index transitions across resident cells.
    pub lod_transitions: Vec<LodTransition>,
    /// Total number of resident cells after this update.
    pub active_cell_count: usize,
    /// Total number of cached cells in the prefetch ring after this update.
    pub prefetched_cell_count: usize,
    /// Aggregate triangle count of all resident cells after this update.
    pub active_triangles: usize,
    /// Aggregate estimated memory footprint in bytes of all resident cells after this update.
    pub active_memory_bytes: usize,
}

impl StreamDiff {
    /// Returns `true` when this update produced no residency, prefetch, HLOD, or LOD changes.
    pub fn is_empty(&self) -> bool {
        self.loaded_cells.is_empty()
            && self.unloaded_cells.is_empty()
            && self.prefetched_cells.is_empty()
            && self.hlod_activated.is_empty()
            && self.hlod_deactivated.is_empty()
            && self.lod_transitions.is_empty()
    }
}

#[derive(Clone, Debug)]
struct ResidentCell {
    content: WorldCellContent,
    evicting: bool,
}

/// Deterministic, budget-enforced open-world spatial streamer with hysteresis residency,
/// velocity-lookahead prefetching, per-prop LOD tracking, and distant HLOD activation.
#[derive(Clone, Debug)]
pub struct WorldStreamer {
    config: StreamConfig,
    resident: BTreeMap<CellCoord, ResidentCell>,
    prefetched: BTreeMap<CellCoord, WorldCellContent>,
    hlod_active: BTreeSet<CellCoord>,
    prop_lods: BTreeMap<u64, usize>,
    active_triangles: usize,
    active_memory_bytes: usize,
}

impl WorldStreamer {
    /// Constructs a new [`WorldStreamer`] after validating `config`.
    pub fn new(config: StreamConfig) -> Result<Self, String> {
        config.validate()?;
        Ok(Self {
            config,
            resident: BTreeMap::new(),
            prefetched: BTreeMap::new(),
            hlod_active: BTreeSet::new(),
            prop_lods: BTreeMap::new(),
            active_triangles: 0,
            active_memory_bytes: 0,
        })
    }

    /// Returns the immutable streaming configuration.
    pub fn config(&self) -> &StreamConfig {
        &self.config
    }

    /// Advances world streaming by one frame for a focus entity at `focus_pos` moving at
    /// `focus_velocity`, returning the exact [`StreamDiff`] of changes performed.
    pub fn update(
        &mut self,
        focus_pos: Vec3,
        focus_velocity: Vec3,
        generator: &dyn WorldCellGenerator,
    ) -> StreamDiff {
        let focus = sanitize_vec3(focus_pos);
        let velocity = sanitize_vec3(focus_velocity);
        let lookahead = focus + velocity * self.config.velocity_lookahead_seconds;
        let cell_size = self.config.cell_size;
        let budget = self.config.budget;

        let mut diff = StreamDiff::default();
        let mut unloads_used = 0usize;

        // 1. Update eviction marks via authoritative focus hysteresis and evict farthest
        //    hysteresis-exceeded cells first up to `max_unloads_per_frame`.
        let mut hysteresis_evict: Vec<(CellCoord, f32)> = Vec::new();
        for (&coord, entry) in &mut self.resident {
            let dist = coord.distance_to_point_xz(focus, cell_size);
            if dist > self.config.unload_hysteresis_distance {
                entry.evicting = true;
                hysteresis_evict.push((coord, dist));
            } else {
                entry.evicting = false;
            }
        }
        hysteresis_evict.sort_by(|(ca, da), (cb, db)| db.total_cmp(da).then_with(|| cb.cmp(ca)));

        for (coord, _) in hysteresis_evict {
            if unloads_used >= budget.max_unloads_per_frame {
                break;
            }
            self.evict_resident_cell(coord, &mut diff);
            unloads_used += 1;
        }

        // 2. Activate missing cells inside `active_ring_distance`, closest first, bounded by
        //    `max_loads_per_frame` and strictly enforcing active cell, triangle, and memory budgets.
        let active_candidates =
            cells_within_distance(focus, self.config.active_ring_distance, cell_size);
        let mut loads_used = 0usize;

        for (coord, cand_dist) in active_candidates {
            if loads_used >= budget.max_loads_per_frame {
                break;
            }
            if self.resident.contains_key(&coord) {
                continue;
            }

            // Fast-path skip before invoking the generator if the cell-count cap is full and no
            // remaining unload slot or farther eviction candidate is available.
            if self.resident.len() >= budget.max_active_cells
                && (unloads_used >= budget.max_unloads_per_frame
                    || !self.has_eviction_victim_for(focus, cand_dist))
            {
                continue;
            }

            let from_prefetch = self.prefetched.remove(&coord);
            let was_prefetched = from_prefetch.is_some();
            let content =
                from_prefetch.unwrap_or_else(|| generator.generate_cell(coord, &self.config));

            let need_tris = content.estimated_triangles;
            let need_mem = content.estimated_memory_bytes;

            // A single cell that exceeds the absolute triangle or memory budget cannot be admitted.
            if need_tris > budget.max_triangles || need_mem > budget.max_memory_bytes {
                if was_prefetched {
                    self.prefetched.insert(coord, content);
                }
                continue;
            }

            let remaining_unloads = budget.max_unloads_per_frame.saturating_sub(unloads_used);
            let Some(victims) = self.plan_budget_evictions(
                focus,
                cand_dist,
                need_tris,
                need_mem,
                remaining_unloads,
            ) else {
                if was_prefetched {
                    self.prefetched.insert(coord, content);
                }
                continue;
            };

            for victim in victims {
                self.evict_resident_cell(victim, &mut diff);
                unloads_used += 1;
            }

            self.active_triangles = self.active_triangles.saturating_add(need_tris);
            self.active_memory_bytes = self.active_memory_bytes.saturating_add(need_mem);
            self.resident.insert(
                coord,
                ResidentCell {
                    content,
                    evicting: false,
                },
            );
            diff.loaded_cells.push(coord);
            loads_used += 1;
        }

        // 3. Prune stale prefetch entries beyond hysteresis from both focus and lookahead,
        //    then prefetch cells within `prefetch_ring_distance` of the lookahead focus.
        let stale_prefetches: Vec<CellCoord> = self
            .prefetched
            .keys()
            .copied()
            .filter(|coord| {
                let d_focus = coord.distance_to_point_xz(focus, cell_size);
                let d_look = coord.distance_to_point_xz(lookahead, cell_size);
                d_focus.min(d_look) > self.config.unload_hysteresis_distance
            })
            .collect();
        for coord in stale_prefetches {
            self.prefetched.remove(&coord);
        }

        let prefetch_candidates =
            cells_within_distance(lookahead, self.config.prefetch_ring_distance, cell_size);
        let max_prefetches_per_frame = budget.max_loads_per_frame.saturating_mul(2).max(1);
        let mut prefetches_used = 0usize;

        for (coord, _) in prefetch_candidates {
            if prefetches_used >= max_prefetches_per_frame {
                break;
            }
            if self.resident.contains_key(&coord) || self.prefetched.contains_key(&coord) {
                continue;
            }
            let content = generator.generate_cell(coord, &self.config);
            self.prefetched.insert(coord, content);
            diff.prefetched_cells.push(coord);
            prefetches_used += 1;
        }

        // 4. Evaluate per-prop LOD levels across all resident cells.
        for (&coord, entry) in &self.resident {
            for prop in &entry.content.props {
                let dist = focus.distance(prop.position);
                let new_lod = select_lod_index(dist, &self.config.lod_distances, prop.lods.len());
                let prev_lod = self.prop_lods.get(&prop.id).copied();
                if prev_lod != Some(new_lod) {
                    self.prop_lods.insert(prop.id, new_lod);
                    diff.lod_transitions.push(LodTransition {
                        prop_id: prop.id,
                        cell: coord,
                        prev_lod,
                        new_lod,
                    });
                }
            }
        }

        // 5. Update distant HLOD proxy activations for resident and prefetched cells.
        let mut desired_hlod = BTreeSet::new();
        for (&coord, entry) in &self.resident {
            if entry.content.hlod_proxy.is_some()
                && coord.distance_to_point_xz(focus, cell_size) >= self.config.hlod_switch_distance
            {
                desired_hlod.insert(coord);
            }
        }
        for (&coord, content) in &self.prefetched {
            if content.hlod_proxy.is_some()
                && coord.distance_to_point_xz(focus, cell_size) >= self.config.hlod_switch_distance
            {
                desired_hlod.insert(coord);
            }
        }

        for &coord in desired_hlod.difference(&self.hlod_active) {
            diff.hlod_activated.push(coord);
        }
        for &coord in self.hlod_active.difference(&desired_hlod) {
            diff.hlod_deactivated.push(coord);
        }
        self.hlod_active = desired_hlod;

        diff.active_cell_count = self.resident.len();
        diff.prefetched_cell_count = self.prefetched.len();
        diff.active_triangles = self.active_triangles;
        diff.active_memory_bytes = self.active_memory_bytes;
        diff
    }

    /// Repeatedly updates streaming at a stationary `focus_pos` until no further changes occur
    /// or `max_steps` iterations have elapsed (useful for world spawn or teleports).
    pub fn update_until_settled(
        &mut self,
        focus_pos: Vec3,
        generator: &dyn WorldCellGenerator,
        max_steps: usize,
    ) -> Vec<StreamDiff> {
        let mut diffs = Vec::new();
        for _ in 0..max_steps {
            let diff = self.update(focus_pos, Vec3::ZERO, generator);
            let done = diff.is_empty();
            diffs.push(diff);
            if done {
                break;
            }
        }
        diffs
    }

    /// Iterates over all currently resident cells in deterministic coordinate order.
    pub fn active_cells(&self) -> impl Iterator<Item = (&CellCoord, &WorldCellContent)> {
        self.resident
            .iter()
            .map(|(coord, entry)| (coord, &entry.content))
    }

    /// Returns the current [`CellState`] of `coord`.
    pub fn cell_state(&self, coord: CellCoord) -> CellState {
        if let Some(entry) = self.resident.get(&coord) {
            if entry.evicting {
                CellState::Evicting
            } else {
                CellState::Active
            }
        } else if self.prefetched.contains_key(&coord) {
            CellState::Prefetching
        } else {
            CellState::Unloaded
        }
    }

    /// Returns a reference to the loaded or prefetched [`WorldCellContent`] for `coord`, if any.
    pub fn cell_content(&self, coord: CellCoord) -> Option<&WorldCellContent> {
        self.resident
            .get(&coord)
            .map(|entry| &entry.content)
            .or_else(|| self.prefetched.get(&coord))
    }

    /// Returns `true` when `coord` currently has its coarse [`HlodProxy`] active.
    pub fn is_hlod_active(&self, coord: CellCoord) -> bool {
        self.hlod_active.contains(&coord)
    }

    /// Returns the currently selected LOD index for `prop_id`, or `None` if not resident.
    pub fn prop_lod(&self, prop_id: u64) -> Option<usize> {
        self.prop_lods.get(&prop_id).copied()
    }

    /// Samples the terrain height at `(world_x, world_z)` from whichever resident [`TerrainTile`]
    /// covers that world coordinate.
    pub fn sample_terrain_height(&self, world_x: f32, world_z: f32) -> Option<f32> {
        if !world_x.is_finite() || !world_z.is_finite() {
            return None;
        }
        let primary =
            CellCoord::from_world_pos(Vec3::new(world_x, 0.0, world_z), self.config.cell_size);
        if let Some(h) = self
            .resident
            .get(&primary)
            .and_then(|entry| entry.content.terrain.as_ref())
            .and_then(|tile| tile.height_at(world_x, world_z))
        {
            return Some(h);
        }
        for dz in -1..=0 {
            for dx in -1..=0 {
                if dx == 0 && dz == 0 {
                    continue;
                }
                let adj =
                    CellCoord::new(primary.x.saturating_add(dx), primary.z.saturating_add(dz));
                if let Some(h) = self
                    .resident
                    .get(&adj)
                    .and_then(|entry| entry.content.terrain.as_ref())
                    .and_then(|tile| tile.height_at(world_x, world_z))
                {
                    return Some(h);
                }
            }
        }
        None
    }

    /// Samples the terrain unit normal at `(world_x, world_z)` from whichever resident
    /// [`TerrainTile`] covers that world coordinate.
    pub fn sample_terrain_normal(&self, world_x: f32, world_z: f32) -> Option<Vec3> {
        if !world_x.is_finite() || !world_z.is_finite() {
            return None;
        }
        let primary =
            CellCoord::from_world_pos(Vec3::new(world_x, 0.0, world_z), self.config.cell_size);
        if let Some(n) = self
            .resident
            .get(&primary)
            .and_then(|entry| entry.content.terrain.as_ref())
            .and_then(|tile| tile.normal_at(world_x, world_z))
        {
            return Some(n);
        }
        for dz in -1..=0 {
            for dx in -1..=0 {
                if dx == 0 && dz == 0 {
                    continue;
                }
                let adj =
                    CellCoord::new(primary.x.saturating_add(dx), primary.z.saturating_add(dz));
                if let Some(n) = self
                    .resident
                    .get(&adj)
                    .and_then(|entry| entry.content.terrain.as_ref())
                    .and_then(|tile| tile.normal_at(world_x, world_z))
                {
                    return Some(n);
                }
            }
        }
        None
    }

    /// Returns the aggregate triangle count across all resident cells.
    pub fn active_triangles(&self) -> usize {
        self.active_triangles
    }

    /// Returns the aggregate estimated memory footprint in bytes across all resident cells.
    pub fn active_memory_bytes(&self) -> usize {
        self.active_memory_bytes
    }

    /// Evicts all resident cells, prefetched cells, HLOD flags, and prop LOD state.
    pub fn clear(&mut self) {
        self.resident.clear();
        self.prefetched.clear();
        self.hlod_active.clear();
        self.prop_lods.clear();
        self.active_triangles = 0;
        self.active_memory_bytes = 0;
    }

    fn evict_resident_cell(&mut self, coord: CellCoord, diff: &mut StreamDiff) {
        if let Some(entry) = self.resident.remove(&coord) {
            self.active_triangles = self
                .active_triangles
                .saturating_sub(entry.content.estimated_triangles);
            self.active_memory_bytes = self
                .active_memory_bytes
                .saturating_sub(entry.content.estimated_memory_bytes);
            for prop in &entry.content.props {
                self.prop_lods.remove(&prop.id);
            }
            diff.unloaded_cells.push(coord);
        }
    }

    fn has_eviction_victim_for(&self, focus: Vec3, cand_dist: f32) -> bool {
        let cell_size = self.config.cell_size;
        self.resident.iter().any(|(&coord, entry)| {
            if entry.evicting {
                return true;
            }
            let dist = coord.distance_to_point_xz(focus, cell_size);
            dist > self.config.active_ring_distance || dist > cand_dist + 1e-3
        })
    }

    /// Plans the minimal set of resident cells to evict so a candidate cell requiring
    /// `(need_tris, need_mem)` at `cand_dist` fits strictly inside all configured budgets
    /// without exceeding `remaining_unloads`.
    fn plan_budget_evictions(
        &self,
        focus: Vec3,
        cand_dist: f32,
        need_tris: usize,
        need_mem: usize,
        remaining_unloads: usize,
    ) -> Option<Vec<CellCoord>> {
        let budget = self.config.budget;
        let fits_now = self.resident.len() < budget.max_active_cells
            && self.active_triangles + need_tris <= budget.max_triangles
            && self.active_memory_bytes + need_mem <= budget.max_memory_bytes;
        if fits_now {
            return Some(Vec::new());
        }
        if remaining_unloads == 0 {
            return None;
        }

        let cell_size = self.config.cell_size;
        // Tier 0: already marked Evicting (beyond hysteresis).
        // Tier 1: outside active_ring_distance (between active ring and hysteresis).
        // Tier 2: inside active_ring_distance, strictly farther than the incoming candidate.
        let mut candidates: Vec<(u8, f32, CellCoord)> = self
            .resident
            .iter()
            .filter_map(|(&coord, entry)| {
                let dist = coord.distance_to_point_xz(focus, cell_size);
                if entry.evicting {
                    Some((0, dist, coord))
                } else if dist > self.config.active_ring_distance {
                    Some((1, dist, coord))
                } else if dist > cand_dist + 1e-3 {
                    Some((2, dist, coord))
                } else {
                    None
                }
            })
            .collect();

        candidates.sort_by(|(ta, da, ca), (tb, db, cb)| {
            ta.cmp(tb)
                .then_with(|| db.total_cmp(da))
                .then_with(|| cb.cmp(ca))
        });

        let mut planned = Vec::new();
        let mut sim_cells = self.resident.len();
        let mut sim_tris = self.active_triangles;
        let mut sim_mem = self.active_memory_bytes;

        for (_, _, victim_coord) in candidates {
            if planned.len() >= remaining_unloads {
                break;
            }
            let content = &self.resident[&victim_coord].content;
            sim_cells = sim_cells.saturating_sub(1);
            sim_tris = sim_tris.saturating_sub(content.estimated_triangles);
            sim_mem = sim_mem.saturating_sub(content.estimated_memory_bytes);
            planned.push(victim_coord);

            if sim_cells < budget.max_active_cells
                && sim_tris + need_tris <= budget.max_triangles
                && sim_mem + need_mem <= budget.max_memory_bytes
            {
                return Some(planned);
            }
        }

        None
    }
}

/// Replaces non-finite vector components with `0.0`.
fn sanitize_vec3(v: Vec3) -> Vec3 {
    Vec3::new(
        if v.x.is_finite() { v.x } else { 0.0 },
        if v.y.is_finite() { v.y } else { 0.0 },
        if v.z.is_finite() { v.z } else { 0.0 },
    )
}

/// Enumerates all grid cells whose XZ AABB lies within `max_dist` of `center_pos`, sorted
/// closest-first with deterministic coordinate tie-breaking.
fn cells_within_distance(center_pos: Vec3, max_dist: f32, cell_size: f32) -> Vec<(CellCoord, f32)> {
    let center_cell = CellCoord::from_world_pos(center_pos, cell_size);
    let span = (max_dist / cell_size).ceil() as i32 + 1;
    let mut out = Vec::new();
    for dz in -span..=span {
        for dx in -span..=span {
            let coord = CellCoord::new(
                center_cell.x.saturating_add(dx),
                center_cell.z.saturating_add(dz),
            );
            let dist = coord.distance_to_point_xz(center_pos, cell_size);
            if dist <= max_dist {
                out.push((coord, dist));
            }
        }
    }
    out.sort_by(|(ca, da), (cb, db)| da.total_cmp(db).then_with(|| ca.cmp(cb)));
    out
}

/// Selects the LOD index for a prop at `distance` given ascending `lod_distances` and `lod_count`.
fn select_lod_index(distance: f32, lod_distances: &[f32], lod_count: usize) -> usize {
    if lod_count <= 1 {
        return 0;
    }
    let mut lod = 0usize;
    for &threshold in lod_distances {
        if distance >= threshold {
            lod += 1;
        } else {
            break;
        }
    }
    lod.min(lod_count - 1)
}

/// Constructs a collision-free deterministic 64-bit prop ID from cell coordinates and local index.
fn stable_prop_id(coord: CellCoord, prop_idx: u32) -> u64 {
    let x_bits = ((coord.x as i64 as u64) & 0x007F_FFFF) << 39;
    let z_bits = ((coord.z as i64 as u64) & 0x007F_FFFF) << 16;
    let i_bits = (prop_idx as u64) & 0xFFFF;
    (1u64 << 62) | x_bits | z_bits | i_bits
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

/// Deterministic avalanche hash for cell prop generation.
fn hash_cell_prop(seed: u32, cx: i32, cz: i32, idx: u32, channel: u32) -> u32 {
    let mixed_seed = seed
        .wrapping_add(idx.wrapping_mul(0x9e37_79b9))
        .wrapping_add(channel.wrapping_mul(0x85eb_ca6b));
    hash_u32(cx, cz, mixed_seed)
}

/// Maps a 32-bit hash uniformly onto `[0.0, 1.0)`.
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn cell_coord_negative_world_positions_and_aabb_distances_have_no_origin_seam() {
        let cell_size = 32.0;

        // Points straddling the origin map cleanly to (-1, -1) and (0, 0) with no gap or overlap.
        assert_eq!(
            CellCoord::from_world_pos(Vec3::new(0.0, 0.0, 0.0), cell_size),
            CellCoord::new(0, 0)
        );
        assert_eq!(
            CellCoord::from_world_pos(Vec3::new(-0.001, 0.0, -0.001), cell_size),
            CellCoord::new(-1, -1)
        );
        assert_eq!(
            CellCoord::from_world_pos(Vec3::new(-32.0, 0.0, 0.0), cell_size),
            CellCoord::new(-1, 0)
        );
        assert_eq!(
            CellCoord::from_world_pos(Vec3::new(-32.001, 0.0, 31.999), cell_size),
            CellCoord::new(-2, 0)
        );

        let neg = CellCoord::new(-1, -1);
        let (min, max) = neg.world_bounds(cell_size);
        assert_eq!(min, Vec3::new(-32.0, 0.0, -32.0));
        assert_eq!(max, Vec3::new(0.0, 0.0, 0.0));
        assert_eq!(neg.world_origin(cell_size), min);
        assert_eq!(neg.world_center(cell_size), Vec3::new(-16.0, 0.0, -16.0));
        assert_eq!(neg.chebyshev_distance(CellCoord::new(2, -3)), 3);

        // Distance inside or on the boundary is exactly 0.0.
        assert_eq!(
            neg.distance_to_point_xz(Vec3::new(-16.0, 12.0, -16.0), cell_size),
            0.0
        );
        assert_eq!(
            neg.distance_to_point_xz(Vec3::new(0.0, 0.0, 0.0), cell_size),
            0.0
        );
        // Distance outside an edge and outside a corner matches exact Euclidean distance.
        assert!(
            (neg.distance_to_point_xz(Vec3::new(5.0, 99.0, -10.0), cell_size) - 5.0).abs() < 1e-5
        );
        assert!((neg.distance_to_point_xz(Vec3::new(3.0, 0.0, 4.0), cell_size) - 5.0).abs() < 1e-5);
    }

    #[test]
    fn adjacent_terrain_tiles_share_bit_identical_seam_heights() {
        // Use a non-power-of-two subdivision count to verify there is zero float drift at seams.
        let cfg = TerrainTileConfig {
            cell_size: 30.0,
            subdivisions: 17,
            height_scale: 8.5,
            frequency: 0.041,
            seed: 4242,
            octaves: 5,
        };
        let side = cfg.subdivisions as usize + 1;

        let t00 = TerrainTile::generate_procedural(CellCoord::new(0, 0), &cfg);
        let t10 = TerrainTile::generate_procedural(CellCoord::new(1, 0), &cfg);
        let t01 = TerrainTile::generate_procedural(CellCoord::new(0, 1), &cfg);
        let tn1n1 = TerrainTile::generate_procedural(CellCoord::new(-1, -1), &cfg);
        let t0n1 = TerrainTile::generate_procedural(CellCoord::new(0, -1), &cfg);

        // East/West seam between (0, 0) and (1, 0).
        for iz in 0..side {
            let h_left = t00.heights[iz * side + (side - 1)];
            let h_right = t10.heights[iz * side];
            assert_eq!(
                h_left.to_bits(),
                h_right.to_bits(),
                "seam mismatch at iz={iz} between (0,0) and (1,0)"
            );
        }

        // North/South seam between (0, 0) and (0, 1).
        for ix in 0..side {
            let h_south = t00.heights[(side - 1) * side + ix];
            let h_north = t01.heights[ix];
            assert_eq!(
                h_south.to_bits(),
                h_north.to_bits(),
                "seam mismatch at ix={ix} between (0,0) and (0,1)"
            );
        }

        // Negative-quadrant seam between (-1, -1) and (0, -1).
        for iz in 0..side {
            let h_left = tn1n1.heights[iz * side + (side - 1)];
            let h_right = t0n1.heights[iz * side];
            assert_eq!(
                h_left.to_bits(),
                h_right.to_bits(),
                "seam mismatch at iz={iz} between (-1,-1) and (0,-1)"
            );
        }

        // Triangle mesh vertices along the shared seam are also bit-identical.
        let (v00, _) = t00.to_triangle_mesh();
        let (v10, _) = t10.to_triangle_mesh();
        for iz in 0..side {
            let p_left = v00[iz * side + (side - 1)];
            let p_right = v10[iz * side];
            assert_eq!(p_left.x.to_bits(), p_right.x.to_bits());
            assert_eq!(p_left.y.to_bits(), p_right.y.to_bits());
            assert_eq!(p_left.z.to_bits(), p_right.z.to_bits());
        }
    }

    #[test]
    fn terrain_tile_triangle_mesh_has_upward_normals_and_valid_indices() {
        let cfg = TerrainTileConfig::default();
        let tile = TerrainTile::generate_procedural(CellCoord::new(-2, 3), &cfg);
        let (vertices, triangles) = tile.to_triangle_mesh();

        let expected_verts = (cfg.subdivisions as usize + 1) * (cfg.subdivisions as usize + 1);
        assert_eq!(vertices.len(), expected_verts);
        assert_eq!(triangles.len(), tile.triangle_count());
        assert!(tile.memory_bytes() > 0);

        for tri in &triangles {
            for &idx in tri {
                assert!((idx as usize) < vertices.len());
            }
            let a = vertices[tri[0] as usize];
            let b = vertices[tri[1] as usize];
            let c = vertices[tri[2] as usize];
            let normal = (b - a).cross(c - a);
            assert!(
                normal.y > 0.0,
                "expected upward-facing CCW triangle normal, got {normal:?}"
            );
        }

        let center = tile.coord.world_center(cfg.cell_size);
        let h = tile.height_at(center.x, center.z).expect("inside tile");
        assert!(h.is_finite());
        let n = tile.normal_at(center.x, center.z).expect("inside tile");
        assert!(n.y > 0.0);
        assert!((n.length() - 1.0).abs() < 1e-4);

        // Points outside tile bounds return None.
        assert!(tile
            .height_at(center.x + cfg.cell_size * 2.0, center.z)
            .is_none());
        assert!(tile
            .normal_at(center.x + cfg.cell_size * 2.0, center.z)
            .is_none());
    }

    #[test]
    fn hysteresis_prevents_boundary_thrashing_when_oscillating_near_cell_edge() {
        let config = StreamConfig {
            cell_size: 32.0,
            active_ring_distance: 32.0,
            prefetch_ring_distance: 48.0,
            unload_hysteresis_distance: 72.0,
            hlod_switch_distance: 56.0,
            budget: StreamBudget {
                max_active_cells: 64,
                max_triangles: 1_000_000,
                max_memory_bytes: 512 * 1024 * 1024,
                max_loads_per_frame: 8,
                max_unloads_per_frame: 8,
            },
            ..StreamConfig::default()
        };
        let gen = ProceduralWorldGenerator::default();
        let mut streamer = WorldStreamer::new(config).expect("valid config");

        // Settle at cell (0, 0) center so (0, 0) and neighbors are active.
        streamer.update_until_settled(Vec3::new(16.0, 0.0, 16.0), &gen, 32);
        assert_eq!(streamer.cell_state(CellCoord::new(0, 0)), CellState::Active);

        // Oscillate back and forth across the active_ring_distance boundary (x = 63..66 =>
        // distance to (0,0) oscillates between 31 and 34, strictly below unload_hysteresis_distance=72).
        for step in 0..20 {
            let x = if step % 2 == 0 { 63.0 } else { 66.0 };
            let diff = streamer.update(Vec3::new(x, 0.0, 16.0), Vec3::ZERO, &gen);
            assert!(
                !diff.unloaded_cells.contains(&CellCoord::new(0, 0)),
                "cell (0,0) thrashed out at step {step}"
            );
            assert!(
                !diff.loaded_cells.contains(&CellCoord::new(0, 0)),
                "cell (0,0) reloaded unexpectedly at step {step}"
            );
            assert_eq!(streamer.cell_state(CellCoord::new(0, 0)), CellState::Active);
        }

        // Moving well beyond unload_hysteresis_distance (x = 120 => dist = 88 > 72) evicts (0, 0).
        streamer.update_until_settled(Vec3::new(120.0, 0.0, 16.0), &gen, 16);
        assert_eq!(
            streamer.cell_state(CellCoord::new(0, 0)),
            CellState::Unloaded
        );
    }

    #[test]
    fn per_frame_load_and_unload_caps_amortize_work_without_hitches() {
        let config = StreamConfig {
            cell_size: 32.0,
            active_ring_distance: 48.0,
            prefetch_ring_distance: 64.0,
            unload_hysteresis_distance: 80.0,
            budget: StreamBudget {
                max_active_cells: 64,
                max_triangles: 1_000_000,
                max_memory_bytes: 512 * 1024 * 1024,
                max_loads_per_frame: 2,
                max_unloads_per_frame: 2,
            },
            ..StreamConfig::default()
        };
        let gen = ProceduralWorldGenerator::default();
        let mut streamer = WorldStreamer::new(config).expect("valid config");

        let origin = Vec3::new(16.0, 0.0, 16.0);
        let load_diffs = streamer.update_until_settled(origin, &gen, 32);
        assert!(
            load_diffs.len() > 2,
            "expected multi-frame amortized loading"
        );
        for d in &load_diffs {
            assert!(d.loaded_cells.len() <= 2);
            assert!(d.unloaded_cells.len() <= 2);
        }
        let initial_active = streamer.active_cells().count();
        assert!(initial_active >= 9);

        // Teleport far away so every previously active cell exceeds unload_hysteresis_distance.
        let far = Vec3::new(1000.0, 0.0, 1000.0);
        let first_far_diff = streamer.update(far, Vec3::ZERO, &gen);
        assert_eq!(first_far_diff.unloaded_cells.len(), 2);
        assert_eq!(first_far_diff.loaded_cells.len(), 2);

        // Remaining old cells must be marked Evicting while awaiting their amortized unload turn.
        let evicting_count = streamer
            .active_cells()
            .filter(|(c, _)| streamer.cell_state(**c) == CellState::Evicting)
            .count();
        assert!(evicting_count >= 1);

        let settle_far = streamer.update_until_settled(far, &gen, 32);
        for d in &settle_far {
            assert!(d.loaded_cells.len() <= 2);
            assert!(d.unloaded_cells.len() <= 2);
        }
        assert_eq!(
            streamer.cell_state(CellCoord::new(0, 0)),
            CellState::Unloaded
        );
    }

    struct FixedCostGenerator {
        tris_per_cell: usize,
        mem_per_cell: usize,
    }

    impl WorldCellGenerator for FixedCostGenerator {
        fn generate_cell(&self, coord: CellCoord, _config: &StreamConfig) -> WorldCellContent {
            WorldCellContent {
                coord,
                terrain: None,
                props: Vec::new(),
                hlod_proxy: None,
                estimated_triangles: self.tris_per_cell,
                estimated_memory_bytes: self.mem_per_cell,
            }
        }
    }

    #[test]
    fn triangle_and_memory_budgets_strictly_bounded_and_evict_farthest_cells() {
        // Each cell costs 1_000 triangles and 10_000 bytes; allow at most 4 cells via triangles
        // and 3 cells via memory => strict cap is 3 resident cells.
        let gen = FixedCostGenerator {
            tris_per_cell: 1_000,
            mem_per_cell: 10_000,
        };
        let config = StreamConfig {
            cell_size: 32.0,
            active_ring_distance: 64.0,
            prefetch_ring_distance: 80.0,
            unload_hysteresis_distance: 120.0,
            budget: StreamBudget {
                max_active_cells: 10,
                max_triangles: 4_000,
                max_memory_bytes: 35_000,
                max_loads_per_frame: 3,
                max_unloads_per_frame: 3,
            },
            ..StreamConfig::default()
        };
        let mut streamer = WorldStreamer::new(config.clone()).expect("valid config");

        for step in 0..12 {
            let focus = Vec3::new(16.0 + step as f32 * 24.0, 0.0, 16.0);
            let diff = streamer.update(focus, Vec3::ZERO, &gen);
            assert!(diff.active_cell_count <= config.budget.max_active_cells);
            assert!(diff.active_triangles <= config.budget.max_triangles);
            assert!(diff.active_memory_bytes <= config.budget.max_memory_bytes);
            assert!(diff.active_cell_count <= 3);
        }

        // After walking east to x = 280 (cell (8, 0)), the closest cell (8, 0) must be active
        // while far behind cell (0, 0) was evicted under budget pressure.
        let final_focus = Vec3::new(16.0 + 11.0 * 24.0, 0.0, 16.0);
        streamer.update_until_settled(final_focus, &gen, 8);
        assert!(streamer.active_triangles() <= config.budget.max_triangles);
        assert!(streamer.active_memory_bytes() <= config.budget.max_memory_bytes);
        assert_eq!(
            streamer.cell_state(CellCoord::from_world_pos(final_focus, config.cell_size)),
            CellState::Active
        );
        assert_eq!(
            streamer.cell_state(CellCoord::new(0, 0)),
            CellState::Unloaded
        );
    }

    #[test]
    fn velocity_lookahead_prefetches_cells_ahead_of_travel_direction() {
        let config = StreamConfig {
            cell_size: 32.0,
            active_ring_distance: 32.0,
            prefetch_ring_distance: 64.0,
            unload_hysteresis_distance: 96.0,
            velocity_lookahead_seconds: 1.5,
            budget: StreamBudget {
                max_active_cells: 64,
                max_triangles: 1_000_000,
                max_memory_bytes: 512 * 1024 * 1024,
                max_loads_per_frame: 4,
                max_unloads_per_frame: 4,
            },
            ..StreamConfig::default()
        };
        let gen = ProceduralWorldGenerator::default();
        let mut streamer = WorldStreamer::new(config).expect("valid config");

        // Move rapidly along +X: focus at (16, 0, 16), velocity = (48, 0, 0) =>
        // lookahead point is at (88, 0, 16), inside cell (2, 0), reaching cells up to x=4!
        let focus = Vec3::new(16.0, 0.0, 16.0);
        let velocity = Vec3::new(48.0, 0.0, 0.0);
        let mut prefetched_all = BTreeSet::new();
        for _ in 0..8 {
            let diff = streamer.update(focus, velocity, &gen);
            for coord in diff.prefetched_cells {
                prefetched_all.insert(coord);
            }
        }

        // Cell (4, 0) is 112m ahead of focus (beyond prefetch_ring_distance=64 from focus),
        // so it can only be prefetched via velocity lookahead.
        assert!(
            prefetched_all.contains(&CellCoord::new(4, 0)),
            "expected ahead cell (4, 0) to be prefetched; prefetched={prefetched_all:?}"
        );
        // Cell (-3, 0) is far behind travel direction and must NOT be prefetched.
        assert!(
            !prefetched_all.contains(&CellCoord::new(-3, 0)),
            "cell (-3, 0) behind velocity vector should not be prefetched"
        );
    }

    #[test]
    fn prop_lod_transitions_and_hlod_activation_track_camera_distance() {
        let config = StreamConfig {
            cell_size: 32.0,
            active_ring_distance: 40.0,
            prefetch_ring_distance: 64.0,
            unload_hysteresis_distance: 100.0,
            hlod_switch_distance: 56.0,
            lod_distances: vec![15.0, 35.0, 60.0],
            budget: StreamBudget {
                max_active_cells: 64,
                max_triangles: 1_000_000,
                max_memory_bytes: 512 * 1024 * 1024,
                max_loads_per_frame: 8,
                max_unloads_per_frame: 8,
            },
            ..StreamConfig::default()
        };
        let gen = ProceduralWorldGenerator::default();
        let mut streamer = WorldStreamer::new(config).expect("valid config");

        // Load cell (0, 0) while standing at its center.
        streamer.update_until_settled(Vec3::new(16.0, 0.0, 16.0), &gen, 16);
        let cell00 = CellCoord::new(0, 0);
        assert_eq!(streamer.cell_state(cell00), CellState::Active);
        assert!(!streamer.is_hlod_active(cell00));

        let tracked_prop = streamer
            .cell_content(cell00)
            .expect("cell (0,0) loaded")
            .props
            .first()
            .expect("at least one prop")
            .clone();

        // Stand right on top of the prop -> LOD 0.
        streamer.update(tracked_prop.position, Vec3::ZERO, &gen);
        assert_eq!(streamer.prop_lod(tracked_prop.id), Some(0));

        // Walk 45m east of the prop -> LOD transitions to coarser LOD 2 while cell (0,0) stays resident.
        let mid_pos = tracked_prop.position + Vec3::new(45.0, 0.0, 0.0);
        let mid_diff = streamer.update(mid_pos, Vec3::ZERO, &gen);
        assert_eq!(streamer.prop_lod(tracked_prop.id), Some(2));
        assert!(
            mid_diff
                .lod_transitions
                .iter()
                .any(|t| t.prop_id == tracked_prop.id && t.prev_lod == Some(0) && t.new_lod == 2),
            "expected LOD 0 -> 2 transition for tracked prop"
        );

        // Move to x = 96 (distance to cell (0,0) is 64m: >= hlod_switch_distance=56 and <= hysteresis=100).
        let hlod_diff = streamer.update(Vec3::new(96.0, 0.0, 16.0), Vec3::ZERO, &gen);
        assert!(
            hlod_diff.hlod_activated.contains(&cell00),
            "expected cell (0,0) HLOD to activate at distance 64m"
        );
        assert!(streamer.is_hlod_active(cell00));

        // Return close to cell (0,0) -> HLOD deactivates and prop LOD returns to 0.
        let back_diff = streamer.update(tracked_prop.position, Vec3::ZERO, &gen);
        assert!(back_diff.hlod_deactivated.contains(&cell00));
        assert!(!streamer.is_hlod_active(cell00));
        assert_eq!(streamer.prop_lod(tracked_prop.id), Some(0));
    }

    #[test]
    fn world_streamer_is_deterministic_across_identical_trajectories() {
        let config = StreamConfig::default();
        let gen = ProceduralWorldGenerator::default();

        let trajectory: Vec<(Vec3, Vec3)> = (0..30)
            .map(|i| {
                let t = i as f32 * 0.5;
                let pos = Vec3::new(t * 14.0 - 40.0, 0.0, (t * 0.7).sin() * 35.0);
                let vel = Vec3::new(14.0, 0.0, (t * 0.7).cos() * 24.5);
                (pos, vel)
            })
            .collect();

        let mut a = WorldStreamer::new(config.clone()).expect("valid config");
        let mut b = WorldStreamer::new(config).expect("valid config");

        for (step, &(pos, vel)) in trajectory.iter().enumerate() {
            let da = a.update(pos, vel, &gen);
            let db = b.update(pos, vel, &gen);
            assert_eq!(da, db, "stream diff diverged at step {step}");
        }

        let cells_a: Vec<_> = a.active_cells().map(|(c, _)| *c).collect();
        let cells_b: Vec<_> = b.active_cells().map(|(c, _)| *c).collect();
        assert_eq!(cells_a, cells_b);
        assert_eq!(a.active_triangles(), b.active_triangles());
        assert_eq!(a.active_memory_bytes(), b.active_memory_bytes());
        assert_eq!(a.config(), b.config());

        a.clear();
        assert_eq!(a.active_cells().count(), 0);
        assert_eq!(a.active_triangles(), 0);
        assert_eq!(a.active_memory_bytes(), 0);
    }

    #[test]
    fn prefetch_promotion_reuses_cached_cell_without_regenerating() {
        struct CountingGenerator {
            inner: ProceduralWorldGenerator,
            calls: AtomicUsize,
        }

        impl WorldCellGenerator for CountingGenerator {
            fn generate_cell(&self, coord: CellCoord, config: &StreamConfig) -> WorldCellContent {
                self.calls.fetch_add(1, Ordering::Relaxed);
                self.inner.generate_cell(coord, config)
            }
        }

        let config = StreamConfig {
            cell_size: 32.0,
            active_ring_distance: 24.0,
            prefetch_ring_distance: 48.0,
            unload_hysteresis_distance: 80.0,
            budget: StreamBudget {
                max_active_cells: 64,
                max_triangles: 1_000_000,
                max_memory_bytes: 512 * 1024 * 1024,
                max_loads_per_frame: 8,
                max_unloads_per_frame: 8,
            },
            ..StreamConfig::default()
        };
        let gen = CountingGenerator {
            inner: ProceduralWorldGenerator::default(),
            calls: AtomicUsize::new(0),
        };
        let mut streamer = WorldStreamer::new(config).expect("valid config");

        // Settle at (16, 0, 16): cell (2, 0) has min_x=64 (dist=48), so it enters Prefetching.
        streamer.update_until_settled(Vec3::new(16.0, 0.0, 16.0), &gen, 16);
        let target = CellCoord::new(2, 0);
        assert_eq!(streamer.cell_state(target), CellState::Prefetching);

        let calls_before = gen.calls.load(Ordering::Relaxed);
        // Step east into (48, 0, 16): (2, 0) is now 16m away (<= active_ring_distance=24) and promotes.
        let diff = streamer.update(Vec3::new(48.0, 0.0, 16.0), Vec3::ZERO, &gen);
        assert!(diff.loaded_cells.contains(&target));
        assert_eq!(streamer.cell_state(target), CellState::Active);

        // Verify terrain height & normal sampling on the newly promoted tile works cleanly.
        let center = target.world_center(32.0);
        assert!(streamer.sample_terrain_height(center.x, center.z).is_some());
        assert!(streamer.sample_terrain_normal(center.x, center.z).is_some());

        // Count how many new cells (beyond already-prefetched ones) needed generation;
        // specifically, promoting `target` itself should not have triggered a duplicate generation.
        let calls_after = gen.calls.load(Ordering::Relaxed);
        let new_prefetches = diff.prefetched_cells.len();
        let non_prefetched_loads = diff.loaded_cells.len().saturating_sub(1);
        assert!(
            calls_after - calls_before <= new_prefetches + non_prefetched_loads,
            "promoted prefetched cell should not be re-generated"
        );
    }

    #[test]
    fn stream_config_validation_and_serde_roundtrip() {
        let cfg = StreamConfig::default();
        assert!(cfg.validate().is_ok());

        let json = serde_json::to_string(&cfg).expect("serialize StreamConfig");
        let back: StreamConfig = serde_json::from_str(&json).expect("deserialize StreamConfig");
        assert_eq!(cfg, back);

        // Hysteresis <= prefetch must be rejected.
        let bad_hyst = StreamConfig {
            unload_hysteresis_distance: cfg.prefetch_ring_distance,
            ..cfg.clone()
        };
        assert!(bad_hyst.validate().is_err());

        // Non-ascending LOD distances must be rejected.
        let bad_lod = StreamConfig {
            lod_distances: vec![20.0, 20.0, 50.0],
            ..cfg.clone()
        };
        assert!(bad_lod.validate().is_err());

        // Zero budget must be rejected.
        let bad_budget = StreamConfig {
            budget: StreamBudget {
                max_loads_per_frame: 0,
                ..StreamBudget::default()
            },
            ..cfg
        };
        assert!(bad_budget.validate().is_err());
    }
}
