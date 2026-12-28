//! High-level unified game world runtime combining Rapier rigid-body physics,
//! navmesh crowd AI, particles, secondary spring motion, level sequencer, and
//! 3D spatial audio.

use std::cell::RefCell;
use std::rc::Rc;

use rndr_motion::glam::{Quat, Vec3};
use rndr_motion::{
    AudioListener, CrowdSim, Cube, Frustum, LocalLight, NavAgent, NavMesh, NavObstacle,
    OrbitCamera, ParticleEmitter, ParticleSystem, Play, ReverbConfig, Scene3d, SequenceEvent,
    Sequencer, Shape, SourceId, Spark, SpatialMixer, SpatialSource, SpringChain, SpringCollider,
    Terrain,
};
use rndr_motion_ui::Player;

use crate::physics::{BodyDesc, BodyId, PhysicsEngine, RayHit};

/// Default audio output sample rate in Hz used by [`GameWorld::default`].
const DEFAULT_AUDIO_SAMPLE_RATE: u32 = 48_000;

/// Fixed timestep in seconds used by [`GameWorld::step`] to advance [`GameWorld::physics`].
const FIXED_PHYSICS_DT: f32 = 1.0 / 60.0;

/// Maximum per-frame time contribution (seconds) fed into the physics accumulator during frame hitches.
const MAX_PHYSICS_CATCHUP: f32 = 0.1;

/// Safety cap on fixed physics substeps per [`GameWorld::step`] invocation.
const MAX_PHYSICS_SUBSTEPS: usize = 8;

/// Maximum terrain mesh resolution per side used when building the static physics collider.
const MAX_TERRAIN_COLLIDER_RES: u32 = 128;

/// Minimum squared horizontal speed required before updating an agent cube's facing yaw.
const AGENT_YAW_SPEED_SQ_EPS: f32 = 1e-4;

/// Maximum camera speed (units/s) treated as continuous motion for spatial audio Doppler tracking.
const MAX_CONTINUOUS_LISTENER_SPEED: f32 = 100.0;

/// Attachment anchor for a registered [`SpringChain`] updated during [`GameWorld::step`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SpringAnchor {
    /// Fixed world-space root position and orientation.
    World {
        /// World-space anchor position for the chain root.
        position: Vec3,
        /// World-space orientation quaternion for the chain root.
        rotation: Quat,
    },
    /// Dynamically follows a [`Cube`] in [`Scene3d::cubes`] at `cube_index` with a local `offset`.
    Cube {
        /// Index of the parent cube in [`Scene3d::cubes`].
        cube_index: usize,
        /// Local-space offset from the cube's center, rotated by the cube's orientation.
        offset: Vec3,
    },
}

#[derive(Clone, Debug)]
struct SpringBinding {
    anchor: SpringAnchor,
    colliders: Vec<SpringCollider>,
}

/// Unified simulation runtime that coordinates Rapier rigid-body physics, navigation-mesh
/// crowd AI, GPU-free particle emitters, 3D spatial audio, cinematic sequencing,
/// and secondary spring chains against a [`Scene3d`].
///
/// Each subsystem remains publicly accessible for direct tuning while [`GameWorld`]
/// maintains object bindings and drives synchronized frame updates in [`Self::step`]
/// or alongside [`Play`] / [`Player`] via [`Self::step_play`], [`Self::compose_scene`],
/// and [`Self::attach_to_player`].
///
/// # Example
///
/// ```
/// use rndr_game::prelude::*;
///
/// let mut world = GameWorld::default();
/// let mut scene = Scene3d::default();
///
/// let (body_id, cube_idx) = world.spawn_rigid_cube(
///     &mut scene,
///     Cube {
///         position: Vec3::new(0.0, 2.0, 0.0),
///         ..Cube::default()
///     },
///     1.0,
/// );
///
/// for _ in 0..60 {
///     world.step(&mut scene, 1.0 / 60.0);
/// }
///
/// let hit = world
///     .raycast(Vec3::new(0.0, 5.0, 0.0), Vec3::NEG_Y, 10.0)
///     .expect("downward ray should hit the settled box");
/// assert_eq!(hit.body, Some(body_id));
/// assert!((scene.cubes[cube_idx].position.y - 0.5).abs() < 0.05);
/// ```
#[derive(Debug)]
pub struct GameWorld {
    /// Rigid-body dynamics, contact solver, and spatial ray/sweep query engine.
    pub physics: PhysicsEngine,
    /// Optional walkable navigation mesh built from a flat grid or [`Terrain`].
    pub nav: Option<NavMesh>,
    /// Multi-agent crowd simulator steering agents across [`Self::nav`].
    pub crowd: CrowdSim,
    /// Multi-emitter particle simulation emitting billboards into [`Scene3d::sparks`].
    pub particles: ParticleSystem,
    /// Real-time 3D stereo spatial audio mixer with listener tracking and room reverb.
    pub audio: SpatialMixer,
    /// Optional master timeline driving camera rails, scalar tracks, and timed cues.
    pub sequencer: Option<Sequencer>,
    /// Secondary-motion spring chains registered with this world.
    pub springs: Vec<SpringChain>,

    body_links: Vec<(BodyId, usize)>,
    agent_links: Vec<(usize, usize)>,
    overlay_bodies: Vec<(BodyId, Cube)>,
    overlay_agents: Vec<(usize, Cube)>,
    agent_goals: Vec<Option<Vec3>>,
    agent_active: Vec<bool>,
    spring_bindings: Vec<SpringBinding>,
    last_emitted_sparks: Vec<Spark>,
    last_events: Vec<SequenceEvent>,
    physics_accumulator: f32,
    last_camera_pos: Option<Vec3>,
    sequencer_set_camera_cut: bool,
    sequencer_applied_this_step: bool,
    time: f32,
}

impl Default for GameWorld {
    fn default() -> Self {
        Self::new(DEFAULT_AUDIO_SAMPLE_RATE)
    }
}

impl GameWorld {
    /// Creates an empty [`GameWorld`] whose [`SpatialMixer`] runs at `audio_sample_rate` Hz.
    pub fn new(audio_sample_rate: u32) -> Self {
        Self {
            physics: PhysicsEngine::new(),
            nav: None,
            crowd: CrowdSim::new(),
            particles: ParticleSystem::new(),
            audio: SpatialMixer::new(audio_sample_rate),
            sequencer: None,
            springs: Vec::new(),
            body_links: Vec::new(),
            agent_links: Vec::new(),
            overlay_bodies: Vec::new(),
            overlay_agents: Vec::new(),
            agent_goals: Vec::new(),
            agent_active: Vec::new(),
            spring_bindings: Vec::new(),
            last_emitted_sparks: Vec::new(),
            last_events: Vec::new(),
            physics_accumulator: 0.0,
            last_camera_pos: None,
            sequencer_set_camera_cut: false,
            sequencer_applied_this_step: false,
            time: 0.0,
        }
    }

    /// Attaches `terrain` to `scene.terrain`, builds a slope-filtered [`NavMesh`] over it,
    /// installs a matching static triangle-mesh collider into [`Self::physics`], disables the
    /// default flat `y = 0` floor (`self.physics.set_floor_y(None)`) so valleys below `y = 0`
    /// work naturally, and replans any active walking crowd agents onto the new navmesh.
    ///
    /// Callers who still want a safety floor plane beneath the terrain can re-enable one
    /// afterward via [`PhysicsEngine::set_floor_y`].
    pub fn set_terrain(
        &mut self,
        scene: &mut Scene3d,
        terrain: Terrain,
        nav_cell_size: f32,
        max_slope: f32,
        obstacles: &[NavObstacle],
    ) {
        let nav = NavMesh::from_terrain(&terrain, nav_cell_size, max_slope, obstacles);
        let (vertices, indices) = build_terrain_collider_mesh(&terrain);
        self.physics.set_terrain_trimesh(vertices, indices);
        self.physics.set_floor_y(None);
        scene.terrain = Some(terrain);
        self.nav = Some(nav);
        self.replan_active_agents();
    }

    /// Builds a uniform flat grid [`NavMesh`] on plane `y` spanning `min_xz..=max_xz`,
    /// carving out cells that overlap any entry in `obstacles`, and replans any active
    /// walking crowd agents onto the updated navigation mesh.
    pub fn set_nav_grid(
        &mut self,
        min_xz: [f32; 2],
        max_xz: [f32; 2],
        cell_size: f32,
        y: f32,
        obstacles: &[NavObstacle],
    ) {
        self.nav = Some(NavMesh::from_grid(min_xz, max_xz, cell_size, y, obstacles));
        self.replan_active_agents();
    }

    /// Spawns a visual [`Cube`] in `scene.cubes` paired with a rigid body described by `desc`
    /// in [`Self::physics`], returning `(body_id, cube_index)`.
    pub fn spawn_body(
        &mut self,
        scene: &mut Scene3d,
        mut cube: Cube,
        desc: BodyDesc,
    ) -> (BodyId, usize) {
        cube.position = desc.position;
        cube.rotation = desc.rotation;
        let cube_idx = scene.cubes.len();
        scene.cubes.push(cube);
        let body_id = self.physics.add_body(desc);
        self.body_links.push((body_id, cube_idx));
        (body_id, cube_idx)
    }

    /// Spawns a visual [`Cube`] in `scene.cubes` paired with a matching box body
    /// in [`Self::physics`], returning `(body_id, cube_index)`.
    ///
    /// When `mass` is finite and strictly positive, a dynamic box collider is created;
    /// otherwise a static box collider is created.
    pub fn spawn_rigid_cube(
        &mut self,
        scene: &mut Scene3d,
        cube: Cube,
        mass: f32,
    ) -> (BodyId, usize) {
        let half_extents = cube.scale.abs() * 0.5;
        let mut desc = if mass.is_finite() && mass > 0.0 {
            BodyDesc::dynamic_box(cube.position, half_extents, mass)
        } else {
            BodyDesc::static_box(cube.position, half_extents)
        };
        desc.rotation = cube.rotation;

        let cube_idx = scene.cubes.len();
        scene.cubes.push(cube);
        let body_id = self.physics.add_body(desc);
        self.body_links.push((body_id, cube_idx));
        (body_id, cube_idx)
    }

    /// Spawns a visual sphere ([`Shape::Sphere`]) in `scene.cubes` paired with a matching
    /// spherical body in [`Self::physics`], returning `(body_id, cube_index)`.
    ///
    /// The sphere collider uses radius `cube.scale.abs().max_element() * 0.5`.
    /// When `mass` is finite and strictly positive, a dynamic sphere is created;
    /// otherwise a static sphere is created.
    pub fn spawn_rigid_sphere(
        &mut self,
        scene: &mut Scene3d,
        mut cube: Cube,
        mass: f32,
    ) -> (BodyId, usize) {
        cube.shape = Shape::Sphere;
        let radius = cube.scale.abs().max_element() * 0.5;
        let mut desc = if mass.is_finite() && mass > 0.0 {
            BodyDesc::dynamic_sphere(cube.position, radius, mass)
        } else {
            BodyDesc::static_sphere(cube.position, radius)
        };
        desc.rotation = cube.rotation;

        let cube_idx = scene.cubes.len();
        scene.cubes.push(cube);
        let body_id = self.physics.add_body(desc);
        self.body_links.push((body_id, cube_idx));
        (body_id, cube_idx)
    }

    /// Spawns a world-owned visual [`Cube`] paired with a rigid body described by `desc`
    /// without mutating a [`Scene3d`]. Its updated cube is appended during [`Self::compose_scene`]
    /// (for [`Play`] / [`Player`] integration) and removed by [`Self::despawn_body`].
    pub fn spawn_overlay_body(&mut self, mut cube: Cube, desc: BodyDesc) -> BodyId {
        cube.position = desc.position;
        cube.rotation = desc.rotation;
        let body_id = self.physics.add_body(desc);
        self.overlay_bodies.push((body_id, cube));
        body_id
    }

    /// Removes `body_id` from [`Self::physics`], removes its linked visual [`Cube`] from
    /// `scene.cubes` (if linked) or from overlay bodies, and repairs all remaining cube indices
    /// across body links, agent links, cube-attached spring chains, and [`Scene3d::skins`] bone references.
    ///
    /// Returns `true` if a live body or link was removed, or `false` if `body_id` was unknown
    /// or already despawned.
    pub fn despawn_body(&mut self, scene: &mut Scene3d, body_id: BodyId) -> bool {
        let removed_physics = self.physics.remove_body(body_id);
        let removed_cube_idx = self
            .body_links
            .iter()
            .position(|&(id, _)| id == body_id)
            .map(|pos| self.body_links.remove(pos).1);
        let overlay_before = self.overlay_bodies.len();
        self.overlay_bodies.retain(|(id, _)| *id != body_id);
        let removed_overlay = self.overlay_bodies.len() < overlay_before;

        if let Some(cube_idx) = removed_cube_idx {
            self.remove_scene_cube(scene, cube_idx);
        }

        removed_physics || removed_cube_idx.is_some() || removed_overlay
    }

    /// Spawns a visual [`Cube`] linked to a new [`NavAgent`] in [`Self::crowd`],
    /// returning `(agent_index, cube_index)`.
    ///
    /// The simulated agent tracks the surface of [`Self::nav`] (if present), while its
    /// linked visual [`Cube`] is elevated by half of `cube.scale.y` so its base rests
    /// cleanly on the walkable surface. When both `goal` and [`Self::nav`] are present,
    /// an initial path is immediately planned via [`NavAgent::set_destination`].
    pub fn spawn_agent(
        &mut self,
        scene: &mut Scene3d,
        mut cube: Cube,
        max_speed: f32,
        clearance: f32,
        goal: Option<Vec3>,
    ) -> (usize, usize) {
        let half_height = cube.scale.y.abs() * 0.5;
        let ground_y = self
            .nav
            .as_ref()
            .and_then(|nav| nav.sample_height(cube.position))
            .unwrap_or(cube.position.y - half_height);
        let agent_pos = Vec3::new(cube.position.x, ground_y, cube.position.z);
        cube.position.y = ground_y + half_height;

        let cube_idx = scene.cubes.len();
        scene.cubes.push(cube);

        let mut agent = NavAgent::new(agent_pos, max_speed, clearance);
        if let (Some(target), Some(nav)) = (goal, &self.nav) {
            agent.set_destination(nav, target);
        }
        let agent_idx = self.crowd.add_agent(agent);
        self.ensure_agent_metadata_len(agent_idx + 1);
        self.agent_goals[agent_idx] = goal.filter(|g| g.is_finite());
        self.agent_active[agent_idx] = true;
        self.agent_links.push((agent_idx, cube_idx));
        (agent_idx, cube_idx)
    }

    /// Spawns a world-owned visual [`Cube`] linked to a new [`NavAgent`] in [`Self::crowd`]
    /// without mutating a [`Scene3d`]. Its updated cube is appended during [`Self::compose_scene`]
    /// (for [`Play`] / [`Player`] integration) and deactivated by [`Self::despawn_agent`].
    pub fn spawn_overlay_agent(
        &mut self,
        mut cube: Cube,
        max_speed: f32,
        clearance: f32,
        goal: Option<Vec3>,
    ) -> usize {
        let half_height = cube.scale.y.abs() * 0.5;
        let ground_y = self
            .nav
            .as_ref()
            .and_then(|nav| nav.sample_height(cube.position))
            .unwrap_or(cube.position.y - half_height);
        let agent_pos = Vec3::new(cube.position.x, ground_y, cube.position.z);
        cube.position.y = ground_y + half_height;

        let mut agent = NavAgent::new(agent_pos, max_speed, clearance);
        if let (Some(target), Some(nav)) = (goal, &self.nav) {
            agent.set_destination(nav, target);
        }
        let agent_idx = self.crowd.add_agent(agent);
        self.ensure_agent_metadata_len(agent_idx + 1);
        self.agent_goals[agent_idx] = goal.filter(|g| g.is_finite());
        self.agent_active[agent_idx] = true;
        self.overlay_agents.push((agent_idx, cube));
        agent_idx
    }

    /// Assigns a new destination `goal` to the agent at `agent_idx` and remembers it for
    /// automatic replanning whenever [`Self::set_nav_grid`] or [`Self::set_terrain`] is called.
    ///
    /// Returns `true` if `agent_idx` is active and a walkable path was immediately planned on
    /// [`Self::nav`].
    pub fn set_agent_destination(&mut self, agent_idx: usize, goal: Vec3) -> bool {
        if agent_idx >= self.crowd.agents.len() || !goal.is_finite() {
            return false;
        }
        self.ensure_agent_metadata_len(self.crowd.agents.len());
        if !self.agent_active[agent_idx] {
            return false;
        }
        self.agent_goals[agent_idx] = Some(goal);
        if let Some(nav) = &self.nav {
            self.crowd.agents[agent_idx].set_destination(nav, goal)
        } else {
            false
        }
    }

    /// Deactivates the crowd agent at `agent_idx`, removes its linked visual [`Cube`] from
    /// `scene.cubes` (or overlay agents), and repairs all remaining cube indices across body links,
    /// agent links, cube-attached spring chains, and [`Scene3d::skins`] bone references.
    ///
    /// Existing indices in [`CrowdSim::agents`] remain stable so other `agent_idx` handles
    /// are never invalidated. Returns `true` if an active agent was despawned.
    pub fn despawn_agent(&mut self, scene: &mut Scene3d, agent_idx: usize) -> bool {
        if agent_idx >= self.crowd.agents.len() {
            return false;
        }
        self.ensure_agent_metadata_len(self.crowd.agents.len());
        let was_active = self.agent_active[agent_idx];
        let removed_cube_idx = self
            .agent_links
            .iter()
            .position(|&(idx, _)| idx == agent_idx)
            .map(|pos| self.agent_links.remove(pos).1);
        let overlay_before = self.overlay_agents.len();
        self.overlay_agents.retain(|(idx, _)| *idx != agent_idx);
        let removed_overlay = self.overlay_agents.len() < overlay_before;

        if !was_active && removed_cube_idx.is_none() && !removed_overlay {
            return false;
        }

        self.agent_active[agent_idx] = false;
        self.agent_goals[agent_idx] = None;
        let agent = &mut self.crowd.agents[agent_idx];
        agent.path.clear();
        agent.waypoint = 0;
        agent.velocity = Vec3::ZERO;
        agent.max_speed = 0.0;

        if let Some(cube_idx) = removed_cube_idx {
            self.remove_scene_cube(scene, cube_idx);
        }
        true
    }

    /// Registers a [`ParticleEmitter`] in [`Self::particles`] and returns its emitter index.
    pub fn add_emitter(&mut self, emitter: ParticleEmitter) -> usize {
        self.particles.add_emitter(emitter)
    }

    /// Registers a 3D [`SpatialSource`] in [`Self::audio`] and returns its [`SourceId`].
    pub fn add_sound(&mut self, source: SpatialSource) -> SourceId {
        self.audio.add_source(source)
    }

    /// Configures the global stereo room reverb on [`Self::audio`].
    pub fn set_reverb(&mut self, config: ReverbConfig) {
        self.audio.set_reverb(config);
    }

    /// Installs or replaces the active [`Sequencer`] driven by [`Self::step`].
    pub fn set_sequencer(&mut self, sequencer: Sequencer) {
        self.sequencer = Some(sequencer);
    }

    /// Appends a secondary-motion [`SpringChain`] to [`Self::springs`] anchored at its
    /// initial rest root position (or [`Vec3::ZERO`] if empty) with identity orientation,
    /// returning its spring index.
    pub fn add_spring(&mut self, chain: SpringChain) -> usize {
        let root_pos = chain
            .nodes()
            .first()
            .map_or(Vec3::ZERO, |first| first.position - first.rest_local);
        let anchor = SpringAnchor::World {
            position: if root_pos.is_finite() {
                root_pos
            } else {
                Vec3::ZERO
            },
            rotation: Quat::IDENTITY,
        };
        self.add_spring_attached(chain, anchor, Vec::new())
    }

    /// Appends a secondary-motion [`SpringChain`] bound to `anchor` and `colliders`,
    /// stepped automatically during [`Self::step`], returning its spring index.
    pub fn add_spring_attached(
        &mut self,
        chain: SpringChain,
        anchor: SpringAnchor,
        colliders: Vec<SpringCollider>,
    ) -> usize {
        self.sync_spring_bindings_len();
        let idx = self.springs.len();
        self.springs.push(chain);
        self.spring_bindings
            .push(SpringBinding { anchor, colliders });
        idx
    }

    /// Replaces the spherical obstacle `colliders` used when stepping the spring chain
    /// at `spring_idx`. Returns `false` if `spring_idx` is out of bounds.
    pub fn set_spring_colliders(
        &mut self,
        spring_idx: usize,
        colliders: Vec<SpringCollider>,
    ) -> bool {
        if spring_idx >= self.springs.len() {
            return false;
        }
        self.sync_spring_bindings_len();
        self.spring_bindings[spring_idx].colliders = colliders;
        true
    }

    /// Appends a dynamic [`LocalLight`] to `scene.lights`.
    pub fn add_light(scene: &mut Scene3d, light: LocalLight) {
        scene.lights.push(light);
    }

    /// Casts a ray from `origin` along `direction` up to `max_dist` against [`Self::physics`].
    pub fn raycast(&self, origin: Vec3, direction: Vec3, max_dist: f32) -> Option<RayHit> {
        self.physics.raycast(origin, direction, max_dist)
    }

    /// Sweeps a sphere of `radius` from `origin` along `direction` up to `max_dist`
    /// against [`Self::physics`].
    pub fn sphere_cast(
        &self,
        origin: Vec3,
        radius: f32,
        direction: Vec3,
        max_dist: f32,
    ) -> Option<RayHit> {
        self.physics
            .sphere_cast(origin, radius, direction, max_dist)
    }

    /// Returns indices of [`Scene3d::cubes`] intersecting the camera's view frustum for
    /// viewport `aspect` ratio, delegating to [`Frustum::cull_scene_cubes`].
    pub fn visible_cubes(&self, scene: &Scene3d, aspect: f32) -> Vec<usize> {
        Frustum::cull_scene_cubes(scene, aspect)
    }

    /// Advances all active subsystems by `dt` seconds and synchronizes results onto `scene`.
    ///
    /// Non-finite or non-positive `dt` values are ignored and return an empty event list.
    /// Rigid-body physics runs on a fixed `1 / 60` s timestep accumulator with a `0.1` s
    /// per-frame catch-up cap (and CCD enabled on dynamic bodies) so frame hitches cannot
    /// destabilize the solver or tunnel fast bodies through thin platforms.
    ///
    /// Otherwise this method:
    /// 1. Advances simulation [`Self::time`].
    /// 2. Steps [`Self::physics`] via the fixed-timestep accumulator and copies rigid-body
    ///    transforms to linked `scene.cubes`.
    /// 3. Steps active agents in [`Self::crowd`] against [`Self::nav`] (if present) and syncs
    ///    linked agent cube positions and movement-facing yaw rotations.
    /// 4. Steps all registered [`Self::springs`] against their resolved [`SpringAnchor`]s
    ///    and [`SpringCollider`]s.
    /// 5. Steps [`Self::particles`] and refreshes `scene.sparks` via [`ParticleSystem::emit_sparks`].
    /// 6. Steps and applies [`Self::sequencer`] ONLY while [`Sequencer::playing`] is `true`,
    ///    auto-pausing a non-looping sequencer after applying its final frame so player
    ///    camera and scene controls regain ownership on subsequent frames.
    /// 7. Updates [`SpatialMixer::listener`] from `scene.camera`, zeroing Doppler listener
    ///    velocity on camera cuts or teleports (`> 100` units/s).
    /// 8. Advances `scene.post.grain_time` and (when present) terrain foliage `wind_time`.
    pub fn step(&mut self, scene: &mut Scene3d, dt: f32) -> Vec<SequenceEvent> {
        if !dt.is_finite() || dt <= 0.0 {
            return Vec::new();
        }

        self.time += dt;

        // 1. Fixed-timestep physics accumulator (1/60s steps, 0.1s max catch-up per frame).
        self.step_physics_accumulator(dt);
        self.physics.sync_to_scene(scene, &self.body_links);
        self.sync_overlay_bodies();

        // 2. NavMesh crowd steering and visual agent cube synchronization.
        self.step_crowd(dt);
        for &(agent_idx, cube_idx) in &self.agent_links {
            if let (Some(agent), Some(cube)) = (
                self.crowd.agents.get(agent_idx),
                scene.cubes.get_mut(cube_idx),
            ) {
                sync_agent_cube(agent, cube);
            }
        }
        self.sync_overlay_agents();

        // 3. Secondary-motion spring chains (post-physics & post-crowd so cube anchors are fresh).
        self.step_springs(Some(scene), dt);

        // 4. Particle simulation and non-destructive billboard spark composition.
        self.particles.step(dt);
        self.compose_sparks(&mut scene.sparks);

        // 5. Sequencer playback, camera/scalar application, and cue collection (only while playing).
        // Clear any sequencer-owned camera_cut latch from the previous frame before evaluating
        // this frame's sequencer state so pausing, finishing, or removing the sequencer right
        // after a cut never leaves motion blur and audio Doppler velocity suppressed.
        if self.sequencer_set_camera_cut {
            scene.camera_cut = false;
            self.sequencer_set_camera_cut = false;
        }
        let (fired_events, seq_camera_cut, applied_seq) = self.step_sequencer(Some(scene), dt);
        self.sequencer_applied_this_step = applied_seq;
        if applied_seq {
            self.sequencer_set_camera_cut = scene.camera_cut;
        }
        self.last_events = fired_events.clone();

        // 6. Spatial audio listener tracking (zero Doppler velocity on cuts or teleports).
        self.update_audio_listener(&scene.camera, seq_camera_cut || scene.camera_cut, dt);

        // 7. Post-process film grain phase and terrain foliage wind phase.
        scene.post.grain_time = self.time;
        if let Some(foliage) = scene.terrain.as_mut().and_then(|t| t.foliage.as_mut()) {
            foliage.wind_time = self.time;
        }

        fired_events
    }

    /// Advances all [`GameWorld`] simulation systems alongside an active [`Play`] instance
    /// using `dt` seconds, without mutating a [`Scene3d`].
    ///
    /// Pair with [`Self::compose_scene`] inside [`Player::on_scene`] (or use
    /// [`Self::attach_to_player`] / [`Self::step_play_scene`]) so `Play`'s gameplay objects,
    /// characters, and sparks coexist with `GameWorld`'s emitters, Rapier overlay bodies,
    /// crowd agents, springs, sequencer, and spatial audio.
    pub fn step_play(&mut self, play: &Play, dt: f32) -> Vec<SequenceEvent> {
        if !dt.is_finite() || dt <= 0.0 {
            self.last_events.clear();
            return Vec::new();
        }

        self.time += dt;

        // 1. Physics accumulator + overlay body visual sync.
        self.step_physics_accumulator(dt);
        self.sync_overlay_bodies();

        // 2. NavMesh crowd steering + overlay agent visual sync.
        self.step_crowd(dt);
        self.sync_overlay_agents();

        // 3. World-anchored spring chains.
        self.step_springs(None, dt);

        // 4. Particle simulation (sparks are appended non-destructively in `compose_scene`).
        self.particles.step(dt);

        // 5. Sequencer playback and cue collection.
        let (fired_events, seq_camera_cut, applied_seq) = self.step_sequencer(None, dt);
        self.sequencer_applied_this_step = applied_seq;
        self.last_events = fired_events.clone();

        // 6. Spatial audio listener tracks active sequencer camera when driving, else `Play`'s camera.
        let active_camera = if applied_seq {
            self.sequencer
                .as_ref()
                .and_then(|seq| seq.evaluate(seq.time()).camera)
                .unwrap_or_else(|| play.camera())
        } else {
            play.camera()
        };
        self.update_audio_listener(&active_camera, seq_camera_cut, dt);

        fired_events
    }

    /// Composes this [`GameWorld`]'s active visual outputs onto `scene` (typically freshly
    /// generated by [`Play::scene`]) without clearing existing gameplay objects or sparks.
    ///
    /// Appends overlay rigid bodies, overlay crowd agents, and [`Self::particles`] sparks,
    /// applies the active [`Self::sequencer`] frame when driving, and synchronizes post-process
    /// grain time and terrain foliage wind time.
    pub fn compose_scene(&self, scene: &mut Scene3d) {
        for (_, cube) in &self.overlay_bodies {
            scene.cubes.push(cube.clone());
        }
        for (_, cube) in &self.overlay_agents {
            scene.cubes.push(cube.clone());
        }
        self.particles.emit_sparks(&mut scene.sparks);
        if self.sequencer_applied_this_step {
            if let Some(sequencer) = self.sequencer.as_ref() {
                sequencer.apply_to_scene(scene);
            }
        }
        scene.post.grain_time = self.time;
        if let Some(foliage) = scene.terrain.as_mut().and_then(|t| t.foliage.as_mut()) {
            foliage.wind_time = self.time;
        }
    }

    /// Convenience shared update path that advances [`Self::step_play`] by `dt`, builds
    /// `play.scene()`, and composes [`GameWorld`]'s visuals onto it via [`Self::compose_scene`].
    pub fn step_play_scene(&mut self, play: &Play, dt: f32) -> (Scene3d, Vec<SequenceEvent>) {
        let events = self.step_play(play, dt);
        let mut scene = play.scene();
        self.compose_scene(&mut scene);
        (scene, events)
    }

    /// Connects a shared [`GameWorld`] to a [`Player`] so every [`Play`] step advances the
    /// world via [`Self::step_play`] and every published frame composes [`GameWorld`]'s
    /// visuals onto `play.scene()` via [`Player::on_scene`] and [`Self::compose_scene`].
    pub fn attach_to_player(world: Rc<RefCell<Self>>, player: Player) -> Player {
        let step_world = Rc::clone(&world);
        let scene_world = world;
        player
            .each_step(move |play| {
                let dt = play.passed().as_secs_f32();
                step_world.borrow_mut().step_play(play, dt);
            })
            .on_scene(move |_play, scene| {
                scene_world.borrow().compose_scene(scene);
            })
    }

    /// Appends all currently alive billboard sparks from [`Self::particles`] into `out`
    /// without clearing any sparks already present in `out`.
    pub fn emit_sparks(&self, out: &mut Vec<Spark>) {
        self.particles.emit_sparks(out);
    }

    /// Returns the [`SequenceEvent`] cues fired during the most recent [`Self::step`] or
    /// [`Self::step_play`].
    pub fn last_events(&self) -> &[SequenceEvent] {
        &self.last_events
    }

    /// Renders interleaved stereo PCM (`[L0, R0, L1, R1, ...]`) from [`Self::audio`]
    /// into `out_stereo`.
    pub fn mix_audio(&mut self, out_stereo: &mut [f32]) {
        self.audio.mix_frame(out_stereo);
    }

    /// Returns the total elapsed simulation time in seconds accumulated by [`Self::step`]
    /// or [`Self::step_play`].
    pub fn time(&self) -> f32 {
        self.time
    }

    fn step_physics_accumulator(&mut self, dt: f32) {
        self.physics_accumulator += dt.min(MAX_PHYSICS_CATCHUP);
        let mut physics_steps = 0usize;
        while self.physics_accumulator >= FIXED_PHYSICS_DT && physics_steps < MAX_PHYSICS_SUBSTEPS {
            self.physics.step(FIXED_PHYSICS_DT);
            self.physics_accumulator -= FIXED_PHYSICS_DT;
            physics_steps += 1;
        }
        if self.physics_accumulator > MAX_PHYSICS_CATCHUP {
            self.physics_accumulator = 0.0;
        }
    }

    fn sync_overlay_bodies(&mut self) {
        for (body_id, cube) in &mut self.overlay_bodies {
            if let Some(state) = self.physics.body(*body_id) {
                cube.position = state.position;
                cube.rotation = state.rotation;
            }
        }
    }

    fn step_crowd(&mut self, dt: f32) {
        let agent_count = self.crowd.agents.len();
        self.ensure_agent_metadata_len(agent_count);
        if let Some(nav) = self.nav.as_ref() {
            step_active_crowd(
                &mut self.crowd,
                &self.agent_active,
                &mut self.agent_goals,
                nav,
                dt,
            );
        }
    }

    fn sync_overlay_agents(&mut self) {
        for (agent_idx, cube) in &mut self.overlay_agents {
            if let Some(agent) = self.crowd.agents.get(*agent_idx) {
                sync_agent_cube(agent, cube);
            }
        }
    }

    fn step_springs(&mut self, scene: Option<&Scene3d>, dt: f32) {
        self.sync_spring_bindings_len();
        for (idx, chain) in self.springs.iter_mut().enumerate() {
            let binding = &self.spring_bindings[idx];
            let (root_pos, root_rot) = match binding.anchor {
                SpringAnchor::World { position, rotation } => (position, rotation),
                SpringAnchor::Cube { cube_index, offset } => {
                    let Some(cube) = scene.and_then(|s| s.cubes.get(cube_index)) else {
                        continue;
                    };
                    (cube.position + cube.rotation * offset, cube.rotation)
                }
            };
            chain.step(root_pos, root_rot, dt, &binding.colliders);
        }
    }

    fn compose_sparks(&mut self, sparks: &mut Vec<Spark>) {
        // On reused `Scene3d` instances, remove only the exact contiguous slice of sparks
        // appended by this `GameWorld` on the previous step, leaving external gameplay
        // sparks (such as `Play::scene()` effects) completely intact.
        if !self.last_emitted_sparks.is_empty() {
            let prev_len = self.last_emitted_sparks.len();
            if let Some(start) = sparks.len().checked_sub(prev_len).and_then(|max_start| {
                (0..=max_start)
                    .rev()
                    .find(|&idx| sparks[idx..idx + prev_len] == self.last_emitted_sparks[..])
            }) {
                sparks.drain(start..start + prev_len);
            }
            self.last_emitted_sparks.clear();
        }

        let before = sparks.len();
        self.particles.emit_sparks(sparks);
        if sparks.len() > before {
            self.last_emitted_sparks
                .extend_from_slice(&sparks[before..]);
        }
    }

    fn step_sequencer(
        &mut self,
        scene: Option<&mut Scene3d>,
        dt: f32,
    ) -> (Vec<SequenceEvent>, bool, bool) {
        let Some(sequencer) = self.sequencer.as_mut() else {
            return (Vec::new(), false, false);
        };
        if !sequencer.playing {
            return (Vec::new(), false, false);
        }
        let fired = sequencer.step(dt);
        if let Some(scene) = scene {
            sequencer.apply_to_scene(scene);
        }
        let seq_camera_cut = sequencer.is_camera_cut();
        let duration = if sequencer.duration.is_finite() {
            sequencer.duration.max(0.0)
        } else {
            0.0
        };
        if !sequencer.looping && sequencer.time() >= duration {
            sequencer.pause();
        }
        (fired, seq_camera_cut, true)
    }

    fn update_audio_listener(&mut self, camera: &OrbitCamera, is_cut: bool, dt: f32) {
        let cam_pos = camera.eye();
        let cam_velocity = if is_cut {
            Vec3::ZERO
        } else {
            match self.last_camera_pos {
                Some(prev) if prev.is_finite() && cam_pos.is_finite() => {
                    let raw_vel = (cam_pos - prev) / dt;
                    if raw_vel.is_finite() && raw_vel.length() <= MAX_CONTINUOUS_LISTENER_SPEED {
                        raw_vel
                    } else {
                        Vec3::ZERO
                    }
                }
                _ => Vec3::ZERO,
            }
        };
        self.last_camera_pos = cam_pos.is_finite().then_some(cam_pos);
        self.audio.listener = AudioListener::from_camera(camera, cam_velocity);
    }

    fn ensure_agent_metadata_len(&mut self, len: usize) {
        if self.agent_goals.len() < len {
            self.agent_goals.resize(len, None);
        }
        if self.agent_active.len() < len {
            self.agent_active.resize(len, true);
        }
    }

    fn sync_spring_bindings_len(&mut self) {
        if self.spring_bindings.len() > self.springs.len() {
            self.spring_bindings.truncate(self.springs.len());
        }
        while self.spring_bindings.len() < self.springs.len() {
            let idx = self.spring_bindings.len();
            let root_pos = self.springs[idx]
                .nodes()
                .first()
                .map_or(Vec3::ZERO, |first| first.position - first.rest_local);
            self.spring_bindings.push(SpringBinding {
                anchor: SpringAnchor::World {
                    position: if root_pos.is_finite() {
                        root_pos
                    } else {
                        Vec3::ZERO
                    },
                    rotation: Quat::IDENTITY,
                },
                colliders: Vec::new(),
            });
        }
    }

    fn remove_scene_cube(&mut self, scene: &mut Scene3d, removed_idx: usize) {
        if removed_idx >= scene.cubes.len() {
            return;
        }
        let removed_cube = scene.cubes.remove(removed_idx);

        self.body_links.retain_mut(|(_, cube_idx)| {
            if *cube_idx == removed_idx {
                return false;
            }
            if *cube_idx > removed_idx {
                *cube_idx -= 1;
            }
            true
        });
        self.agent_links.retain_mut(|(_, cube_idx)| {
            if *cube_idx == removed_idx {
                return false;
            }
            if *cube_idx > removed_idx {
                *cube_idx -= 1;
            }
            true
        });
        for binding in &mut self.spring_bindings {
            if let SpringAnchor::Cube { cube_index, offset } = binding.anchor {
                if cube_index == removed_idx {
                    binding.anchor = SpringAnchor::World {
                        position: removed_cube.position + removed_cube.rotation * offset,
                        rotation: removed_cube.rotation,
                    };
                } else if cube_index > removed_idx {
                    binding.anchor = SpringAnchor::Cube {
                        cube_index: cube_index - 1,
                        offset,
                    };
                }
            }
        }
        scene.skins.retain_mut(|skin| {
            if skin.bones.contains(&removed_idx) {
                return false;
            }
            for bone_idx in &mut skin.bones {
                if *bone_idx > removed_idx {
                    *bone_idx -= 1;
                }
            }
            true
        });
    }

    fn replan_active_agents(&mut self) {
        let count = self.crowd.agents.len();
        self.ensure_agent_metadata_len(count);
        let Some(nav) = self.nav.as_ref() else {
            return;
        };

        for (idx, agent) in self.crowd.agents.iter_mut().enumerate() {
            if !self.agent_active[idx] {
                continue;
            }
            let goal = if !agent.has_arrived() {
                self.agent_goals[idx].or_else(|| agent.path.last().copied())
            } else {
                self.agent_goals[idx]
            };
            if let Some(target) = goal {
                if let Some(ground_y) = nav.sample_height(agent.position) {
                    agent.position.y = ground_y;
                }
                agent.set_destination(nav, target);
            }
        }
    }
}

/// Synchronizes a visual agent [`Cube`]'s position (resting on the navmesh surface) and
/// movement-facing yaw rotation from its [`NavAgent`] simulation state.
fn sync_agent_cube(agent: &NavAgent, cube: &mut Cube) {
    let half_height = cube.scale.y.abs() * 0.5;
    cube.position = Vec3::new(
        agent.position.x,
        agent.position.y + half_height,
        agent.position.z,
    );
    let horiz_speed_sq = agent.velocity.x * agent.velocity.x + agent.velocity.z * agent.velocity.z;
    if horiz_speed_sq > AGENT_YAW_SPEED_SQ_EPS {
        let yaw = agent.velocity.x.atan2(agent.velocity.z);
        cube.rotation = Quat::from_rotation_y(yaw);
    }
}

/// Steps only active agents in `crowd` against `nav`, keeping despawned agent indices stable
/// without allowing inactive slots to exert separation forces on live agents.
fn step_active_crowd(
    crowd: &mut CrowdSim,
    agent_active: &[bool],
    agent_goals: &mut [Option<Vec3>],
    nav: &NavMesh,
    dt: f32,
) {
    let count = crowd.agents.len();
    let any_inactive = agent_active[..count].iter().any(|&active| !active);
    if !any_inactive {
        crowd.step(nav, dt);
    } else {
        let mut active_indices = Vec::with_capacity(count);
        let mut active_crowd = CrowdSim::new();
        active_crowd.separation_weight = crowd.separation_weight;
        for (idx, agent) in crowd.agents.iter().enumerate() {
            if agent_active[idx] {
                active_indices.push(idx);
                active_crowd.agents.push(agent.clone());
            }
        }
        active_crowd.step(nav, dt);
        for (slot, updated) in active_indices.into_iter().zip(active_crowd.agents) {
            crowd.agents[slot] = updated;
        }
    }

    for (idx, agent) in crowd.agents.iter().enumerate() {
        if agent_active[idx] && agent.has_arrived() {
            agent_goals[idx] = None;
        }
    }
}

/// Samples `terrain` onto a CCW triangle mesh matching [`Terrain::height_at`] for Rapier.
fn build_terrain_collider_mesh(terrain: &Terrain) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let res = terrain.resolution.clamp(2, MAX_TERRAIN_COLLIDER_RES) as usize;
    let size = if terrain.size.is_finite() && terrain.size > 1e-3 {
        terrain.size
    } else {
        1.0
    };
    let half = size * 0.5;
    let inv_span = 1.0 / (res - 1) as f32;

    let mut vertices = Vec::with_capacity(res * res);
    for iz in 0..res {
        let v = iz as f32 * inv_span;
        let z = -half + v * size;
        for ix in 0..res {
            let u = ix as f32 * inv_span;
            let x = -half + u * size;
            let y = terrain.height_at(x, z);
            vertices.push(Vec3::new(x, if y.is_finite() { y } else { 0.0 }, z));
        }
    }

    let mut indices = Vec::with_capacity((res - 1) * (res - 1) * 2);
    let res_u32 = res as u32;
    for iz in 0..(res - 1) as u32 {
        let row0 = iz * res_u32;
        let row1 = (iz + 1) * res_u32;
        for ix in 0..(res - 1) as u32 {
            let i00 = row0 + ix;
            let i10 = i00 + 1;
            let i01 = row1 + ix;
            let i11 = i01 + 1;
            // Matches Terrain::build_mesh_capped outward CCW winding (+Y normals).
            indices.push([i00, i01, i10]);
            indices.push([i10, i01, i11]);
        }
    }

    (vertices, indices)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rndr_core::Color;
    use rndr_motion::{
        CameraRail, CameraShot, CameraTarget, Ease, Foliage, OrbitCamera, ScalarTrack,
        SpringConfig, TRACK_EXPOSURE,
    };

    #[test]
    fn integrated_multi_system_simulation() {
        let mut world = GameWorld::default();
        let mut scene = Scene3d::default();

        // 1. Dynamic box dropped from height onto the default y = 0 floor.
        let (box_body_id, box_cube_idx) = world.spawn_rigid_cube(
            &mut scene,
            Cube {
                position: Vec3::new(-4.0, 2.5, -4.0),
                scale: Vec3::ONE,
                ..Cube::default()
            },
            2.0,
        );

        // 2. Static central obstacle carved out of the navigation grid.
        let obstacle_pos = Vec3::new(0.0, 0.75, 0.0);
        let obstacle_scale = Vec3::new(2.0, 1.5, 2.0);
        let (_obs_body_id, _obs_cube_idx) = world.spawn_rigid_cube(
            &mut scene,
            Cube {
                position: obstacle_pos,
                scale: obstacle_scale,
                ..Cube::default()
            },
            0.0,
        );
        let nav_obstacle = NavObstacle::new(Vec3::new(-1.0, -0.5, -1.0), Vec3::new(1.0, 2.0, 1.0));
        world.set_nav_grid([-8.0, -8.0], [8.0, 8.0], 1.0, 0.0, &[nav_obstacle]);

        // 3. Autonomous AI agent navigating around the central obstacle.
        let agent_start = Vec3::new(-5.0, 0.5, 0.0);
        let agent_goal = Vec3::new(5.0, 0.0, 0.0);
        let (agent_idx, agent_cube_idx) = world.spawn_agent(
            &mut scene,
            Cube {
                position: agent_start,
                scale: Vec3::new(0.6, 1.0, 0.6),
                ..Cube::default()
            },
            6.0,
            0.35,
            Some(agent_goal),
        );
        assert!(
            !world.crowd.agents[agent_idx].path.is_empty(),
            "agent should have a valid path around the obstacle"
        );

        // 4. Fire particle emitter.
        let emitter_idx = world.add_emitter(ParticleEmitter::fire(Vec3::new(2.0, 0.1, 2.5)));
        assert_eq!(emitter_idx, 0);

        // 5. Spatial audio sine tone + room reverb.
        world.set_reverb(ReverbConfig::small_room());
        let _sound_id = world.add_sound(SpatialSource::sine_tone(
            440.0,
            4.0,
            48_000,
            Vec3::new(2.0, 1.0, 0.0),
        ));

        // 6. Camera rail sequencer with a timed event cue.
        let mut seq = Sequencer::new(2.0);
        seq.add_shot(CameraShot {
            name: "hero_dolly".into(),
            start: 0.0,
            end: 2.0,
            rail: CameraRail::new(
                vec![
                    Vec3::new(-6.0, 4.0, 10.0),
                    Vec3::new(0.0, 4.5, 11.0),
                    Vec3::new(6.0, 4.0, 10.0),
                ],
                false,
            ),
            target: CameraTarget::Fixed(Vec3::new(0.0, 0.5, 0.0)),
            fov_start_deg: 45.0,
            fov_end_deg: 40.0,
            focus_distance: None,
            ease: Ease::Linear,
        });
        seq.add_event(SequenceEvent::new(0.75, "cue_ignite", "stage_1"));
        seq.play();
        world.set_sequencer(seq);

        // Step 90 frames at 60 Hz (1.5 seconds total).
        let dt = 1.0 / 60.0;
        let mut all_events = Vec::new();
        let mut first_cam_eye = None;
        let mut saw_nonzero_listener_velocity = false;
        let mut max_agent_z_detour = 0.0_f32;

        for frame in 0..90 {
            let fired = world.step(&mut scene, dt);
            all_events.extend(fired);
            if frame == 0 {
                first_cam_eye = Some(scene.camera.eye());
            }
            if world.audio.listener.velocity.length() > 0.5 {
                saw_nonzero_listener_velocity = true;
            }
            let pos = world.crowd.agents[agent_idx].position;
            max_agent_z_detour = max_agent_z_detour.max(pos.z.abs());
            assert!(
                !(pos.x.abs() < 0.85 && pos.z.abs() < 0.85),
                "agent cut directly through central obstacle at {pos:?}"
            );
        }

        // Check 1: Dynamic box dropped and rests cleanly on y = 0 floor (center at y ≈ 0.5).
        let box_cube = &scene.cubes[box_cube_idx];
        let box_body = world.physics.body(box_body_id).unwrap();
        assert!(
            (box_cube.position.y - 0.5).abs() < 0.05,
            "expected dynamic box to rest near y = 0.5, got {}",
            box_cube.position.y
        );
        assert!(
            (box_cube.position - box_body.position).length() < 1e-5,
            "cube position should stay synced to rigid body"
        );

        // Check 2: AI agent moved smoothly around obstacle toward goal and synced its cube.
        let agent = &world.crowd.agents[agent_idx];
        let agent_cube = &scene.cubes[agent_cube_idx];
        assert!(
            agent.position.x > 1.5,
            "expected agent to make strong forward progress past obstacle, got {:?}",
            agent.position
        );
        assert!(
            max_agent_z_detour > 0.5,
            "expected agent to steer laterally around central obstacle, max |z| = {max_agent_z_detour}"
        );
        assert!((agent_cube.position.x - agent.position.x).abs() < 1e-4);
        assert!((agent_cube.position.z - agent.position.z).abs() < 1e-4);
        assert!(
            (agent_cube.position.y - (agent.position.y + 0.5)).abs() < 1e-4,
            "agent cube base should rest on navmesh surface"
        );

        // Check 3: Fire particles emitted non-empty valid Sparks into scene.sparks.
        assert!(
            !scene.sparks.is_empty(),
            "fire emitter should populate scene.sparks"
        );
        for spark in &scene.sparks {
            assert!(spark.at.is_finite());
            assert!(spark.size.is_finite() && spark.size > 0.0);
        }

        // Check 4: Sequencer fired its timed cue and drove scene.camera along the rail.
        assert_eq!(all_events.len(), 1);
        assert_eq!(all_events[0].name, "cue_ignite");
        assert_eq!(all_events[0].payload, "stage_1");
        let moved_dist = scene.camera.eye().distance(first_cam_eye.unwrap());
        assert!(
            moved_dist > 5.0,
            "expected sequencer camera rail to move camera, moved {moved_dist}"
        );

        // Check 5: Spatial audio listener tracked camera velocity and mixes bounded stereo PCM.
        assert!(
            saw_nonzero_listener_velocity,
            "expected audio listener velocity to track moving camera"
        );
        let mut stereo_pcm = vec![0.0_f32; 512 * 2];
        world.mix_audio(&mut stereo_pcm);
        let mut peak = 0.0_f32;
        for &sample in &stereo_pcm {
            assert!(sample.is_finite(), "mixed PCM sample must be finite");
            assert!(
                (-1.0..=1.0).contains(&sample),
                "mixed PCM sample out of [-1, 1] bounds: {sample}"
            );
            peak = peak.max(sample.abs());
        }
        assert!(peak > 1e-3, "expected audible non-silent mixed PCM signal");

        // Check 6: Simulation time and post-process grain time stayed synchronized.
        assert!((world.time() - 1.5).abs() < 1e-4);
        assert!((scene.post.grain_time - world.time()).abs() < 1e-6);
    }

    #[test]
    fn terrain_navmesh_and_foliage_wind_advance() {
        let mut world = GameWorld::default();
        let mut scene = Scene3d::default();

        let terrain = Terrain {
            size: 20.0,
            resolution: 16,
            height_scale: 1.5,
            foliage: Some(Foliage::default()),
            ..Terrain::default()
        };
        world.set_terrain(&mut scene, terrain, 2.0, 0.45, &[]);

        assert!(scene.terrain.is_some());
        let nav = world.nav.as_ref().expect("navmesh should be built");
        assert!(
            nav.poly_count() > 0,
            "gentle terrain should produce walkable navmesh polygons"
        );

        let (agent_idx, cube_idx) = world.spawn_agent(
            &mut scene,
            Cube {
                position: Vec3::new(-4.0, 0.0, -4.0),
                scale: Vec3::new(0.6, 1.2, 0.6),
                ..Cube::default()
            },
            4.0,
            0.35,
            Some(Vec3::new(4.0, 0.0, 4.0)),
        );

        let dt = 1.0 / 60.0;
        for _ in 0..30 {
            world.step(&mut scene, dt);
        }

        let terrain_ref = scene.terrain.as_ref().unwrap();
        let foliage = terrain_ref.foliage.as_ref().unwrap();
        assert!(
            (foliage.wind_time - 0.5).abs() < 1e-4,
            "foliage wind_time should advance with world.time(), got {}",
            foliage.wind_time
        );

        let agent = &world.crowd.agents[agent_idx];
        let terrain_y = terrain_ref.height_at(agent.position.x, agent.position.z);
        assert!(
            (agent.position.y - terrain_y).abs() < 0.4,
            "agent should stay snapped to terrain height ({terrain_y}), got {}",
            agent.position.y
        );
        let cube = &scene.cubes[cube_idx];
        assert!(
            (cube.position.y - (agent.position.y + 0.6)).abs() < 1e-4,
            "agent cube should stand on top of the terrain surface"
        );
    }

    #[test]
    fn raycast_frustum_culling_and_helpers() {
        let mut world = GameWorld::default();
        let mut scene = Scene3d {
            camera: OrbitCamera::looking(Vec3::new(0.0, 2.0, 6.0), Vec3::new(0.0, 0.5, 0.0)),
            ..Scene3d::default()
        };

        // Sphere centered at (0, 0.5, 0) with radius 0.5 -> visible and hit by downward ray.
        let (sphere_body, sphere_idx) = world.spawn_rigid_sphere(
            &mut scene,
            Cube {
                position: Vec3::new(0.0, 0.5, 0.0),
                scale: Vec3::ONE,
                ..Cube::default()
            },
            0.0,
        );
        assert_eq!(scene.cubes[sphere_idx].shape, Shape::Sphere);

        // Cube placed far behind the camera -> culled from frustum.
        let (_behind_body, behind_idx) = world.spawn_rigid_cube(
            &mut scene,
            Cube {
                position: Vec3::new(0.0, 0.5, 40.0),
                scale: Vec3::ONE,
                ..Cube::default()
            },
            0.0,
        );

        let hit = world
            .raycast(Vec3::new(0.0, 5.0, 0.0), Vec3::NEG_Y, 10.0)
            .expect("downward ray should hit sphere");
        assert_eq!(hit.body, Some(sphere_body));
        assert!((hit.distance - 4.0).abs() < 0.05);
        assert!(world
            .raycast(Vec3::new(0.0, 5.0, 0.0), Vec3::Y, 10.0)
            .is_none());

        let visible = world.visible_cubes(&scene, 16.0 / 9.0);
        assert!(visible.contains(&sphere_idx));
        assert!(!visible.contains(&behind_idx));

        // Helpers: add_light, add_spring, and non-positive dt guard.
        GameWorld::add_light(
            &mut scene,
            LocalLight::point(Vec3::new(0.0, 3.0, 0.0), Color::WHITE, 2.0, 12.0),
        );
        assert_eq!(scene.lights.len(), 1);

        let spring_idx = world.add_spring(SpringChain::from_rest_points(
            Vec3::ZERO,
            &[Vec3::new(0.0, -0.5, 0.0), Vec3::new(0.0, -1.0, 0.0)],
            SpringConfig::default(),
        ));
        assert_eq!(spring_idx, 0);
        assert_eq!(world.springs.len(), 1);

        assert!(world.step(&mut scene, 0.0).is_empty());
        assert!(world.step(&mut scene, -0.1).is_empty());
        assert!(world.step(&mut scene, f32::NAN).is_empty());
        assert_eq!(world.time(), 0.0);
    }

    // ── Regression tests for PR #253 physics solver findings (now backed by Rapier 0.36) ──

    #[test]
    fn kinematic_body_wakes_and_pushes_sleeping_dynamic_body() {
        let mut engine = PhysicsEngine::new();

        let sleeper = engine.add_body(
            BodyDesc::dynamic_box(Vec3::new(2.0, 0.5, 0.0), Vec3::splat(0.5), 1.0)
                .with_sleeping(true),
        );
        assert!(
            engine.body(sleeper).unwrap().sleeping,
            "dynamic box should start asleep"
        );

        let pusher = engine.add_body(
            BodyDesc::kinematic_box(Vec3::new(0.0, 0.5, 0.0), Vec3::splat(0.5))
                .with_linear_velocity(Vec3::new(2.0, 0.0, 0.0)),
        );

        let dt = 1.0 / 60.0;
        for _ in 0..90 {
            engine.step(dt);
        }

        let kin_state = engine.body(pusher).unwrap();
        let dyn_state = engine.body(sleeper).unwrap();
        assert!(
            (kin_state.position.x - 3.0).abs() < 0.05,
            "kinematic pusher should advance smoothly to x ≈ 3.0, got {:?}",
            kin_state.position
        );
        assert!(
            !dyn_state.sleeping,
            "sleeping dynamic box should be woken by kinematic contact: kin={kin_state:?}, dyn={dyn_state:?}"
        );
        assert!(
            dyn_state.position.x > 3.5,
            "dynamic box should be pushed ahead of the kinematic box, got {:?}",
            dyn_state.position
        );
    }

    #[test]
    fn overlapping_spawn_separates_without_launching() {
        let mut engine = PhysicsEngine::new();

        let a = engine.add_body(BodyDesc::dynamic_box(
            Vec3::new(0.0, 0.5, 0.0),
            Vec3::splat(0.5),
            1.0,
        ));
        let b = engine.add_body(BodyDesc::dynamic_box(
            Vec3::new(0.2, 0.5, 0.0),
            Vec3::splat(0.5),
            1.0,
        ));

        let dt = 1.0 / 60.0;
        let mut max_y = 0.0_f32;
        let mut max_speed = 0.0_f32;
        for _ in 0..120 {
            engine.step(dt);
            for id in [a, b] {
                let s = engine.body(id).unwrap();
                assert!(s.position.is_finite() && s.linear_velocity.is_finite());
                max_y = max_y.max(s.position.y);
                max_speed = max_speed.max(s.linear_velocity.length());
            }
        }

        assert!(
            max_y < 3.0,
            "overlapping boxes should separate calmly without launching, max_y = {max_y}"
        );
        assert!(
            max_speed < 10.0,
            "overlapping separation speed should stay bounded, max_speed = {max_speed}"
        );
        let sa = engine.body(a).unwrap();
        let sb = engine.body(b).unwrap();
        let dist = sa.position.distance(sb.position);
        assert!(
            dist >= 0.9,
            "overlapping boxes should resolve separation cleanly, dist = {dist}"
        );
    }

    #[test]
    fn eight_stacked_boxes_remain_stable() {
        let mut engine = PhysicsEngine::new();
        let mut boxes = Vec::with_capacity(8);
        for i in 0..8 {
            let id = engine.add_body(BodyDesc::dynamic_box(
                Vec3::new(0.0, 0.5 + i as f32, 0.0),
                Vec3::splat(0.5),
                1.0,
            ));
            boxes.push(id);
        }

        let dt = 1.0 / 60.0;
        // Simulate 10 full seconds (600 steps).
        for _ in 0..600 {
            engine.step(dt);
        }

        for (i, &id) in boxes.iter().enumerate() {
            let s = engine.body(id).unwrap();
            let expected_y = 0.5 + i as f32;
            let horiz = s.position.x.hypot(s.position.z);
            assert!(
                (s.position.y - expected_y).abs() < 0.2,
                "box {i} collapsed vertically: expected y ≈ {expected_y}, got {:?}",
                s.position
            );
            assert!(
                horiz < 0.25,
                "box {i} drifted horizontally from stack: {:?}",
                s.position
            );
        }
    }

    #[test]
    fn parallel_capsules_collide_without_spurious_spin() {
        let mut engine = PhysicsEngine::new();
        engine.set_gravity(Vec3::ZERO);
        engine.set_floor_y(None);

        let left = engine.add_body(
            BodyDesc::dynamic_capsule(Vec3::new(-1.0, 0.0, 0.0), 0.5, 0.3, 1.0)
                .with_linear_velocity(Vec3::new(2.0, 0.0, 0.0))
                .with_restitution(0.5),
        );
        let right = engine.add_body(
            BodyDesc::dynamic_capsule(Vec3::new(1.0, 0.0, 0.0), 0.5, 0.3, 1.0)
                .with_linear_velocity(Vec3::new(-2.0, 0.0, 0.0))
                .with_restitution(0.5),
        );

        let dt = 1.0 / 60.0;
        for _ in 0..90 {
            engine.step(dt);
        }

        let sl = engine.body(left).unwrap();
        let sr = engine.body(right).unwrap();
        assert!(
            sl.position.x < sr.position.x,
            "capsules should collide and rebound without passing through each other"
        );
        assert!(
            (sl.rotation * Vec3::Y).y > 0.99 && (sr.rotation * Vec3::Y).y > 0.99,
            "head-on parallel capsules must stay upright: left={:?}, right={:?}",
            sl.rotation * Vec3::Y,
            sr.rotation * Vec3::Y
        );
        assert!(
            sl.angular_velocity.z.abs() < 0.05 && sr.angular_velocity.z.abs() < 0.05,
            "parallel capsules must not gain spurious Z spin: left={:?}, right={:?}",
            sl.angular_velocity,
            sr.angular_velocity
        );
    }

    #[test]
    fn raycast_and_sphere_cast_hit_default_floor_and_terrain() {
        let mut world = GameWorld::default();
        let mut scene = Scene3d::default();

        // Default y = 0 floor: raycast and sphere_cast both hit with body == None.
        let floor_ray = world
            .raycast(Vec3::new(0.0, 5.0, 0.0), Vec3::NEG_Y, 10.0)
            .expect("downward ray should hit default floor");
        assert_eq!(floor_ray.body, None);
        assert!((floor_ray.distance - 5.0).abs() < 1e-3);
        assert!(floor_ray.point.y.abs() < 1e-3);
        assert!((floor_ray.normal - Vec3::Y).length() < 1e-3);

        let floor_sweep = world
            .sphere_cast(Vec3::new(0.0, 5.0, 0.0), 0.5, Vec3::NEG_Y, 10.0)
            .expect("downward sphere cast should hit default floor");
        assert_eq!(floor_sweep.body, None);
        assert!(
            (floor_sweep.distance - 4.5).abs() < 0.05,
            "expected sphere sweep distance ≈ 4.5, got {}",
            floor_sweep.distance
        );
        assert!((floor_sweep.normal - Vec3::Y).length() < 1e-2);

        // Elevated flat terrain at y = 2.0 replaces the default floor.
        let res = 9usize;
        let terrain = Terrain {
            size: 20.0,
            resolution: res as u32,
            heights: Some(vec![2.0; res * res]),
            ..Terrain::default()
        };
        world.set_terrain(&mut scene, terrain, 2.0, 0.6, &[]);
        assert_eq!(world.physics.floor_y(), None);
        assert!(world.physics.has_terrain());

        let terrain_ray = world
            .raycast(Vec3::new(0.0, 8.0, 0.0), Vec3::NEG_Y, 15.0)
            .expect("downward ray should hit terrain");
        assert_eq!(terrain_ray.body, None);
        assert!(
            (terrain_ray.distance - 6.0).abs() < 0.05,
            "expected terrain ray distance ≈ 6.0, got {}",
            terrain_ray.distance
        );
        assert!((terrain_ray.point.y - 2.0).abs() < 0.05);
        assert!(terrain_ray.normal.y > 0.95);

        let terrain_sweep = world
            .sphere_cast(Vec3::new(0.0, 8.0, 0.0), 0.5, Vec3::NEG_Y, 15.0)
            .expect("downward sphere cast should hit terrain");
        assert_eq!(terrain_sweep.body, None);
        assert!(
            (terrain_sweep.distance - 5.5).abs() < 0.05,
            "expected terrain sphere sweep distance ≈ 5.5, got {}",
            terrain_sweep.distance
        );
        assert!(terrain_sweep.normal.y > 0.95);
    }

    #[test]
    fn small_die_spins_physically_on_off_center_impulse() {
        let mut engine = PhysicsEngine::new();
        engine.set_gravity(Vec3::ZERO);
        engine.set_floor_y(None);

        // 16mm tabletop die: half_extents = 0.008 m, mass = 0.005 kg.
        let half = 0.008_f32;
        let mass = 0.005_f32;
        let die = engine.add_body(BodyDesc::dynamic_box(Vec3::ZERO, Vec3::splat(half), mass));

        let impulse = Vec3::new(0.001, 0.0, 0.0);
        let hit_point = Vec3::new(0.0, 0.006, 0.0);
        assert!(engine.apply_impulse_at_point(die, impulse, hit_point));

        // Analytical solid cube inertia: I = m * s^2 / 6 where s = 2 * half = 0.016.
        let side = half * 2.0;
        let expected_i = mass * side * side / 6.0;
        let expected_v_x = impulse.x / mass;
        let expected_omega_z = -(hit_point.y * impulse.x) / expected_i;

        let initial = engine.body(die).unwrap();
        assert!(
            (initial.linear_velocity.x - expected_v_x).abs() < 1e-3,
            "expected linear_velocity.x ≈ {expected_v_x}, got {}",
            initial.linear_velocity.x
        );
        assert!(
            (initial.angular_velocity.z - expected_omega_z).abs() / expected_omega_z.abs() < 0.02,
            "expected exact analytical die spin ≈ {expected_omega_z} rad/s, got {}",
            initial.angular_velocity.z
        );

        let dt = 1.0 / 60.0;
        for _ in 0..10 {
            engine.step(dt);
        }
        let spun = engine.body(die).unwrap();
        assert!(spun.position.is_finite() && spun.rotation.is_finite());
        let angle = spun.rotation.angle_between(Quat::IDENTITY);
        assert!(
            angle > 0.5,
            "small die should tumble noticeably under off-center impulse, angle = {angle}"
        );
    }

    // ── Regression tests for PR #254 GameWorld findings ──

    #[test]
    fn registered_spring_chains_step_and_follow_cube_anchor() {
        let mut world = GameWorld::default();
        let mut scene = Scene3d::default();

        // World-anchored horizontal cape chain should sag under gravity during GameWorld::step.
        let world_spring = world.add_spring(SpringChain::from_rest_points(
            Vec3::new(0.0, 3.0, 0.0),
            &[Vec3::new(0.5, 3.0, 0.0), Vec3::new(1.0, 3.0, 0.0)],
            SpringConfig::cape(),
        ));
        let initial_world_tip = world.springs[world_spring].positions()[1];

        // Kinematic carrier cube moving along +X with an attached spring chain + obstacle collider.
        let (_carrier_body, carrier_cube) = world.spawn_body(
            &mut scene,
            Cube {
                scale: Vec3::ONE,
                ..Cube::default()
            },
            BodyDesc::kinematic_box(Vec3::new(0.0, 2.0, 0.0), Vec3::splat(0.5))
                .with_linear_velocity(Vec3::new(3.0, 0.0, 0.0)),
        );

        let attached_spring = world.add_spring_attached(
            SpringChain::from_rest_points(
                Vec3::new(0.0, 2.5, 0.0),
                &[Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 1.5, 0.0)],
                SpringConfig::tail(),
            ),
            SpringAnchor::Cube {
                cube_index: carrier_cube,
                offset: Vec3::new(0.0, 0.5, 0.0),
            },
            Vec::new(),
        );
        assert!(world.set_spring_colliders(
            attached_spring,
            vec![SpringCollider {
                center: Vec3::new(0.0, 0.5, 0.0),
                extent: 0.25,
            }],
        ));
        assert!(!world.set_spring_colliders(99, Vec::new()));

        let dt = 1.0 / 60.0;
        for _ in 0..60 {
            world.step(&mut scene, dt);
        }

        let final_world_tip = world.springs[world_spring].positions()[1];
        assert!(
            final_world_tip.y < initial_world_tip.y - 0.1,
            "world-anchored spring chain should sag under gravity: before={initial_world_tip:?}, after={final_world_tip:?}"
        );

        let final_attached_tip = world.springs[attached_spring].positions()[1];
        assert!(
            final_attached_tip.x > 1.5,
            "cube-anchored spring chain should follow moving carrier cube along +X: {final_attached_tip:?}"
        );
    }

    #[test]
    fn sequencer_releases_camera_control_when_finished_or_paused() {
        let mut world = GameWorld::default();
        let mut scene = Scene3d::default();

        let mut seq = Sequencer::new(0.5);
        seq.add_shot(CameraShot {
            name: "intro".into(),
            start: 0.0,
            end: 0.5,
            rail: CameraRail::new(
                vec![Vec3::new(-4.0, 2.0, 6.0), Vec3::new(4.0, 2.0, 6.0)],
                false,
            ),
            target: CameraTarget::Fixed(Vec3::ZERO),
            fov_start_deg: 50.0,
            fov_end_deg: 45.0,
            focus_distance: None,
            ease: Ease::Linear,
        });
        let mut exp_track = ScalarTrack::new(TRACK_EXPOSURE);
        exp_track.add_key(0.0, 0.0, Ease::Linear);
        exp_track.add_key(0.5, 1.5, Ease::Linear);
        seq.add_scalar_track(exp_track);
        seq.play();
        world.set_sequencer(seq);

        let dt = 1.0 / 60.0;
        for _ in 0..35 {
            world.step(&mut scene, dt);
        }

        // Non-looping sequencer applied its final frame once and automatically paused.
        assert!(
            !world.sequencer.as_ref().unwrap().playing,
            "finished non-looping sequencer must pause automatically"
        );
        assert!((scene.exposure - 1.5).abs() < 1e-4);

        // Player takes control of camera and exposure; subsequent steps must not overwrite them.
        let player_cam = OrbitCamera::looking(Vec3::new(10.0, 5.0, 12.0), Vec3::new(1.0, 1.0, 0.0));
        scene.camera = player_cam;
        scene.exposure = -0.75;

        for _ in 0..10 {
            world.step(&mut scene, dt);
        }
        assert_eq!(scene.camera, player_cam);
        assert!((scene.exposure - (-0.75)).abs() < 1e-6);

        // Mid-playback pause also releases control immediately.
        let seq_mut = world.sequencer.as_mut().unwrap();
        seq_mut.seek(0.1);
        seq_mut.play();
        world.step(&mut scene, dt);
        world.sequencer.as_mut().unwrap().pause();

        let paused_player_cam =
            OrbitCamera::looking(Vec3::new(-8.0, 3.0, -8.0), Vec3::new(0.0, 0.5, 0.0));
        scene.camera = paused_player_cam;
        scene.exposure = 0.25;
        for _ in 0..5 {
            world.step(&mut scene, dt);
        }
        assert_eq!(scene.camera, paused_player_cam);
        assert!((scene.exposure - 0.25).abs() < 1e-6);
    }

    #[test]
    fn rigid_bodies_collide_with_terrain_hills_and_valleys() {
        let mut world = GameWorld::default();
        let mut scene = Scene3d::default();

        // Sculpted 20x20 terrain: flat hill at y = +3.0 for x <= -2, flat valley at y = -3.0 for x >= 2.
        let res = 21usize;
        let size = 20.0_f32;
        let half = size * 0.5;
        let mut heights = Vec::with_capacity(res * res);
        for _iz in 0..res {
            for ix in 0..res {
                let x = -half + (ix as f32 / (res - 1) as f32) * size;
                let h = if x <= -2.0 {
                    3.0
                } else if x >= 2.0 {
                    -3.0
                } else {
                    // Smooth ramp from +3 at x = -2 to -3 at x = +2.
                    let t = (x + 2.0) / 4.0;
                    3.0 - 6.0 * t
                };
                heights.push(h);
            }
        }
        let terrain = Terrain {
            size,
            resolution: res as u32,
            heights: Some(heights),
            ..Terrain::default()
        };
        world.set_terrain(&mut scene, terrain, 1.0, 0.6, &[]);
        assert_eq!(
            world.physics.floor_y(),
            None,
            "set_terrain should disable flat y = 0 floor so valleys below y = 0 are reachable"
        );

        let (hill_ball, _) = world.spawn_rigid_sphere(
            &mut scene,
            Cube {
                position: Vec3::new(-6.0, 6.0, 0.0),
                scale: Vec3::ONE,
                ..Cube::default()
            },
            1.0,
        );
        let (valley_ball, _) = world.spawn_rigid_sphere(
            &mut scene,
            Cube {
                position: Vec3::new(6.0, 1.0, 0.0),
                scale: Vec3::ONE,
                ..Cube::default()
            },
            1.0,
        );

        let dt = 1.0 / 60.0;
        for _ in 0..180 {
            world.step(&mut scene, dt);
        }

        let hill_pos = world.physics.body(hill_ball).unwrap().position;
        let valley_pos = world.physics.body(valley_ball).unwrap().position;
        assert!(
            (hill_pos.y - 3.5).abs() < 0.2,
            "sphere over hill should rest near y = 3.5, got {hill_pos:?}"
        );
        assert!(
            valley_pos.y < -1.5 && (valley_pos.y - (-2.5)).abs() < 0.2,
            "sphere over valley should fall below y = 0 and rest near y = -2.5, got {valley_pos:?}"
        );
    }

    #[test]
    fn camera_cut_and_teleport_zero_listener_doppler_velocity() {
        let mut world = GameWorld::default();
        let mut scene = Scene3d::default();

        // 1. Sequencer hard cut between two shots separated by 50m at t = 0.25s.
        let mut seq = Sequencer::new(0.5);
        seq.add_shot(CameraShot {
            name: "shot_a".into(),
            start: 0.0,
            end: 0.25,
            rail: CameraRail::new(
                vec![Vec3::new(-10.0, 2.0, 10.0), Vec3::new(-9.0, 2.0, 10.0)],
                false,
            ),
            target: CameraTarget::Fixed(Vec3::ZERO),
            fov_start_deg: 45.0,
            fov_end_deg: 45.0,
            focus_distance: None,
            ease: Ease::Linear,
        });
        seq.add_shot(CameraShot {
            name: "shot_b".into(),
            start: 0.25,
            end: 0.5,
            rail: CameraRail::new(
                vec![Vec3::new(40.0, 2.0, 10.0), Vec3::new(41.0, 2.0, 10.0)],
                false,
            ),
            target: CameraTarget::Fixed(Vec3::new(40.0, 0.0, 0.0)),
            fov_start_deg: 45.0,
            fov_end_deg: 45.0,
            focus_distance: None,
            ease: Ease::Linear,
        });
        seq.play();
        world.set_sequencer(seq);

        let dt = 1.0 / 60.0;
        let mut saw_cut = false;
        for _ in 0..20 {
            world.step(&mut scene, dt);
            if world.sequencer.as_ref().unwrap().is_camera_cut() {
                saw_cut = true;
                assert!(
                    world.audio.listener.velocity.length() < 1e-4,
                    "sequencer shot cut must zero listener Doppler velocity, got {:?}",
                    world.audio.listener.velocity
                );
            }
        }
        assert!(saw_cut, "test should have crossed the shot boundary");

        // 2. Manual scene.camera_cut flag zeros listener velocity even for moderate jumps.
        world.sequencer.as_mut().unwrap().pause();
        scene.camera_cut = false;
        scene.camera = OrbitCamera::looking(Vec3::new(0.0, 2.0, 5.0), Vec3::ZERO);
        world.step(&mut scene, dt);

        scene.camera = OrbitCamera::looking(Vec3::new(1.0, 2.0, 5.0), Vec3::ZERO);
        scene.camera_cut = true;
        world.step(&mut scene, dt);
        assert_eq!(world.audio.listener.velocity, Vec3::ZERO);

        // 3. Unflagged teleport (> 100 units/s) also zeros listener Doppler velocity.
        scene.camera_cut = false;
        scene.camera = OrbitCamera::looking(Vec3::new(60.0, 2.0, 5.0), Vec3::new(60.0, 0.0, 0.0));
        world.step(&mut scene, dt);
        assert_eq!(world.audio.listener.velocity, Vec3::ZERO);
    }

    #[test]
    fn despawn_body_and_agent_remove_colliders_and_repair_cube_links() {
        let mut world = GameWorld::default();
        let mut scene = Scene3d::default();
        world.set_nav_grid([-10.0, -10.0], [10.0, 10.0], 1.0, 0.0, &[]);

        let (body_a, _) = world.spawn_rigid_cube(
            &mut scene,
            Cube {
                position: Vec3::new(0.0, 0.5, 0.0),
                scale: Vec3::ONE,
                ..Cube::default()
            },
            0.0,
        );
        let (agent_a, _) = world.spawn_agent(
            &mut scene,
            Cube {
                position: Vec3::new(-4.0, 0.5, -2.0),
                scale: Vec3::new(0.6, 1.0, 0.6),
                ..Cube::default()
            },
            4.0,
            0.35,
            Some(Vec3::new(4.0, 0.0, -2.0)),
        );
        let (body_b, body_b_cube_before) = world.spawn_rigid_cube(
            &mut scene,
            Cube {
                position: Vec3::new(3.0, 3.0, 0.0),
                scale: Vec3::ONE,
                ..Cube::default()
            },
            1.0,
        );
        let (agent_b, _) = world.spawn_agent(
            &mut scene,
            Cube {
                position: Vec3::new(-4.0, 0.5, 2.0),
                scale: Vec3::new(0.6, 1.0, 0.6),
                ..Cube::default()
            },
            5.0,
            0.35,
            Some(Vec3::new(4.0, 0.0, 2.0)),
        );
        let spring_b = world.add_spring_attached(
            SpringChain::from_rest_points(
                Vec3::new(3.0, 3.0, 0.0),
                &[Vec3::new(3.0, 2.5, 0.0)],
                SpringConfig::tail(),
            ),
            SpringAnchor::Cube {
                cube_index: body_b_cube_before,
                offset: Vec3::ZERO,
            },
            Vec::new(),
        );
        assert_eq!(scene.cubes.len(), 4);
        assert_eq!(
            world
                .raycast(Vec3::new(0.0, 5.0, 0.0), Vec3::NEG_Y, 10.0)
                .unwrap()
                .body,
            Some(body_a)
        );

        // Despawn body_a: collider removed immediately and cube indices shift down cleanly.
        assert!(world.despawn_body(&mut scene, body_a));
        assert!(!world.despawn_body(&mut scene, body_a));
        assert!(world.physics.body(body_a).is_none());
        assert_eq!(scene.cubes.len(), 3);
        let hit_after = world
            .raycast(Vec3::new(0.0, 5.0, 0.0), Vec3::NEG_Y, 10.0)
            .expect("ray should now hit floor after body_a is despawned");
        assert_eq!(hit_after.body, None);

        // Despawn agent_a: agent deactivated and remaining links shift to indices 0 (body_b) and 1 (agent_b).
        assert!(world.despawn_agent(&mut scene, agent_a));
        assert!(!world.despawn_agent(&mut scene, agent_a));
        assert_eq!(scene.cubes.len(), 2);

        let dt = 1.0 / 60.0;
        for _ in 0..90 {
            world.step(&mut scene, dt);
        }

        // Cube 0 must still track body_b (fallen to y ≈ 0.5); cube 1 must still track agent_b (moved toward +X).
        let body_b_state = world.physics.body(body_b).unwrap();
        assert!((body_b_state.position.y - 0.5).abs() < 0.05);
        assert!((scene.cubes[0].position - body_b_state.position).length() < 1e-4);

        let agent_b_state = &world.crowd.agents[agent_b];
        assert!(agent_b_state.position.x > 0.5);
        assert!((scene.cubes[1].position.x - agent_b_state.position.x).abs() < 1e-4);
        assert!((scene.cubes[1].position.z - agent_b_state.position.z).abs() < 1e-4);

        // Spring chain attached to body_b followed its repaired cube index down to y ≈ 0.5.
        let spring_tip = world.springs[spring_b].positions()[0];
        assert!(
            spring_tip.y < 1.0,
            "spring bound to body_b should follow body_b after earlier cubes were despawned: {spring_tip:?}"
        );
    }

    #[test]
    fn one_second_frame_hitch_does_not_tunnel_through_thin_platform() {
        let mut world = GameWorld::default();
        let mut scene = Scene3d::default();

        // Thin 0.2m static platform centered at y = 2.0 (top surface at y = 2.1, bottom at y = 1.9).
        let (_plat_body, _) = world.spawn_rigid_cube(
            &mut scene,
            Cube {
                position: Vec3::new(0.0, 2.0, 0.0),
                scale: Vec3::new(10.0, 0.2, 10.0),
                ..Cube::default()
            },
            0.0,
        );

        // Fast-falling dynamic box aimed straight at the thin platform.
        let (ball_body, _) = world.spawn_body(
            &mut scene,
            Cube {
                scale: Vec3::splat(0.4),
                ..Cube::default()
            },
            BodyDesc::dynamic_box(Vec3::new(0.0, 4.0, 0.0), Vec3::splat(0.2), 1.0)
                .with_linear_velocity(Vec3::new(0.0, -35.0, 0.0)),
        );

        // Simulate a 1.0-second frame hitch, then let the body settle at 60 Hz.
        world.step(&mut scene, 1.0);
        let post_hitch = world.physics.body(ball_body).unwrap().position;
        assert!(
            post_hitch.y >= 2.1,
            "fast body must not tunnel through 0.2m platform during 1s hitch, got {post_hitch:?}"
        );

        let dt = 1.0 / 60.0;
        for _ in 0..60 {
            world.step(&mut scene, dt);
        }
        let settled = world.physics.body(ball_body).unwrap().position;
        assert!(
            (settled.y - 2.3).abs() < 0.08,
            "body should rest cleanly on top of the 0.2m platform (y ≈ 2.3), got {settled:?}"
        );
    }

    #[test]
    fn replacing_navmesh_replans_active_walking_agents() {
        let mut world = GameWorld::default();
        let mut scene = Scene3d::default();

        // Open grid with no obstacles.
        world.set_nav_grid([-8.0, -8.0], [8.0, 8.0], 1.0, 0.0, &[]);
        let (agent_idx, _) = world.spawn_agent(
            &mut scene,
            Cube {
                position: Vec3::new(-5.0, 0.5, 0.0),
                scale: Vec3::new(0.6, 1.0, 0.6),
                ..Cube::default()
            },
            5.0,
            0.35,
            Some(Vec3::new(5.0, 0.0, 0.0)),
        );

        // Walk partway across the open grid straight along z ≈ 0.
        let dt = 1.0 / 60.0;
        for _ in 0..15 {
            world.step(&mut scene, dt);
        }
        let mid_pos = world.crowd.agents[agent_idx].position;
        assert!(mid_pos.x > -4.5 && mid_pos.x < -1.5);

        // Replace navmesh with a central wall blocking the agent's straight-line path.
        let wall = NavObstacle::new(Vec3::new(-1.0, -0.5, -1.5), Vec3::new(1.0, 2.0, 1.5));
        world.set_nav_grid([-8.0, -8.0], [8.0, 8.0], 1.0, 0.0, &[wall]);
        assert!(
            !world.crowd.agents[agent_idx].path.is_empty(),
            "active walking agent must be replanned immediately when navmesh is replaced"
        );

        let mut max_z_detour = 0.0_f32;
        for _ in 0..180 {
            world.step(&mut scene, dt);
            let pos = world.crowd.agents[agent_idx].position;
            max_z_detour = max_z_detour.max(pos.z.abs());
            assert!(
                !(pos.x.abs() < 0.85 && pos.z.abs() < 1.35),
                "replanned agent should not walk through the newly placed obstacle at {pos:?}"
            );
        }

        let final_pos = world.crowd.agents[agent_idx].position;
        assert!(
            max_z_detour > 1.0,
            "replanned agent should detour around the new obstacle, max_z_detour = {max_z_detour}"
        );
        assert!(
            final_pos.x > 3.0,
            "replanned agent should continue to its destination past the wall, got {final_pos:?}"
        );
    }

    #[test]
    fn despawning_physics_object_preserves_skinned_model_skeleton() {
        use rndr_motion::{Look, Model, SculptMesh, Skin};
        use std::sync::Arc;

        let mut world = GameWorld::default();
        let mut scene = Scene3d {
            camera: OrbitCamera::looking(Vec3::new(0.0, 0.5, 4.0), Vec3::new(0.0, 0.5, 0.0)),
            ..Scene3d::default()
        };

        // 1. Spawn an unrelated physics crate at cube index 0 (off to the side).
        let (unrelated_crate, crate_idx) = world.spawn_rigid_cube(
            &mut scene,
            Cube {
                position: Vec3::new(-5.0, 0.5, 0.0),
                scale: Vec3::ONE,
                ..Cube::default()
            },
            1.0,
        );
        assert_eq!(crate_idx, 0);

        // 2. Load a skinned vendor model whose bone cube sits at cube index 1 (center of view).
        let glb = SculptMesh::cube(1.0).to_glb("vendor", Color::WHITE, Look::default());
        let vendor_model = Arc::new(Model::read(glb).expect("valid vendor GLB"));
        let vendor_bone_idx = scene.cubes.len();
        scene.cubes.push(Cube {
            shape: Shape::Bone,
            position: Vec3::new(0.0, 0.5, 0.0),
            scale: Vec3::ONE,
            ..Cube::default()
        });
        scene.skins.push(Skin {
            model: Arc::clone(&vendor_model),
            bones: vec![vendor_bone_idx],
            morphs: Vec::new(),
        });

        // 3. Spawn a second physics prop whose own cube is used as a bone of a disposable skin.
        let (prop_body, prop_cube_idx) = world.spawn_rigid_cube(
            &mut scene,
            Cube {
                shape: Shape::Bone,
                position: Vec3::new(5.0, 0.5, 0.0),
                scale: Vec3::ONE,
                ..Cube::default()
            },
            0.0,
        );
        scene.skins.push(Skin {
            model: Arc::clone(&vendor_model),
            bones: vec![prop_cube_idx],
            morphs: Vec::new(),
        });

        assert_eq!(scene.skins[0].bones, vec![1]);
        assert_eq!(scene.skins[1].bones, vec![2]);

        // Despawn the unrelated physics crate before the vendor.
        assert!(world.despawn_body(&mut scene, unrelated_crate));
        assert_eq!(scene.cubes.len(), 2);
        assert_eq!(scene.skins.len(), 2);
        assert_eq!(
            scene.skins[0].bones,
            vec![0],
            "vendor skeleton bone index must shift down from 1 to 0"
        );
        assert_eq!(
            scene.skins[1].bones,
            vec![1],
            "second skin bone index must shift down from 2 to 1"
        );
        assert_eq!(scene.cubes[0].shape, Shape::Bone);
        assert_eq!(scene.cubes[0].position, Vec3::new(0.0, 0.5, 0.0));

        // Picking the center of the viewport must still resolve the vendor's skinned mesh at cube 0.
        let hit = scene
            .pick([0.5, 0.5], 1.0)
            .expect("vendor skin should remain valid and pickable after unrelated despawn");
        assert_eq!(hit.cube, 0);

        // Despawning a body whose cube is a bone of skin 1 removes skin 1 instead of binding to a wrong cube.
        assert!(world.despawn_body(&mut scene, prop_body));
        assert_eq!(scene.skins.len(), 1);
        assert_eq!(scene.skins[0].bones, vec![0]);
    }

    #[test]
    fn pausing_after_camera_cut_restores_motion_blur_and_audio_velocity() {
        let mut world = GameWorld::default();
        let mut scene = Scene3d::default();

        // 1. Manual pause immediately after a sequencer shot cut.
        let mut seq = Sequencer::new(1.0);
        seq.add_shot(CameraShot {
            name: "shot_a".into(),
            start: 0.0,
            end: 0.25,
            rail: CameraRail::new(
                vec![Vec3::new(-10.0, 2.0, 10.0), Vec3::new(-9.0, 2.0, 10.0)],
                false,
            ),
            target: CameraTarget::Fixed(Vec3::ZERO),
            fov_start_deg: 45.0,
            fov_end_deg: 45.0,
            focus_distance: None,
            ease: Ease::Linear,
        });
        seq.add_shot(CameraShot {
            name: "shot_b".into(),
            start: 0.25,
            end: 1.0,
            rail: CameraRail::new(
                vec![Vec3::new(20.0, 2.0, 10.0), Vec3::new(23.0, 2.0, 10.0)],
                false,
            ),
            target: CameraTarget::Fixed(Vec3::new(20.0, 0.0, 0.0)),
            fov_start_deg: 45.0,
            fov_end_deg: 45.0,
            focus_distance: None,
            ease: Ease::Linear,
        });
        seq.play();
        world.set_sequencer(seq);

        let dt = 1.0 / 60.0;
        let mut hit_cut = false;
        for _ in 0..25 {
            world.step(&mut scene, dt);
            if world.sequencer.as_ref().unwrap().is_camera_cut() {
                hit_cut = true;
                assert!(
                    scene.camera_cut,
                    "cut frame must keep scene.camera_cut=true so motion blur skips the cut"
                );
                assert_eq!(
                    world.audio.listener.velocity,
                    Vec3::ZERO,
                    "cut frame must suppress audio Doppler velocity"
                );
                // Immediately pause on the cut frame without manually clearing scene.camera_cut.
                world.sequencer.as_mut().unwrap().pause();
                break;
            }
        }
        assert!(hit_cut, "sequencer must have crossed the shot boundary");

        // Next frame under player camera control: smoothly move camera at 6 m/s along +X.
        let base_eye = scene.camera.eye();
        let base_target = scene.camera.target;
        let delta_x = 6.0 * dt;
        scene.camera = OrbitCamera::looking(
            base_eye + Vec3::new(delta_x, 0.0, 0.0),
            base_target + Vec3::new(delta_x, 0.0, 0.0),
        );
        world.step(&mut scene, dt);
        assert!(
            !scene.camera_cut,
            "pausing after a camera cut must clear scene.camera_cut on the next frame so motion blur resumes"
        );
        assert!(
            (world.audio.listener.velocity.x - 6.0).abs() < 0.1,
            "pausing after a camera cut must restore continuous audio listener velocity, got {:?}",
            world.audio.listener.velocity
        );

        // 2. Non-looping sequencer whose cut lands on the final frame (auto-pauses on the cut frame).
        let mut end_cut_seq = Sequencer::new(0.25);
        end_cut_seq.add_shot(CameraShot {
            name: "only_shot".into(),
            start: 0.0,
            end: 0.2,
            rail: CameraRail::new(
                vec![Vec3::new(0.0, 2.0, 8.0), Vec3::new(1.0, 2.0, 8.0)],
                false,
            ),
            target: CameraTarget::Fixed(Vec3::ZERO),
            fov_start_deg: 45.0,
            fov_end_deg: 45.0,
            focus_distance: None,
            ease: Ease::Linear,
        });
        end_cut_seq.add_shot(CameraShot {
            name: "end_tag".into(),
            start: 0.2,
            end: 0.25,
            rail: CameraRail::new(
                vec![Vec3::new(15.0, 2.0, 8.0), Vec3::new(15.0, 2.0, 8.0)],
                false,
            ),
            target: CameraTarget::Fixed(Vec3::new(15.0, 0.0, 0.0)),
            fov_start_deg: 45.0,
            fov_end_deg: 45.0,
            focus_distance: None,
            ease: Ease::Linear,
        });
        end_cut_seq.play();
        world.set_sequencer(end_cut_seq);

        // Step up to t = 0.19s, then jump across the 0.20s cut straight to the 0.25s end (auto-pausing).
        world.step(&mut scene, 0.19);
        world.step(&mut scene, 0.06);
        assert!(!world.sequencer.as_ref().unwrap().playing);
        assert!(scene.camera_cut);

        let end_eye = scene.camera.eye();
        let end_target = scene.camera.target;
        scene.camera = OrbitCamera::looking(
            end_eye + Vec3::new(delta_x, 0.0, 0.0),
            end_target + Vec3::new(delta_x, 0.0, 0.0),
        );
        world.step(&mut scene, dt);
        assert!(
            !scene.camera_cut,
            "auto-pausing on a cut frame must clear scene.camera_cut on the following frame"
        );
        assert!(
            (world.audio.listener.velocity.x - 6.0).abs() < 0.1,
            "auto-pausing on a cut frame must restore audio listener velocity, got {:?}",
            world.audio.listener.velocity
        );
    }

    #[test]
    fn particle_composition_preserves_gameplay_sparks_and_coexists_with_emitters() {
        use rndr_motion::{Spark, Speck};

        let gameplay_spark_a = Spark {
            at: Vec3::new(-2.0, 1.0, 0.0),
            size: 0.25,
            color: Color::rgb(1.0, 0.8, 0.2),
            glow: 0.9,
            speck: Speck::Star,
            turn: 0.2,
        };
        let gameplay_spark_b = Spark {
            at: Vec3::new(2.0, 0.5, 1.0),
            size: 0.18,
            color: Color::rgb(0.6, 0.7, 0.8),
            glow: 0.0,
            speck: Speck::Soft,
            turn: 0.0,
        };

        // 1. Stepping an empty GameWorld must NEVER clear existing gameplay sparks.
        let mut empty_world = GameWorld::default();
        let mut scene = Scene3d::default();
        scene.sparks.push(gameplay_spark_a);
        scene.sparks.push(gameplay_spark_b);

        for _ in 0..10 {
            empty_world.step(&mut scene, 1.0 / 60.0);
        }
        assert_eq!(
            scene.sparks,
            vec![gameplay_spark_a, gameplay_spark_b],
            "stepping an empty GameWorld must leave existing scene.sparks untouched"
        );

        // 2. Active GameWorld emitter coexists with persistent gameplay sparks on a reused Scene3d
        //    without wiping gameplay sparks or leaking stale emitter sparks across frames.
        let mut world = GameWorld::default();
        world.add_emitter(ParticleEmitter::fire(Vec3::new(0.0, 0.2, 0.0)));

        let dt = 1.0 / 60.0;
        for _ in 0..30 {
            world.step(&mut scene, dt);
        }
        let expected_emitter_count = {
            let mut probe = Vec::new();
            world.emit_sparks(&mut probe);
            probe.len()
        };
        assert!(
            expected_emitter_count > 0,
            "fire emitter should have active sparks"
        );
        assert_eq!(
            scene.sparks.len(),
            2 + expected_emitter_count,
            "scene.sparks must hold exactly the 2 gameplay sparks plus live emitter sparks (no stale leaks)"
        );
        assert_eq!(scene.sparks[0], gameplay_spark_a);
        assert_eq!(scene.sparks[1], gameplay_spark_b);

        // 3. When the emitter is disabled and its particles expire, dead emitter sparks are
        //    removed cleanly while the gameplay sparks remain intact.
        world.particles.emitter_mut(0).unwrap().enabled = false;
        for _ in 0..180 {
            world.step(&mut scene, dt);
        }
        assert_eq!(
            scene.sparks,
            vec![gameplay_spark_a, gameplay_spark_b],
            "expired emitter sparks must clear without touching external gameplay sparks"
        );
    }

    #[test]
    fn game_world_integrates_with_play_and_player_shared_update_path() {
        use crate::Level;
        use std::cell::RefCell;
        use std::rc::Rc;

        let level = Level::new();

        let world = Rc::new(RefCell::new(GameWorld::default()));
        let overlay_body;
        let overlay_agent;
        {
            let mut w = world.borrow_mut();
            w.set_nav_grid([-8.0, -8.0], [8.0, 8.0], 1.0, 0.0, &[]);
            w.add_emitter(ParticleEmitter::fire(Vec3::new(3.0, 0.2, 0.0)));
            overlay_body = w.spawn_overlay_body(
                Cube {
                    scale: Vec3::ONE,
                    ..Cube::default()
                },
                BodyDesc::dynamic_box(Vec3::new(-3.0, 2.5, 0.0), Vec3::splat(0.5), 1.0),
            );
            overlay_agent = w.spawn_overlay_agent(
                Cube {
                    position: Vec3::new(-4.0, 0.5, 3.0),
                    scale: Vec3::new(0.6, 1.0, 0.6),
                    ..Cube::default()
                },
                5.0,
                0.35,
                Some(Vec3::new(4.0, 0.0, 3.0)),
            );
            let mut seq = Sequencer::new(1.0);
            seq.add_event(SequenceEvent::new(0.15, "ambient_cue", "torch_lit"));
            seq.play();
            w.set_sequencer(seq);
            w.add_sound(SpatialSource::sine_tone(
                440.0,
                2.0,
                48_000,
                Vec3::new(3.0, 1.0, 0.0),
            ));
        }

        let fired_cues = Rc::new(RefCell::new(Vec::new()));
        let cues_sink = Rc::clone(&fired_cues);
        let world_events = Rc::clone(&world);
        let player = GameWorld::attach_to_player(Rc::clone(&world), level.play("Shared"))
            .each_step(move |_play| {
                cues_sink
                    .borrow_mut()
                    .extend(world_events.borrow().last_events().iter().cloned());
            });

        let mut rehearsal = player.rehearse();
        let base_cube_count = rehearsal.game().scene().cubes.len();
        // Have the Play hero jump and run so Play emits gameplay dust sparks alongside GameWorld fire.
        rehearsal.press(0, "jump");
        rehearsal.hold(0, "right");
        rehearsal.wait(0.8);
        rehearsal.let_go(0);

        let play_only = rehearsal.game().scene();
        let composed = rehearsal.scene();

        // Composed scene preserves all Play cubes and appends the 2 GameWorld overlay cubes.
        assert_eq!(composed.cubes.len(), base_cube_count + 2);
        // GameWorld sparks coexist with Play's sparks (never wiped, strictly more than play-only).
        assert!(
            composed.sparks.len() > play_only.sparks.len(),
            "composed scene should include GameWorld emitter sparks alongside Play sparks ({} vs {})",
            composed.sparks.len(),
            play_only.sparks.len()
        );
        // Overlay rigid body settled onto y = 0 floor, overlay crowd agent advanced toward +X.
        let w = world.borrow();
        let body_y = w.physics.body(overlay_body).unwrap().position.y;
        assert!(
            (body_y - 0.5).abs() < 0.08,
            "overlay physics body should settle on floor during Player loop, got y = {body_y}"
        );
        let agent_x = w.crowd.agents[overlay_agent].position.x;
        assert!(
            agent_x > -2.5,
            "overlay crowd agent should walk toward goal during Player loop, got x = {agent_x}"
        );
        assert!(
            (composed.post.grain_time - w.time()).abs() < 1e-4 && w.time() > 0.5,
            "composed scene grain_time should match shared GameWorld simulation time"
        );
        assert!(
            fired_cues.borrow().iter().any(|e| e.name == "ambient_cue"),
            "sequencer cues should fire through the shared Player update path"
        );
    }

    #[test]
    fn fixed_keyboard_pair_rehearsal_and_pair_solves_enforce_focus_and_neutral_relink() {
        use crate::Level;
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut level = Level::new();
        level.start_at([-1.5, 0.0, 0.0]);
        let p1 = level.hero();
        let p2 = level.add_hero([1.5, 0.0, 0.0]);

        let log: Rc<RefCell<Vec<rndr_motion::PairSolve>>> = Rc::new(RefCell::new(Vec::new()));
        let log_sink = Rc::clone(&log);

        let player = level
            .play("Sparring")
            .fixed_keyboard_pair()
            .each_step(move |play| {
                log_sink.borrow_mut().extend_from_slice(play.pair_solves());
            });

        let mut r = player.rehearse_keys();
        // Starts unfocused -> unlinked on initial frames.
        assert!(!r.game().keyboard_pair());

        // Focus transition frame is interrupted -> still unlinked.
        r.window_event(true);
        assert!(!r.game().keyboard_pair());

        // First clean focused neutral poll arms neutral; second links keyboard pair.
        r.keyboard().frame();
        assert!(!r.game().keyboard_pair());
        r.keyboard().frame();
        assert!(
            r.game().keyboard_pair(),
            "fixed keyboard pair should link after a valid neutral poll"
        );

        // Verify consecutive step numbering, stable hero IDs, grounding, clearance, and open lane.
        let before_move = r.game().feet_of(p1).unwrap();
        r.keyboard().hold("d").expect("hold P1 right");
        r.keyboard().wait(80);
        assert!(
            r.game().feet_of(p1).unwrap().distance(before_move) > 0.05,
            "linked P1 should respond to WASD keys"
        );

        // Blur while holding "d": immediately unlinks and HeldKeys is cleared on blur.
        r.window_event(false);
        assert!(!r.game().keyboard_pair(), "blur must unlink keyboard pair");
        let after_blur = r.game().feet_of(p1).unwrap();
        // Simulate a key still held / repeated across blur into refocus.
        r.keyboard().hold("d").expect("hold P1 right while blurred");
        r.keyboard().wait(40);
        assert!(!r.game().keyboard_pair());
        // Solver keeps advancing even while unlinked (measurement separate from input linkage).
        let steps_during_blur = r.game().completed_steps();
        assert!(steps_during_blur > 0);

        // Refocus while "d" is STILL held: interrupted on focus frame, then still unlinked because key is held!
        r.window_event(true);
        assert!(!r.game().keyboard_pair());
        r.keyboard().frame();
        assert!(
            !r.game().keyboard_pair(),
            "holding a key across blur/refocus must block re-linking until a neutral poll"
        );
        r.keyboard().wait(40);
        assert!(
            !r.game().keyboard_pair(),
            "continued held key after refocus must stay unlinked"
        );
        // Controls must have been suppressed while unlinked (p1 coasts to stop, doesn't keep accelerating away).
        let still_held_pos = r.game().feet_of(p1).unwrap();
        assert!(
            still_held_pos.distance(after_blur) < 0.25,
            "controls must be suppressed while unlinked"
        );

        // Release the held key: release() runs one clean neutral poll (arming neutral, still unlinked),
        // and the next clean poll re-links!
        r.keyboard().release("d").expect("release P1 right");
        assert!(
            !r.game().keyboard_pair(),
            "release frame records neutral before re-linking on the next valid poll"
        );
        r.keyboard().frame();
        assert!(
            r.game().keyboard_pair(),
            "releasing held key for a neutral poll must allow re-linking on the next valid poll"
        );

        // Active question invalidates linkage and requires a neutral poll after dismissal.
        r.change(|play| play.ask("Ready?", &["Yes", "No"]));
        r.keyboard().frame();
        assert!(
            !r.game().keyboard_pair(),
            "active question must invalidate fixed keyboard pair linkage"
        );
        r.change(|play| {
            play.take_question();
        });
        r.keyboard().frame();
        assert!(!r.game().keyboard_pair());
        r.keyboard().frame();
        assert!(
            r.game().keyboard_pair(),
            "clearing question should re-link after a neutral poll"
        );

        // Pause (Escape) clears neutral so resuming requires a fresh neutral poll before re-linking.
        // `key("Escape")` runs press (closes pause dialog) + release (first resumed poll: neutral, still unlinked).
        r.keyboard().key("Escape").expect("open pause dialog");
        r.keyboard().key("Escape").expect("close pause dialog");
        assert!(
            !r.game().keyboard_pair(),
            "first poll after unpausing must be neutral before re-linking"
        );
        r.keyboard().frame();
        assert!(
            r.game().keyboard_pair(),
            "second clean poll after unpausing should re-link"
        );

        // Check all recorded PairSolve snapshots across the entire run for strict consecutive step order.
        let all_solves = log.borrow();
        assert!(!all_solves.is_empty());
        for pair in all_solves.windows(2) {
            assert_eq!(
                pair[1].step,
                pair[0].step + 1,
                "completed PairSolve step numbers must be strictly consecutive with no silent renumbering"
            );
        }
        let last = all_solves.last().unwrap();
        assert_eq!(last.ids, [p1, p2]);
        assert!(last.grounded.iter().all(|&g| g));
        assert!(last.clear.iter().all(|&c| c));
        assert!(last.lane);
        assert_eq!(last.step, r.game().completed_steps());
    }
}
