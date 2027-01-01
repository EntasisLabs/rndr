//! Wave 4 cross-wave integration contract tests for the Open-World Production Engine epic.
//!
//! Proves end-to-end interoperability across:
//! - **Wave 1** (`rndr_game`): multi-tile terrain streaming (`StreamingWorldBridge`),
//!   richer physics (`ColliderShape::{ConvexHull, Compound}`, sensors, raycast suspension
//!   `VehicleRig`, `DestructibleProp` 8-shard fracture, and active-to-ragdoll `RagdollInstance`).
//! - **Wave 2** (`rndr_pipeline` + `rndr_character`): `GeometrySource::Multires`,
//!   2×2 RGSS supersampled bake (`BakeStageSpec { supersample: 2, .. }`), conformal
//!   rotated-skyline UV packing, MikkTSpace-style vertex tangents, Forsyth vertex-cache
//!   optimization, `PbrExtensions` GLB round-trip, and `StreamingAssetBundle` collision proxies.
//! - **Wave 3** (`rndr_motion` + `rndr_render`): headless Vulkan rendering of the streamed
//!   open-world scene + `PbrExtensions` GLB with `LightProbe::sky_ground`,
//!   `VolumetricAtmosphere::open_world_epic()`, PCSS `soft_penumbra`, and 16-phase Halton TAA,
//!   plus deterministic Fold baseline comparison and reset.

use glam::{Quat, Vec3};
use rndr_character::{Character, PbrExtensions};
use rndr_core::Color;
use rndr_game::{
    BodyDesc, ColliderShape, DestructibleProp, DestructibleSpec, PhysicsEngine,
    ProceduralWorldGenerator, RagdollBlueprint, RagdollInstance, RagdollMode, Scene3d,
    StreamBudget, StreamConfig, StreamingBridgeConfig, StreamingWorldBridge, TerrainTileConfig,
    VehicleInput, VehicleRig, VehicleSpec,
};
use rndr_motion::Model;
use rndr_pipeline::{
    compute_uv_stretch, compute_vertex_tangents, optimize_vertex_cache,
    unwrap_and_pack_uvs_with_options, AssetPipeline, AssetRecipe, BakeStageSpec,
    CreatureMaterialSpec, FullPipelineExecutor, GeometrySource, HalfEdgeMesh, LodStageSpec,
    MaterialStageSpec, MultiresAlphaKind, MultiresStampSpec, PbrSurfaceHints, PipelineCache,
    ProxyBuildConfig, RetopoStageSpec, RigStageSpec, UvPackOptions, UvPackingMode, UvUnwrapConfig,
};

fn build_multires_carapace_recipe(name: &str, texture_size: u32, rigged: bool) -> AssetRecipe {
    let base_mesh = HalfEdgeMesh::box_mesh(Vec3::splat(0.45));
    let stamps = vec![
        MultiresStampSpec {
            level: 1,
            center: Vec3::new(0.0, 0.45, 0.0),
            extent: 0.36,
            strength: 0.06,
            alpha: MultiresAlphaKind::SoftDome,
        },
        MultiresStampSpec {
            level: 1,
            center: Vec3::new(0.45, 0.0, 0.0),
            extent: 0.30,
            strength: 0.045,
            alpha: MultiresAlphaKind::RivetRing,
        },
    ];

    let mut recipe = AssetRecipe::new(
        name,
        GeometrySource::Multires {
            base_mesh,
            subdivision_levels: 1,
            stamps,
            strokes: Vec::new(),
        },
    );
    recipe.retopo = RetopoStageSpec {
        enabled: true,
        target_triangles: 64,
        uv_angle_threshold_deg: 55.0,
        uv_gutter_px: 2,
        uv_atlas_size: 128,
    };
    recipe.bake = BakeStageSpec {
        enabled: true,
        texture_width: texture_size,
        texture_height: texture_size,
        cage_offset: 0.06,
        max_ray_distance: 0.30,
        ao_samples: 8,
        thickness_samples: 4,
        dilation_px: 2,
        supersample: 2,
        ..BakeStageSpec::default()
    };
    recipe.material = MaterialStageSpec {
        preset_name: "cobalt_axle_mech".to_owned(),
        revision_tag: 1,
        ..MaterialStageSpec::default()
    };
    recipe.rig = RigStageSpec {
        enabled: rigged,
        template_name: "asymmetric_mech".to_owned(),
        scale: 1.0,
        revision_tag: 1,
    };
    recipe.lods = LodStageSpec {
        ratios: vec![1.0, 0.6],
        distances: vec![14.0, 42.0],
        preserve_material_boundaries: true,
        preserve_uv_seams: true,
    };
    recipe
}

fn open_world_stream_config() -> (StreamConfig, ProceduralWorldGenerator) {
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
    (stream_cfg, generator)
}

#[test]
fn epic_streaming_physics_vehicle_ragdoll_and_pipeline_bundle_contract() {
    // -------------------------------------------------------------------------
    // 1. Wave 2: Multires sculpt + 2x2 RGSS bake + rotated-skyline UVs + PBR extensions
    // -------------------------------------------------------------------------
    let pbr_ext = PbrExtensions {
        clearcoat_factor: 0.85,
        clearcoat_roughness: 0.14,
        sheen_color: [0.38, 0.46, 0.62],
        sheen_roughness: 0.42,
        anisotropy_strength: 0.60,
        anisotropy_rotation: 0.48,
        subsurface_strength: 0.35,
        subsurface_color: [0.88, 0.28, 0.16],
        subsurface_extent: 0.04,
    };

    let recipe = build_multires_carapace_recipe("epic_axle_carapace", 64, true);
    let executor = FullPipelineExecutor::new().with_material(
        CreatureMaterialSpec::new("EpicCarapace", Color::WHITE, 0.35, 0.22)
            .with_extensions(pbr_ext),
    );
    let mut cache = PipelineCache::new();
    let compiled = AssetPipeline::compile(&recipe, &mut cache, &executor)
        .expect("multires 2x2 RGSS pipeline compile should succeed");
    assert_eq!(compiled.report.stages_executed().len(), 7);

    // Explicitly verify conformal rotated-skyline UV packing, vertex cache optimization,
    // and MikkTSpace-style tangents on the compiled low-poly mesh.
    let low_bake = compiled.low_poly.to_bake_tri_mesh();
    let unwrapped = unwrap_and_pack_uvs_with_options(
        &low_bake,
        &[],
        &UvPackOptions {
            base: UvUnwrapConfig {
                angle_threshold_deg: 55.0,
                gutter_px: 2,
                atlas_size: 128,
                split_by_material: true,
            },
            conformal_iterations: 4,
            packing_mode: UvPackingMode::RotatedSkyline,
        },
    )
    .expect("rotated-skyline UV packing should succeed");
    assert!(!unwrapped.charts.is_empty());
    let stretch = compute_uv_stretch(&unwrapped.mesh);
    assert!(
        stretch.is_finite() && stretch >= 1.0,
        "invalid UV stretch: {stretch}"
    );

    let optimized = optimize_vertex_cache(&unwrapped.mesh.indices, unwrapped.mesh.positions.len());
    assert_eq!(optimized.len(), unwrapped.mesh.indices.len());
    for &idx in &optimized {
        assert!(
            (idx as usize) < unwrapped.mesh.positions.len(),
            "out-of-bounds optimized vertex index: {idx}"
        );
    }

    let tangents = compute_vertex_tangents(
        &unwrapped.mesh.positions,
        &unwrapped.mesh.normals,
        &unwrapped.mesh.uvs,
        &optimized,
    );
    assert_eq!(tangents.len(), unwrapped.mesh.positions.len());
    for (t, n) in tangents.iter().zip(&unwrapped.mesh.normals) {
        let tv = Vec3::new(t[0], t[1], t[2]);
        assert!(tv.is_finite(), "non-finite tangent: {t:?}");
        assert!(
            (tv.length() - 1.0).abs() < 1e-3,
            "non-unit tangent length: {}",
            tv.length()
        );
        assert!(
            tv.dot(n.normalize_or(Vec3::Y)).abs() < 1e-3,
            "tangent not orthogonal to normal"
        );
        assert!(t[3] == 1.0 || t[3] == -1.0, "invalid handedness: {}", t[3]);
    }

    // -------------------------------------------------------------------------
    // 2. StreamingAssetBundle + GLB round-trip with intact PbrExtensions
    // -------------------------------------------------------------------------
    let bundle =
        compiled.to_streaming_bundle(&ProxyBuildConfig::default(), PbrSurfaceHints::from(pbr_ext));
    assert_eq!(bundle.name, recipe.name);
    assert!(!bundle.lods.is_empty());
    for entry in &bundle.lods {
        assert!(entry.triangle_count > 0);
        assert!(entry.vertex_count > 0);
        assert!(entry.acmr_before.is_finite() && entry.acmr_after.is_finite());
        assert!(
            entry.acmr_after <= entry.acmr_before + 1e-3,
            "vertex cache optimization regressed: before={} after={}",
            entry.acmr_before,
            entry.acmr_after
        );
    }

    assert!(
        bundle.collision_proxy.convex_hull.points.len() >= 4,
        "convex hull proxy must have >= 4 points, got {}",
        bundle.collision_proxy.convex_hull.points.len()
    );
    assert!(
        !bundle.collision_proxy.compound_boxes.is_empty(),
        "compound box proxy must be non-empty"
    );
    for &pt in &bundle.collision_proxy.convex_hull.points {
        assert!(pt.is_finite(), "non-finite convex hull point: {pt:?}");
    }
    for part in &bundle.collision_proxy.compound_boxes {
        assert!(part.center.is_finite() && part.half_extents.is_finite());
        assert!(part.half_extents.min_element() > 0.0);
    }
    assert_eq!(
        PbrExtensions::from(bundle.pbr_hints),
        pbr_ext,
        "PbrSurfaceHints must faithfully preserve PbrExtensions"
    );

    let glb_bytes = bundle
        .glb_bytes
        .as_ref()
        .expect("compiled bundle must include GLB bytes");
    let loaded_model =
        Model::read(glb_bytes.clone()).expect("GLB must load cleanly via rndr_motion::Model::read");
    assert!(loaded_model.has_pictures());
    assert!(!loaded_model.bone_names().is_empty());

    let loaded_char =
        Character::read(glb_bytes.clone()).expect("GLB must load cleanly via Character::read");
    let roundtrip_ext = loaded_char.materials[0].extensions;
    assert!((roundtrip_ext.clearcoat_factor - pbr_ext.clearcoat_factor).abs() < 1e-4);
    assert!((roundtrip_ext.clearcoat_roughness - pbr_ext.clearcoat_roughness).abs() < 1e-4);
    assert!((roundtrip_ext.sheen_color[0] - pbr_ext.sheen_color[0]).abs() < 1e-4);
    assert!((roundtrip_ext.sheen_color[1] - pbr_ext.sheen_color[1]).abs() < 1e-4);
    assert!((roundtrip_ext.sheen_color[2] - pbr_ext.sheen_color[2]).abs() < 1e-4);
    assert!((roundtrip_ext.sheen_roughness - pbr_ext.sheen_roughness).abs() < 1e-4);
    assert!((roundtrip_ext.anisotropy_strength - pbr_ext.anisotropy_strength).abs() < 1e-4);
    assert!((roundtrip_ext.anisotropy_rotation - pbr_ext.anisotropy_rotation).abs() < 1e-4);
    assert!((roundtrip_ext.subsurface_strength - pbr_ext.subsurface_strength).abs() < 1e-4);
    assert!((roundtrip_ext.subsurface_color[0] - pbr_ext.subsurface_color[0]).abs() < 1e-4);
    assert!((roundtrip_ext.subsurface_extent - pbr_ext.subsurface_extent).abs() < 1e-4);

    // -------------------------------------------------------------------------
    // 3. Wave 1 + Wave 2 bridge: Feed bundle CollisionProxy into PhysicsEngine
    //    alongside StreamingWorldBridge, VehicleRig, DestructibleProp, RagdollInstance
    // -------------------------------------------------------------------------
    let mut physics = PhysicsEngine::new();
    // Disable infinite flat floor so every body genuinely rides/collides on streamed terrain.
    physics.set_floor_y(None);

    let (stream_cfg, generator) = open_world_stream_config();
    let mut bridge = StreamingWorldBridge::new(stream_cfg, StreamingBridgeConfig::default())
        .expect("valid StreamingWorldBridge");
    let mut scene = Scene3d::default();

    let spawn_x = 4.0;
    let spawn_z = 4.0;
    let init = bridge.prime_around(
        Vec3::new(spawn_x, 0.0, spawn_z),
        &generator,
        &mut physics,
        Some(&mut scene),
        16,
    );
    assert!(
        init.terrain_chunks_mounted >= 4 && bridge.mounted_terrain_chunk_count() >= 4,
        "expected >= 4 streamed terrain chunks mounted around spawn"
    );

    let ground_y = bridge
        .sample_terrain_height(spawn_x, spawn_z)
        .expect("origin terrain tile must be resident");

    // Spawn Wave 2 ConvexHull proxy body on streamed terrain.
    let hull_x = spawn_x - 5.5;
    let hull_z = spawn_z + 3.0;
    let hull_ground_y = bridge
        .sample_terrain_height(hull_x, hull_z)
        .unwrap_or(ground_y);
    let hull_start_y = hull_ground_y + 2.2;
    let hull_body = physics.add_body(BodyDesc::dynamic_convex_hull(
        Vec3::new(hull_x, hull_start_y, hull_z),
        bundle.collision_proxy.convex_hull.points.clone(),
        18.0,
    ));

    // Spawn Wave 2 Compound boxes proxy body on streamed terrain.
    let compound_x = spawn_x - 7.5;
    let compound_z = spawn_z + 3.0;
    let compound_ground_y = bridge
        .sample_terrain_height(compound_x, compound_z)
        .unwrap_or(ground_y);
    let compound_start_y = compound_ground_y + 2.2;
    let compound_parts: Vec<(Vec3, Quat, ColliderShape)> = bundle
        .collision_proxy
        .compound_boxes
        .iter()
        .map(|part| {
            (
                part.center,
                Quat::IDENTITY,
                ColliderShape::Box {
                    half_extents: part.half_extents,
                },
            )
        })
        .collect();
    let compound_body = physics.add_body(BodyDesc::dynamic_compound(
        Vec3::new(compound_x, compound_start_y, compound_z),
        compound_parts,
        24.0,
    ));

    // Spawn AXLE_07 suspension crawler vehicle on streamed terrain.
    let mut crawler = VehicleRig::spawn(
        &mut physics,
        VehicleSpec::axle_mech_crawler(),
        Vec3::new(spawn_x, ground_y + 1.05, spawn_z),
        Quat::IDENTITY,
    )
    .expect("axle_mech_crawler spawn");

    // Place a checkpoint sensor zone ahead along +Z.
    let sensor_z = spawn_z + 7.0;
    let sensor_y = bridge
        .sample_terrain_height(spawn_x, sensor_z)
        .unwrap_or(ground_y);
    let checkpoint = physics.add_body(BodyDesc::sensor_box(
        Vec3::new(spawn_x, sensor_y + 1.0, sensor_z),
        Vec3::new(4.5, 2.5, 2.5),
    ));

    // Spawn a DestructibleProp crate_box nearby above streamed terrain.
    let crate_x = spawn_x + 4.5;
    let crate_z = spawn_z + 2.5;
    let crate_y = bridge
        .sample_terrain_height(crate_x, crate_z)
        .unwrap_or(ground_y);
    let mut crate_prop = DestructibleProp::spawn(
        &mut physics,
        DestructibleSpec::crate_box(
            Vec3::new(crate_x, crate_y + 0.85, crate_z),
            Vec3::splat(0.5),
            6.0,
        ),
    );
    assert!(crate_prop.is_intact());

    // Spawn RagdollInstance from RagdollBlueprint::asymmetric_brute in ActivePowered mode.
    let brute_bp = RagdollBlueprint::asymmetric_brute(1.0);
    let brute_x = spawn_x + 6.5;
    let brute_z = spawn_z + 5.5;
    let brute_y = bridge
        .sample_terrain_height(brute_x, brute_z)
        .unwrap_or(ground_y);
    let mut brute = RagdollInstance::spawn(
        &mut physics,
        &brute_bp,
        Vec3::new(brute_x, brute_y + 1.25, brute_z),
        Quat::IDENTITY,
        RagdollMode::ActivePowered {
            position_stiffness: 180.0,
            rotation_stiffness: 90.0,
            damping: 18.0,
        },
    )
    .expect("asymmetric_brute ragdoll spawn");
    assert_eq!(brute.body_count(), 12);
    let rest_pose = brute.read_bone_poses(&physics);

    // Step simulation: drive crawler across terrain & sensor, fracture crate into 8 shards,
    // and collapse brute from ActivePowered into FullRagdoll.
    let dt = 1.0 / 60.0;
    let mut sensor_triggered = false;
    let mut saw_wheel_contact = false;
    let mut max_suspension_compression = 0.0_f32;
    let mut shard_positions_at_fracture: Option<Vec<Vec3>> = None;
    let mut brute_torso_y_before_collapse: Option<f32> = None;
    let mut brute_torso_pos_before_collapse: Option<Vec3> = None;

    for step_idx in 0..220 {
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

        if crawler.grounded_wheel_count() > 0 {
            saw_wheel_contact = true;
            for ws in crawler.wheel_states() {
                if ws.grounded {
                    max_suspension_compression = max_suspension_compression.max(ws.compression);
                }
            }
        }

        if !matches!(brute.mode(), RagdollMode::FullRagdoll) {
            brute.drive_towards_pose(&mut physics, &rest_pose, dt);
        }

        // Fracture the destructible crate mid-run and capture initial shard positions.
        if step_idx == 80 && crate_prop.is_intact() {
            let intact_pos = crate_prop
                .intact_body()
                .and_then(|id| physics.body(id))
                .map(|b| b.position)
                .unwrap_or(Vec3::new(crate_x, crate_y + 0.85, crate_z));
            let res = crate_prop
                .force_fracture(
                    &mut physics,
                    intact_pos + Vec3::new(0.0, -0.55, -0.25),
                    60.0,
                )
                .expect("crate_box must fracture into shards");
            assert_eq!(res.debris_bodies.len(), 8);
            let initial_pos: Vec<Vec3> = crate_prop
                .debris_bodies()
                .iter()
                .map(|&id| physics.body(id).expect("shard body alive").position)
                .collect();
            shard_positions_at_fracture = Some(initial_pos);
        }

        // Collapse brute from ActivePowered into FullRagdoll with heavy torso impulse.
        if step_idx == 110 {
            let poses = brute.read_bone_poses(&physics);
            let torso = poses.get("Torso").expect("Torso bone present");
            brute_torso_y_before_collapse = Some(torso.position.y);
            brute_torso_pos_before_collapse = Some(torso.position);

            let collapsed = brute.apply_impact_and_check_collapse(
                &mut physics,
                "Torso",
                Vec3::new(0.0, 2.0, 110.0),
                40.0,
            );
            assert!(
                collapsed,
                "heavy torso impulse must trigger FullRagdoll collapse"
            );
            assert_eq!(brute.mode(), RagdollMode::FullRagdoll);
        }

        physics.step(dt);

        for ev in physics.trigger_events() {
            if ev.sensor == checkpoint && ev.other == crawler.chassis_body() && ev.entered {
                sensor_triggered = true;
            }
        }

        let chassis = physics
            .body(crawler.chassis_body())
            .expect("crawler chassis alive");
        bridge.update(
            chassis.position,
            chassis.linear_velocity,
            &generator,
            &mut physics,
            Some(&mut scene),
        );
    }

    // Verify Wave 2 CollisionProxy bodies settled cleanly on streamed terrain.
    let hull_final = physics.body(hull_body).expect("convex hull body alive");
    assert!(
        hull_final.position.is_finite() && hull_final.rotation.is_finite(),
        "convex hull proxy transform must stay finite"
    );
    assert!(
        hull_final.position.y < hull_start_y - 0.5 && hull_final.position.y > hull_ground_y - 1.0,
        "convex hull proxy should fall onto and be supported by streamed terrain (y={:.2}, ground={:.2})",
        hull_final.position.y,
        hull_ground_y
    );

    let compound_final = physics.body(compound_body).expect("compound body alive");
    assert!(
        compound_final.position.is_finite() && compound_final.rotation.is_finite(),
        "compound proxy transform must stay finite"
    );
    assert!(
        compound_final.position.y < compound_start_y - 0.5
            && compound_final.position.y > compound_ground_y - 1.0,
        "compound proxy should fall onto and be supported by streamed terrain (y={:.2}, ground={:.2})",
        compound_final.position.y,
        compound_ground_y
    );

    // Verify vehicle displacement, wheel contact / suspension compression, and sensor crossing.
    let final_chassis = physics
        .body(crawler.chassis_body())
        .expect("crawler chassis alive");
    assert!(
        final_chassis.position.z > spawn_z + 10.0,
        "crawler must drive forward across streamed terrain (z={:.2}, spawn_z={:.2})",
        final_chassis.position.z,
        spawn_z
    );
    assert!(
        final_chassis.position.y.is_finite() && final_chassis.position.y > -20.0,
        "crawler must remain supported by streamed terrain (y={:.2})",
        final_chassis.position.y
    );
    assert!(
        saw_wheel_contact,
        "crawler must establish active wheel ground contact on streamed terrain"
    );
    assert!(
        max_suspension_compression > 0.01,
        "crawler suspension must compress under chassis load (max={max_suspension_compression:.4})"
    );
    assert!(
        sensor_triggered,
        "crawler must cross and trigger the checkpoint sensor zone"
    );

    // Verify all 8 destructible shards spawned and moved under gravity/impulse.
    assert!(!crate_prop.is_intact());
    assert_eq!(crate_prop.debris_bodies().len(), 8);
    let initial_shards = shard_positions_at_fracture.expect("crate should have fractured");
    for (idx, (&shard_id, &start_pos)) in crate_prop
        .debris_bodies()
        .iter()
        .zip(initial_shards.iter())
        .enumerate()
    {
        let shard = physics.body(shard_id).expect("shard body alive");
        assert!(
            shard.position.is_finite() && shard.rotation.is_finite(),
            "shard {idx} transform must be finite"
        );
        let disp = (shard.position - start_pos).length();
        assert!(
            disp > 0.15,
            "shard {idx} should move under gravity/impulse after fracture (disp={disp:.3})"
        );
    }

    // Verify ragdoll collapsed with real displacement and zero NaN transforms across all 12 bodies.
    assert_eq!(brute.mode(), RagdollMode::FullRagdoll);
    let final_poses = brute.read_bone_poses(&physics);
    assert_eq!(final_poses.len(), 12);
    for (bone, pose) in &final_poses {
        assert!(
            pose.position.is_finite() && pose.rotation.is_finite(),
            "ragdoll bone `{bone}` has non-finite transform: {pose:?}"
        );
        assert!(
            (pose.rotation.length() - 1.0).abs() < 1e-2,
            "ragdoll bone `{bone}` rotation is not normalized"
        );
    }
    let torso_after = final_poses.get("Torso").expect("Torso bone present");
    let torso_before_y = brute_torso_y_before_collapse.expect("captured pre-collapse Y");
    let torso_before_pos = brute_torso_pos_before_collapse.expect("captured pre-collapse pos");
    let collapse_disp = (torso_after.position - torso_before_pos).length();
    assert!(
        collapse_disp > 0.45 && torso_after.position.y < torso_before_y - 0.15,
        "ragdoll torso must collapse/drop after FullRagdoll transition (disp={collapse_disp:.3}, y_before={torso_before_y:.3}, y_after={:.3})",
        torso_after.position.y
    );

    // Clean teardown verifies zero leaked physics bodies or terrain chunks.
    crawler.despawn(&mut physics);
    brute.despawn(&mut physics);
    crate_prop.despawn(&mut physics);
    assert!(physics.remove_body(checkpoint));
    assert!(physics.remove_body(hull_body));
    assert!(physics.remove_body(compound_body));
    bridge.clear(&mut physics, Some(&mut scene));
    assert_eq!(physics.terrain_chunk_count(), 0);
    assert_eq!(physics.body_count(), 0);
}

#[cfg(feature = "export")]
#[test]
fn epic_wave3_gpu_render_with_streamed_world_and_pbr_extensions() {
    use std::sync::Arc;
    use std::time::Duration;

    use rndr_core::clock::ManualClock;
    use rndr_core::{
        set_parent, Absolute, App, EffectSlot, Input, Layout, Size, TextEngine,
        Viewport as WindowArea,
    };
    use rndr_motion::{
        Cube, Floor, Light, LightProbe, OrbitCamera, Shape, SharedScene, Skin, Sky, SkyKind,
        TaaConfig, Terrain, ViewMode, Viewport, VolumetricAtmosphere,
    };
    use rndr_render::{Exporter, GpuEffects, ParleyText, RgbaImage};

    const VIEWPORT_ID: u64 = 7;
    const WIDTH: u32 = 256;
    const HEIGHT: u32 = 144;

    // 1. Compile a static PbrExtensions GLB (clearcoat + subsurface + sheen) via rndr_pipeline
    //    and load it into rndr_motion::Model::read.
    let pbr_ext = PbrExtensions {
        clearcoat_factor: 0.90,
        clearcoat_roughness: 0.08,
        sheen_color: [0.85, 0.72, 0.40],
        sheen_roughness: 0.35,
        anisotropy_strength: 0.0,
        anisotropy_rotation: 0.0,
        subsurface_strength: 0.65,
        subsurface_color: [0.95, 0.22, 0.12],
        subsurface_extent: 0.08,
    };

    let recipe = build_multires_carapace_recipe("epic_wave3_pbr_hero", 32, false);
    let executor = FullPipelineExecutor::new().with_material(
        CreatureMaterialSpec::new("EpicWave3Pbr", Color::rgb(0.20, 0.36, 0.68), 0.15, 0.42)
            .with_extensions(pbr_ext),
    );
    let mut cache = PipelineCache::new();
    let compiled = AssetPipeline::compile(&recipe, &mut cache, &executor)
        .expect("static Wave 3 PbrExtensions compile should succeed");
    let glb_bytes = compiled
        .glb_bytes
        .expect("static compile must emit GLB bytes");
    let hero_model =
        Arc::new(Model::read(glb_bytes).expect("PbrExtensions GLB must load via Model::read"));
    assert_eq!(hero_model.bone_names().len(), 1);

    // 2. Populate Scene3d with hero PBR model + StreamingWorldBridge props/terrain.
    let mut physics = PhysicsEngine::new();
    physics.set_floor_y(None);
    let (stream_cfg, generator) = open_world_stream_config();
    let mut bridge = StreamingWorldBridge::new(
        stream_cfg,
        StreamingBridgeConfig {
            terrain_visual_blocks: true,
            ..StreamingBridgeConfig::default()
        },
    )
    .expect("valid StreamingWorldBridge");

    let build_fold_baseline_scene =
        |bridge: &mut StreamingWorldBridge, physics: &mut PhysicsEngine| -> Scene3d {
            let mut scene = Scene3d {
                camera: OrbitCamera {
                    target: Vec3::new(0.0, 2.2, 0.0),
                    yaw: 0.42,
                    pitch: 0.16,
                    distance: 4.8,
                    ..OrbitCamera::default()
                },
                light: Light {
                    toward: Vec3::new(-0.55, 0.62, 0.56).normalize(),
                    color: Color::rgb(1.0, 0.96, 0.90),
                    intensity: 1.25,
                    ambient: 0.08,
                    ..Light::default()
                },
                floor: Floor::None,
                sky: Some(Sky::new(SkyKind::Day)),
                terrain: Some(Terrain {
                    size: 48.0,
                    resolution: 24,
                    height_scale: 2.0,
                    ..Terrain::default()
                }),
                view_mode: ViewMode::Lit,
                ao_strength: 0.55,
                soft_penumbra: 0.0,
                probes: Vec::new(),
                volumetrics: None,
                taa: None,
                camera_cut: true,
                ..Scene3d::default()
            };

            // Bone cube at index 0 anchors the compiled PbrExtensions hero model cleanly in front of the camera.
            scene.cubes.push(Cube {
                shape: Shape::Bone,
                position: Vec3::new(0.0, 2.2, 0.0),
                scale: Vec3::splat(1.8),
                ..Cube::default()
            });
            scene.skins.push(Skin {
                model: Arc::clone(&hero_model),
                bones: vec![0],
                morphs: Vec::new(),
            });

            // Streamed open-world terrain markers and props append after caller-owned cubes.
            let report = bridge.prime_around(Vec3::ZERO, &generator, physics, Some(&mut scene), 16);
            assert!(
                report.terrain_chunks_mounted >= 4,
                "expected streamed terrain chunks in GPU scene"
            );
            assert!(
                scene.cubes.len() > 1,
                "expected streamed prop/terrain visual cubes appended to Scene3d"
            );
            scene
        };

    let fold_scene = build_fold_baseline_scene(&mut bridge, &mut physics);

    let shared = SharedScene::default();
    *shared.lock().unwrap() = fold_scene.clone();

    let mut app = App::new();
    let clock = Arc::new(ManualClock::new());
    app.set_clock(Arc::clone(&clock) as Arc<dyn rndr_core::clock::Clock>);
    {
        let world = app.world_mut();
        world.insert_resource::<Arc<dyn TextEngine>>(Arc::new(ParleyText::bundled()));
        let mut effects = GpuEffects::new();
        effects.insert(VIEWPORT_ID, Viewport::new(Arc::clone(&shared)));
        world.insert_resource(effects);
        world.insert_resource(WindowArea::new(WIDTH as f32, HEIGHT as f32));
        world.insert_resource(Input::default());

        let fill = || Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        };
        let root = world.spawn((fill(), Color::rgb(0.08, 0.10, 0.14)));
        let view = world.spawn((
            fill(),
            Absolute::fill(0.0),
            EffectSlot::new(VIEWPORT_ID).animated(),
        ));
        set_parent(world, view, root);
    }

    let mut exporter = Exporter::new().expect("headless Vulkan Exporter must initialize");

    let mut render_frame = |app: &mut App| -> RgbaImage {
        clock.advance(Duration::from_millis(16));
        app.update();
        let painted = rndr_paint::frame(app);
        exporter
            .render_frame(Some(app.world()), &painted, WIDTH, HEIGHT, 1.0)
            .expect("headless Vulkan frame render should succeed")
    };

    // 3. Render Fold baseline first.
    let fold_baseline = render_frame(&mut app);
    assert_eq!(fold_baseline.width, WIDTH);
    assert_eq!(fold_baseline.height, HEIGHT);
    assert_eq!(fold_baseline.rgba.len(), (WIDTH * HEIGHT * 4) as usize);

    // 4. Enable full Wave 3 stack: LightProbe::sky_ground + VolumetricAtmosphere::open_world_epic
    //    + PCSS soft_penumbra=1.6 + TaaConfig::default() (camera_cut=true on frame 0, false on 1..=2).
    {
        let mut scene = shared.lock().unwrap();
        *scene = fold_scene.clone();
        scene.probes = vec![LightProbe::sky_ground(
            Vec3::new(0.0, 3.0, 0.0),
            Vec3::splat(24.0),
            [0.36, 0.56, 0.92],
            [0.26, 0.18, 0.10],
            [0.72, 0.62, 0.48],
        )];
        scene.volumetrics = Some(VolumetricAtmosphere::open_world_epic());
        scene.soft_penumbra = 1.6;
        scene.taa = Some(TaaConfig::default());
        scene.camera_cut = true;
    }
    let _wave3_f0 = render_frame(&mut app);
    {
        let mut scene = shared.lock().unwrap();
        scene.camera_cut = false;
    }
    let _wave3_f1 = render_frame(&mut app);
    let wave3_f2 = render_frame(&mut app);

    // 5. Inspect Wave 3 RGBA pixels via Rust 1.95 `as_chunks::<4>()`: non-black, opaque, rich variance.
    let (wave3_pixels, rem) = wave3_f2.rgba.as_chunks::<4>();
    assert!(rem.is_empty());
    let mut non_black = 0usize;
    let mut lum_sum = 0.0_f64;
    let mut lum_sq_sum = 0.0_f64;
    let mut min_lum = 255.0_f64;
    let mut max_lum = 0.0_f64;
    for &[r, g, b, a] in wave3_pixels {
        assert_eq!(a, 255, "rendered frame pixels must be opaque");
        if r > 4 || g > 4 || b > 4 {
            non_black += 1;
        }
        let lum = 0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b);
        assert!(lum.is_finite());
        lum_sum += lum;
        lum_sq_sum += lum * lum;
        min_lum = min_lum.min(lum);
        max_lum = max_lum.max(lum);
    }
    let pixel_count = wave3_pixels.len() as f64;
    let mean_lum = lum_sum / pixel_count;
    let variance = (lum_sq_sum / pixel_count - mean_lum * mean_lum).max(0.0);
    let stddev = variance.sqrt();
    assert!(
        non_black > wave3_pixels.len() * 3 / 4,
        "Wave 3 open-world frame must not be mostly black (non_black={non_black}/{})",
        wave3_pixels.len()
    );
    assert!(
        stddev > 8.0 && (max_lum - min_lum) > 40.0,
        "Wave 3 open-world frame must have rich visual contrast (stddev={stddev:.2}, range={min_lum:.1}..{max_lum:.1})"
    );

    // 6. Compare Wave 3 render vs Fold baseline: must show measurable, non-zero pixel difference.
    let (fold_pixels, fold_rem) = fold_baseline.rgba.as_chunks::<4>();
    assert!(fold_rem.is_empty());
    let mut changed_pixels = 0usize;
    let mut channel_diff_sum = 0u64;
    for (&[r0, g0, b0, _], &[r1, g1, b1, _]) in fold_pixels.iter().zip(wave3_pixels.iter()) {
        let dr = u64::from(r0.abs_diff(r1));
        let dg = u64::from(g0.abs_diff(g1));
        let db = u64::from(b0.abs_diff(b1));
        let delta = dr + dg + db;
        if delta > 3 {
            changed_pixels += 1;
        }
        channel_diff_sum += delta;
    }
    assert!(
        changed_pixels > 500 && channel_diff_sum > 20_000,
        "Wave 3 features must visibly alter the open-world scene vs Fold baseline (changed_pixels={changed_pixels}, channel_diff_sum={channel_diff_sum})"
    );

    // 7. Disabling Wave 3 features with `camera_cut = true` restores deterministic Fold output
    //    (byte-for-byte identical across two consecutive Fold renders and matching baseline).
    {
        let mut scene = shared.lock().unwrap();
        *scene = fold_scene.clone();
        scene.probes.clear();
        scene.volumetrics = None;
        scene.soft_penumbra = 0.0;
        scene.taa = None;
        scene.camera_cut = true;
    }
    let fold_restored_a = render_frame(&mut app);
    {
        let mut scene = shared.lock().unwrap();
        scene.camera_cut = false;
    }
    let fold_restored_b = render_frame(&mut app);

    assert_eq!(
        fold_restored_a.rgba, fold_restored_b.rgba,
        "two consecutive Fold baseline renders after camera_cut reset must be byte-for-byte identical"
    );
    assert_eq!(
        fold_baseline.rgba, fold_restored_a.rgba,
        "restored Fold baseline after Wave 3 must match initial Fold baseline byte-for-byte"
    );
}

#[cfg(feature = "export")]
struct SpyViewport {
    inner: rndr_motion::Viewport,
    stats: std::sync::Arc<std::sync::Mutex<rndr_motion::ResidentSkinStats>>,
}

#[cfg(feature = "export")]
impl rndr_render::GpuEffect for SpyViewport {
    fn draw(&mut self, cx: &mut rndr_render::EffectContext<'_>) {
        self.inner.draw(cx);
        *self.stats.lock().unwrap() = self.inner.resident_skin_stats();
    }
}

#[cfg(feature = "export")]
fn maybe_dump_review_png(name: &str, image: &rndr_render::RgbaImage) {
    if let Ok(dir) = std::env::var("RNDR_DUMP_REVIEW_PROOFS_DIR") {
        let path = std::path::Path::new(&dir);
        let _ = std::fs::create_dir_all(path);
        if let Ok(png) = rndr_render::encode_png(image) {
            let _ = std::fs::write(path.join(name), png);
        }
    }
}

/// Proves end-to-end across `rndr_pipeline` -> `rndr_game::StreamingWorldBridge` ->
/// `rndr_motion::Viewport` (real Vulkan GPU!) that real textured multi-LOD Tokyo buildings
/// and characters compile to per-LOD GLBs, stream lazily on demand into `Scene3d::skins`,
/// swap geometry and GPU buffers across `LOD0 -> LOD1 -> LOD2`, stay strictly within a
/// measured `max_resident_asset_bytes` budget, and evict both CPU and GPU geometry/textures
/// cleanly back to `0` bytes when leaving the district.
#[cfg(feature = "export")]
#[test]
fn epic_tokyo_multi_lod_textured_streaming_and_gpu_eviction_under_budget() {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use rndr_core::clock::ManualClock;
    use rndr_core::{
        set_parent, Absolute, App, EffectSlot, Input, Layout, Size, TextEngine,
        Viewport as WindowArea,
    };
    use rndr_game::{CellCoord, StreamLodSpec, StreamedProp, WorldCellContent, WorldCellGenerator};
    use rndr_motion::{
        Floor, Light, OrbitCamera, ResidentSkinStats, Shape, SharedScene, Sky, SkyKind, ViewMode,
        Viewport,
    };
    use rndr_render::{Exporter, GpuEffects, ParleyText, RgbaImage};

    const VIEWPORT_ID: u64 = 11;
    const WIDTH: u32 = 256;
    const HEIGHT: u32 = 144;

    // 1. Compile real textured 3-LOD Tokyo neon tower and character StreamingAssetBundles
    //    through rndr_pipeline::AssetPipeline.
    let mut tower_recipe = AssetRecipe::new(
        "tokyo_neon_tower",
        GeometrySource::Multires {
            base_mesh: HalfEdgeMesh::box_mesh(Vec3::new(0.85, 2.2, 0.85)),
            subdivision_levels: 1,
            stamps: vec![MultiresStampSpec {
                level: 1,
                center: Vec3::new(0.0, 2.0, 0.85),
                extent: 0.75,
                strength: 0.12,
                alpha: MultiresAlphaKind::RivetRing,
            }],
            strokes: Vec::new(),
        },
    );
    tower_recipe.retopo = RetopoStageSpec {
        enabled: true,
        target_triangles: 140,
        uv_angle_threshold_deg: 55.0,
        uv_gutter_px: 2,
        uv_atlas_size: 128,
    };
    tower_recipe.bake = BakeStageSpec {
        enabled: true,
        texture_width: 32,
        texture_height: 32,
        cage_offset: 0.08,
        max_ray_distance: 0.35,
        ao_samples: 8,
        thickness_samples: 4,
        dilation_px: 2,
        supersample: 1,
        ..BakeStageSpec::default()
    };
    tower_recipe.lods = LodStageSpec {
        ratios: vec![1.0, 0.55, 0.25],
        distances: vec![18.0, 42.0, 88.0],
        preserve_material_boundaries: true,
        preserve_uv_seams: true,
    };

    let mut runner_recipe = build_multires_carapace_recipe("tokyo_runner_character", 32, false);
    runner_recipe.retopo.target_triangles = 120;
    runner_recipe.bake.supersample = 1;
    runner_recipe.lods = LodStageSpec {
        ratios: vec![1.0, 0.55, 0.25],
        distances: vec![18.0, 42.0, 88.0],
        preserve_material_boundaries: true,
        preserve_uv_seams: true,
    };

    let tower_exec = FullPipelineExecutor::new().with_material(CreatureMaterialSpec::new(
        "TokyoNeonConcrete",
        Color::rgb(0.82, 0.24, 0.72),
        0.35,
        0.32,
    ));
    let runner_exec = FullPipelineExecutor::new().with_material(CreatureMaterialSpec::new(
        "TokyoCyberJacket",
        Color::rgb(0.18, 0.78, 0.94),
        0.18,
        0.38,
    ));

    let mut cache = PipelineCache::new();
    let tower_compiled = AssetPipeline::compile(&tower_recipe, &mut cache, &tower_exec)
        .expect("tokyo_neon_tower compile must succeed");
    let runner_compiled = AssetPipeline::compile(&runner_recipe, &mut cache, &runner_exec)
        .expect("tokyo_runner_character compile must succeed");

    let tower_bundle = tower_compiled
        .to_streaming_bundle(&ProxyBuildConfig::default(), PbrSurfaceHints::default());
    let runner_bundle = runner_compiled
        .to_streaming_bundle(&ProxyBuildConfig::default(), PbrSurfaceHints::default());

    assert_eq!(tower_bundle.lod_glbs.len(), 3);
    assert_eq!(runner_bundle.lod_glbs.len(), 3);
    assert!(
        tower_bundle.lods[0].triangle_count > tower_bundle.lods[2].triangle_count,
        "tower LOD2 must have strictly fewer triangles than LOD0 ({:?})",
        tower_bundle.lods
    );
    assert!(
        runner_bundle.lods[0].triangle_count > runner_bundle.lods[2].triangle_count,
        "runner LOD2 must have strictly fewer triangles than LOD0 ({:?})",
        runner_bundle.lods
    );

    struct TokyoGpuGenerator {
        cells: Vec<CellCoord>,
    }

    impl WorldCellGenerator for TokyoGpuGenerator {
        fn generate_cell(&self, coord: CellCoord, config: &StreamConfig) -> WorldCellContent {
            if !self.cells.contains(&coord) {
                return WorldCellContent {
                    coord,
                    terrain: None,
                    props: Vec::new(),
                    hlod_proxy: None,
                    estimated_triangles: 0,
                    estimated_memory_bytes: 0,
                };
            }
            let c = coord.world_center(config.cell_size);
            let base_id = ((coord.x as i64 as u64 & 0xFFFF) << 16)
                | (coord.z as i64 as u64 & 0xFFFF)
                | (1u64 << 42);
            WorldCellContent {
                coord,
                terrain: None,
                props: vec![
                    StreamedProp {
                        id: base_id * 2,
                        name: "tokyo_neon_tower".to_owned(),
                        position: Vec3::new(c.x - 1.2, 2.2, c.z),
                        rotation: Quat::IDENTITY,
                        scale: Vec3::ONE,
                        bounding_extent: 2.5,
                        color_rgb: [0.82, 0.24, 0.72],
                        shape: Shape::Cube,
                        is_destructible: false,
                        has_collider: true,
                        lods: vec![
                            StreamLodSpec {
                                triangle_count: 140,
                                memory_bytes: 80_000,
                                asset_key: "tokyo_neon_tower_lod0".to_owned(),
                            },
                            StreamLodSpec {
                                triangle_count: 77,
                                memory_bytes: 50_000,
                                asset_key: "tokyo_neon_tower_lod1".to_owned(),
                            },
                            StreamLodSpec {
                                triangle_count: 35,
                                memory_bytes: 30_000,
                                asset_key: "tokyo_neon_tower_lod2".to_owned(),
                            },
                        ],
                    },
                    StreamedProp {
                        id: base_id * 2 + 1,
                        name: "tokyo_runner_character".to_owned(),
                        position: Vec3::new(c.x + 1.4, 0.9, c.z + 0.5),
                        rotation: Quat::IDENTITY,
                        scale: Vec3::splat(1.2),
                        bounding_extent: 1.0,
                        color_rgb: [0.18, 0.78, 0.94],
                        shape: Shape::Cylinder,
                        is_destructible: false,
                        has_collider: false,
                        lods: vec![
                            StreamLodSpec {
                                triangle_count: 120,
                                memory_bytes: 70_000,
                                asset_key: "tokyo_runner_character".to_owned(),
                            },
                            StreamLodSpec {
                                triangle_count: 66,
                                memory_bytes: 45_000,
                                asset_key: "tokyo_runner_character".to_owned(),
                            },
                            StreamLodSpec {
                                triangle_count: 30,
                                memory_bytes: 25_000,
                                asset_key: "tokyo_runner_character".to_owned(),
                            },
                        ],
                    },
                ],
                hlod_proxy: None,
                estimated_triangles: 260,
                estimated_memory_bytes: 150_000,
            }
        }
    }

    let stream_cfg = StreamConfig {
        cell_size: 20.0,
        active_ring_distance: 46.0,
        prefetch_ring_distance: 58.0,
        unload_hysteresis_distance: 66.0,
        hlod_switch_distance: 56.0,
        lod_distances: vec![12.0, 26.0, 54.0],
        velocity_lookahead_seconds: 0.0,
        budget: StreamBudget {
            max_active_cells: 16,
            max_triangles: 120_000,
            max_memory_bytes: 64 * 1024 * 1024,
            max_loads_per_frame: 8,
            max_unloads_per_frame: 8,
        },
    };
    let generator = TokyoGpuGenerator {
        cells: vec![CellCoord::new(0, 0)],
    };

    let mut physics = PhysicsEngine::new();
    let mut bridge = StreamingWorldBridge::new(
        stream_cfg.clone(),
        StreamingBridgeConfig {
            sync_terrain_colliders: false,
            sync_prop_colliders: true,
            sync_scene_cubes: false,
            sync_scene_skins: true,
            sync_nav_obstacles: false,
            terrain_visual_blocks: false,
            ..StreamingBridgeConfig::default()
        },
    )
    .expect("valid Tokyo bridge");
    bridge.register_asset_lod_glbs("tokyo_neon_tower", tower_bundle.lod_glbs.clone());
    bridge.register_asset_lod_glbs("tokyo_runner_character", runner_bundle.lod_glbs.clone());

    let district_center = CellCoord::new(0, 0).world_center(stream_cfg.cell_size);
    let make_scene = || Scene3d {
        camera: OrbitCamera {
            target: Vec3::new(district_center.x, 1.8, district_center.z),
            yaw: 0.35,
            pitch: 0.14,
            distance: 7.5,
            ..OrbitCamera::default()
        },
        light: Light {
            toward: Vec3::new(-0.4, 0.7, 0.55).normalize(),
            color: Color::rgb(1.0, 0.96, 0.92),
            intensity: 1.3,
            ambient: 0.12,
            ..Light::default()
        },
        floor: Floor::Plain,
        sky: Some(Sky::new(SkyKind::Sunset)),
        view_mode: ViewMode::Lit,
        ao_strength: 0.0,
        camera_cut: true,
        ..Scene3d::default()
    };

    let shared = SharedScene::default();
    *shared.lock().unwrap() = make_scene();
    let gpu_stats = Arc::new(Mutex::new(ResidentSkinStats::default()));

    let mut app = App::new();
    let clock = Arc::new(ManualClock::new());
    app.set_clock(Arc::clone(&clock) as Arc<dyn rndr_core::clock::Clock>);
    {
        let world = app.world_mut();
        world.insert_resource::<Arc<dyn TextEngine>>(Arc::new(ParleyText::bundled()));
        let mut effects = GpuEffects::new();
        effects.insert(
            VIEWPORT_ID,
            SpyViewport {
                inner: Viewport::new(Arc::clone(&shared)),
                stats: Arc::clone(&gpu_stats),
            },
        );
        world.insert_resource(effects);
        world.insert_resource(WindowArea::new(WIDTH as f32, HEIGHT as f32));
        world.insert_resource(Input::default());

        let fill = || Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        };
        let root = world.spawn((fill(), Color::rgb(0.06, 0.08, 0.12)));
        let view = world.spawn((
            fill(),
            Absolute::fill(0.0),
            EffectSlot::new(VIEWPORT_ID).animated(),
        ));
        set_parent(world, view, root);
    }

    let mut exporter = Exporter::new().expect("headless Vulkan Exporter must initialize");
    let mut render_frame = |app: &mut App| -> (RgbaImage, ResidentSkinStats) {
        clock.advance(Duration::from_millis(16));
        app.update();
        let painted = rndr_paint::frame(app);
        let img = exporter
            .render_frame(Some(app.world()), &painted, WIDTH, HEIGHT, 1.0)
            .expect("headless Vulkan render must succeed");
        let stats = *gpu_stats.lock().unwrap();
        (img, stats)
    };

    // Phase A: Before priming -> 0 CPU bytes, 0 GPU models/bytes (lazy on-demand streaming).
    let (_, stats_empty) = render_frame(&mut app);
    assert_eq!(bridge.resident_asset_bytes(), 0);
    assert_eq!(stats_empty.loaded_model_count, 0);
    assert_eq!(stats_empty.loaded_gpu_bytes, 0);

    // Phase B: Prime at district center -> LOD0 textured Tokyo building + character live on GPU.
    {
        let mut scene = shared.lock().unwrap();
        bridge.prime_around(
            district_center,
            &generator,
            &mut physics,
            Some(&mut scene),
            8,
        );
    }
    let (img_lod0, stats_lod0) = render_frame(&mut app);
    maybe_dump_review_png("tokyo_lod0.png", &img_lod0);
    let cpu_lod0_bytes = bridge.resident_asset_bytes();
    assert!(
        cpu_lod0_bytes > 0 && bridge.active_streamed_skin_count() == 2,
        "LOD0 streaming must mount 2 textured skins (skins={}, cpu_bytes={cpu_lod0_bytes})",
        bridge.active_streamed_skin_count()
    );
    assert_eq!(
        stats_lod0.loaded_model_count, 2,
        "GPU Skins cache must hold both LOD0 textured models"
    );
    assert!(
        stats_lod0.loaded_texture_count >= 2 && stats_lod0.loaded_gpu_bytes > 0,
        "GPU Skins cache must upload real PBR textures and buffers: {stats_lod0:?}"
    );

    // Phase C: Move player focus outward -> LOD transitions to LOD2, evicting LOD0 on both CPU & GPU!
    let far_lod_focus = district_center + Vec3::new(0.0, 0.0, 34.0);
    {
        let mut scene = shared.lock().unwrap();
        bridge.update(
            far_lod_focus,
            Vec3::ZERO,
            &generator,
            &mut physics,
            Some(&mut scene),
        );
    }
    let (img_lod2, stats_lod2) = render_frame(&mut app);
    maybe_dump_review_png("tokyo_lod2.png", &img_lod2);
    assert!(
        bridge.total_assets_evicted() >= 2,
        "superseded LOD0 models must be evicted on CPU (evicted={})",
        bridge.total_assets_evicted()
    );
    assert!(
        stats_lod2.loaded_model_count == 2
            && stats_lod2.loaded_triangle_count < stats_lod0.loaded_triangle_count
            && stats_lod2.loaded_gpu_bytes < stats_lod0.loaded_gpu_bytes,
        "GPU Skins cache must swap to coarser LOD and drop geometry/bytes (lod0={stats_lod0:?}, lod2={stats_lod2:?})"
    );

    // Phase D: Travel past unload hysteresis -> complete CPU & GPU eviction back to 0 bytes!
    let unload_focus = district_center + Vec3::new(0.0, 0.0, 140.0);
    {
        let mut scene = shared.lock().unwrap();
        for _ in 0..4 {
            bridge.update(
                unload_focus,
                Vec3::ZERO,
                &generator,
                &mut physics,
                Some(&mut scene),
            );
        }
    }
    let (_, stats_evicted) = render_frame(&mut app);
    assert_eq!(bridge.active_streamed_skin_count(), 0);
    assert_eq!(bridge.resident_asset_bytes(), 0);
    assert_eq!(
        stats_evicted,
        ResidentSkinStats::default(),
        "GPU Skins cache must evict all models, textures, and buffers back to 0 bytes"
    );

    // Phase E: Tight memory budget forces LOD downgrade/eviction strictly <= budget!
    let lod2_bytes_total = {
        let mut sum = 0usize;
        for glb in [&tower_bundle.lod_glbs[2], &runner_bundle.lod_glbs[2]] {
            let m = Model::read(glb.clone()).expect("LOD2 GLB parses");
            sum += rndr_game::estimate_model_memory_bytes(&m);
        }
        sum
    };
    assert!(
        lod2_bytes_total < cpu_lod0_bytes,
        "LOD2 combined footprint ({lod2_bytes_total}) must be strictly smaller than LOD0 ({cpu_lod0_bytes})"
    );
    let tight_budget = lod2_bytes_total + (cpu_lod0_bytes - lod2_bytes_total) / 2;
    let mut budgeted_bridge = StreamingWorldBridge::new(
        stream_cfg,
        StreamingBridgeConfig {
            sync_terrain_colliders: false,
            sync_prop_colliders: false,
            sync_scene_cubes: false,
            sync_scene_skins: true,
            sync_nav_obstacles: false,
            terrain_visual_blocks: false,
            max_resident_asset_bytes: tight_budget,
        },
    )
    .expect("valid budgeted bridge");
    budgeted_bridge.register_asset_lod_glbs("tokyo_neon_tower", tower_bundle.lod_glbs);
    budgeted_bridge.register_asset_lod_glbs("tokyo_runner_character", runner_bundle.lod_glbs);
    {
        let mut scene = shared.lock().unwrap();
        budgeted_bridge.prime_around(
            district_center,
            &generator,
            &mut physics,
            Some(&mut scene),
            8,
        );
    }
    let (_, stats_budgeted) = render_frame(&mut app);
    assert!(
        budgeted_bridge.resident_asset_bytes() <= tight_budget,
        "resident asset bytes ({}) must stay strictly within tight budget ({tight_budget})",
        budgeted_bridge.resident_asset_bytes()
    );
    assert!(
        stats_budgeted.loaded_model_count >= 1
            && stats_budgeted.loaded_gpu_bytes < stats_lod0.loaded_gpu_bytes,
        "budgeted GPU render must downgrade/evict below full LOD0 footprint (budgeted={stats_budgeted:?}, lod0={stats_lod0:?})"
    );
}

/// Proves that running a `rndr_pipeline`-compiled crimson SSS Ossified Brute across a
/// stationary camera frame under Wave 3 `TaaConfig::default()` produces zero trailing ghost
/// trails in the disoccluded wake thanks to per-bone `Rg16Float` motion vectors and
/// `prev_depth` disocclusion rejection.
#[cfg(feature = "export")]
#[test]
fn epic_running_brute_stationary_camera_taa_zero_ghost_trails() {
    use std::sync::Arc;
    use std::time::Duration;

    use rndr_core::clock::ManualClock;
    use rndr_core::{
        set_parent, Absolute, App, EffectSlot, Input, Layout, Size, TextEngine,
        Viewport as WindowArea,
    };
    use rndr_motion::{
        Cube, Floor, Light, OrbitCamera, Shape, SharedScene, Skin, Sky, SkyKind, TaaConfig,
        ViewMode, Viewport,
    };
    use rndr_render::{Exporter, GpuEffects, ParleyText, RgbaImage};

    const VIEWPORT_ID: u64 = 12;
    const WIDTH: u32 = 256;
    const HEIGHT: u32 = 144;

    // 1. Compile a vivid crimson Ossified Brute model with SSS PbrExtensions via rndr_pipeline.
    let brute_ext = PbrExtensions {
        subsurface_strength: 0.85,
        subsurface_color: [0.95, 0.16, 0.10],
        subsurface_extent: 0.65,
        ..PbrExtensions::default()
    };
    let mut brute_recipe = build_multires_carapace_recipe("running_brute_taa", 32, false);
    brute_recipe.bake.supersample = 1;
    brute_recipe.material.preset_name = "ossified_brute_flesh".to_owned();
    brute_recipe
        .material
        .colors
        .insert("pale_flesh".to_owned(), [0.92, 0.14, 0.10]);
    brute_recipe
        .material
        .colors
        .insert("necrosis_crevice".to_owned(), [0.65, 0.08, 0.06]);
    brute_recipe
        .material
        .colors
        .insert("bleached_bone".to_owned(), [0.94, 0.20, 0.14]);
    let brute_exec = FullPipelineExecutor::new().with_material(
        CreatureMaterialSpec::new("CrimsonBrute", Color::rgb(0.92, 0.12, 0.10), 0.05, 0.55)
            .with_extensions(brute_ext),
    );
    let mut cache = PipelineCache::new();
    let compiled = AssetPipeline::compile(&brute_recipe, &mut cache, &brute_exec)
        .expect("running brute compile must succeed");
    let brute_model = Arc::new(
        Model::read(compiled.glb_bytes.expect("brute GLB bytes"))
            .expect("brute GLB must parse via Model::read"),
    );

    // 2. Completely stationary camera looking across a clean neutral valley floor.
    let make_brute_scene = |x: f32, yaw_stride: f32, taa: Option<TaaConfig>, cut: bool| {
        let mut scene = Scene3d {
            camera: OrbitCamera {
                target: Vec3::new(0.0, 0.9, 0.0),
                yaw: 0.0,
                pitch: 0.12,
                distance: 6.2,
                ..OrbitCamera::default()
            },
            light: Light {
                toward: Vec3::new(-0.25, 0.72, 0.65).normalize(),
                color: Color::rgb(1.0, 0.97, 0.94),
                intensity: 1.35,
                ambient: 0.18,
                ..Light::default()
            },
            floor: Floor::Plain,
            sky: Some(Sky::new(SkyKind::Day)),
            view_mode: ViewMode::Lit,
            ao_strength: 0.0,
            taa,
            camera_cut: cut,
            ..Scene3d::default()
        };
        scene.cubes.push(Cube {
            shape: Shape::Bone,
            position: Vec3::new(x, 0.95, 0.0),
            rotation: Quat::from_rotation_y(yaw_stride),
            scale: Vec3::splat(1.25),
            ..Cube::default()
        });
        scene.skins.push(Skin {
            model: Arc::clone(&brute_model),
            bones: vec![0],
            morphs: Vec::new(),
        });
        scene
    };

    let shared = SharedScene::default();
    let mut app = App::new();
    let clock = Arc::new(ManualClock::new());
    app.set_clock(Arc::clone(&clock) as Arc<dyn rndr_core::clock::Clock>);
    {
        let world = app.world_mut();
        world.insert_resource::<Arc<dyn TextEngine>>(Arc::new(ParleyText::bundled()));
        let mut effects = GpuEffects::new();
        effects.insert(VIEWPORT_ID, Viewport::new(Arc::clone(&shared)));
        world.insert_resource(effects);
        world.insert_resource(WindowArea::new(WIDTH as f32, HEIGHT as f32));
        world.insert_resource(Input::default());

        let fill = || Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        };
        let root = world.spawn((fill(), Color::rgb(0.10, 0.14, 0.18)));
        let view = world.spawn((
            fill(),
            Absolute::fill(0.0),
            EffectSlot::new(VIEWPORT_ID).animated(),
        ));
        set_parent(world, view, root);
    }

    let mut exporter = Exporter::new().expect("headless Vulkan Exporter must initialize");
    let mut render_at = |app: &mut App, scene: Scene3d| -> RgbaImage {
        *shared.lock().unwrap() = scene;
        clock.advance(Duration::from_millis(16));
        app.update();
        let painted = rndr_paint::frame(app);
        exporter
            .render_frame(Some(app.world()), &painted, WIDTH, HEIGHT, 1.0)
            .expect("headless Vulkan render must succeed")
    };

    // 3. Ground-truth clean reference with TAA disabled at the final sprint position (x = +1.55).
    let ref_final = render_at(&mut app, make_brute_scene(1.55, 0.4, None, true));
    maybe_dump_review_png("brute_notaa_ref.png", &ref_final);

    // 4. Enable Wave 3 TAA: 4 warmup frames at x = -1.35, then sprint across stationary camera!
    let taa_on = Some(TaaConfig::default());
    let _ = render_at(&mut app, make_brute_scene(-1.35, -0.4, taa_on, true));
    for _ in 0..3 {
        let _ = render_at(&mut app, make_brute_scene(-1.35, -0.4, taa_on, false));
    }
    let sprint_steps = [(-0.65_f32, -0.2_f32), (0.0, 0.0), (0.65, 0.2), (1.55, 0.4)];
    let mut taa_final = ref_final.clone();
    for (x, yaw) in sprint_steps {
        taa_final = render_at(&mut app, make_brute_scene(x, yaw, taa_on, false));
    }
    maybe_dump_review_png("brute_taa_sprint.png", &taa_final);

    // 5. Measure disoccluded wake (center band 26%..56% where the Brute ran through at x=-0.65,
    //    x=0.0, and x=+0.65) vs clean no-TAA reference: assert ZERO ghost trails!
    let (ref_px, rem0) = ref_final.rgba.as_chunks::<4>();
    let (taa_px, rem1) = taa_final.rgba.as_chunks::<4>();
    assert!(rem0.is_empty() && rem1.is_empty());

    let mut wake_max_delta = 0u8;
    let mut wake_max_red_bleed = 0u8;
    let mut wake_delta_sum = 0u64;
    let mut wake_samples = 0u64;
    // Measure below the sky/grass horizon (42%..66% height) across the exact wake band (26%..56% width)
    // where the crimson Brute sprinted through on frames t-3, t-2, and t-1.
    for y in (HEIGHT * 42 / 100)..(HEIGHT * 66 / 100) {
        for x in (WIDTH * 26 / 100)..(WIDTH * 56 / 100) {
            let idx = (y * WIDTH + x) as usize;
            let [r0, g0, b0, _] = ref_px[idx];
            let [r1, g1, b1, _] = taa_px[idx];
            let d = r0.abs_diff(r1).max(g0.abs_diff(g1)).max(b0.abs_diff(b1));
            wake_max_delta = wake_max_delta.max(d);
            wake_max_red_bleed = wake_max_red_bleed.max(r1.saturating_sub(r0));
            wake_delta_sum += u64::from(d);
            wake_samples += 1;
        }
    }
    assert!(
        wake_samples > 200,
        "wake measurement window must cover background pixels"
    );
    let wake_mean_delta = wake_delta_sum as f64 / wake_samples as f64;
    assert!(
        wake_max_delta < 12 && wake_max_red_bleed <= 6 && wake_mean_delta < 2.0,
        "running Brute under stationary-camera TAA left ghost trail in disoccluded wake (max_delta={wake_max_delta}, red_bleed={wake_max_red_bleed}, mean_delta={wake_mean_delta:.2})"
    );

    // 6. Verify the moving Brute's final silhouette on the right half remains vivid crimson (no smearing).
    let mut brute_crimson_pixels = 0usize;
    for y in (HEIGHT * 25 / 100)..(HEIGHT * 78 / 100) {
        for x in (WIDTH * 60 / 100)..(WIDTH * 94 / 100) {
            let idx = (y * WIDTH + x) as usize;
            let [r, g, b, _] = taa_px[idx];
            if r > g.saturating_add(30) && r > b.saturating_add(30) {
                brute_crimson_pixels += 1;
            }
        }
    }
    assert!(
        brute_crimson_pixels > 40,
        "sprinting Brute silhouette must remain vivid crimson without TAA smearing (crimson_px={brute_crimson_pixels})"
    );
}
