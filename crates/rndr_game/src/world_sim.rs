//! High-level unified game world runtime combining physics, navmesh crowd AI,
//! particles, secondary spring motion, level sequencer, and 3D spatial audio.

use rndr_motion::glam::{Quat, Vec3};
use rndr_motion::{
    AudioListener, BodyId, CrowdSim, Cube, Frustum, LocalLight, NavAgent, NavMesh, NavObstacle,
    ParticleEmitter, ParticleSystem, PhysicsWorld, RayHit, ReverbConfig, RigidBody, Scene3d,
    SequenceEvent, Sequencer, Shape, SourceId, SpatialMixer, SpatialSource, SpringChain, Terrain,
};

/// Default audio output sample rate in Hz used by [`GameWorld::default`].
const DEFAULT_AUDIO_SAMPLE_RATE: u32 = 48_000;

/// Minimum squared horizontal speed required before updating an agent cube's facing yaw.
const AGENT_YAW_SPEED_SQ_EPS: f32 = 1e-4;

/// Unified simulation runtime that coordinates rigid-body physics, navigation-mesh
/// crowd AI, GPU-free particle emitters, 3D spatial audio, cinematic sequencing,
/// and secondary spring chains against a [`Scene3d`].
///
/// Each subsystem remains publicly accessible for direct tuning while [`GameWorld`]
/// maintains object bindings and drives synchronized frame updates in [`Self::step`].
#[derive(Clone, Debug)]
pub struct GameWorld {
    /// Rigid-body dynamics, contact solver, and spatial ray/sweep query world.
    pub physics: PhysicsWorld,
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
    last_camera_pos: Option<Vec3>,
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
            physics: PhysicsWorld::new(),
            nav: None,
            crowd: CrowdSim::new(),
            particles: ParticleSystem::new(),
            audio: SpatialMixer::new(audio_sample_rate),
            sequencer: None,
            springs: Vec::new(),
            body_links: Vec::new(),
            agent_links: Vec::new(),
            last_camera_pos: None,
            time: 0.0,
        }
    }

    /// Attaches `terrain` to `scene.terrain` and builds a slope-filtered [`NavMesh`]
    /// over it using `nav_cell_size`, `max_slope`, and static `obstacles`.
    ///
    /// [`Self::physics`]'s [`PhysicsWorld::floor_y`] is left untouched so callers can
    /// keep or disable the infinite flat floor plane as needed.
    pub fn set_terrain(
        &mut self,
        scene: &mut Scene3d,
        terrain: Terrain,
        nav_cell_size: f32,
        max_slope: f32,
        obstacles: &[NavObstacle],
    ) {
        let nav = NavMesh::from_terrain(&terrain, nav_cell_size, max_slope, obstacles);
        scene.terrain = Some(terrain);
        self.nav = Some(nav);
    }

    /// Builds a uniform flat grid [`NavMesh`] on plane `y` spanning `min_xz..=max_xz`,
    /// carving out cells that overlap any entry in `obstacles`.
    pub fn set_nav_grid(
        &mut self,
        min_xz: [f32; 2],
        max_xz: [f32; 2],
        cell_size: f32,
        y: f32,
        obstacles: &[NavObstacle],
    ) {
        self.nav = Some(NavMesh::from_grid(min_xz, max_xz, cell_size, y, obstacles));
    }

    /// Spawns a visual [`Cube`] in `scene.cubes` paired with a matching box [`RigidBody`]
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
        let mut body = if mass.is_finite() && mass > 0.0 {
            RigidBody::dynamic_box(cube.position, half_extents, mass)
        } else {
            RigidBody::static_box(cube.position, half_extents)
        };
        body.rotation = cube.rotation;

        let cube_idx = scene.cubes.len();
        scene.cubes.push(cube);
        let body_id = self.physics.add_body(body);
        self.body_links.push((body_id, cube_idx));
        (body_id, cube_idx)
    }

    /// Spawns a visual sphere ([`Shape::Sphere`]) in `scene.cubes` paired with a matching
    /// spherical [`RigidBody`] in [`Self::physics`], returning `(body_id, cube_index)`.
    ///
    /// The sphere collider uses half-width `cube.scale.abs().max_element() * 0.5`.
    /// When `mass` is finite and strictly positive, a dynamic sphere is created;
    /// otherwise a static sphere is created.
    pub fn spawn_rigid_sphere(
        &mut self,
        scene: &mut Scene3d,
        mut cube: Cube,
        mass: f32,
    ) -> (BodyId, usize) {
        cube.shape = Shape::Sphere;
        let extent = cube.scale.abs().max_element() * 0.5;
        let mut body = if mass.is_finite() && mass > 0.0 {
            RigidBody::dynamic_sphere(cube.position, extent, mass)
        } else {
            RigidBody::static_sphere(cube.position, extent)
        };
        body.rotation = cube.rotation;

        let cube_idx = scene.cubes.len();
        scene.cubes.push(cube);
        let body_id = self.physics.add_body(body);
        self.body_links.push((body_id, cube_idx));
        (body_id, cube_idx)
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
        self.agent_links.push((agent_idx, cube_idx));
        (agent_idx, cube_idx)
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

    /// Appends a secondary-motion [`SpringChain`] to [`Self::springs`] and returns its index.
    pub fn add_spring(&mut self, chain: SpringChain) -> usize {
        let idx = self.springs.len();
        self.springs.push(chain);
        idx
    }

    /// Appends a dynamic [`LocalLight`] to `scene.lights`.
    pub fn add_light(scene: &mut Scene3d, light: LocalLight) {
        scene.lights.push(light);
    }

    /// Casts a ray from `origin` along `direction` up to `max_dist` against [`Self::physics`].
    pub fn raycast(&self, origin: Vec3, direction: Vec3, max_dist: f32) -> Option<RayHit> {
        self.physics.raycast(origin, direction, max_dist)
    }

    /// Returns indices of [`Scene3d::cubes`] intersecting the camera's view frustum for
    /// viewport `aspect` ratio, delegating to [`Frustum::cull_scene_cubes`].
    pub fn visible_cubes(&self, scene: &Scene3d, aspect: f32) -> Vec<usize> {
        Frustum::cull_scene_cubes(scene, aspect)
    }

    /// Advances all active subsystems by `dt` seconds and synchronizes results onto `scene`.
    ///
    /// Non-finite or non-positive `dt` values are ignored and return an empty event list.
    /// Otherwise this method:
    /// 1. Advances simulation [`Self::time`].
    /// 2. Steps [`Self::physics`] and copies rigid-body transforms to linked `scene.cubes`.
    /// 3. Steps [`Self::crowd`] against [`Self::nav`] (if present) and syncs linked agent
    ///    cube positions and movement-facing yaw rotations.
    /// 4. Steps [`Self::particles`], refreshes `scene.sparks` via [`ParticleSystem::emit_sparks`].
    /// 5. Steps [`Self::sequencer`] (if present), applies camera and scalar tracks onto `scene`,
    ///    and collects any fired [`SequenceEvent`]s.
    /// 6. Updates [`SpatialMixer::listener`] from `scene.camera` and its finite-difference
    ///    velocity since the previous step.
    /// 7. Advances `scene.post.grain_time` and (when present) terrain foliage `wind_time`.
    pub fn step(&mut self, scene: &mut Scene3d, dt: f32) -> Vec<SequenceEvent> {
        if !dt.is_finite() || dt <= 0.0 {
            return Vec::new();
        }

        self.time += dt;

        // 1. Physics integration and transform synchronization.
        self.physics.step(dt);
        self.physics.sync_to_scene(scene, &self.body_links);

        // 2. NavMesh crowd steering and visual agent cube synchronization.
        if let Some(nav) = &self.nav {
            self.crowd.step(nav, dt);
            for &(agent_idx, cube_idx) in &self.agent_links {
                if let (Some(agent), Some(cube)) = (
                    self.crowd.agents.get(agent_idx),
                    scene.cubes.get_mut(cube_idx),
                ) {
                    let half_height = cube.scale.y.abs() * 0.5;
                    cube.position = Vec3::new(
                        agent.position.x,
                        agent.position.y + half_height,
                        agent.position.z,
                    );
                    let horiz_speed_sq =
                        agent.velocity.x * agent.velocity.x + agent.velocity.z * agent.velocity.z;
                    if horiz_speed_sq > AGENT_YAW_SPEED_SQ_EPS {
                        let yaw = agent.velocity.x.atan2(agent.velocity.z);
                        cube.rotation = Quat::from_rotation_y(yaw);
                    }
                }
            }
        }

        // 3. Particle simulation and billboard spark emission.
        self.particles.step(dt);
        scene.sparks.clear();
        self.particles.emit_sparks(&mut scene.sparks);

        // 4. Sequencer playback, camera/scalar application, and cue collection.
        let fired_events = if let Some(sequencer) = self.sequencer.as_mut() {
            let fired = sequencer.step(dt);
            sequencer.apply_to_scene(scene);
            fired
        } else {
            Vec::new()
        };

        // 5. Spatial audio listener tracking (using post-sequencer camera pose).
        let cam_pos = scene.camera.eye();
        let cam_velocity = match self.last_camera_pos {
            Some(prev) if prev.is_finite() && cam_pos.is_finite() => (cam_pos - prev) / dt,
            _ => Vec3::ZERO,
        };
        self.last_camera_pos = cam_pos.is_finite().then_some(cam_pos);
        self.audio.listener = AudioListener::from_camera(&scene.camera, cam_velocity);

        // 6. Post-process film grain phase and terrain foliage wind phase.
        scene.post.grain_time = self.time;
        if let Some(foliage) = scene.terrain.as_mut().and_then(|t| t.foliage.as_mut()) {
            foliage.wind_time = self.time;
        }

        fired_events
    }

    /// Renders interleaved stereo PCM (`[L0, R0, L1, R1, ...]`) from [`Self::audio`]
    /// into `out_stereo`.
    pub fn mix_audio(&mut self, out_stereo: &mut [f32]) {
        self.audio.mix_frame(out_stereo);
    }

    /// Returns the total elapsed simulation time in seconds accumulated by [`Self::step`].
    pub fn time(&self) -> f32 {
        self.time
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rndr_core::Color;
    use rndr_motion::{
        CameraRail, CameraShot, CameraTarget, Ease, Foliage, OrbitCamera, SpringConfig,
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
        assert_eq!(hit.body, sphere_body);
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
}
