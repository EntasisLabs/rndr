//! Live world-streaming bridge synchronizing [`rndr_motion::WorldStreamer`]
//! cells into [`rndr_motion::Scene3d`], [`crate::physics::PhysicsEngine`], and
//! [`rndr_motion::NavMesh`].

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use rndr_core::Color;
use rndr_motion::glam::{Quat, Vec3};
use rndr_motion::{
    CellCoord, Cube, HlodProxy, Look, NavObstacle, Scene3d, Shape, StreamConfig, StreamDiff,
    StreamedProp, TerrainTile, WorldCellGenerator, WorldStreamer,
};

use crate::physics::{BodyDesc, BodyId, CollisionGroup, PhysicsEngine};

/// Minimum positive collider half-extent along any axis to prevent degenerate shapes.
const MIN_PROP_HALF_EXTENT: f32 = 1e-3;
/// Vertical thickness of optional debug terrain visual marker blocks.
const TERRAIN_MARKER_THICKNESS: f32 = 0.25;
/// Fallback neutral-green linear RGB tint for terrain visual marker blocks lacking an HLOD tint.
const DEFAULT_TERRAIN_MARKER_RGB: [f32; 3] = [0.30, 0.45, 0.26];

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
    /// Maintain bridge-owned visual [`Cube`] instances for active props and distant
    /// [`HlodProxy`] volumes inside [`Scene3d::cubes`] without altering caller-owned cubes.
    pub sync_scene_cubes: bool,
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
            sync_nav_obstacles: true,
            terrain_visual_blocks: false,
        }
    }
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

/// Deterministic live bridge connecting [`WorldStreamer`] cell residency, terrain tiles,
/// props, and distant HLOD proxies into [`PhysicsEngine`], [`Scene3d`], and
/// [`NavObstacle`] collections.
///
/// The bridge strictly owns only the physics chunks, prop bodies, and scene cubes that it
/// mounts, leaving caller-owned rigid bodies, terrain chunks, and [`Scene3d::cubes`]
/// untouched across updates and [`Self::clear`].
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

    /// Advances world streaming by one frame for a focus entity at `focus_pos` moving at
    /// `focus_velocity`, synchronizing terrain chunks, static prop colliders, navigation
    /// obstacles, and (when `scene` is `Some` and [`StreamingBridgeConfig::sync_scene_cubes`]
    /// is enabled) visual [`Scene3d::cubes`].
    pub fn update(
        &mut self,
        focus_pos: Vec3,
        focus_velocity: Vec3,
        generator: &dyn WorldCellGenerator,
        physics: &mut PhysicsEngine,
        scene: Option<&mut Scene3d>,
    ) -> StreamingSyncReport {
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

        // 4. Synchronize bridge-owned visual cubes into `Scene3d` without clobbering caller cubes.
        if self.config.sync_scene_cubes {
            if let Some(scene) = scene {
                self.active_scene_proxies = self.sync_into_scene(scene);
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

            if done {
                break;
            }
        }

        if self.config.sync_scene_cubes {
            if let Some(scene) = scene {
                self.active_scene_proxies = self.sync_into_scene(scene);
            }
        }

        aggregate.active_scene_proxies = self.active_scene_proxies;
        aggregate.active_nav_obstacles = self.nav_obstacle_count();
        aggregate
    }

    /// Builds the deterministic list of visual [`Cube`] proxies representing all currently
    /// active non-HLOD props, optional terrain tile markers, and active distant [`HlodProxy`]
    /// volumes.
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

    /// Replaces only the previously synchronized bridge-owned cubes in `scene.cubes` with
    /// the current output of [`Self::build_scene_cubes`], preserving all caller-owned cubes.
    ///
    /// Returns the number of bridge-owned cubes written into `scene`.
    pub fn sync_into_scene(&mut self, scene: &mut Scene3d) -> usize {
        self.strip_synced_cubes(scene);

        let new_cubes = self.build_scene_cubes();
        let count = new_cubes.len();
        self.last_scene_signatures = new_cubes.iter().map(CubeSignature::from_cube).collect();

        if count > 0 {
            let start = scene.cubes.len();
            scene.cubes.extend(new_cubes);
            let end = scene.cubes.len();
            self.streamed_cube_range = Some(start..end);
        } else {
            self.streamed_cube_range = None;
        }

        self.active_scene_proxies = count;
        count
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
    /// and bridge-owned visual cube managed by this bridge, and clears the underlying
    /// [`WorldStreamer`].
    ///
    /// Caller-owned rigid bodies, caller-owned terrain chunks, and caller-owned cubes in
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
            self.strip_synced_cubes(scene);
        }
        self.streamed_cube_range = None;
        self.last_scene_signatures.clear();
        self.active_scene_proxies = 0;
    }

    fn nav_obstacle_count(&self) -> usize {
        self.cell_nav_obstacles.values().map(Vec::len).sum()
    }

    fn strip_synced_cubes(&mut self, scene: &mut Scene3d) {
        let expected_len = self.last_scene_signatures.len();
        if expected_len == 0 {
            self.streamed_cube_range = None;
            return;
        }

        if let Some(range) = self.streamed_cube_range.take() {
            if range.end <= scene.cubes.len()
                && range.len() == expected_len
                && slice_matches(&scene.cubes[range.clone()], &self.last_scene_signatures)
            {
                if range.end == scene.cubes.len() {
                    scene.cubes.truncate(range.start);
                } else {
                    scene.cubes.drain(range);
                }
                return;
            }
        }

        if let Some(start) = find_matching_slice_rev(&scene.cubes, &self.last_scene_signatures) {
            let end = start + expected_len;
            if end == scene.cubes.len() {
                scene.cubes.truncate(start);
            } else {
                scene.cubes.drain(start..end);
            }
        }
    }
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
