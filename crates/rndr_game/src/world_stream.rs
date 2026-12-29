//! Live world-streaming bridge synchronizing [`rndr_motion::WorldStreamer`]
//! cells into [`rndr_motion::Scene3d`], [`crate::physics::PhysicsEngine`], and
//! [`rndr_motion::NavMesh`].

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::{Arc, Weak};

use rndr_core::Color;
use rndr_motion::glam::{Quat, Vec3};
use rndr_motion::{
    CellCoord, Cube, HlodProxy, Look, Model, NavObstacle, OrbitCamera, Project, Scene3d, Shape,
    Skin, StreamConfig, StreamDiff, StreamedProp, TerrainTile, WorldCellGenerator, WorldStreamer,
};

use crate::physics::{BodyDesc, BodyId, CollisionGroup, PhysicsEngine};

/// Minimum positive collider half-extent along any axis to prevent degenerate shapes.
const MIN_PROP_HALF_EXTENT: f32 = 1e-3;
/// Vertical thickness of optional debug terrain visual marker blocks.
const TERRAIN_MARKER_THICKNESS: f32 = 0.25;
/// Fallback neutral-green linear RGB tint for terrain visual marker blocks lacking an HLOD tint.
const DEFAULT_TERRAIN_MARKER_RGB: [f32; 3] = [0.30, 0.45, 0.26];
/// Default resident decoded model memory budget (`64 MiB`).
pub const DEFAULT_MAX_RESIDENT_ASSET_BYTES: usize = 64 * 1024 * 1024;
/// Resident per-vertex stride in `rndr_motion::skin` (`SkinIn`: 96 bytes).
const MODEL_VERTEX_STRIDE_BYTES: usize = 96;
/// Resident per-morph-target delta stride (`position: Vec3` + `normal: Vec3` = 24 bytes).
const MODEL_MORPH_DELTA_BYTES: usize = 24;
/// Estimated resident metadata footprint per skeleton bone in bytes.
const MODEL_BONE_STRIDE_BYTES: usize = 128;

/// Configuration governing which subsystems [`StreamingWorldBridge`] synchronizes
/// as [`WorldStreamer`] activates, updates, and evicts world cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamingBridgeConfig {
    /// Mount and unmount static terrain triangle-mesh chunk colliders in
    /// [`PhysicsEngine`] as cells load and unload.
    pub sync_terrain_colliders: bool,
    /// Spawn and remove static box colliders in [`PhysicsEngine`] for active props
    /// with [`StreamedProp::has_collider`] enabled.
    pub sync_prop_colliders: bool,
    /// Maintain bridge-owned visual [`Cube`] instances for unregistered active props and
    /// distant [`HlodProxy`] volumes inside [`Scene3d::cubes`] without altering caller-owned cubes.
    pub sync_scene_cubes: bool,
    /// Maintain bridge-owned multi-LOD textured [`Skin`] instances inside [`Scene3d::skins`]
    /// for active props whose asset has registered per-LOD `.glb` payloads.
    pub sync_scene_skins: bool,
    /// Maximum resident memory budget in bytes for decoded [`Model`] geometry and embedded
    /// PBR textures held by [`StreamingWorldBridge`].
    pub max_resident_asset_bytes: usize,
    /// Track deterministic axis-aligned [`NavObstacle`] volumes for active collidable
    /// props so [`rndr_motion::NavMesh`] instances can be rebuilt cleanly.
    pub sync_nav_obstacles: bool,
    /// Emit one lightweight visual marker [`Cube`] at each resident terrain tile center
    /// when syncing into [`Scene3d`] (useful for debug views or minimal scenes).
    pub terrain_visual_blocks: bool,
}

impl Default for StreamingBridgeConfig {
    fn default() -> Self {
        Self {
            sync_terrain_colliders: true,
            sync_prop_colliders: true,
            sync_scene_cubes: true,
            sync_scene_skins: true,
            max_resident_asset_bytes: DEFAULT_MAX_RESIDENT_ASSET_BYTES,
            sync_nav_obstacles: true,
            terrain_visual_blocks: false,
        }
    }
}

/// Residency telemetry for a single decoded `(asset_id, lod)` [`Model`] currently cached
/// inside [`StreamingWorldBridge`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResidentAssetLodStats {
    /// Registered asset identifier.
    pub asset_id: String,
    /// Zero-based LOD index (`0` = finest detail).
    pub lod: usize,
    /// Measured resident memory footprint (geometry + decoded PBR textures) in bytes.
    pub memory_bytes: usize,
    /// Triangle count of this decoded LOD mesh.
    pub triangle_count: usize,
    /// Number of embedded PBR textures decoded for this LOD model.
    pub texture_count: usize,
    /// Number of active streamed [`Skin`] instances referencing this `(asset_id, lod)`.
    pub instance_count: usize,
}

/// Telemetry returned by [`StreamingWorldBridge::update`] and
/// [`StreamingWorldBridge::prime_around`] describing cell streaming deltas and
/// synchronized subsystem totals.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamingSyncReport {
    /// Underlying cell residency, prefetch, HLOD, and per-prop LOD diff from [`WorldStreamer`].
    pub diff: StreamDiff,
    /// Number of terrain chunk colliders mounted into [`PhysicsEngine`] during this sync.
    pub terrain_chunks_mounted: usize,
    /// Number of terrain chunk colliders unmounted from [`PhysicsEngine`] during this sync.
    pub terrain_chunks_unmounted: usize,
    /// Number of static prop rigid bodies spawned into [`PhysicsEngine`] during this sync.
    pub prop_bodies_spawned: usize,
    /// Number of static prop rigid bodies removed from [`PhysicsEngine`] during this sync.
    pub prop_bodies_removed: usize,
    /// Number of bridge-owned visual [`Cube`] proxies currently synchronized into [`Scene3d`].
    pub active_scene_proxies: usize,
    /// Total number of active [`NavObstacle`] descriptors tracked across all resident cells.
    pub active_nav_obstacles: usize,
    /// Number of bridge-owned real textured [`Skin`] instances currently synchronized into [`Scene3d`].
    pub active_streamed_skins: usize,
    /// Total measured resident memory footprint in bytes of all currently cached decoded [`Model`]s.
    pub resident_asset_bytes: usize,
    /// Number of `(asset_id, lod)` models lazily decoded during this sync.
    pub assets_loaded: u64,
    /// Number of `(asset_id, lod)` models evicted during this sync.
    pub assets_evicted: u64,
}

/// Compact deterministic fingerprint of a bridge-emitted [`Cube`] used to locate and
/// replace only bridge-owned cubes inside [`Scene3d::cubes`].
#[derive(Clone, Debug, PartialEq)]
struct CubeSignature {
    shape: Shape,
    position_bits: [u32; 3],
    rotation_bits: [u32; 4],
    scale_bits: [u32; 3],
    color_bits: [u32; 4],
}

impl CubeSignature {
    fn from_cube(cube: &Cube) -> Self {
        Self {
            shape: cube.shape.clone(),
            position_bits: [
                cube.position.x.to_bits(),
                cube.position.y.to_bits(),
                cube.position.z.to_bits(),
            ],
            rotation_bits: [
                cube.rotation.x.to_bits(),
                cube.rotation.y.to_bits(),
                cube.rotation.z.to_bits(),
                cube.rotation.w.to_bits(),
            ],
            scale_bits: [
                cube.scale.x.to_bits(),
                cube.scale.y.to_bits(),
                cube.scale.z.to_bits(),
            ],
            color_bits: [
                cube.color.r.to_bits(),
                cube.color.g.to_bits(),
                cube.color.b.to_bits(),
                cube.color.a.to_bits(),
            ],
        }
    }

    fn matches(&self, cube: &Cube) -> bool {
        self.shape == cube.shape
            && self.position_bits
                == [
                    cube.position.x.to_bits(),
                    cube.position.y.to_bits(),
                    cube.position.z.to_bits(),
                ]
            && self.rotation_bits
                == [
                    cube.rotation.x.to_bits(),
                    cube.rotation.y.to_bits(),
                    cube.rotation.z.to_bits(),
                    cube.rotation.w.to_bits(),
                ]
            && self.scale_bits
                == [
                    cube.scale.x.to_bits(),
                    cube.scale.y.to_bits(),
                    cube.scale.z.to_bits(),
                ]
            && self.color_bits
                == [
                    cube.color.r.to_bits(),
                    cube.color.g.to_bits(),
                    cube.color.b.to_bits(),
                    cube.color.a.to_bits(),
                ]
    }
}

/// Non-owning fingerprint of a bridge-emitted [`Skin`] used to strip only bridge-owned skins
/// without retaining strong [`Arc<Model>`] references across evictions.
#[derive(Clone, Debug)]
struct SkinSignature {
    model_weak: Weak<Model>,
    bone_count: usize,
}

impl SkinSignature {
    fn from_skin(skin: &Skin) -> Self {
        Self {
            model_weak: Arc::downgrade(&skin.model),
            bone_count: skin.bones.len(),
        }
    }

    fn matches(&self, skin: &Skin) -> bool {
        self.model_weak.as_ptr() == Arc::as_ptr(&skin.model) && self.bone_count == skin.bones.len()
    }
}

/// Resident decoded [`Model`] cached by `(asset_id, lod)` with exact geometry & texture footprint.
#[derive(Debug)]
struct ResidentModelEntry {
    model: Arc<Model>,
    rest_cubes: Vec<Cube>,
    memory_bytes: usize,
    triangle_count: usize,
    texture_count: usize,
    instance_count: usize,
    last_used_tick: u64,
}

/// Decoded geometry and embedded PBR texture telemetry parsed from a glTF 2.0 / `.glb` payload.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ModelGlbMetrics {
    vertex_count: usize,
    triangle_count: usize,
    texture_count: usize,
    decoded_texture_bytes: usize,
    geometry_bytes: usize,
    total_memory_bytes: usize,
}

/// Computes the measured resident memory footprint in bytes of a decoded [`Model`],
/// accounting for all vertex buffers (positions, normals, UVs, colors, skin joints/weights,
/// tangents), triangle indices, morph target deltas, skeleton bone transforms, the retained
/// `.glb` buffer, and decoded RGBA8 pixel buffers across all embedded PBR textures (albedo,
/// normal, metallic-roughness, occlusion, and emissive maps).
pub fn estimate_model_memory_bytes(model: &Model) -> usize {
    inspect_glb_metrics(model.file(), Some(model.bone_names().len())).total_memory_bytes
}

/// Deterministic live bridge connecting [`WorldStreamer`] cell residency, terrain tiles,
/// props, multi-LOD textured [`Model`]/[`Skin`] assets, and distant HLOD proxies into
/// [`PhysicsEngine`], [`Scene3d`], and [`NavObstacle`] collections.
///
/// The bridge strictly owns only the physics chunks, prop bodies, scene cubes, and scene skins
/// that it mounts, leaving caller-owned rigid bodies, terrain chunks, [`Scene3d::cubes`], and
/// [`Scene3d::skins`] untouched across updates and [`Self::clear`].
#[derive(Debug)]
pub struct StreamingWorldBridge {
    streamer: WorldStreamer,
    config: StreamingBridgeConfig,
    cell_prop_bodies: BTreeMap<CellCoord, Vec<(u64, BodyId)>>,
    prop_body_lookup: BTreeMap<u64, BodyId>,
    mounted_terrain_chunks: BTreeSet<CellCoord>,
    cell_nav_obstacles: BTreeMap<CellCoord, Vec<NavObstacle>>,
    active_hlod_cells: BTreeSet<CellCoord>,
    streamed_cube_range: Option<Range<usize>>,
    last_scene_signatures: Vec<CubeSignature>,
    active_scene_proxies: usize,
    asset_catalog: BTreeMap<String, Vec<Vec<u8>>>,
    resident_models: BTreeMap<(String, usize), ResidentModelEntry>,
    streamed_skin_range: Option<Range<usize>>,
    last_skin_signatures: Vec<SkinSignature>,
    active_streamed_skins: usize,
    total_assets_loaded: u64,
    total_assets_evicted: u64,
    sync_tick: u64,
    last_focus_pos: Vec3,
}

impl StreamingWorldBridge {
    /// Creates a new [`StreamingWorldBridge`] after validating `stream_config`.
    pub fn new(
        stream_config: StreamConfig,
        bridge_config: StreamingBridgeConfig,
    ) -> Result<Self, String> {
        let streamer = WorldStreamer::new(stream_config)?;
        Ok(Self {
            streamer,
            config: bridge_config,
            cell_prop_bodies: BTreeMap::new(),
            prop_body_lookup: BTreeMap::new(),
            mounted_terrain_chunks: BTreeSet::new(),
            cell_nav_obstacles: BTreeMap::new(),
            active_hlod_cells: BTreeSet::new(),
            streamed_cube_range: None,
            last_scene_signatures: Vec::new(),
            active_scene_proxies: 0,
            asset_catalog: BTreeMap::new(),
            resident_models: BTreeMap::new(),
            streamed_skin_range: None,
            last_skin_signatures: Vec::new(),
            active_streamed_skins: 0,
            total_assets_loaded: 0,
            total_assets_evicted: 0,
            sync_tick: 0,
            last_focus_pos: Vec3::ZERO,
        })
    }

    /// Returns a read-only reference to the underlying [`WorldStreamer`].
    pub fn streamer(&self) -> &WorldStreamer {
        &self.streamer
    }

    /// Returns the immutable bridge synchronization configuration.
    pub fn config(&self) -> &StreamingBridgeConfig {
        &self.config
    }

    /// Registers raw per-LOD binary glTF 2.0 (`.glb`) payloads for `asset_id` ordered from
    /// finest (`LOD0`) to coarsest without decoding them up front.
    ///
    /// Payloads are lazily decoded on demand when matching props stream into view and evicted
    /// automatically when unused or when [`StreamingBridgeConfig::max_resident_asset_bytes`]
    /// requires memory reclamation.
    pub fn register_asset_lod_glbs(&mut self, asset_id: impl Into<String>, lod_glbs: Vec<Vec<u8>>) {
        let id = asset_id.into();
        self.evict_asset_entries(&id);
        if lod_glbs.is_empty() {
            self.asset_catalog.remove(&id);
        } else {
            self.asset_catalog.insert(id, lod_glbs);
        }
    }

    /// Removes `asset_id` from the streaming catalog and immediately evicts any resident
    /// decoded LOD models for that asset.
    pub fn unregister_asset(&mut self, asset_id: &str) {
        self.asset_catalog.remove(asset_id);
        self.evict_asset_entries(asset_id);
    }

    /// Returns the exact sum in bytes of all currently resident decoded [`Model`] instances
    /// (geometry + decoded PBR textures) held by this bridge.
    pub fn resident_asset_bytes(&self) -> usize {
        self.resident_models
            .values()
            .map(|entry| entry.memory_bytes)
            .sum()
    }

    /// Returns a deterministic sorted snapshot of all currently resident `(asset_id, lod)`
    /// decoded models with their measured memory, triangle, texture, and active instance counts.
    pub fn resident_asset_lods(&self) -> Vec<ResidentAssetLodStats> {
        self.resident_models
            .iter()
            .map(|((asset_id, lod), entry)| ResidentAssetLodStats {
                asset_id: asset_id.clone(),
                lod: *lod,
                memory_bytes: entry.memory_bytes,
                triangle_count: entry.triangle_count,
                texture_count: entry.texture_count,
                instance_count: entry.instance_count,
            })
            .collect()
    }

    /// Returns the total triangle count across all currently active streamed [`Skin`] instances.
    pub fn resident_model_triangles(&self) -> usize {
        self.resident_models
            .values()
            .map(|entry| entry.triangle_count.saturating_mul(entry.instance_count))
            .sum()
    }

    /// Returns the cumulative number of `(asset_id, lod)` models lazily decoded since creation
    /// or the last [`Self::clear`].
    pub fn total_assets_loaded(&self) -> u64 {
        self.total_assets_loaded
    }

    /// Returns the cumulative number of `(asset_id, lod)` models evicted since creation
    /// or the last [`Self::clear`].
    pub fn total_assets_evicted(&self) -> u64 {
        self.total_assets_evicted
    }

    /// Returns the number of bridge-owned streamed [`Skin`] instances currently synchronized
    /// into [`Scene3d::skins`].
    pub fn active_streamed_skin_count(&self) -> usize {
        self.active_streamed_skins
    }

    /// Advances world streaming by one frame for a focus entity at `focus_pos` moving at
    /// `focus_velocity`, synchronizing terrain chunks, static prop colliders, navigation
    /// obstacles, and (when `scene` is `Some`) visual [`Scene3d::cubes`] and streamed
    /// [`Scene3d::skins`].
    pub fn update(
        &mut self,
        focus_pos: Vec3,
        focus_velocity: Vec3,
        generator: &dyn WorldCellGenerator,
        physics: &mut PhysicsEngine,
        scene: Option<&mut Scene3d>,
    ) -> StreamingSyncReport {
        self.last_focus_pos = sanitize_vec3(focus_pos);
        let diff = self.streamer.update(focus_pos, focus_velocity, generator);
        let mut terrain_chunks_mounted = 0usize;
        let mut terrain_chunks_unmounted = 0usize;
        let mut prop_bodies_spawned = 0usize;
        let mut prop_bodies_removed = 0usize;

        // 1. Unmount evicted cells first so physics and nav state never leak or collide with reloads.
        for &coord in &diff.unloaded_cells {
            if self.mounted_terrain_chunks.remove(&coord)
                && physics.remove_terrain_chunk((coord.x, coord.z))
            {
                terrain_chunks_unmounted += 1;
            }
            if let Some(bodies) = self.cell_prop_bodies.remove(&coord) {
                for (prop_id, body_id) in bodies {
                    self.prop_body_lookup.remove(&prop_id);
                    if physics.remove_body(body_id) {
                        prop_bodies_removed += 1;
                    }
                }
            }
            self.cell_nav_obstacles.remove(&coord);
        }

        // 2. Mount newly active cells into physics and navigation obstacle caches.
        for &coord in &diff.loaded_cells {
            let Some(content) = self.streamer.cell_content(coord) else {
                continue;
            };

            if self.config.sync_terrain_colliders {
                if let Some(tile) = &content.terrain {
                    let (vertices, indices) = tile.to_triangle_mesh();
                    if !vertices.is_empty()
                        && !indices.is_empty()
                        && physics.add_terrain_chunk((coord.x, coord.z), vertices, indices)
                    {
                        self.mounted_terrain_chunks.insert(coord);
                        terrain_chunks_mounted += 1;
                    }
                }
            }

            if self.config.sync_prop_colliders {
                // Defensive cleanup in case a custom workflow ever re-inserted a cell.
                if let Some(stale) = self.cell_prop_bodies.remove(&coord) {
                    for (prop_id, body_id) in stale {
                        self.prop_body_lookup.remove(&prop_id);
                        if physics.remove_body(body_id) {
                            prop_bodies_removed += 1;
                        }
                    }
                }

                let mut spawned = Vec::new();
                for prop in &content.props {
                    if !prop.has_collider {
                        continue;
                    }
                    let desc = build_prop_body_desc(prop);
                    let body_id = physics.add_body(desc);
                    spawned.push((prop.id, body_id));
                    self.prop_body_lookup.insert(prop.id, body_id);
                    prop_bodies_spawned += 1;
                }
                if !spawned.is_empty() {
                    self.cell_prop_bodies.insert(coord, spawned);
                }
            }

            if self.config.sync_nav_obstacles {
                let obstacles: Vec<NavObstacle> = content
                    .props
                    .iter()
                    .filter(|prop| prop.has_collider)
                    .map(prop_nav_obstacle)
                    .collect();
                if !obstacles.is_empty() {
                    self.cell_nav_obstacles.insert(coord, obstacles);
                } else {
                    self.cell_nav_obstacles.remove(&coord);
                }
            }
        }

        // 3. Track active distant HLOD cells deterministically from the streamer diff.
        for &coord in &diff.hlod_deactivated {
            self.active_hlod_cells.remove(&coord);
        }
        for &coord in &diff.hlod_activated {
            self.active_hlod_cells.insert(coord);
        }

        // 4. Synchronize bridge-owned visual cubes and streamed multi-LOD skins into `Scene3d`.
        let loaded_before = self.total_assets_loaded;
        let evicted_before = self.total_assets_evicted;
        if self.config.sync_scene_cubes || self.config.sync_scene_skins {
            if let Some(scene) = scene {
                self.sync_into_scene(scene);
            }
        }

        StreamingSyncReport {
            diff,
            terrain_chunks_mounted,
            terrain_chunks_unmounted,
            prop_bodies_spawned,
            prop_bodies_removed,
            active_scene_proxies: self.active_scene_proxies,
            active_nav_obstacles: self.nav_obstacle_count(),
            active_streamed_skins: self.active_streamed_skins,
            resident_asset_bytes: self.resident_asset_bytes(),
            assets_loaded: self.total_assets_loaded.saturating_sub(loaded_before),
            assets_evicted: self.total_assets_evicted.saturating_sub(evicted_before),
        }
    }

    /// Repeatedly streams stationary cells around `focus_pos` until streaming settles or
    /// `max_steps` iterations elapse, synchronizing physics chunks/colliders on each tick
    /// and updating `scene` once at the settled state.
    pub fn prime_around(
        &mut self,
        focus_pos: Vec3,
        generator: &dyn WorldCellGenerator,
        physics: &mut PhysicsEngine,
        scene: Option<&mut Scene3d>,
        max_steps: usize,
    ) -> StreamingSyncReport {
        self.last_focus_pos = sanitize_vec3(focus_pos);
        let mut aggregate = StreamingSyncReport::default();
        aggregate.diff.active_cell_count = self.streamer.active_cells().count();
        aggregate.diff.active_triangles = self.streamer.active_triangles();
        aggregate.diff.active_memory_bytes = self.streamer.active_memory_bytes();

        for _ in 0..max_steps {
            let step = self.update(focus_pos, Vec3::ZERO, generator, physics, None);
            let done = step.diff.is_empty();

            aggregate.diff.loaded_cells.extend(step.diff.loaded_cells);
            aggregate
                .diff
                .unloaded_cells
                .extend(step.diff.unloaded_cells);
            aggregate
                .diff
                .prefetched_cells
                .extend(step.diff.prefetched_cells);
            aggregate
                .diff
                .hlod_activated
                .extend(step.diff.hlod_activated);
            aggregate
                .diff
                .hlod_deactivated
                .extend(step.diff.hlod_deactivated);
            aggregate
                .diff
                .lod_transitions
                .extend(step.diff.lod_transitions);
            aggregate.diff.active_cell_count = step.diff.active_cell_count;
            aggregate.diff.prefetched_cell_count = step.diff.prefetched_cell_count;
            aggregate.diff.active_triangles = step.diff.active_triangles;
            aggregate.diff.active_memory_bytes = step.diff.active_memory_bytes;

            aggregate.terrain_chunks_mounted += step.terrain_chunks_mounted;
            aggregate.terrain_chunks_unmounted += step.terrain_chunks_unmounted;
            aggregate.prop_bodies_spawned += step.prop_bodies_spawned;
            aggregate.prop_bodies_removed += step.prop_bodies_removed;
            aggregate.assets_loaded += step.assets_loaded;
            aggregate.assets_evicted += step.assets_evicted;

            if done {
                break;
            }
        }

        let loaded_before = self.total_assets_loaded;
        let evicted_before = self.total_assets_evicted;
        if self.config.sync_scene_cubes || self.config.sync_scene_skins {
            if let Some(scene) = scene {
                self.sync_into_scene(scene);
            }
        }

        aggregate.active_scene_proxies = self.active_scene_proxies;
        aggregate.active_nav_obstacles = self.nav_obstacle_count();
        aggregate.active_streamed_skins = self.active_streamed_skins;
        aggregate.resident_asset_bytes = self.resident_asset_bytes();
        aggregate.assets_loaded += self.total_assets_loaded.saturating_sub(loaded_before);
        aggregate.assets_evicted += self.total_assets_evicted.saturating_sub(evicted_before);
        aggregate
    }

    /// Builds the deterministic list of visual [`Cube`] proxies representing all currently
    /// active non-HLOD props without registered multi-LOD GLB assets, optional terrain tile
    /// markers, and active distant [`HlodProxy`] volumes.
    pub fn build_scene_cubes(&self) -> Vec<Cube> {
        let mut cubes = Vec::new();

        for (&coord, content) in self.streamer.active_cells() {
            if self.config.terrain_visual_blocks {
                if let Some(tile) = &content.terrain {
                    let tint = content
                        .hlod_proxy
                        .as_ref()
                        .map(|hlod| hlod.color_rgb)
                        .unwrap_or(DEFAULT_TERRAIN_MARKER_RGB);
                    cubes.push(build_terrain_marker_cube(tile, tint));
                }
            }

            let replaced_by_hlod =
                self.streamer.is_hlod_active(coord) && content.hlod_proxy.is_some();
            if !replaced_by_hlod {
                for prop in &content.props {
                    let lod = self.streamer.prop_lod(prop.id).unwrap_or(0);
                    if self.config.sync_scene_skins
                        && self.resolve_registered_asset(prop, lod).is_some()
                    {
                        continue;
                    }
                    cubes.push(build_prop_cube(prop, lod));
                }
            }
        }

        for &coord in &self.active_hlod_cells {
            if !self.streamer.is_hlod_active(coord) {
                continue;
            }
            if let Some(proxy) = self
                .streamer
                .cell_content(coord)
                .and_then(|content| content.hlod_proxy.as_ref())
            {
                cubes.push(build_hlod_cube(proxy));
            }
        }

        cubes
    }

    /// Replaces only previously synchronized bridge-owned skins and cubes in `scene`,
    /// lazily streaming multi-LOD [`Model`]s under [`StreamingBridgeConfig::max_resident_asset_bytes`],
    /// evicting unused or over-budget cached LODs immediately, and preserving all caller-owned
    /// cubes and skins.
    ///
    /// Returns the number of bridge-owned visual proxy cubes written into `scene`.
    pub fn sync_into_scene(&mut self, scene: &mut Scene3d) -> usize {
        // Strip bridge-owned skins BEFORE cubes so dropped skins immediately release their
        // `Arc<Model>` references and remaining caller skins remap cleanly if cubes shift.
        self.strip_synced_skins(scene);
        self.strip_synced_cubes(scene);

        self.sync_tick = self.sync_tick.wrapping_add(1);
        for entry in self.resident_models.values_mut() {
            entry.instance_count = 0;
        }

        let mut proxy_cubes: Vec<Cube> = Vec::new();
        let mut skin_requests: Vec<PendingSkinRequest> = Vec::new();

        for (&coord, content) in self.streamer.active_cells() {
            if self.config.sync_scene_cubes && self.config.terrain_visual_blocks {
                if let Some(tile) = &content.terrain {
                    let tint = content
                        .hlod_proxy
                        .as_ref()
                        .map(|hlod| hlod.color_rgb)
                        .unwrap_or(DEFAULT_TERRAIN_MARKER_RGB);
                    proxy_cubes.push(build_terrain_marker_cube(tile, tint));
                }
            }

            let replaced_by_hlod =
                self.streamer.is_hlod_active(coord) && content.hlod_proxy.is_some();
            if !replaced_by_hlod {
                for prop in &content.props {
                    let lod = self.streamer.prop_lod(prop.id).unwrap_or(0);
                    if self.config.sync_scene_skins {
                        if let Some(asset_id) = self.resolve_registered_asset(prop, lod) {
                            let dist_sq =
                                sanitize_vec3(prop.position).distance_squared(self.last_focus_pos);
                            skin_requests.push(PendingSkinRequest {
                                prop_id: prop.id,
                                asset_id: asset_id.to_string(),
                                requested_lod: lod,
                                position: sanitize_vec3(prop.position),
                                rotation: sanitize_quat(prop.rotation),
                                scale: sanitize_model_scale(prop.scale),
                                dist_sq,
                            });
                            continue;
                        }
                    }
                    if self.config.sync_scene_cubes {
                        proxy_cubes.push(build_prop_cube(prop, lod));
                    }
                }
            }
        }

        if self.config.sync_scene_cubes {
            for &coord in &self.active_hlod_cells {
                if !self.streamer.is_hlod_active(coord) {
                    continue;
                }
                if let Some(proxy) = self
                    .streamer
                    .cell_content(coord)
                    .and_then(|content| content.hlod_proxy.as_ref())
                {
                    proxy_cubes.push(build_hlod_cube(proxy));
                }
            }
        }

        // Prioritize nearest props first so tight memory budgets preserve foreground fidelity
        // while distant props gracefully downgrade to coarser LODs or yield residency.
        skin_requests.sort_by(|a, b| {
            a.dist_sq
                .total_cmp(&b.dist_sq)
                .then_with(|| a.prop_id.cmp(&b.prop_id))
        });

        let requested_keys: BTreeSet<(String, usize)> = skin_requests
            .iter()
            .filter_map(|req| {
                let glbs = self.asset_catalog.get(&req.asset_id)?;
                if glbs.is_empty() {
                    return None;
                }
                Some((req.asset_id.clone(), req.requested_lod.min(glbs.len() - 1)))
            })
            .collect();

        let mut committed: Vec<(PendingSkinRequest, usize)> =
            Vec::with_capacity(skin_requests.len());
        let mut active_this_frame: BTreeMap<(String, usize), f32> = BTreeMap::new();

        for req in skin_requests {
            if let Some(chosen_lod) =
                self.acquire_lod_under_budget(&req, &requested_keys, &active_this_frame)
            {
                let key = (req.asset_id.clone(), chosen_lod);
                if let Some(entry) = self.resident_models.get_mut(&key) {
                    entry.instance_count += 1;
                    entry.last_used_tick = self.sync_tick;
                }
                active_this_frame
                    .entry(key)
                    .and_modify(|best_d| {
                        if req.dist_sq < *best_d {
                            *best_d = req.dist_sq;
                        }
                    })
                    .or_insert(req.dist_sq);
                committed.push((req, chosen_lod));
            }
        }

        // Immediately evict every cached `(asset_id, lod)` whose active instance count is 0.
        let unreferenced_keys: Vec<(String, usize)> = self
            .resident_models
            .iter()
            .filter(|(_, entry)| entry.instance_count == 0)
            .map(|(key, _)| key.clone())
            .collect();
        for key in unreferenced_keys {
            if self.resident_models.remove(&key).is_some() {
                self.total_assets_evicted += 1;
            }
        }

        // Enforce strict budget invariant even if pre-existing cached models exceeded a tight cap.
        let budget = self.config.max_resident_asset_bytes;
        while self.resident_asset_bytes() > budget && !self.resident_models.is_empty() {
            let victim = self
                .resident_models
                .keys()
                .max_by(|a, b| {
                    let da = active_this_frame.get(*a).copied().unwrap_or(f32::INFINITY);
                    let db = active_this_frame.get(*b).copied().unwrap_or(f32::INFINITY);
                    let ta = self.resident_models[*a].last_used_tick;
                    let tb = self.resident_models[*b].last_used_tick;
                    da.total_cmp(&db)
                        .then_with(|| tb.cmp(&ta))
                        .then_with(|| a.cmp(b))
                })
                .cloned();
            let Some(victim_key) = victim else {
                break;
            };
            if self.resident_models.remove(&victim_key).is_some() {
                self.total_assets_evicted += 1;
            }
            committed.retain(|(req, lod)| {
                (req.asset_id.as_str(), *lod) != (&victim_key.0, victim_key.1)
            });
        }

        // Emit bridge-owned proxy cubes + bone anchor cubes and streamed skins into `scene`.
        let proxy_count = proxy_cubes.len();
        let cube_start = scene.cubes.len();
        let mut bridge_cubes = proxy_cubes;
        let mut new_skins: Vec<Skin> = Vec::with_capacity(committed.len());

        for (req, chosen_lod) in committed {
            let key = (req.asset_id, chosen_lod);
            let Some(entry) = self.resident_models.get(&key) else {
                continue;
            };
            let mut bone_indices = Vec::with_capacity(entry.rest_cubes.len());
            for rest_cube in &entry.rest_cubes {
                let mut bone_cube = rest_cube.clone();
                bone_cube.shape = Shape::Bone;
                bone_cube.position = req.position + req.rotation * (rest_cube.position * req.scale);
                bone_cube.rotation = req.rotation * rest_cube.rotation;
                bone_cube.scale = rest_cube.scale * req.scale;
                let idx = cube_start + bridge_cubes.len();
                bridge_cubes.push(bone_cube);
                bone_indices.push(idx);
            }
            new_skins.push(Skin {
                model: Arc::clone(&entry.model),
                bones: bone_indices,
                morphs: Vec::new(),
            });
        }

        self.last_scene_signatures = bridge_cubes.iter().map(CubeSignature::from_cube).collect();
        if !bridge_cubes.is_empty() {
            scene.cubes.extend(bridge_cubes);
            let cube_end = scene.cubes.len();
            self.streamed_cube_range = Some(cube_start..cube_end);
        } else {
            self.streamed_cube_range = None;
        }

        let skin_count = new_skins.len();
        self.last_skin_signatures = new_skins.iter().map(SkinSignature::from_skin).collect();
        if skin_count > 0 {
            let skin_start = scene.skins.len();
            scene.skins.extend(new_skins);
            let skin_end = scene.skins.len();
            self.streamed_skin_range = Some(skin_start..skin_end);
        } else {
            self.streamed_skin_range = None;
        }

        self.active_scene_proxies = proxy_count;
        self.active_streamed_skins = skin_count;
        proxy_count
    }

    /// Returns the live [`BodyId`] mounted in [`PhysicsEngine`] for an active prop `prop_id`,
    /// or `None` if that prop is not currently resident with a mounted collider.
    pub fn active_prop_body(&self, prop_id: u64) -> Option<BodyId> {
        self.prop_body_lookup.get(&prop_id).copied()
    }

    /// Returns the number of active static prop rigid bodies currently mounted by this bridge.
    pub fn active_prop_body_count(&self) -> usize {
        self.prop_body_lookup.len()
    }

    /// Returns the number of terrain heightfield chunk colliders currently mounted by this bridge.
    pub fn mounted_terrain_chunk_count(&self) -> usize {
        self.mounted_terrain_chunks.len()
    }

    /// Returns a deterministic coordinate-ordered list of all active [`NavObstacle`] volumes
    /// across resident streamed cells.
    pub fn nav_obstacles(&self) -> Vec<NavObstacle> {
        let mut out = Vec::with_capacity(self.nav_obstacle_count());
        for obstacles in self.cell_nav_obstacles.values() {
            out.extend_from_slice(obstacles);
        }
        out
    }

    /// Samples the terrain surface height at `(world_x, world_z)` from whichever resident
    /// streamed [`TerrainTile`] covers that world coordinate.
    pub fn sample_terrain_height(&self, world_x: f32, world_z: f32) -> Option<f32> {
        self.streamer.sample_terrain_height(world_x, world_z)
    }

    /// Unmounts every terrain chunk collider, static prop rigid body, navigation obstacle,
    /// resident decoded [`Model`], and bridge-owned visual cube/skin managed by this bridge,
    /// resets streaming residency counters, and clears the underlying [`WorldStreamer`].
    ///
    /// Caller-owned rigid bodies, caller-owned terrain chunks, and caller-owned cubes/skins in
    /// `scene` are left completely intact.
    pub fn clear(&mut self, physics: &mut PhysicsEngine, scene: Option<&mut Scene3d>) {
        let chunk_coords: Vec<CellCoord> = self.mounted_terrain_chunks.iter().copied().collect();
        self.mounted_terrain_chunks.clear();
        for coord in chunk_coords {
            physics.remove_terrain_chunk((coord.x, coord.z));
        }

        let prop_cells: Vec<Vec<(u64, BodyId)>> = self.cell_prop_bodies.values().cloned().collect();
        self.cell_prop_bodies.clear();
        self.prop_body_lookup.clear();
        for bodies in prop_cells {
            for (_, body_id) in bodies {
                physics.remove_body(body_id);
            }
        }

        self.cell_nav_obstacles.clear();
        self.active_hlod_cells.clear();
        self.streamer.clear();

        if let Some(scene) = scene {
            self.strip_synced_skins(scene);
            self.strip_synced_cubes(scene);
        }
        self.resident_models.clear();
        self.streamed_cube_range = None;
        self.last_scene_signatures.clear();
        self.active_scene_proxies = 0;
        self.streamed_skin_range = None;
        self.last_skin_signatures.clear();
        self.active_streamed_skins = 0;
        self.total_assets_loaded = 0;
        self.total_assets_evicted = 0;
        self.sync_tick = 0;
    }

    fn nav_obstacle_count(&self) -> usize {
        self.cell_nav_obstacles.values().map(Vec::len).sum()
    }

    fn evict_asset_entries(&mut self, asset_id: &str) {
        let keys: Vec<(String, usize)> = self
            .resident_models
            .keys()
            .filter(|(id, _)| id == asset_id)
            .cloned()
            .collect();
        for key in keys {
            if self.resident_models.remove(&key).is_some() {
                self.total_assets_evicted += 1;
            }
        }
    }

    fn resolve_registered_asset<'a>(
        &'a self,
        prop: &'a StreamedProp,
        requested_lod: usize,
    ) -> Option<&'a str> {
        if self.asset_catalog.is_empty() {
            return None;
        }
        if let Some(spec) = prop.lods.get(requested_lod) {
            if let Some((key, _)) = self.asset_catalog.get_key_value(&spec.asset_key) {
                return Some(key.as_str());
            }
            if let Some(base) = strip_lod_suffix(&spec.asset_key) {
                if let Some((key, _)) = self.asset_catalog.get_key_value(base) {
                    return Some(key.as_str());
                }
            }
        }
        if let Some(spec0) = prop.lods.first() {
            if let Some((key, _)) = self.asset_catalog.get_key_value(&spec0.asset_key) {
                return Some(key.as_str());
            }
            if let Some(base) = strip_lod_suffix(&spec0.asset_key) {
                if let Some((key, _)) = self.asset_catalog.get_key_value(base) {
                    return Some(key.as_str());
                }
            }
        }
        if let Some((key, _)) = self.asset_catalog.get_key_value(&prop.name) {
            return Some(key.as_str());
        }
        None
    }

    /// Acquires `req`'s requested LOD or gracefully downgrades to the finest coarser LOD
    /// that fits within [`StreamingBridgeConfig::max_resident_asset_bytes`], evicting
    /// unreferenced cached LODs from prior frames first.
    fn acquire_lod_under_budget(
        &mut self,
        req: &PendingSkinRequest,
        requested_keys: &BTreeSet<(String, usize)>,
        active_this_frame: &BTreeMap<(String, usize), f32>,
    ) -> Option<usize> {
        let lod_count = self.asset_catalog.get(&req.asset_id)?.len();
        if lod_count == 0 {
            return None;
        }
        let budget = self.config.max_resident_asset_bytes;
        let start_lod = req.requested_lod.min(lod_count - 1);

        for candidate_lod in start_lod..lod_count {
            let key = (req.asset_id.clone(), candidate_lod);
            if let Some(existing) = self.resident_models.get(&key) {
                let entry_bytes = existing.memory_bytes;
                if entry_bytes <= budget {
                    if self.resident_asset_bytes() > budget {
                        self.evict_unreferenced_until(
                            0,
                            budget,
                            requested_keys,
                            active_this_frame,
                            Some(&key),
                        );
                    }
                    if self.resident_models.contains_key(&key)
                        && self.resident_asset_bytes() <= budget
                    {
                        return Some(candidate_lod);
                    }
                }
                continue;
            }

            let pre_metrics = {
                let raw_glb = self.asset_catalog.get(&req.asset_id)?.get(candidate_lod)?;
                if raw_glb.is_empty() {
                    continue;
                }
                inspect_glb_metrics(raw_glb, None)
            };
            if pre_metrics.total_memory_bytes > budget {
                continue;
            }

            // Free any unreferenced cached LODs from prior frames before testing budget headroom.
            if self
                .resident_asset_bytes()
                .saturating_add(pre_metrics.total_memory_bytes)
                > budget
            {
                self.evict_unreferenced_until(
                    pre_metrics.total_memory_bytes,
                    budget,
                    requested_keys,
                    active_this_frame,
                    None,
                );
            }
            if self
                .resident_asset_bytes()
                .saturating_add(pre_metrics.total_memory_bytes)
                > budget
            {
                continue;
            }

            let raw_clone = self
                .asset_catalog
                .get(&req.asset_id)?
                .get(candidate_lod)?
                .clone();
            let Ok(decoded) = Model::read(raw_clone) else {
                continue;
            };
            let metrics = inspect_glb_metrics(decoded.file(), Some(decoded.bone_names().len()));
            if metrics.total_memory_bytes > budget {
                continue;
            }
            if self
                .resident_asset_bytes()
                .saturating_add(metrics.total_memory_bytes)
                > budget
            {
                self.evict_unreferenced_until(
                    metrics.total_memory_bytes,
                    budget,
                    requested_keys,
                    active_this_frame,
                    None,
                );
            }
            if self
                .resident_asset_bytes()
                .saturating_add(metrics.total_memory_bytes)
                > budget
            {
                continue;
            }

            let model = Arc::new(decoded);
            let rest_cubes = extract_model_rest_cubes(&model, &req.asset_id);
            self.resident_models.insert(
                key,
                ResidentModelEntry {
                    model,
                    rest_cubes,
                    memory_bytes: metrics.total_memory_bytes,
                    triangle_count: metrics.triangle_count,
                    texture_count: metrics.texture_count,
                    instance_count: 0,
                    last_used_tick: self.sync_tick,
                },
            );
            self.total_assets_loaded += 1;
            return Some(candidate_lod);
        }

        None
    }

    /// Evicts cached resident models not yet committed on the current frame (preferring stale
    /// LODs not requested this frame, then least-recently-used entries) until `needed_bytes`
    /// fits within `budget` or no evictable entries remain.
    fn evict_unreferenced_until(
        &mut self,
        needed_bytes: usize,
        budget: usize,
        requested_keys: &BTreeSet<(String, usize)>,
        active_this_frame: &BTreeMap<(String, usize), f32>,
        keep_key: Option<&(String, usize)>,
    ) {
        while self.resident_asset_bytes().saturating_add(needed_bytes) > budget {
            let victim = self
                .resident_models
                .iter()
                .filter(|(key, _)| !active_this_frame.contains_key(*key) && keep_key != Some(*key))
                .min_by(|(ka, ea), (kb, eb)| {
                    let req_a = requested_keys.contains(*ka);
                    let req_b = requested_keys.contains(*kb);
                    req_a
                        .cmp(&req_b)
                        .then_with(|| ea.last_used_tick.cmp(&eb.last_used_tick))
                        .then_with(|| ka.cmp(kb))
                })
                .map(|(k, _)| k.clone());

            let Some(victim_key) = victim else {
                break;
            };
            if self.resident_models.remove(&victim_key).is_some() {
                self.total_assets_evicted += 1;
            }
        }
    }

    fn strip_synced_skins(&mut self, scene: &mut Scene3d) {
        let expected_len = self.last_skin_signatures.len();
        if expected_len == 0 {
            self.streamed_skin_range = None;
            return;
        }

        if let Some(range) = self.streamed_skin_range.take() {
            if range.end <= scene.skins.len()
                && range.len() == expected_len
                && skin_slice_matches(&scene.skins[range.clone()], &self.last_skin_signatures)
            {
                if range.end == scene.skins.len() {
                    scene.skins.truncate(range.start);
                } else {
                    scene.skins.drain(range);
                }
                return;
            }
        }

        if let Some(start) = find_matching_skin_slice_rev(&scene.skins, &self.last_skin_signatures)
        {
            let end = start + expected_len;
            if end == scene.skins.len() {
                scene.skins.truncate(start);
            } else {
                scene.skins.drain(start..end);
            }
        }
    }

    fn strip_synced_cubes(&mut self, scene: &mut Scene3d) {
        let expected_len = self.last_scene_signatures.len();
        if expected_len == 0 {
            self.streamed_cube_range = None;
            return;
        }

        let removed_range = if let Some(range) = self.streamed_cube_range.take() {
            if range.end <= scene.cubes.len()
                && range.len() == expected_len
                && slice_matches(&scene.cubes[range.clone()], &self.last_scene_signatures)
            {
                Some(range)
            } else {
                find_matching_slice_rev(&scene.cubes, &self.last_scene_signatures)
                    .map(|start| start..start + expected_len)
            }
        } else {
            find_matching_slice_rev(&scene.cubes, &self.last_scene_signatures)
                .map(|start| start..start + expected_len)
        };

        if let Some(range) = removed_range {
            let old_len = scene.cubes.len();
            let drained_len = range.len();
            let range_end = range.end;
            if range_end == old_len {
                scene.cubes.truncate(range.start);
            } else {
                scene.cubes.drain(range);
                // Keep bone indices of any caller-owned skins appended after the bridge block valid.
                for skin in &mut scene.skins {
                    for bone_idx in &mut skin.bones {
                        if *bone_idx >= range_end {
                            *bone_idx -= drained_len;
                        }
                    }
                }
            }
        }
    }
}

struct PendingSkinRequest {
    prop_id: u64,
    asset_id: String,
    requested_lod: usize,
    position: Vec3,
    rotation: Quat,
    scale: Vec3,
    dist_sq: f32,
}

fn strip_lod_suffix(key: &str) -> Option<&str> {
    let idx = key.rfind("_lod")?;
    let suffix = &key[idx + 4..];
    if !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) {
        Some(&key[..idx])
    } else {
        None
    }
}

fn sanitize_model_scale(scale: Vec3) -> Vec3 {
    let axis = |v: f32| {
        if v.is_finite() && v.abs() > MIN_PROP_HALF_EXTENT {
            v.abs()
        } else {
            1.0
        }
    };
    Vec3::new(axis(scale.x), axis(scale.y), axis(scale.z))
}

fn extract_model_rest_cubes(model: &Arc<Model>, asset_id: &str) -> Vec<Cube> {
    let mut project = Project::default();
    if project
        .add_model(Arc::clone(model), asset_id, Vec3::ZERO)
        .is_ok()
    {
        let temp_scene = project.document().scene(0.0, OrbitCamera::default());
        if let Some(skin) = temp_scene.skins.first() {
            let cubes: Vec<Cube> = skin
                .bones
                .iter()
                .filter_map(|&idx| temp_scene.cubes.get(idx).cloned())
                .collect();
            if cubes.len() == model.bone_names().len() && !cubes.is_empty() {
                return cubes;
            }
        }
    }
    let count = model.bone_names().len().max(1);
    let size = model.size().max(Vec3::splat(0.01));
    (0..count)
        .map(|_| Cube {
            shape: Shape::Bone,
            position: Vec3::new(0.0, size.y * 0.5, 0.0),
            scale: size,
            ..Cube::default()
        })
        .collect()
}

fn slice_matches(cubes: &[Cube], signatures: &[CubeSignature]) -> bool {
    cubes.len() == signatures.len()
        && cubes
            .iter()
            .zip(signatures.iter())
            .all(|(cube, sig)| sig.matches(cube))
}

fn find_matching_slice_rev(cubes: &[Cube], signatures: &[CubeSignature]) -> Option<usize> {
    let len = signatures.len();
    if len == 0 || cubes.len() < len {
        return None;
    }
    (0..=cubes.len() - len)
        .rev()
        .find(|&start| slice_matches(&cubes[start..start + len], signatures))
}

fn skin_slice_matches(skins: &[Skin], signatures: &[SkinSignature]) -> bool {
    skins.len() == signatures.len()
        && skins
            .iter()
            .zip(signatures.iter())
            .all(|(skin, sig)| sig.matches(skin))
}

fn find_matching_skin_slice_rev(skins: &[Skin], signatures: &[SkinSignature]) -> Option<usize> {
    let len = signatures.len();
    if len == 0 || skins.len() < len {
        return None;
    }
    (0..=skins.len() - len)
        .rev()
        .find(|&start| skin_slice_matches(&skins[start..start + len], signatures))
}

// =============================================================================
// Zero-Dependency GLB / glTF Geometry & Embedded PBR Texture Memory Inspector
// =============================================================================

fn inspect_glb_metrics(file: &[u8], bone_count_hint: Option<usize>) -> ModelGlbMetrics {
    let (json_bytes, bin_bytes) = if file.len() >= 20 && &file[0..4] == b"glTF" {
        let json_len = u32::from_le_bytes([file[12], file[13], file[14], file[15]]) as usize;
        if &file[16..20] != b"JSON" || 20usize.saturating_add(json_len) > file.len() {
            return ModelGlbMetrics {
                total_memory_bytes: file.len(),
                ..ModelGlbMetrics::default()
            };
        }
        let json_slice = &file[20..20 + json_len];
        let bin_header = 20 + json_len;
        let bin_slice = if bin_header.saturating_add(8) <= file.len()
            && &file[bin_header + 4..bin_header + 8] == b"BIN\0"
        {
            let bin_len = u32::from_le_bytes([
                file[bin_header],
                file[bin_header + 1],
                file[bin_header + 2],
                file[bin_header + 3],
            ]) as usize;
            let bin_start = bin_header + 8;
            let bin_end = bin_start.saturating_add(bin_len).min(file.len());
            &file[bin_start..bin_end]
        } else {
            &[]
        };
        (json_slice, bin_slice)
    } else if file.first().copied() == Some(b'{') {
        (file, &[][..])
    } else {
        return ModelGlbMetrics {
            total_memory_bytes: file.len(),
            ..ModelGlbMetrics::default()
        };
    };

    let Ok(json_str) = std::str::from_utf8(json_bytes) else {
        return ModelGlbMetrics {
            total_memory_bytes: file.len(),
            ..ModelGlbMetrics::default()
        };
    };
    let Some(root) = JsonParser::new(json_str).parse() else {
        return ModelGlbMetrics {
            total_memory_bytes: file.len(),
            ..ModelGlbMetrics::default()
        };
    };

    let accessor_counts: Vec<usize> = root
        .get("accessors")
        .and_then(JsonVal::as_array)
        .map(|arr| {
            arr.iter()
                .map(|acc| acc.get("count").and_then(JsonVal::as_usize).unwrap_or(0))
                .collect()
        })
        .unwrap_or_default();

    let mut vertex_count = 0usize;
    let mut index_count = 0usize;
    let mut morph_delta_verts = 0usize;

    if let Some(meshes) = root.get("meshes").and_then(JsonVal::as_array) {
        for mesh in meshes {
            let Some(primitives) = mesh.get("primitives").and_then(JsonVal::as_array) else {
                continue;
            };
            for prim in primitives {
                let prim_verts = prim
                    .get("attributes")
                    .and_then(|a| a.get("POSITION"))
                    .and_then(JsonVal::as_usize)
                    .and_then(|idx| accessor_counts.get(idx).copied())
                    .unwrap_or(0);
                let prim_indices = prim
                    .get("indices")
                    .and_then(JsonVal::as_usize)
                    .and_then(|idx| accessor_counts.get(idx).copied())
                    .unwrap_or(prim_verts);
                let prim_targets = prim
                    .get("targets")
                    .and_then(JsonVal::as_array)
                    .map_or(0, Vec::len);

                vertex_count = vertex_count.saturating_add(prim_verts);
                index_count = index_count.saturating_add(prim_indices);
                morph_delta_verts =
                    morph_delta_verts.saturating_add(prim_verts.saturating_mul(prim_targets));
            }
        }
    }

    let triangle_count = index_count / 3;
    let geometry_bytes = vertex_count
        .saturating_mul(MODEL_VERTEX_STRIDE_BYTES)
        .saturating_add(index_count.saturating_mul(std::mem::size_of::<u32>()))
        .saturating_add(morph_delta_verts.saturating_mul(MODEL_MORPH_DELTA_BYTES));

    let buffer_views: Vec<(usize, usize)> = root
        .get("bufferViews")
        .and_then(JsonVal::as_array)
        .map(|arr| {
            arr.iter()
                .map(|view| {
                    let offset = view
                        .get("byteOffset")
                        .and_then(JsonVal::as_usize)
                        .unwrap_or(0);
                    let length = view
                        .get("byteLength")
                        .and_then(JsonVal::as_usize)
                        .unwrap_or(0);
                    (offset, length)
                })
                .collect()
        })
        .unwrap_or_default();

    let mut texture_count = 0usize;
    let mut decoded_texture_bytes = 0usize;
    if let Some(images) = root.get("images").and_then(JsonVal::as_array) {
        for image in images {
            if let Some(view_idx) = image.get("bufferView").and_then(JsonVal::as_usize) {
                if let Some(&(offset, length)) = buffer_views.get(view_idx) {
                    if let Some(img_bytes) = bin_bytes.get(offset..offset.saturating_add(length)) {
                        if !img_bytes.is_empty() {
                            texture_count += 1;
                            decoded_texture_bytes = decoded_texture_bytes
                                .saturating_add(estimate_encoded_image_rgba_bytes(img_bytes));
                        }
                    }
                }
            } else if let Some(uri) = image.get("uri").and_then(JsonVal::as_str) {
                if let Some(decoded_header) = decode_data_uri_prefix(uri, 64) {
                    if !decoded_header.is_empty() {
                        texture_count += 1;
                        decoded_texture_bytes = decoded_texture_bytes
                            .saturating_add(estimate_encoded_image_rgba_bytes(&decoded_header));
                    }
                }
            }
        }
    }

    let bone_count = bone_count_hint.unwrap_or_else(|| {
        root.get("skins")
            .and_then(JsonVal::as_array)
            .and_then(|skins| skins.first())
            .and_then(|s| s.get("joints"))
            .and_then(JsonVal::as_array)
            .map_or(1, |joints| joints.len().max(1))
    });
    let bone_bytes = bone_count.saturating_mul(MODEL_BONE_STRIDE_BYTES);

    let total_memory_bytes = file
        .len()
        .saturating_add(geometry_bytes)
        .saturating_add(decoded_texture_bytes)
        .saturating_add(bone_bytes);

    ModelGlbMetrics {
        vertex_count,
        triangle_count,
        texture_count,
        decoded_texture_bytes,
        geometry_bytes,
        total_memory_bytes,
    }
}

/// Inspects an encoded PNG/JPEG header to compute its exact decoded RGBA8 pixel buffer size.
fn estimate_encoded_image_rgba_bytes(bytes: &[u8]) -> usize {
    // PNG: 8-byte signature + 4-byte IHDR length + 4-byte "IHDR" + 4-byte width + 4-byte height.
    if bytes.len() >= 24 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" && &bytes[12..16] == b"IHDR" {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]) as usize;
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]) as usize;
        if w > 0 && h > 0 {
            return w.saturating_mul(h).saturating_mul(4);
        }
    }
    // JPEG: scan SOF0..SOF3 markers for frame dimensions.
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut i = 2usize;
        while i + 9 < bytes.len() {
            if bytes[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = bytes[i + 1];
            if matches!(marker, 0xC0..=0xC3) {
                let h = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as usize;
                let w = u16::from_be_bytes([bytes[i + 7], bytes[i + 8]]) as usize;
                if w > 0 && h > 0 {
                    return w.saturating_mul(h).saturating_mul(4);
                }
                break;
            }
            let seg_len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
            if seg_len < 2 {
                break;
            }
            i = i.saturating_add(2 + seg_len);
        }
    }
    bytes.len().saturating_mul(4)
}

fn decode_data_uri_prefix(uri: &str, max_out: usize) -> Option<Vec<u8>> {
    let (meta, payload) = uri.strip_prefix("data:")?.split_once(',')?;
    if !meta.ends_with(";base64") {
        return None;
    }
    let mut out = Vec::with_capacity(max_out.min(payload.len()));
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for b in payload.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xFF) as u8);
            if out.len() >= max_out {
                break;
            }
        }
    }
    Some(out)
}

enum JsonVal {
    Null,
    Bool,
    Number(f64),
    Str(String),
    Array(Vec<JsonVal>),
    Object(Vec<(String, JsonVal)>),
}

impl JsonVal {
    fn get(&self, key: &str) -> Option<&JsonVal> {
        let Self::Object(entries) = self else {
            return None;
        };
        entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    fn as_array(&self) -> Option<&Vec<JsonVal>> {
        match self {
            Self::Array(arr) => Some(arr),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn as_usize(&self) -> Option<usize> {
        match self {
            Self::Number(n) if n.is_finite() && *n >= 0.0 => Some(*n as usize),
            _ => None,
        }
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn parse(&mut self) -> Option<JsonVal> {
        self.parse_value(0)
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\n' | b'\r' | b'\t')
        {
            self.pos += 1;
        }
    }

    fn parse_value(&mut self, depth: usize) -> Option<JsonVal> {
        if depth > 64 {
            return None;
        }
        self.skip_ws();
        let &ch = self.bytes.get(self.pos)?;
        match ch {
            b'{' => self.parse_object(depth + 1),
            b'[' => self.parse_array(depth + 1),
            b'"' => self.parse_string().map(JsonVal::Str),
            b't' => self.expect_literal(b"true").map(|()| JsonVal::Bool),
            b'f' => self.expect_literal(b"false").map(|()| JsonVal::Bool),
            b'n' => self.expect_literal(b"null").map(|()| JsonVal::Null),
            b'-' | b'0'..=b'9' => self.parse_number().map(JsonVal::Number),
            _ => None,
        }
    }

    fn expect_literal(&mut self, lit: &[u8]) -> Option<()> {
        if self.bytes.get(self.pos..self.pos + lit.len()) == Some(lit) {
            self.pos += lit.len();
            Some(())
        } else {
            None
        }
    }

    fn parse_object(&mut self, depth: usize) -> Option<JsonVal> {
        self.pos += 1; // '{'
        let mut entries = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b'}') {
            self.pos += 1;
            return Some(JsonVal::Object(entries));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b':') {
                return None;
            }
            self.pos += 1;
            let val = self.parse_value(depth)?;
            entries.push((key, val));
            self.skip_ws();
            match self.bytes.get(self.pos)? {
                b',' => self.pos += 1,
                b'}' => {
                    self.pos += 1;
                    return Some(JsonVal::Object(entries));
                }
                _ => return None,
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Option<JsonVal> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b']') {
            self.pos += 1;
            return Some(JsonVal::Array(items));
        }
        loop {
            items.push(self.parse_value(depth)?);
            self.skip_ws();
            match self.bytes.get(self.pos)? {
                b',' => self.pos += 1,
                b']' => {
                    self.pos += 1;
                    return Some(JsonVal::Array(items));
                }
                _ => return None,
            }
        }
    }

    fn parse_string(&mut self) -> Option<String> {
        if self.bytes.get(self.pos) != Some(&b'"') {
            return None;
        }
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            match b {
                b'"' => return Some(out),
                b'\\' => {
                    let esc = *self.bytes.get(self.pos)?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hex = self.bytes.get(self.pos..self.pos + 4)?;
                            self.pos += 4;
                            let code =
                                u32::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
                            out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                        }
                        _ => return None,
                    }
                }
                other => out.push(other as char),
            }
        }
        None
    }

    fn parse_number(&mut self) -> Option<f64> {
        let start = self.pos;
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
        }
        if matches!(self.bytes.get(self.pos), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
        }
        std::str::from_utf8(&self.bytes[start..self.pos])
            .ok()?
            .parse::<f64>()
            .ok()
    }
}

fn rgb_color([r, g, b]: [f32; 3]) -> Color {
    let r = if r.is_finite() {
        r.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let g = if g.is_finite() {
        g.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let b = if b.is_finite() {
        b.clamp(0.0, 1.0)
    } else {
        0.5
    };
    Color::rgb(r, g, b) // design-lint: Streamed prop material colour.
}

fn sanitize_vec3(v: Vec3) -> Vec3 {
    Vec3::new(
        if v.x.is_finite() { v.x } else { 0.0 },
        if v.y.is_finite() { v.y } else { 0.0 },
        if v.z.is_finite() { v.z } else { 0.0 },
    )
}

fn sanitize_quat(q: Quat) -> Quat {
    if q.is_finite() && q.length_squared() > 1e-8 {
        q.normalize()
    } else {
        Quat::IDENTITY
    }
}

fn prop_half_extents(prop: &StreamedProp) -> Vec3 {
    let fallback =
        if prop.bounding_extent.is_finite() && prop.bounding_extent > MIN_PROP_HALF_EXTENT {
            prop.bounding_extent
        } else {
            0.5
        };
    let axis = |v: f32| {
        if v.is_finite() && v.abs() > MIN_PROP_HALF_EXTENT * 2.0 {
            v.abs() * 0.5
        } else {
            fallback
        }
    };
    Vec3::new(axis(prop.scale.x), axis(prop.scale.y), axis(prop.scale.z))
}

fn build_prop_body_desc(prop: &StreamedProp) -> BodyDesc {
    let pos = sanitize_vec3(prop.position);
    let rot = sanitize_quat(prop.rotation);
    let half_extents = prop_half_extents(prop);
    BodyDesc::static_box(pos, half_extents)
        .with_rotation(rot)
        .with_collision_group(CollisionGroup::new(CollisionGroup::LAYER_STATIC, u32::MAX))
}

fn prop_nav_obstacle(prop: &StreamedProp) -> NavObstacle {
    let pos = sanitize_vec3(prop.position);
    let rot = sanitize_quat(prop.rotation);
    let half = prop_half_extents(prop);
    let ax = (rot * Vec3::X).abs();
    let ay = (rot * Vec3::Y).abs();
    let az = (rot * Vec3::Z).abs();
    let world_half = ax * half.x + ay * half.y + az * half.z;
    NavObstacle::new(pos - world_half, pos + world_half)
}

fn build_prop_cube(prop: &StreamedProp, lod: usize) -> Cube {
    let use_coarse_box = prop.lods.len() > 1 && lod + 1 >= prop.lods.len();
    let shape = if use_coarse_box {
        Shape::Cube
    } else {
        prop.shape.clone()
    };
    let half = prop_half_extents(prop);
    Cube {
        shape,
        position: sanitize_vec3(prop.position),
        rotation: sanitize_quat(prop.rotation),
        scale: half * 2.0,
        color: rgb_color(prop.color_rgb),
        look: Look {
            roughness: Some(0.78),
            ..Look::default()
        },
        ..Cube::default()
    }
}

fn build_hlod_cube(proxy: &HlodProxy) -> Cube {
    let scale = Vec3::new(
        (proxy.half_extents.x.abs() * 2.0).max(MIN_PROP_HALF_EXTENT * 2.0),
        (proxy.half_extents.y.abs() * 2.0).max(MIN_PROP_HALF_EXTENT * 2.0),
        (proxy.half_extents.z.abs() * 2.0).max(MIN_PROP_HALF_EXTENT * 2.0),
    );
    Cube {
        shape: Shape::Cube,
        position: sanitize_vec3(proxy.center),
        rotation: Quat::IDENTITY,
        scale,
        color: rgb_color(proxy.color_rgb),
        look: Look {
            roughness: Some(0.92),
            ..Look::default()
        },
        ..Cube::default()
    }
}

fn build_terrain_marker_cube(tile: &TerrainTile, color_rgb: [f32; 3]) -> Cube {
    let center = tile.coord.world_center(tile.cell_size);
    let height = tile.height_at(center.x, center.z).unwrap_or(0.0);
    Cube {
        shape: Shape::Cube,
        position: Vec3::new(center.x, height - TERRAIN_MARKER_THICKNESS * 0.5, center.z),
        rotation: Quat::IDENTITY,
        scale: Vec3::new(tile.cell_size, TERRAIN_MARKER_THICKNESS, tile.cell_size),
        color: rgb_color(color_rgb),
        look: Look {
            roughness: Some(0.9),
            ..Look::default()
        },
        ..Cube::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rndr_motion::{
        NavMesh, ProceduralWorldGenerator, StreamBudget, StreamLodSpec, TerrainTileConfig,
        WorldCellContent,
    };

    fn test_stream_config() -> StreamConfig {
        StreamConfig {
            cell_size: 16.0,
            active_ring_distance: 20.0,
            prefetch_ring_distance: 36.0,
            unload_hysteresis_distance: 52.0,
            hlod_switch_distance: 28.0,
            lod_distances: vec![10.0, 22.0],
            velocity_lookahead_seconds: 1.0,
            budget: StreamBudget {
                max_active_cells: 25,
                max_triangles: 200_000,
                max_memory_bytes: 64 * 1024 * 1024,
                max_loads_per_frame: 2,
                max_unloads_per_frame: 2,
            },
        }
    }

    fn test_generator() -> ProceduralWorldGenerator {
        ProceduralWorldGenerator {
            terrain_config: TerrainTileConfig {
                cell_size: 16.0,
                subdivisions: 8,
                height_scale: 4.0,
                frequency: 0.04,
                seed: 42,
                octaves: 3,
            },
            props_per_cell: 4,
        }
    }

    struct MixedColliderGenerator;

    impl WorldCellGenerator for MixedColliderGenerator {
        fn generate_cell(&self, coord: CellCoord, config: &StreamConfig) -> WorldCellContent {
            let center = coord.world_center(config.cell_size);
            let base_id = ((coord.x as i64 as u64 & 0xFFFF) << 16)
                | (coord.z as i64 as u64 & 0xFFFF)
                | (1u64 << 40);
            let solid_prop = StreamedProp {
                id: base_id * 2,
                name: format!("solid_{}_{}", coord.x, coord.z),
                position: Vec3::new(center.x, 1.0, center.z),
                rotation: Quat::IDENTITY,
                scale: Vec3::new(2.0, 2.0, 2.0),
                bounding_extent: 1.732,
                color_rgb: [0.6, 0.4, 0.3],
                shape: Shape::Cylinder,
                is_destructible: false,
                has_collider: true,
                lods: vec![
                    StreamLodSpec {
                        triangle_count: 120,
                        memory_bytes: 4096,
                        asset_key: "solid_lod0".to_string(),
                    },
                    StreamLodSpec {
                        triangle_count: 36,
                        memory_bytes: 1024,
                        asset_key: "solid_lod1".to_string(),
                    },
                    StreamLodSpec {
                        triangle_count: 12,
                        memory_bytes: 512,
                        asset_key: "solid_lod2".to_string(),
                    },
                ],
            };
            let visual_only_prop = StreamedProp {
                id: base_id * 2 + 1,
                name: format!("foliage_{}_{}", coord.x, coord.z),
                position: Vec3::new(center.x + 3.0, 0.5, center.z - 2.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::new(0.8, 0.8, 0.8),
                bounding_extent: 0.7,
                color_rgb: [0.2, 0.65, 0.25],
                shape: Shape::Sphere,
                is_destructible: false,
                has_collider: false,
                lods: vec![
                    StreamLodSpec {
                        triangle_count: 64,
                        memory_bytes: 2048,
                        asset_key: "foliage_lod0".to_string(),
                    },
                    StreamLodSpec {
                        triangle_count: 16,
                        memory_bytes: 512,
                        asset_key: "foliage_lod1".to_string(),
                    },
                ],
            };
            let hlod = HlodProxy {
                cell: coord,
                center: Vec3::new(center.x, 1.5, center.z),
                half_extents: Vec3::new(config.cell_size * 0.5, 1.5, config.cell_size * 0.5),
                color_rgb: [0.4, 0.5, 0.3],
                triangle_count: 12,
                memory_bytes: 512,
            };
            WorldCellContent {
                coord,
                terrain: None,
                props: vec![solid_prop, visual_only_prop],
                hlod_proxy: Some(hlod),
                estimated_triangles: 184,
                estimated_memory_bytes: 8192,
            }
        }
    }

    #[test]
    fn prime_around_mounts_terrain_chunks_and_prop_colliders_supporting_dynamic_bodies() {
        let mut bridge =
            StreamingWorldBridge::new(test_stream_config(), StreamingBridgeConfig::default())
                .expect("valid stream config");
        let gen = test_generator();
        let mut physics = PhysicsEngine::new();
        // Disable flat floor so ONLY streamed terrain chunks can catch falling bodies.
        physics.set_floor_y(None);
        let mut scene = Scene3d::default();

        let spawn_xz = Vec3::new(8.0, 0.0, 8.0);
        let report = bridge.prime_around(spawn_xz, &gen, &mut physics, Some(&mut scene), 32);

        assert!(report.terrain_chunks_mounted > 0);
        assert_eq!(
            bridge.mounted_terrain_chunk_count(),
            physics.terrain_chunk_count()
        );
        assert_eq!(
            bridge.mounted_terrain_chunk_count(),
            bridge.streamer().active_cells().count()
        );
        assert!(bridge.active_prop_body_count() > 0);
        assert_eq!(physics.body_count(), bridge.active_prop_body_count());
        assert_eq!(scene.cubes.len(), report.active_scene_proxies);
        assert!(bridge.config().sync_terrain_colliders);

        // Verify every active collidable prop has a live body matching its world transform.
        for (_, content) in bridge.streamer().active_cells() {
            for prop in &content.props {
                if prop.has_collider {
                    let body_id = bridge
                        .active_prop_body(prop.id)
                        .expect("collidable prop should have mounted BodyId");
                    let state = physics
                        .body(body_id)
                        .expect("mounted prop body must exist in physics");
                    assert!((state.position - prop.position).length() < 1e-4);
                }
            }
        }

        // Drop a dynamic sphere onto the streamed terrain surface and verify it lands cleanly.
        let ground_y = bridge
            .sample_terrain_height(spawn_xz.x, spawn_xz.z)
            .expect("spawn cell terrain should be resident");
        let radius = 0.5;
        let ball = physics.add_body(BodyDesc::dynamic_sphere(
            Vec3::new(spawn_xz.x, ground_y + 3.0, spawn_xz.z),
            radius,
            2.0,
        ));
        for _ in 0..180 {
            physics.step(1.0 / 60.0);
        }

        let ball_state = physics.body(ball).expect("dynamic sphere still live");
        let resting_ground = bridge
            .sample_terrain_height(ball_state.position.x, ball_state.position.z)
            .expect("resting position remains over streamed terrain");
        assert!(
            ball_state.position.y >= resting_ground + radius * 0.5
                && ball_state.position.y <= resting_ground + radius + 0.35,
            "ball should rest on streamed terrain (ball y={}, ground y={resting_ground})",
            ball_state.position.y
        );

        let ray = physics
            .raycast_filtered(
                Vec3::new(spawn_xz.x, ground_y + 10.0, spawn_xz.z),
                Vec3::NEG_Y,
                20.0,
                CollisionGroup::LAYER_STATIC,
                Some(ball),
            )
            .expect("static downward ray should hit streamed terrain chunk");
        assert!((ray.point.y - ground_y).abs() < 0.25);
    }

    #[test]
    fn moving_across_world_streams_new_cells_and_unmounts_distant_chunks_without_leaking_bodies() {
        let mut bridge =
            StreamingWorldBridge::new(test_stream_config(), StreamingBridgeConfig::default())
                .expect("valid stream config");
        let gen = test_generator();
        let mut physics = PhysicsEngine::new();
        physics.set_floor_y(None);

        let initial = bridge.prime_around(Vec3::new(8.0, 0.0, 8.0), &gen, &mut physics, None, 32);
        assert!(initial.terrain_chunks_mounted > 0);
        assert!(physics.has_terrain_chunk((0, 0)));

        let origin_prop_id = bridge
            .streamer()
            .cell_content(CellCoord::new(0, 0))
            .expect("origin cell active")
            .props[0]
            .id;
        let origin_body_id = bridge
            .active_prop_body(origin_prop_id)
            .expect("origin prop body mounted");
        assert!(physics.body(origin_body_id).is_some());

        let mut total_mounted = initial.terrain_chunks_mounted;
        let mut total_unmounted = 0usize;
        let mut total_props_removed = 0usize;

        // Travel far along +X so origin cells pass unload hysteresis and new cells stream in.
        for step in 1..=80 {
            let focus = Vec3::new(8.0 + step as f32 * 3.0, 0.0, 8.0);
            let report = bridge.update(focus, Vec3::new(12.0, 0.0, 0.0), &gen, &mut physics, None);
            total_mounted += report.terrain_chunks_mounted;
            total_unmounted += report.terrain_chunks_unmounted;
            total_props_removed += report.prop_bodies_removed;

            // Zero leaks on every single frame.
            assert_eq!(
                physics.terrain_chunk_count(),
                bridge.mounted_terrain_chunk_count()
            );
            assert_eq!(physics.body_count(), bridge.active_prop_body_count());
        }

        // Settle at final destination.
        let final_pos = Vec3::new(248.0, 0.0, 8.0);
        let settle = bridge.prime_around(final_pos, &gen, &mut physics, None, 32);
        total_mounted += settle.terrain_chunks_mounted;
        total_unmounted += settle.terrain_chunks_unmounted;
        total_props_removed += settle.prop_bodies_removed;

        assert!(total_mounted > initial.terrain_chunks_mounted);
        assert!(total_unmounted > 0);
        assert!(total_props_removed > 0);

        // Origin chunk and its prop bodies must be cleanly evicted from physics.
        assert!(!physics.has_terrain_chunk((0, 0)));
        assert!(bridge.active_prop_body(origin_prop_id).is_none());
        assert!(physics.body(origin_body_id).is_none());

        // Destination chunk must be resident and mounted in physics.
        let dest_cell = CellCoord::from_world_pos(final_pos, bridge.streamer().config().cell_size);
        assert!(physics.has_terrain_chunk((dest_cell.x, dest_cell.z)));
        assert_eq!(
            physics.terrain_chunk_count(),
            bridge.mounted_terrain_chunk_count()
        );
        assert_eq!(physics.body_count(), bridge.active_prop_body_count());
    }

    #[test]
    fn scene_sync_preserves_caller_owned_cubes_while_updating_streamed_props_and_hlods() {
        let mut bridge = StreamingWorldBridge::new(
            test_stream_config(),
            StreamingBridgeConfig {
                terrain_visual_blocks: true,
                ..StreamingBridgeConfig::default()
            },
        )
        .expect("valid stream config");
        let gen = test_generator();
        let mut physics = PhysicsEngine::new();
        let mut scene = Scene3d::default();

        let caller_a = Cube {
            shape: Shape::Sphere,
            position: Vec3::new(-100.0, 5.0, -100.0),
            scale: Vec3::splat(1.25),
            color: Color::WHITE,
            ..Cube::default()
        };
        let caller_b = Cube {
            shape: Shape::Cylinder,
            position: Vec3::new(-95.0, 2.5, -100.0),
            scale: Vec3::new(0.6, 2.2, 0.6),
            color: Color::BLACK,
            ..Cube::default()
        };
        scene.cubes.push(caller_a.clone());
        scene.cubes.push(caller_b.clone());

        let initial = bridge.prime_around(
            Vec3::new(8.0, 0.0, 8.0),
            &gen,
            &mut physics,
            Some(&mut scene),
            32,
        );
        assert!(initial.active_scene_proxies > 0);
        assert_eq!(scene.cubes.len(), 2 + initial.active_scene_proxies);
        assert_eq!(scene.cubes[0].position, caller_a.position);
        assert_eq!(scene.cubes[0].shape, caller_a.shape);
        assert_eq!(scene.cubes[1].position, caller_b.position);
        assert_eq!(scene.cubes[1].shape, caller_b.shape);

        // Append a third caller cube AFTER the streamed block to verify non-tail preservation.
        let caller_c = Cube {
            shape: Shape::Cube,
            position: Vec3::new(-90.0, 9.0, -100.0),
            scale: Vec3::splat(2.0),
            color: Color::WHITE,
            ..Cube::default()
        };
        scene.cubes.push(caller_c.clone());

        // Advance focus so resident cells and distant HLOD proxies change.
        let moved = bridge.prime_around(
            Vec3::new(64.0, 0.0, 8.0),
            &gen,
            &mut physics,
            Some(&mut scene),
            32,
        );
        assert!(moved.active_scene_proxies > 0);
        assert_eq!(scene.cubes.len(), 3 + moved.active_scene_proxies);

        // All three caller-owned cubes must remain intact at their preserved positions.
        assert_eq!(scene.cubes[0].position, caller_a.position);
        assert_eq!(scene.cubes[1].position, caller_b.position);
        assert_eq!(scene.cubes[2].position, caller_c.position);

        // Verify terrain visual marker cubes are present among the synced bridge cubes.
        let marker_count = scene.cubes[3..]
            .iter()
            .filter(|c| (c.scale.y - TERRAIN_MARKER_THICKNESS).abs() < 1e-4)
            .count();
        assert_eq!(marker_count, bridge.streamer().active_cells().count());
    }

    #[test]
    fn nav_obstacles_track_active_streamed_cells_deterministically() {
        let cfg = test_stream_config();
        let mut bridge_a = StreamingWorldBridge::new(cfg.clone(), StreamingBridgeConfig::default())
            .expect("valid stream config");
        let mut bridge_b = StreamingWorldBridge::new(cfg, StreamingBridgeConfig::default())
            .expect("valid stream config");
        let gen = MixedColliderGenerator;
        let mut physics_a = PhysicsEngine::new();
        let mut physics_b = PhysicsEngine::new();

        let report_a =
            bridge_a.prime_around(Vec3::new(8.0, 0.0, 8.0), &gen, &mut physics_a, None, 32);
        let report_b =
            bridge_b.prime_around(Vec3::new(8.0, 0.0, 8.0), &gen, &mut physics_b, None, 32);

        let obstacles_a = bridge_a.nav_obstacles();
        let obstacles_b = bridge_b.nav_obstacles();
        assert_eq!(obstacles_a, obstacles_b);
        assert_eq!(report_a.active_nav_obstacles, obstacles_a.len());
        assert_eq!(report_b.active_nav_obstacles, obstacles_b.len());

        // MixedColliderGenerator places 1 collidable prop + 1 visual-only prop per cell.
        let active_cells = bridge_a.streamer().active_cells().count();
        assert_eq!(obstacles_a.len(), active_cells);
        assert_eq!(bridge_a.active_prop_body_count(), active_cells);

        for obs in &obstacles_a {
            assert!(obs.min.is_finite() && obs.max.is_finite());
            assert!(obs.min.x < obs.max.x && obs.min.y < obs.max.y && obs.min.z < obs.max.z);
        }

        // Obstacles must actually carve blocked cells out of a NavMesh over cell (0, 0).
        let open_mesh = NavMesh::from_grid([0.0, 0.0], [16.0, 16.0], 1.0, 0.0, &[]);
        let blocked_mesh = NavMesh::from_grid([0.0, 0.0], [16.0, 16.0], 1.0, 0.0, &obstacles_a);
        assert!(
            blocked_mesh.polygons().len() < open_mesh.polygons().len(),
            "streamed prop nav obstacles should carve walkable polygons out of NavMesh"
        );

        // Travel far enough to evict cell (0, 0) and confirm its obstacle disappears.
        bridge_a.prime_around(Vec3::new(200.0, 0.0, 8.0), &gen, &mut physics_a, None, 64);
        let moved_obstacles = bridge_a.nav_obstacles();
        assert_eq!(
            moved_obstacles.len(),
            bridge_a.streamer().active_cells().count()
        );
        assert!(
            moved_obstacles.iter().all(|obs| obs.min.x > 16.0),
            "evicted origin cell obstacles should no longer be reported"
        );
    }

    #[test]
    fn clear_unmounts_all_streamed_physics_and_scene_state() {
        let mut bridge =
            StreamingWorldBridge::new(test_stream_config(), StreamingBridgeConfig::default())
                .expect("valid stream config");
        let gen = test_generator();
        let mut physics = PhysicsEngine::new();
        let mut scene = Scene3d::default();

        // Install caller-owned physics body, caller-owned terrain chunk, and caller-owned cubes.
        let caller_body = physics.add_body(BodyDesc::dynamic_box(
            Vec3::new(0.0, 10.0, 0.0),
            Vec3::splat(0.5),
            1.0,
        ));
        let caller_chunk_added = physics.add_terrain_chunk(
            (999, 999),
            vec![
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(0.0, 0.0, 4.0),
                Vec3::new(4.0, 0.0, 0.0),
            ],
            vec![[0, 1, 2]],
        );
        assert!(caller_chunk_added);

        let caller_cube_0 = Cube {
            position: Vec3::new(-50.0, 1.0, -50.0),
            ..Cube::default()
        };
        let caller_cube_1 = Cube {
            position: Vec3::new(-48.0, 1.0, -50.0),
            ..Cube::default()
        };
        scene.cubes.push(caller_cube_0.clone());
        scene.cubes.push(caller_cube_1.clone());

        let report = bridge.prime_around(
            Vec3::new(8.0, 0.0, 8.0),
            &gen,
            &mut physics,
            Some(&mut scene),
            32,
        );
        assert!(report.terrain_chunks_mounted > 0);
        assert!(report.prop_bodies_spawned > 0);
        assert!(report.active_scene_proxies > 0);
        assert!(report.active_nav_obstacles > 0);

        bridge.clear(&mut physics, Some(&mut scene));

        assert_eq!(bridge.mounted_terrain_chunk_count(), 0);
        assert_eq!(bridge.active_prop_body_count(), 0);
        assert!(bridge.nav_obstacles().is_empty());
        assert_eq!(bridge.streamer().active_cells().count(), 0);

        // Caller-owned state must be completely preserved.
        assert_eq!(physics.body_count(), 1);
        assert!(physics.body(caller_body).is_some());
        assert_eq!(physics.terrain_chunk_count(), 1);
        assert!(physics.has_terrain_chunk((999, 999)));
        assert_eq!(scene.cubes.len(), 2);
        assert_eq!(scene.cubes[0].position, caller_cube_0.position);
        assert_eq!(scene.cubes[1].position, caller_cube_1.position);
    }

    #[test]
    fn prop_lod_transitions_and_hlod_proxies_sync_cleanly_as_focus_travels() {
        let cfg = StreamConfig {
            cell_size: 16.0,
            active_ring_distance: 24.0,
            prefetch_ring_distance: 60.0,
            unload_hysteresis_distance: 80.0,
            hlod_switch_distance: 26.0,
            lod_distances: vec![8.0, 18.0],
            velocity_lookahead_seconds: 0.5,
            budget: StreamBudget {
                max_active_cells: 36,
                max_triangles: 200_000,
                max_memory_bytes: 64 * 1024 * 1024,
                max_loads_per_frame: 4,
                max_unloads_per_frame: 4,
            },
        };
        let mut bridge = StreamingWorldBridge::new(cfg, StreamingBridgeConfig::default())
            .expect("valid stream config");
        let gen = MixedColliderGenerator;
        let mut physics = PhysicsEngine::new();
        let mut scene = Scene3d::default();

        // Prime at cell (0, 0) center so (0, 0)'s solid Cylinder prop starts at LOD 0,
        // while distant prefetched cell (4, 0) activates an HLOD proxy.
        let start = Vec3::new(8.0, 0.0, 8.0);
        bridge.prime_around(start, &gen, &mut physics, Some(&mut scene), 48);

        let origin_cell = CellCoord::new(0, 0);
        let origin_prop = bridge
            .streamer()
            .cell_content(origin_cell)
            .expect("origin cell resident")
            .props[0]
            .clone();
        let origin_hlod = bridge
            .streamer()
            .cell_content(origin_cell)
            .and_then(|c| c.hlod_proxy.as_ref())
            .expect("origin cell has HLOD proxy")
            .clone();
        assert_eq!(bridge.streamer().prop_lod(origin_prop.id), Some(0));

        // At LOD 0, the cylinder prop keeps its Cylinder shape in Scene3d.
        let prop_cube_lod0 = scene
            .cubes
            .iter()
            .find(|c| (c.position - origin_prop.position).length() < 1e-3)
            .expect("origin prop cube should be in scene");
        assert_eq!(prop_cube_lod0.shape, Shape::Cylinder);

        // Distant cell (4, 0) spans x in [64, 80] (distance 56 <= prefetch 60 and >= hlod 26),
        // so its HLOD proxy cube must be synced into Scene3d.
        let distant_cell = CellCoord::new(4, 0);
        assert!(bridge.streamer().is_hlod_active(distant_cell));
        let distant_hlod = bridge
            .streamer()
            .cell_content(distant_cell)
            .and_then(|c| c.hlod_proxy.as_ref())
            .expect("distant cell has HLOD proxy")
            .clone();
        assert!(
            scene.cubes.iter().any(|c| {
                (c.position - distant_hlod.center).length() < 1e-3
                    && (c.scale - distant_hlod.half_extents * 2.0).length() < 1e-3
            }),
            "active distant HLOD proxy cube should be present in Scene3d"
        );

        // Move focus 20 units along +X: origin_prop crosses lod_distances[1] (18.0) to LOD 2,
        // while cell (0, 0) remains non-HLOD (dist 12 < 26) and cell (4, 0) remains HLOD (dist 36 >= 26).
        let mid_focus = Vec3::new(28.0, 0.0, 8.0);
        let mid_report = bridge.update(mid_focus, Vec3::ZERO, &gen, &mut physics, Some(&mut scene));
        assert!(mid_report
            .diff
            .lod_transitions
            .iter()
            .any(|tr| tr.prop_id == origin_prop.id && tr.new_lod == 2));
        assert_eq!(bridge.streamer().prop_lod(origin_prop.id), Some(2));
        assert!(bridge.streamer().is_hlod_active(distant_cell));

        let prop_cube_lod2 = scene
            .cubes
            .iter()
            .find(|c| (c.position - origin_prop.position).length() < 1e-3)
            .expect("origin prop cube should still be rendered while non-HLOD");
        assert_eq!(
            prop_cube_lod2.shape,
            Shape::Cube,
            "coarsest LOD prop should simplify to a box proxy"
        );

        // Continue traveling into distant_cell (4, 0) center (72.0, 0.0, 8.0).
        // distant_cell's HLOD must deactivate and be replaced by its detailed individual props,
        // while origin_cell (0, 0) (dist 56 >= 26) activates its HLOD proxy!
        let arrived = bridge.prime_around(
            Vec3::new(72.0, 0.0, 8.0),
            &gen,
            &mut physics,
            Some(&mut scene),
            48,
        );
        assert!(arrived.diff.hlod_deactivated.contains(&distant_cell));
        assert!(!bridge.streamer().is_hlod_active(distant_cell));
        assert!(arrived.diff.hlod_activated.contains(&origin_cell));
        assert!(bridge.streamer().is_hlod_active(origin_cell));

        // The coarse HLOD proxy cube for (4, 0) must no longer be in Scene3d.
        assert!(
            !scene.cubes.iter().any(|c| {
                (c.position - distant_hlod.center).length() < 1e-3
                    && (c.scale - distant_hlod.half_extents * 2.0).length() < 1e-3
            }),
            "deactivated HLOD proxy cube should be removed from Scene3d"
        );

        // Origin cell (0, 0) should now render its HLOD proxy cube instead of its individual prop.
        assert!(
            scene.cubes.iter().any(|c| {
                (c.position - origin_hlod.center).length() < 1e-3
                    && (c.scale - origin_hlod.half_extents * 2.0).length() < 1e-3
            }),
            "origin cell HLOD proxy cube should appear after focus departs"
        );
        assert!(
            !scene
                .cubes
                .iter()
                .any(|c| (c.position - origin_prop.position).length() < 1e-3),
            "individual origin prop cube should be replaced by its cell HLOD proxy"
        );

        // Meanwhile, (4, 0)'s detailed Cylinder prop must now be present at LOD 0.
        let distant_prop = &bridge
            .streamer()
            .cell_content(distant_cell)
            .expect("cell (4, 0) now active")
            .props[0];
        assert_eq!(bridge.streamer().prop_lod(distant_prop.id), Some(0));
        let detailed_cube = scene
            .cubes
            .iter()
            .find(|c| (c.position - distant_prop.position).length() < 1e-3)
            .expect("detailed prop cube for (4, 0) must be synced after HLOD deactivation");
        assert_eq!(detailed_cube.shape, Shape::Cylinder);
    }
}
