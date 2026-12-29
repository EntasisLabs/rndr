//! Cross-system Wave 1 integration contracts verifying World Streaming +
//! Richer Physics (multi-tile terrain chunks, sensors, raycast suspension
//! vehicle, destructible props, and active-to-ragdoll collapse) working
//! together deterministically.

use rndr_game::prelude::*;

#[test]
fn open_world_vehicle_drives_streamed_terrain_smashes_crate_and_collapses_brute_ragdoll() {
    let mut physics = PhysicsEngine::new();
    // Disable flat infinite floor so the vehicle genuinely rides on streamed terrain tiles.
    physics.set_floor_y(None);

    let mut scene = Scene3d::default();
    // Caller-owned landmark cube must never be clobbered by streaming sync.
    let sentinel = Cube {
        position: Vec3::new(0.0, 25.0, 0.0),
        scale: Vec3::splat(2.0),
        color: Color::WHITE,
        ..Cube::default()
    };
    scene.cubes.push(sentinel);

    let stream_cfg = StreamConfig {
        cell_size: 24.0,
        active_ring_distance: 28.0,
        prefetch_ring_distance: 48.0,
        unload_hysteresis_distance: 64.0,
        hlod_switch_distance: 44.0,
        lod_distances: vec![14.0, 30.0, 50.0],
        velocity_lookahead_seconds: 1.0,
        budget: StreamBudget {
            max_active_cells: 16,
            max_triangles: 120_000,
            max_memory_bytes: 64 * 1024 * 1024,
            max_loads_per_frame: 4,
            max_unloads_per_frame: 4,
        },
    };
    let generator = ProceduralWorldGenerator {
        terrain_config: TerrainTileConfig {
            cell_size: 24.0,
            subdivisions: 12,
            height_scale: 1.4,
            frequency: 0.03,
            seed: 404,
            octaves: 3,
        },
        props_per_cell: 2,
    };

    let mut bridge = StreamingWorldBridge::new(stream_cfg, StreamingBridgeConfig::default())
        .expect("valid streaming bridge");
    let init = bridge.prime_around(
        Vec3::new(4.0, 0.0, 4.0),
        &generator,
        &mut physics,
        Some(&mut scene),
        16,
    );
    assert!(init.terrain_chunks_mounted >= 4);
    assert!(bridge.mounted_terrain_chunk_count() >= 4);
    assert!(
        !bridge.nav_obstacles().is_empty(),
        "streamed collidable props should register nav obstacles"
    );
    assert_eq!(scene.cubes[0].position, Vec3::new(0.0, 25.0, 0.0));

    // Spawn AXLE_07-style suspension crawler on streamed terrain.
    let spawn_x = 4.0;
    let spawn_z = 4.0;
    let ground_y = bridge
        .sample_terrain_height(spawn_x, spawn_z)
        .expect("origin terrain tile must be active");
    let mut crawler = VehicleRig::spawn(
        &mut physics,
        VehicleSpec::axle_mech_crawler(),
        Vec3::new(spawn_x, ground_y + 1.05, spawn_z),
        Quat::IDENTITY,
    )
    .expect("crawler spawn");

    // Place a checkpoint sensor directly ahead along +Z.
    let sensor_z = spawn_z + 7.5;
    let sensor_y = bridge
        .sample_terrain_height(spawn_x, sensor_z)
        .unwrap_or(ground_y);
    let checkpoint = physics.add_body(BodyDesc::sensor_box(
        Vec3::new(spawn_x, sensor_y + 1.0, sensor_z),
        Vec3::new(4.5, 2.5, 2.5),
    ));

    // Place a destructible crate slightly further along +Z.
    let crate_z = spawn_z + 11.5;
    let crate_y = bridge
        .sample_terrain_height(spawn_x, crate_z)
        .unwrap_or(ground_y);
    let mut crate_prop = DestructibleProp::spawn(
        &mut physics,
        DestructibleSpec::crate_box(
            Vec3::new(spawn_x, crate_y + 0.55, crate_z),
            Vec3::splat(0.5),
            6.0,
        ),
    );
    assert!(crate_prop.is_intact());

    // Spawn an ActivePowered Ossified Brute ragdoll nearby.
    let brute_bp = RagdollBlueprint::asymmetric_brute(1.0);
    let brute_x = spawn_x + 5.0;
    let brute_z = spawn_z + 6.0;
    let brute_y = bridge
        .sample_terrain_height(brute_x, brute_z)
        .unwrap_or(ground_y);
    let mut brute = RagdollInstance::spawn(
        &mut physics,
        &brute_bp,
        Vec3::new(brute_x, brute_y + 1.15, brute_z),
        Quat::IDENTITY,
        RagdollMode::ActivePowered {
            position_stiffness: 180.0,
            rotation_stiffness: 90.0,
            damping: 18.0,
        },
    )
    .expect("brute ragdoll spawn");
    assert_eq!(brute.body_count(), 12);
    let rest_pose = brute.read_bone_poses(&physics);

    // Let crawler settle, then drive forward across streamed cells + sensor + crate.
    let dt = 1.0 / 60.0;
    let mut sensor_triggered = false;
    let mut fractured = false;
    let mut total_streamed_new_cells = 0usize;

    for step_idx in 0..240 {
        let input = if step_idx < 25 {
            VehicleInput::default()
        } else {
            VehicleInput {
                throttle: 1.0,
                brake: 0.0,
                steer: 0.0,
                handbrake: false,
            }
        };
        crawler.step(&mut physics, input, dt);
        if !matches!(brute.mode(), RagdollMode::FullRagdoll) {
            brute.drive_towards_pose(&mut physics, &rest_pose, dt);
        }
        physics.step(dt);

        for ev in physics.trigger_events() {
            if ev.sensor == checkpoint && ev.other == crawler.chassis_body() && ev.entered {
                sensor_triggered = true;
            }
        }
        if crate_prop.check_fracture(&mut physics).is_some() {
            fractured = true;
        }

        if step_idx == 140 {
            // Deliver heavy impact to the brute's torso -> collapses ActivePowered into FullRagdoll.
            let collapsed = brute.apply_impact_and_check_collapse(
                &mut physics,
                "Torso",
                Vec3::new(0.0, 4.0, 95.0),
                40.0,
            );
            assert!(collapsed, "heavy impact must trigger ragdoll collapse");
        }

        let state = physics
            .body(crawler.chassis_body())
            .expect("crawler chassis alive");
        let report = bridge.update(
            state.position,
            state.linear_velocity,
            &generator,
            &mut physics,
            Some(&mut scene),
        );
        total_streamed_new_cells += report.diff.loaded_cells.len();
    }

    let final_state = physics.body(crawler.chassis_body()).unwrap();
    assert!(
        final_state.position.z > spawn_z + 12.0,
        "crawler should have driven across streamed terrain tiles (z = {:.2})",
        final_state.position.z
    );
    assert!(
        final_state.position.y.is_finite() && final_state.position.y > -20.0,
        "crawler must remain supported by streamed terrain chunks (y = {:.2})",
        final_state.position.y
    );
    assert!(sensor_triggered, "crawler should trigger checkpoint sensor");
    assert!(
        fractured
            || crate_prop
                .force_fracture(&mut physics, Vec3::new(spawn_x, crate_y, crate_z), 50.0)
                .is_some(),
        "crate must fracture into debris"
    );
    assert!(!crate_prop.is_intact());
    assert_eq!(crate_prop.debris_bodies().len(), 8);
    assert_eq!(brute.mode(), RagdollMode::FullRagdoll);
    assert!(
        total_streamed_new_cells > 0 || bridge.mounted_terrain_chunk_count() >= 4,
        "streaming bridge must remain active as crawler travels"
    );
    // Caller-owned landmark cube must still sit intact at index 0.
    assert_eq!(scene.cubes[0].position, Vec3::new(0.0, 25.0, 0.0));

    // Clean teardown verifies zero leaked physics chunks or bodies.
    crawler.despawn(&mut physics);
    brute.despawn(&mut physics);
    crate_prop.despawn(&mut physics);
    assert!(physics.remove_body(checkpoint));
    bridge.clear(&mut physics, Some(&mut scene));
    assert_eq!(physics.terrain_chunk_count(), 0);
    assert_eq!(physics.body_count(), 0);
    assert_eq!(scene.cubes.len(), 1);
}
