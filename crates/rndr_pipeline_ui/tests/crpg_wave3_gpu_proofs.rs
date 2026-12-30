//! Wave 3 cross-crate Vulkan GPU proof combining:
//! - `rndr_pipeline::env_kit` (`build_coastal_village_kit`: spline road/stairs/fence/dock,
//!   SDF mossy rock formations, HalfEdge thatched cottage with split body & roof GLBs,
//!   structural timber stall, stone ruins archway, and world-space env decals)
//! - `rndr_game::tactical` (`TacticalPresentation`, `TacticalCamera`, `PartyController`,
//!   `OcclusionFadeController`, `RoofCutawayVolume`, `ground_rings_to_decals`)
//! - `rndr_motion` (`Viewport`, `TerrainMaterialStack`, `VegetationField`, `WaterSurface`,
//!   `DecalPass`)

use std::sync::Arc;

use glam::Vec3;
use rndr_core::{App, Color, EffectSlot, Layout, Size, Viewport as WindowArea};
use rndr_game::{
    ground_rings_to_decals, FormationKind, OcclusionFadeController, PartyController, PartyMember,
    RoofCutawayVolume, TacticalCamera, TacticalCameraConfig, TacticalCameraInput, TacticalLensMode,
    TacticalPresentation,
};
use rndr_motion::{
    Cube, Floor, Light, OrbitCamera, Scene3d, Shape, SharedScene, Sky, SkyKind, Terrain,
    TerrainMaterialStack, VegetationField, Viewport, WaterSurface, WorldDecal,
};
use rndr_pipeline::{build_coastal_village_kit, EnvAssetGlb};
use rndr_render::{Exporter, GpuEffects};

fn maybe_dump_wave3_png(name: &str, image: &rndr_render::RgbaImage) {
    if let Ok(dir) = std::env::var("RNDR_DUMP_WAVE3_PROOFS_DIR") {
        let path = std::path::Path::new(&dir);
        let _ = std::fs::create_dir_all(path);
        if let Ok(png) = rndr_render::encode_png(image) {
            let _ = std::fs::write(path.join(name), png);
        }
    }
}

/// Mounts a cooked `EnvAssetGlb` at exact 1:1 world-meter scale and returns its bone cube index.
fn mount_env_glb(scene: &mut Scene3d, asset: &EnvAssetGlb, position: Vec3, yaw: f32) -> usize {
    asset
        .mount_in_scene(scene, position, yaw)
        .unwrap_or_else(|err| panic!("env_kit GLB '{}' must mount: {err}", asset.name))
}

#[test]
fn crpg_env_kit_village_and_tactical_roof_cutaway_render_on_vulkan() {
    const W: u32 = 512;
    const H: u32 = 320;
    const WATER_LEVEL: f32 = 0.0;

    // 1. Sculpt a coastal village terrain sloping from a sunlit sandy cove (+Z/+X) up to
    //    a flat village terrace (center) and a northern ruins bluff (-Z).
    let res = 64u32;
    let size = 44.0_f32;
    let mut heights = Vec::with_capacity((res * res) as usize);
    for gz in 0..res {
        let z = ((gz as f32) / ((res - 1) as f32) - 0.5) * size;
        for gx in 0..res {
            let x = ((gx as f32) / ((res - 1) as f32) - 0.5) * size;
            let cove = if z > 8.0 {
                -((z - 8.0) * 0.32).clamp(0.0, 3.8)
            } else {
                0.0
            };
            let bluff = if z < -8.0 {
                ((-8.0 - z) * 0.34).clamp(0.0, 3.6)
            } else {
                0.0
            };
            let undulation = 0.18 * (x * 0.16).sin() * (z * 0.14).cos();
            heights.push(1.1 + cove + bluff + undulation);
        }
    }

    let mut terrain = Terrain {
        size,
        resolution: res,
        height_scale: 5.0,
        rock_slope: 0.34,
        snow_height: 25.0,
        heights: Some(heights),
        ..Terrain::default()
    }
    .with_materials(TerrainMaterialStack::crpg_coastal_village(128));
    let mut veg = VegetationField::crpg_coastal_meadow(size, 3030);

    // 2. Build the complete Wave 3 Environment Construction Kit and apply road/building masks!
    let kit = build_coastal_village_kit(&terrain, WATER_LEVEL, 3030);
    kit.apply_to_terrain_and_vegetation(&mut terrain, &mut veg);

    // 3. Assemble Scene3d with every cooked EnvAssetGlb + environmental decals.
    let mut scene = Scene3d {
        light: Light {
            toward: Vec3::new(0.56, 0.68, 0.48).normalize(),
            color: Color::rgb(1.0, 0.96, 0.88),
            intensity: 1.48,
            ambient: 0.18,
            ..Light::default()
        },
        floor: Floor::None,
        sky: Some(Sky::new(SkyKind::Day)),
        terrain: Some(terrain.clone()),
        vegetation: Some(veg),
        water: Some({
            let mut w = WaterSurface::tropical_cove(WATER_LEVEL);
            w.bounds_min = [-22.0, 6.0];
            w.bounds_max = [22.0, 22.0];
            w
        }),
        ao_strength: 0.48,
        camera_cut: true,
        ..Scene3d::default()
    };

    mount_env_glb(&mut scene, &kit.road.asset, Vec3::ZERO, 0.0);
    mount_env_glb(&mut scene, &kit.cliff_stairs.asset, Vec3::ZERO, 0.0);
    mount_env_glb(&mut scene, &kit.meadow_fence.asset, Vec3::ZERO, 0.0);
    mount_env_glb(&mut scene, &kit.cove_dock.asset, Vec3::ZERO, 0.0);
    for rock in &kit.rock_formations {
        mount_env_glb(&mut scene, &rock.asset, Vec3::ZERO, 0.0);
    }
    mount_env_glb(&mut scene, &kit.cottage.body, Vec3::ZERO, 0.0);
    let cottage_roof_bone = mount_env_glb(&mut scene, &kit.cottage.roof, Vec3::ZERO, 0.0);
    mount_env_glb(&mut scene, &kit.market_stall.asset, Vec3::ZERO, 0.0);
    mount_env_glb(&mut scene, &kit.stone_ruins.asset, Vec3::ZERO, 0.0);

    // 4. Configure Wave 3 CRPG TacticalPresentation centered on the thatched cottage & plaza!
    let world_cutaway = kit.cottage.cutaway_bounds.clone();
    let cottage_center = (world_cutaway.bounds_min + world_cutaway.bounds_max) * 0.5;
    let plaza_spot = kit.cottage_position + Vec3::new(4.2, 0.0, 3.0);
    let plaza_y = terrain.height_at(plaza_spot.x, plaza_spot.z);

    let mut party = PartyController::new(vec![
        PartyMember::ally(1, "Leader", Vec3::new(plaza_spot.x, plaza_y, plaza_spot.z)),
        PartyMember::ally(
            2,
            "Ranger",
            Vec3::new(
                plaza_spot.x - 1.5,
                terrain.height_at(plaza_spot.x - 1.5, plaza_spot.z + 1.1),
                plaza_spot.z + 1.1,
            ),
        ),
        PartyMember::ally(
            3,
            "Mage",
            Vec3::new(
                plaza_spot.x + 1.4,
                terrain.height_at(plaza_spot.x + 1.4, plaza_spot.z + 1.2),
                plaza_spot.z + 1.2,
            ),
        ),
    ]);
    party.formation = FormationKind::Diamond;
    party.formation_spacing = 1.65;
    party.members[0].selected = true;
    party.members[1].selected = true;
    party.active_move_order = Some(Vec3::new(
        cottage_center.x,
        terrain.height_at(cottage_center.x, cottage_center.z),
        cottage_center.z,
    ));

    // Place stylized hero pillar markers so each party member is clearly visible on screen!
    let hero_colors = [
        Color::rgb(0.18, 0.62, 0.48),
        Color::rgb(0.24, 0.46, 0.78),
        Color::rgb(0.62, 0.34, 0.74),
    ];
    let hero_cube_start = scene.cubes.len();
    for (member, color) in party.members.iter().zip(hero_colors) {
        scene.cubes.push(Cube {
            shape: Shape::Cylinder,
            position: member.position + Vec3::Y * 0.85,
            scale: Vec3::new(0.55, 1.7, 0.55),
            color,
            ..Cube::default()
        });
    }

    let mut occlusion = OcclusionFadeController::default();
    occlusion.add_roof_volume(RoofCutawayVolume::new(
        "village_cottage",
        world_cutaway.bounds_min,
        world_cutaway.bounds_max,
        vec![cottage_roof_bone],
    ));

    let cam_focus = (kit.cottage_position + plaza_spot) * 0.5 + Vec3::Y * 0.9;
    let mut tactical_cam = TacticalCamera::new(
        cam_focus,
        TacticalLensMode::LongLens { fov_degrees: 28.0 },
        TacticalCameraConfig {
            dof_aperture: 0.0,
            ..TacticalCameraConfig::default()
        },
    );
    tactical_cam.set_angles(0.32, 0.72);
    tactical_cam.set_zoom(21.0);
    tactical_cam.follow_party = false;

    let mut presentation = TacticalPresentation::new(tactical_cam, party, occlusion);
    let env_decals: Vec<WorldDecal> = kit.decals.iter().map(|d| d.to_world_decal()).collect();

    let shared = SharedScene::default();
    let mut app = App::new();
    {
        let world = app.world_mut();
        world.insert_resource(WindowArea::new(W as f32, H as f32));
        let mut effects = GpuEffects::new();
        effects.insert(1, Viewport::new(Arc::clone(&shared)));
        world.insert_resource(effects);
        world.spawn((
            Layout {
                width: Size::Fill,
                height: Size::Fill,
                ..Layout::column()
            },
            EffectSlot::new(1),
        ));
    }

    let mut gpu = Exporter::new().expect("headless Vulkan exporter");
    let mut render = |current_scene: &Scene3d| -> rndr_render::RgbaImage {
        *shared.lock().unwrap() = current_scene.clone();
        app.update();
        let frame = rndr_paint::frame(&mut app);
        gpu.render_frame(Some(app.world()), &frame, W, H, 1.0)
            .unwrap()
    };

    // Frame 1: Party outside cottage -> thatch roof is 100% intact!
    let input = TacticalCameraInput::default();
    let rings_outside = presentation.step_and_apply(0.016, &input, Some(&terrain), &mut scene);
    assert!(
        !presentation.occlusion.is_roof_cut_away("village_cottage"),
        "roof must remain opaque while party is outside cottage"
    );
    assert!(
        (scene.cubes[cottage_roof_bone].look.opacity - 1.0).abs() < 1e-3,
        "cottage roof bone opacity must stay 1.0 when outside"
    );
    scene.decals = env_decals
        .iter()
        .copied()
        .chain(ground_rings_to_decals(&rings_outside))
        .collect();
    let intact_img = render(&scene);
    maybe_dump_wave3_png("wave3_village_roof_intact.png", &intact_img);

    // Frame 2: Move leader inside the thatched cottage interior -> smooth roof cutaway!
    let inside_pos = Vec3::new(
        cottage_center.x,
        terrain
            .height_at(cottage_center.x, cottage_center.z)
            .max(world_cutaway.bounds_min.y + 0.15),
        cottage_center.z,
    );
    presentation.party.members[0].position = inside_pos;
    scene.cubes[hero_cube_start].position = inside_pos + Vec3::Y * 0.85;

    let mut rings_inside = Vec::new();
    for _ in 0..45 {
        rings_inside = presentation.step_and_apply(0.033, &input, Some(&terrain), &mut scene);
    }
    assert!(
        presentation.occlusion.is_roof_cut_away("village_cottage"),
        "entering cottage interior footprint must trigger roof cutaway"
    );
    assert!(
        scene.cubes[cottage_roof_bone].look.opacity < 0.05,
        "cottage roof opacity must fade cleanly to cutaway (< 0.05), got {}",
        scene.cubes[cottage_roof_bone].look.opacity
    );
    // Keep camera identical for clean before/after comparison.
    let _: OrbitCamera = scene.camera;
    scene.decals = env_decals
        .iter()
        .copied()
        .chain(ground_rings_to_decals(&rings_inside))
        .collect();
    let cutaway_img = render(&scene);
    maybe_dump_wave3_png("wave3_village_roof_cutaway.png", &cutaway_img);

    // Verify the cottage roof visibly vanished on screen in Vulkan!
    let (a_px, r0) = intact_img.rgba.as_chunks::<4>();
    let (b_px, r1) = cutaway_img.rgba.as_chunks::<4>();
    assert!(r0.is_empty() && r1.is_empty());
    let mut diff_px = 0usize;
    for (pa, pb) in a_px.iter().zip(b_px.iter()) {
        let d = u32::from(pa[0].abs_diff(pb[0]))
            + u32::from(pa[1].abs_diff(pb[1]))
            + u32::from(pa[2].abs_diff(pb[2]));
        if d > 18 {
            diff_px += 1;
        }
    }
    assert!(
        diff_px > 2_500,
        "cutting away the thatched cottage roof must visibly change the rendered cottage pixels (diff_px={diff_px})"
    );
}
