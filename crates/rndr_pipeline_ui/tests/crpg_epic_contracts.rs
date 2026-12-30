//! Cross-wave CRPG & High-Craft Environment Production integration contract suite.
//!
//! Verifies that all six CRPG gaps shipped across Waves 1–3 interoperate end-to-end
//! on headless Vulkan hardware with zero regressions to RNDR Fold:
//! 1. Full Wave 1–3 + Photoreal Finish stack rendering (512px height-blended POM &
//!    anti-tiled PBR terrain, tropical cove water, multi-species alpha-cutout vegetation,
//!    baked static lightmap + dynamic character probes, 2048px shadows, screen-space contact
//!    shadows, AgX filmic grading, declarative micro-clutter, articulated geared heroes,
//!    cooked `env_kit` village GLBs, world decals, and tactical ground rings) and exact
//!    byte-for-byte restoration of RNDR Fold pixels on the same `Viewport`.
//! 2. RNDR Fold vegetation frustum/cascade culling, canopy shadow casting, and bounded
//!    chunk residency eviction under live `TacticalCamera` edge-panning in both
//!    `LongLens` and `Orthographic` modes.
//! 3. Static baked lightmap contact AO & bounce vs dynamic L0+L1 SH character probes,
//!    plus end-to-end `NavMesh` + `pick_terrain` + `click_to_move` + `PartyController`
//!    + `RoofCutawayVolume` live Vulkan roof cutaway and restoration flow.
//! 4. Environment construction kit interoperability: spline roads/stairs/fences/docks,
//!    seabed-anchored pilings, SDF rocks, HalfEdge split cottage body+roof, timber stall,
//!    stone ruins, terrain splat + vegetation exclusion enforcement, 1:1 GLB mounting,
//!    and decal + tactical formation ring packing across all `FormationKind` variants.
//! 5. Photoreal CRPG Finish GPU contracts on headless Vulkan: screen-space contact shadow
//!    darkening, `PreserveSdr`/`AgxFilmic`/`AcesFilmic` tone mapping distinction, 512px
//!    terrain POM + anti-tiling relief, and alpha-cutout L-system trees + 2048px dappled
//!    shadows + declarative `scatter_clutter` (`seam`, `disc`, `dock`, `seabed`) + geared
//!    character stance transitions (`NaturalIdle` vs `CombatReady`).

use std::sync::{Arc, Mutex};

use glam::{Vec2, Vec3};
use rndr_core::{App, Color, EffectSlot, Layout, Size, Viewport as WindowArea};
use rndr_game::{
    compute_formation_slots, ground_rings_to_decals, pick_terrain, FormationKind,
    OcclusionFadeController, PartyController, PartyMember, RoofCutawayVolume, TacticalCamera,
    TacticalCameraConfig, TacticalCameraInput, TacticalLensMode, TacticalPresentation,
};
use rndr_motion::{
    bake_scene_lightmap_with_canopies, canopy_spheres, eval_sh_l1, extract_character_probes,
    pack_decals_uniform, scatter_vegetation, Cube, Floor, Light, LightmapConfig, Look, Model,
    NavMesh, OrbitCamera, Scene3d, Shape, SharedScene, Sky, SkyKind, Terrain, TerrainMaterialStack,
    TerrainSplatMap, TonemapMode, VegetationField, VegetationResidencyStats, Viewport,
    WaterSurface, WorldDecal, DECALS_UNIFORM_FLOATS, MAX_LOCAL_PROBES, MAX_WORLD_DECALS,
};
use rndr_pipeline::{
    build_coastal_village_kit, mount_geared_character, scatter_clutter, CharacterStance,
    ClutterPropKind, ClutterScatterSpec, CoastalVillageKit, EnvAssetGlb, GearedCharacterSpec,
    HeroArchetype,
};
use rndr_render::{EffectContext, Exporter, GpuEffect, GpuEffects, RgbaImage};

const WATER_LEVEL: f32 = 0.0;

/// Thin `GpuEffect` wrapper retaining shared read access to live `Viewport` telemetry.
struct ObservedViewport(Arc<Mutex<Viewport>>);

impl GpuEffect for ObservedViewport {
    fn draw(&mut self, cx: &mut EffectContext<'_>) {
        self.0
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .draw(cx);
    }
}

/// Deterministic sculpted coastal village terrain:
/// - Sunlit sandy cove sloping below `WATER_LEVEL` on the south/east shoreline (`z > 6.5`)
/// - Flat village terrace around the origin (`y ≈ 1.1`)
/// - Rising northern bluff (`z < -8.0`) for cliff stairs and headland stone ruins
fn build_coastal_terrain(size: f32, res: u32, with_materials: bool) -> Terrain {
    let mut heights = Vec::with_capacity((res * res) as usize);
    for gz in 0..res {
        let z = ((gz as f32) / ((res - 1) as f32) - 0.5) * size;
        for gx in 0..res {
            let x = ((gx as f32) / ((res - 1) as f32) - 0.5) * size;
            let cove = if z > 6.5 {
                -((z - 6.5) * 0.34).clamp(0.0, 3.8)
            } else {
                0.0
            };
            let eastern_inlet = if x > 10.0 && z < -3.0 {
                -((x - 10.0) * 0.28).clamp(0.0, 2.4)
            } else {
                0.0
            };
            let bluff = if z < -8.0 {
                ((-8.0 - z) * 0.32).clamp(0.0, 3.4)
            } else {
                0.0
            };
            let undulation = 0.16 * (x * 0.15).sin() * (z * 0.13).cos();
            heights.push(1.1 + cove + eastern_inlet + bluff + undulation);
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
    };
    if with_materials {
        let mut stack = TerrainMaterialStack::crpg_coastal_village(64);
        stack.splat = TerrainSplatMap::from_terrain_rules(&terrain, 64);
        terrain = terrain.with_materials(stack);
    }
    terrain
}

/// Mounts a cooked `EnvAssetGlb` at exact 1:1 world-meter scale and returns its bone cube index.
fn mount_env_glb(scene: &mut Scene3d, asset: &EnvAssetGlb, position: Vec3, yaw: f32) -> usize {
    asset
        .mount_in_scene(scene, position, yaw)
        .unwrap_or_else(|err| panic!("env_kit GLB '{}' must mount: {err}", asset.name))
}

/// Mounts every asset in a `CoastalVillageKit` into `scene` at its authored world placement
/// and returns the bone index of the cottage roof for cutaway control.
fn mount_village_kit(scene: &mut Scene3d, kit: &CoastalVillageKit) -> usize {
    // Spline-built world-space assets sit directly in world coordinates.
    mount_env_glb(scene, &kit.road.asset, Vec3::ZERO, 0.0);
    mount_env_glb(scene, &kit.cliff_stairs.asset, Vec3::ZERO, 0.0);
    mount_env_glb(scene, &kit.meadow_fence.asset, Vec3::ZERO, 0.0);
    mount_env_glb(scene, &kit.cove_dock.asset, Vec3::ZERO, 0.0);

    // Modular local-space architectural & natural assets mount at their world anchors.
    for rock in &kit.rock_formations {
        mount_env_glb(scene, &rock.asset, rock.position, rock.yaw);
    }
    mount_env_glb(
        scene,
        &kit.cottage.body,
        kit.cottage_position,
        kit.cottage_yaw,
    );
    let roof_bone = mount_env_glb(
        scene,
        &kit.cottage.roof,
        kit.cottage_position,
        kit.cottage_yaw,
    );
    mount_env_glb(
        scene,
        &kit.market_stall.asset,
        kit.market_stall_position,
        kit.market_stall_yaw,
    );
    mount_env_glb(
        scene,
        &kit.stone_ruins.asset,
        kit.stone_ruins_position,
        kit.stone_ruins_yaw,
    );
    roof_bone
}

/// Projects a world-space point into normalized viewport UVs (`[0, 0]` top-left to `[1, 1]` bottom-right)
/// matching `OrbitCamera::ray`.
fn project_world_to_uv(camera: &OrbitCamera, world: Vec3, aspect: f32) -> [f32; 2] {
    let clip = camera.view_projection(aspect) * world.extend(1.0);
    let inv_w = if clip.w.abs() > 1e-6 {
        1.0 / clip.w
    } else {
        1.0
    };
    let ndc = clip.truncate() * inv_w;
    [ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5]
}

/// Computes `(changed_pixels, mean_rgb_l1_delta)` across two equal-length RGBA8 frames.
fn pixel_diff_stats(a: &[u8], b: &[u8], threshold: u32) -> (usize, f64) {
    assert_eq!(
        a.len(),
        b.len(),
        "RGBA buffers must have identical byte length"
    );
    let (a_px, rem_a) = a.as_chunks::<4>();
    let (b_px, rem_b) = b.as_chunks::<4>();
    assert!(rem_a.is_empty() && rem_b.is_empty());

    let mut changed = 0usize;
    let mut delta_sum = 0u64;
    for (pa, pb) in a_px.iter().zip(b_px.iter()) {
        let d = u32::from(pa[0].abs_diff(pb[0]))
            + u32::from(pa[1].abs_diff(pb[1]))
            + u32::from(pa[2].abs_diff(pb[2]));
        delta_sum += u64::from(d);
        if d > threshold {
            changed += 1;
        }
    }
    let mean_channel_delta = if a_px.is_empty() {
        0.0
    } else {
        delta_sum as f64 / (a_px.len() as f64 * 3.0)
    };
    (changed, mean_channel_delta)
}

/// Validates RGBA8 frame opacity and computes `(non_black_px, mean_luma, luma_std)`.
fn frame_health_stats(rgba: &[u8]) -> (usize, f64, f64) {
    let (px, rem) = rgba.as_chunks::<4>();
    assert!(rem.is_empty(), "RGBA buffer length must be a multiple of 4");
    let mut non_black = 0usize;
    let mut luma_sum = 0.0_f64;
    let mut luma_sq_sum = 0.0_f64;
    for &[r, g, b, a] in px {
        assert_eq!(
            a, 255,
            "rendered frame must stay fully opaque without alpha corruption"
        );
        let luma = 0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b);
        luma_sum += luma;
        luma_sq_sum += luma * luma;
        if r > 4 || g > 4 || b > 4 {
            non_black += 1;
        }
    }
    let n = px.len().max(1) as f64;
    let mean_luma = luma_sum / n;
    let luma_std = ((luma_sq_sum / n) - mean_luma * mean_luma).max(0.0).sqrt();
    (non_black, mean_luma, luma_std)
}

/// Projects a world-space AABB into a clamped pixel rectangle `(x0, x1, y0, y1)`.
fn project_world_aabb_to_rect(
    camera: &OrbitCamera,
    min: Vec3,
    max: Vec3,
    width: u32,
    height: u32,
) -> (u32, u32, u32, u32) {
    let aspect = width as f32 / height as f32;
    let corners = [
        Vec3::new(min.x, min.y, min.z),
        Vec3::new(max.x, min.y, min.z),
        Vec3::new(min.x, min.y, max.z),
        Vec3::new(max.x, min.y, max.z),
        Vec3::new(min.x, max.y, min.z),
        Vec3::new(max.x, max.y, min.z),
        Vec3::new(min.x, max.y, max.z),
        Vec3::new(max.x, max.y, max.z),
    ];
    let (mut min_u, mut max_u) = (1.0_f32, 0.0_f32);
    let (mut min_v, mut max_v) = (1.0_f32, 0.0_f32);
    for c in corners {
        let [u, v] = project_world_to_uv(camera, c, aspect);
        min_u = min_u.min(u);
        max_u = max_u.max(u);
        min_v = min_v.min(v);
        max_v = max_v.max(v);
    }
    let x0 = ((min_u.clamp(0.0, 1.0) * width as f32).floor() as u32).min(width.saturating_sub(1));
    let x1 = ((max_u.clamp(0.0, 1.0) * width as f32).ceil() as u32).min(width);
    let y0 = ((min_v.clamp(0.0, 1.0) * height as f32).floor() as u32).min(height.saturating_sub(1));
    let y1 = ((max_v.clamp(0.0, 1.0) * height as f32).ceil() as u32).min(height);
    (x0, x1, y0, y1)
}

/// Compares luminance within pixel rect `(x0..x1, y0..y1)` of `before` vs `after`.
/// Returns `(mean_luma_before, mean_luma_after, darker_px, brighter_px, changed_px)`.
#[allow(clippy::too_many_arguments)]
fn rect_luma_comparison(
    before: &[u8],
    after: &[u8],
    width: u32,
    x0: u32,
    x1: u32,
    y0: u32,
    y1: u32,
    luma_eps: f64,
    rgb_threshold: u32,
) -> (f64, f64, usize, usize, usize) {
    let (a_px, rem_a) = before.as_chunks::<4>();
    let (b_px, rem_b) = after.as_chunks::<4>();
    assert!(rem_a.is_empty() && rem_b.is_empty());

    let mut sum_a = 0.0_f64;
    let mut sum_b = 0.0_f64;
    let mut count = 0usize;
    let mut darker = 0usize;
    let mut brighter = 0usize;
    let mut changed = 0usize;

    for y in y0..y1 {
        for x in x0..x1 {
            let idx = (y * width + x) as usize;
            let pa = a_px[idx];
            let pb = b_px[idx];
            let la =
                0.2126 * f64::from(pa[0]) + 0.7152 * f64::from(pa[1]) + 0.0722 * f64::from(pa[2]);
            let lb =
                0.2126 * f64::from(pb[0]) + 0.7152 * f64::from(pb[1]) + 0.0722 * f64::from(pb[2]);
            sum_a += la;
            sum_b += lb;
            count += 1;
            if lb + luma_eps < la {
                darker += 1;
            } else if lb > la + luma_eps {
                brighter += 1;
            }
            let d = u32::from(pa[0].abs_diff(pb[0]))
                + u32::from(pa[1].abs_diff(pb[1]))
                + u32::from(pa[2].abs_diff(pb[2]));
            if d > rgb_threshold {
                changed += 1;
            }
        }
    }

    let denom = count.max(1) as f64;
    (sum_a / denom, sum_b / denom, darker, brighter, changed)
}

/// Sets up a headless Vulkan `App`, `Exporter`, `SharedScene`, and observed `Viewport`.
struct HeadlessHarness {
    app: App,
    gpu: Exporter,
    shared: SharedScene,
    viewport: Arc<Mutex<Viewport>>,
    width: u32,
    height: u32,
}

impl HeadlessHarness {
    fn new(width: u32, height: u32) -> Self {
        let shared = SharedScene::default();
        let viewport = Arc::new(Mutex::new(Viewport::new(Arc::clone(&shared))));
        let mut app = App::new();
        {
            let world = app.world_mut();
            world.insert_resource(WindowArea::new(width as f32, height as f32));
            let mut effects = GpuEffects::new();
            effects.insert(1, ObservedViewport(Arc::clone(&viewport)));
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
        let gpu = Exporter::new().expect("headless Vulkan exporter must initialize");
        Self {
            app,
            gpu,
            shared,
            viewport,
            width,
            height,
        }
    }

    fn render(&mut self, scene: &Scene3d) -> RgbaImage {
        *self.shared.lock().unwrap() = scene.clone();
        self.app.update();
        let frame = rndr_paint::frame(&mut self.app);
        self.gpu
            .render_frame(Some(self.app.world()), &frame, self.width, self.height, 1.0)
            .expect("headless Vulkan frame render must succeed")
    }

    fn veg_stats(&self) -> VegetationResidencyStats {
        self.viewport.lock().unwrap().vegetation_residency_stats()
    }
}

/// Point-to-polyline minimum distance in XZ for verifying vegetation road exclusions.
fn distance_to_polyline_xz(point: [f32; 2], polyline: &[[f32; 2]]) -> f32 {
    if polyline.is_empty() {
        return f32::INFINITY;
    }
    if polyline.len() == 1 {
        return (point[0] - polyline[0][0]).hypot(point[1] - polyline[0][1]);
    }
    let p = Vec2::new(point[0], point[1]);
    let mut best = f32::INFINITY;
    for seg in polyline.windows(2) {
        let a = Vec2::new(seg[0][0], seg[0][1]);
        let b = Vec2::new(seg[1][0], seg[1][1]);
        let ab = b - a;
        let len_sq = ab.length_squared();
        let t = if len_sq > 1e-8 {
            ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let proj = a + ab * t;
        best = best.min(p.distance(proj));
    }
    best
}

#[test]
fn crpg_wave1_to_3_full_stack_renders_and_restores_byte_identical_fold() {
    const W: u32 = 256;
    const H: u32 = 160;
    const SIZE: f32 = 44.0;

    let mut harness = HeadlessHarness::new(W, H);

    // 1. Clean RNDR Fold baseline: no TerrainMaterialStack, no WaterSurface, no VegetationField,
    //    no SceneLightmap, no WorldDecals, perspective OrbitCamera (`ortho_height: None`).
    let bare_terrain = build_coastal_terrain(SIZE, 48, false);
    assert!(bare_terrain.materials.is_none());

    let baseline_camera = OrbitCamera {
        target: Vec3::new(0.0, 0.8, 3.5),
        yaw: 0.28,
        pitch: 0.56,
        distance: 22.0,
        fov_y: 34.0_f32.to_radians(),
        fit: 0.0,
        ortho_height: None,
    };
    let baseline_scene = Scene3d {
        camera: baseline_camera,
        light: Light {
            toward: Vec3::new(0.55, 0.68, 0.48).normalize(),
            color: Color::rgb(1.0, 0.96, 0.88),
            intensity: 1.45,
            ambient: 0.18,
            ..Light::default()
        },
        floor: Floor::None,
        sky: Some(Sky::new(SkyKind::Day)),
        terrain: Some(bare_terrain),
        water: None,
        vegetation: None,
        lightmap: None,
        decals: Vec::new(),
        probes: Vec::new(),
        contact_shadow_strength: 0.0,
        shadow_map_resolution: 0,
        tonemap: TonemapMode::PreserveSdr,
        ao_strength: 0.45,
        camera_cut: true,
        ..Scene3d::default()
    };

    let baseline_img = harness.render(&baseline_scene);
    assert_eq!(baseline_img.rgba.len(), (W * H * 4) as usize);

    // 2. Full Wave 1–3 + Photoreal Finish CRPG stack on the SAME Viewport instance:
    //    512px POM & anti-tiled TerrainMaterialStack + WaterSurface::tropical_cove +
    //    VegetationField::crpg_coastal_meadow + baked lightmap + character probes +
    //    2048px shadow map + contact shadows + AgX filmic grading + declarative clutter +
    //    geared Knight & CoastalRaider + cooked CoastalVillageKit GLBs + decals & ground rings.
    let mut crpg_terrain = build_coastal_terrain(SIZE, 48, false);
    let mut stack = TerrainMaterialStack::crpg_coastal_village(512);
    stack.tile_resolution = 512;
    stack.splat = TerrainSplatMap::from_terrain_rules(&crpg_terrain, 512);
    assert!(
        stack.parallax_scale > 0.0
            && stack.anti_tiling > 0.0
            && stack.effective_tile_resolution() == 512
            && stack.splat.resolution == 512,
        "crpg_coastal_village(512) must enable 512px tile/splat resolution, POM, and anti-tiling"
    );
    crpg_terrain = crpg_terrain.with_materials(stack);

    let mut veg = VegetationField::crpg_coastal_meadow(SIZE, 4040);
    veg.chunk_size = 11.0;

    let kit = build_coastal_village_kit(&crpg_terrain, WATER_LEVEL, 4040);
    kit.apply_to_terrain_and_vegetation(&mut crpg_terrain, &mut veg);

    let chunks = scatter_vegetation(&crpg_terrain, &veg);
    let canopies = canopy_spheres(&chunks);
    assert!(
        !canopies.is_empty(),
        "coastal meadow must produce tree canopies for lightmap bake"
    );

    // Bake lightmap with static village structure proxy + scattered tree canopies.
    let mut bake_scene = Scene3d {
        light: baseline_scene.light,
        sky: baseline_scene.sky,
        terrain: Some(crpg_terrain.clone()),
        ..Scene3d::default()
    };
    let cottage_center =
        (kit.cottage.cutaway_bounds.bounds_min + kit.cottage.cutaway_bounds.bounds_max) * 0.5;
    bake_scene.cubes.push(Cube {
        position: cottage_center,
        scale: (kit.cottage.cutaway_bounds.bounds_max - kit.cottage.cutaway_bounds.bounds_min)
            .max(Vec3::splat(1.0)),
        color: Color::rgb(0.68, 0.62, 0.52),
        ..Cube::default()
    });
    let lm_cfg = LightmapConfig {
        resolution: 32,
        samples_per_texel: 16,
        ao_radius: 5.0,
        ao_strength: 0.88,
        bounce_strength: 0.90,
        denoise_passes: 1,
        ..LightmapConfig::default()
    };
    let (lightmap, lm_stats) = bake_scene_lightmap_with_canopies(&bake_scene, &canopies, &lm_cfg);
    assert!(
        lightmap.is_active() && lm_stats.occluder_canopies > 0 && lm_stats.min_ao < 0.75,
        "full-stack lightmap bake must be active with canopy/structure AO: {lm_stats:?}"
    );
    let char_probes = extract_character_probes(&bake_scene, &lightmap, [4, 4], 1.2);
    assert!(
        !char_probes.is_empty() && char_probes.len() <= MAX_LOCAL_PROBES,
        "character probes must populate within MAX_LOCAL_PROBES"
    );

    let mut crpg_scene = Scene3d {
        camera: baseline_camera,
        light: baseline_scene.light,
        floor: Floor::None,
        sky: Some(Sky::new(SkyKind::Day)),
        terrain: Some(crpg_terrain.clone()),
        vegetation: Some(veg),
        water: Some({
            let mut w = WaterSurface::tropical_cove(WATER_LEVEL);
            w.bounds_min = [-22.0, 5.0];
            w.bounds_max = [22.0, 22.0];
            w
        }),
        lightmap: Some(lightmap),
        probes: char_probes,
        ao_strength: 0.48,
        contact_shadow_strength: 0.78,
        shadow_map_resolution: 2048,
        tonemap: TonemapMode::AgxFilmic,
        camera_cut: true,
        ..Scene3d::default()
    };

    let cottage_roof_bone = mount_village_kit(&mut crpg_scene, &kit);

    // Declarative micro-clutter (wall seam, village disc, dockside cargo, and shallow seabed).
    let clutter_script = r#"
        scatter_clutter {
            seed 4040;
            seam (-6.0, -2.0) -> (2.0, -2.0) offset 0.35 density 0.9 [SeamWeeds, ScatteredPebbles, SupplyCrate];
            disc (0.5, 2.5) radius 3.8 density 0.28 [HoopedBarrel, WickerBasket, HayBale, FallenTwigs];
            dock (1.5, 0.65, 8.5) -> (1.5, 0.65, 13.5) half_width 1.1 count 6 [CoiledRope, HoopedBarrel, SupplyCrate];
            seabed (0.0, 12.5) radius 5.5 depth 0.12..2.2 count 10 [SubmergedPebbles, SubmergedSeaweed];
        }
    "#;
    let clutter_spec = ClutterScatterSpec::from_script(clutter_script)
        .expect("declarative clutter script must parse");
    let clutter_out = scatter_clutter(&clutter_spec, &crpg_terrain, WATER_LEVEL);
    assert!(
        !clutter_out.instances.is_empty(),
        "scatter_clutter must produce grounded clutter instances"
    );
    let clutter_parts = clutter_out.mount_in_scene(&mut crpg_scene);
    assert!(
        clutter_parts > 0,
        "mount_in_scene must mount clutter assemblies into Scene3d"
    );

    // Articulated geared characters: Knight + CoastalRaider.
    let plaza_spot = Vec3::new(0.5, crpg_terrain.height_at(0.5, 2.0), 2.0);
    let knight_rig = mount_geared_character(
        &GearedCharacterSpec::new(
            "Sir Aldric",
            HeroArchetype::Knight,
            CharacterStance::NaturalIdle,
            plaza_spot,
            0.35,
        ),
        &mut crpg_scene,
    );
    let raider_spot = Vec3::new(3.2, crpg_terrain.height_at(3.2, 4.2), 4.2);
    let raider_rig = mount_geared_character(
        &GearedCharacterSpec::new(
            "Cove Raider",
            HeroArchetype::CoastalRaider,
            CharacterStance::CombatReady,
            raider_spot,
            -2.4,
        ),
        &mut crpg_scene,
    );
    assert!(
        knight_rig.part_count() >= 26 && raider_rig.part_count() >= 26,
        "geared heroes must mount articulated rigs (knight={}, raider={})",
        knight_rig.part_count(),
        raider_rig.part_count()
    );

    // Tactical party + ground rings + environmental decals.
    let mut party = PartyController::new(vec![
        PartyMember::ally(1, "Vanguard", plaza_spot),
        PartyMember::ally(
            2,
            "Ranger",
            Vec3::new(-1.8, crpg_terrain.height_at(-1.8, 3.2), 3.2),
        ),
        PartyMember::ally(
            3,
            "Cleric",
            Vec3::new(2.2, crpg_terrain.height_at(2.2, 3.0), 3.0),
        ),
    ]);
    party.formation = FormationKind::Diamond;
    party.active_move_order = Some(Vec3::new(-2.0, crpg_terrain.height_at(-2.0, 5.0), 5.0));

    let mut occlusion = OcclusionFadeController::default();
    occlusion.add_roof_volume(RoofCutawayVolume::new(
        "coastal_cottage",
        kit.cottage.cutaway_bounds.bounds_min,
        kit.cottage.cutaway_bounds.bounds_max,
        vec![cottage_roof_bone],
    ));

    let mut tactical_cam = TacticalCamera::new(
        baseline_camera.target,
        TacticalLensMode::LongLens { fov_degrees: 30.0 },
        TacticalCameraConfig {
            dof_aperture: 0.0,
            ..TacticalCameraConfig::default()
        },
    );
    tactical_cam.set_angles(baseline_camera.yaw, baseline_camera.pitch);
    tactical_cam.set_zoom(14.0);
    let mut presentation = TacticalPresentation::new(tactical_cam, party, occlusion);
    let rings = presentation.step_and_apply(
        0.016,
        &TacticalCameraInput::default(),
        Some(&crpg_terrain),
        &mut crpg_scene,
    );
    crpg_scene.camera = baseline_camera;
    crpg_scene.decals = kit
        .decals
        .iter()
        .map(|d| d.to_world_decal())
        .chain(ground_rings_to_decals(&rings))
        .collect();
    assert!(!crpg_scene.decals.is_empty());

    let crpg_img = harness.render(&crpg_scene);
    assert_eq!(crpg_img.rgba.len(), (W * H * 4) as usize);

    // Inspect visual richness & non-collapse signals on the full CRPG frame.
    let (changed_px, mean_delta) = pixel_diff_stats(&baseline_img.rgba, &crpg_img.rgba, 12);
    assert!(
        changed_px > (W * H) as usize / 5 && mean_delta > 8.0,
        "full CRPG stack must strongly diverge from bare baseline (changed_px={changed_px}, mean_delta={mean_delta:.2})"
    );

    let (crpg_px, rem) = crpg_img.rgba.as_chunks::<4>();
    assert!(rem.is_empty());
    let mut turquoise_water_px = 0usize;
    let mut foliage_green_px = 0usize;
    let mut luma_sum = 0.0_f64;
    let mut luma_sq_sum = 0.0_f64;
    let mut non_black_px = 0usize;

    for &[r, g, b, a] in crpg_px {
        assert_eq!(
            a, 255,
            "rendered frame must stay fully opaque without alpha corruption"
        );
        let luma = 0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b);
        luma_sum += luma;
        luma_sq_sum += luma * luma;
        if r > 4 || g > 4 || b > 4 {
            non_black_px += 1;
        }
        if b > r.saturating_add(10) && g > r.saturating_add(6) {
            turquoise_water_px += 1;
        }
        if g > r.saturating_add(8) && g > b.saturating_add(8) {
            foliage_green_px += 1;
        }
    }
    let n = crpg_px.len() as f64;
    let mean_luma = luma_sum / n;
    let luma_std = ((luma_sq_sum / n) - mean_luma * mean_luma).max(0.0).sqrt();

    assert!(
        non_black_px > (W * H) as usize * 95 / 100
            && (20.0..=235.0).contains(&mean_luma)
            && luma_std > 12.0,
        "full CRPG frame must not collapse to black/white/flat (non_black={non_black_px}, mean_luma={mean_luma:.2}, std={luma_std:.2})"
    );
    assert!(
        turquoise_water_px > 250,
        "tropical cove water must produce measurable turquoise water pixels (got {turquoise_water_px})"
    );
    assert!(
        foliage_green_px > 250,
        "meadow foliage & terrain grass must produce measurable green signal (got {foliage_green_px})"
    );

    // 3. Toggle ALL opt-in CRPG Wave 1-3 + Photoreal Finish features back off and restore
    //    the exact baseline Scene3d on the SAME Viewport: output must be EXACTLY 163,840/163,840
    //    byte-for-byte identical to baseline!
    let restored_img = harness.render(&baseline_scene);
    assert_eq!(baseline_img.rgba.len(), 163_840);
    assert_eq!(
        restored_img.rgba,
        baseline_img.rgba,
        "disabling all CRPG Wave 1-3 + Photoreal Finish features on the same Viewport must restore byte-identical RNDR Fold RGBA ({} bytes)",
        baseline_img.rgba.len()
    );
    println!(
        "[contract-1] byte_identical_bytes={}/{} ({}x{} px) changed_px={} mean_delta={:.2} turquoise_water_px={} foliage_green_px={} clutter_instances={} clutter_parts={} hero_parts={}+{} mean_luma={:.2} luma_std={:.2}",
        restored_img.rgba.len(),
        baseline_img.rgba.len(),
        W,
        H,
        changed_px,
        mean_delta,
        turquoise_water_px,
        foliage_green_px,
        clutter_out.instances.len(),
        clutter_parts,
        knight_rig.part_count(),
        raider_rig.part_count(),
        mean_luma,
        luma_std
    );
}

#[test]
fn crpg_vegetation_fold_culling_canopy_shadows_and_eviction_under_tactical_camera() {
    const W: u32 = 256;
    const H: u32 = 160;
    const SIZE: f32 = 64.0;
    const MAX_CHUNKS: u32 = 6;

    // Gentle sunlit coastal meadow terrain so all 8×8 chunks populate with trees + undergrowth.
    let res = 64u32;
    let mut heights = Vec::with_capacity((res * res) as usize);
    for gz in 0..res {
        let z = ((gz as f32) / ((res - 1) as f32) - 0.5) * SIZE;
        for gx in 0..res {
            let x = ((gx as f32) / ((res - 1) as f32) - 0.5) * SIZE;
            heights.push(1.2 + 0.45 * (x * 0.09).sin() * (z * 0.08).cos());
        }
    }
    let terrain = Terrain {
        size: SIZE,
        resolution: res,
        height_scale: 4.0,
        rock_slope: 0.38,
        snow_height: 30.0,
        heights: Some(heights),
        ..Terrain::default()
    }
    .with_materials(TerrainMaterialStack::crpg_coastal_village(64));

    let mut veg = VegetationField::crpg_coastal_meadow(SIZE, 5151);
    veg.chunk_size = 8.0; // 8×8 = 64 spatial chunks across 64m terrain
    veg.max_resident_chunks = MAX_CHUNKS;

    let mut harness = HeadlessHarness::new(W, H);
    assert_eq!(
        harness.veg_stats(),
        VegetationResidencyStats::default(),
        "before first draw, vegetation residency stats must be zero"
    );

    let cam_cfg = TacticalCameraConfig {
        world_bounds_min: [-28.0, -28.0],
        world_bounds_max: [28.0, 28.0],
        edge_margin_px: 24.0,
        edge_pan_speed: 18.0,
        smoothing: 20.0,
        dof_aperture: 0.0,
        ..TacticalCameraConfig::default()
    };
    let mut cam = TacticalCamera::new(
        Vec3::new(-16.0, terrain.height_at(-16.0, 14.0), 14.0),
        TacticalLensMode::LongLens { fov_degrees: 28.0 },
        cam_cfg,
    );
    cam.set_angles(0.25, 0.70);
    cam.set_zoom(22.0);

    let build_scene = |orbit: OrbitCamera| Scene3d {
        camera: orbit,
        light: Light {
            toward: Vec3::new(0.58, 0.65, 0.48).normalize(),
            color: Color::rgb(1.0, 0.96, 0.88),
            intensity: 1.45,
            ambient: 0.18,
            ..Light::default()
        },
        floor: Floor::None,
        sky: Some(Sky::new(SkyKind::Day)),
        terrain: Some(terrain.clone()),
        vegetation: Some(veg.clone()),
        ao_strength: 0.45,
        camera_cut: true,
        ..Scene3d::default()
    };

    // --- Mode A: LongLens { fov_degrees: 28.0 } + live cursor edge-pan ---
    let orbit_ll_start = cam.to_orbit_camera();
    assert!(orbit_ll_start.ortho_height.is_none());
    let img_ll_a = harness.render(&build_scene(orbit_ll_start));
    let stats_ll_a = harness.veg_stats();
    assert!(
        stats_ll_a.total_chunks > MAX_CHUNKS
            && stats_ll_a.visible_camera_chunks > 0
            && stats_ll_a.shadow_caster_chunks > 0
            && stats_ll_a.resident_chunks > 0
            && stats_ll_a.resident_chunks <= MAX_CHUNKS
            && stats_ll_a.evicted_chunks > 0,
        "LongLens initial frame must show visible + shadow-casting chunks, stay <= budget, and evict excess chunks: {stats_ll_a:?}"
    );

    // Pan across the meadow by holding cursor near top-right screen edge.
    let start_target_ll = cam.target();
    let edge_pan_ne = TacticalCameraInput {
        cursor_px: Some([W as f32 - 2.0, 2.0]),
        viewport_px: [W as f32, H as f32],
        edge_pan_enabled: true,
        ..TacticalCameraInput::default()
    };
    let mut ll_eviction_frames = 0u32;
    for step_idx in 0..16 {
        cam.step(0.12, &edge_pan_ne, Some(&terrain), &[]);
        if step_idx % 4 == 3 {
            let _ = harness.render(&build_scene(cam.to_orbit_camera()));
            let st = harness.veg_stats();
            assert!(
                st.resident_chunks <= MAX_CHUNKS,
                "resident chunks must never exceed budget during LongLens edge-pan: {st:?}"
            );
            if st.evicted_chunks > 0 {
                ll_eviction_frames += 1;
            }
        }
    }
    let end_target_ll = cam.target();
    let moved_ll = Vec2::new(
        end_target_ll.x - start_target_ll.x,
        end_target_ll.z - start_target_ll.z,
    )
    .length();
    assert!(
        moved_ll > 12.0,
        "LongLens edge-pan must substantially pan camera target across the world (moved={moved_ll:.2}m)"
    );
    let img_ll_b = harness.render(&build_scene(cam.to_orbit_camera()));
    let stats_ll_b = harness.veg_stats();
    assert!(
        stats_ll_b.visible_camera_chunks > 0
            && stats_ll_b.shadow_caster_chunks > 0
            && stats_ll_b.resident_chunks <= MAX_CHUNKS
            && stats_ll_b.evicted_chunks > 0
            && ll_eviction_frames > 0,
        "LongLens panned frame must maintain culling, canopy shadows, and eviction budget: {stats_ll_b:?}"
    );
    let (ll_diff_px, _) = pixel_diff_stats(&img_ll_a.rgba, &img_ll_b.rgba, 12);
    assert!(
        ll_diff_px > (W * H) as usize / 6,
        "panning across meadow chunks in LongLens must visibly change the rendered frame (diff_px={ll_diff_px})"
    );

    // --- Mode B: Orthographic { height: 18.0 } + live cursor edge-pan ---
    cam.set_lens_mode(TacticalLensMode::Orthographic { height: 18.0 });
    cam.set_zoom(18.0);
    let orbit_ortho_start = cam.to_orbit_camera();
    assert!(
        orbit_ortho_start
            .ortho_height
            .is_some_and(|h| (h - 18.0).abs() < 1e-3),
        "Orthographic tactical mode must emit OrbitCamera::ortho_height == Some(18.0)"
    );

    let img_ortho_a = harness.render(&build_scene(orbit_ortho_start));
    let stats_ortho_a = harness.veg_stats();
    assert!(
        stats_ortho_a.visible_camera_chunks > 0
            && stats_ortho_a.shadow_caster_chunks > 0
            && stats_ortho_a.resident_chunks > 0
            && stats_ortho_a.resident_chunks <= MAX_CHUNKS
            && stats_ortho_a.evicted_chunks > 0,
        "Orthographic initial frame must cull, cast canopy shadows, cap residency, and evict excess chunks: {stats_ortho_a:?}"
    );

    // Edge-pan back southwest by holding cursor near bottom-left screen edge.
    let start_target_ortho = cam.target();
    let edge_pan_sw = TacticalCameraInput {
        cursor_px: Some([2.0, H as f32 - 2.0]),
        viewport_px: [W as f32, H as f32],
        edge_pan_enabled: true,
        ..TacticalCameraInput::default()
    };
    let mut ortho_eviction_frames = 0u32;
    for step_idx in 0..16 {
        cam.step(0.12, &edge_pan_sw, Some(&terrain), &[]);
        if step_idx % 4 == 3 {
            let _ = harness.render(&build_scene(cam.to_orbit_camera()));
            let st = harness.veg_stats();
            assert!(
                st.resident_chunks <= MAX_CHUNKS,
                "resident chunks must never exceed budget during Orthographic edge-pan: {st:?}"
            );
            if st.evicted_chunks > 0 {
                ortho_eviction_frames += 1;
            }
        }
    }
    let end_target_ortho = cam.target();
    let moved_ortho = Vec2::new(
        end_target_ortho.x - start_target_ortho.x,
        end_target_ortho.z - start_target_ortho.z,
    )
    .length();
    assert!(
        moved_ortho > 12.0,
        "Orthographic edge-pan must substantially pan camera target across the world (moved={moved_ortho:.2}m)"
    );

    let img_ortho_b = harness.render(&build_scene(cam.to_orbit_camera()));
    let stats_ortho_b = harness.veg_stats();
    assert!(
        stats_ortho_b.visible_camera_chunks > 0
            && stats_ortho_b.shadow_caster_chunks > 0
            && stats_ortho_b.resident_chunks <= MAX_CHUNKS
            && stats_ortho_b.evicted_chunks > 0
            && ortho_eviction_frames > 0,
        "Orthographic panned frame must maintain culling, canopy shadows, and eviction budget: {stats_ortho_b:?}"
    );
    let (ortho_diff_px, _) = pixel_diff_stats(&img_ortho_a.rgba, &img_ortho_b.rgba, 12);
    assert!(
        ortho_diff_px > (W * H) as usize / 6,
        "panning across meadow chunks in Orthographic mode must visibly change the frame (diff_px={ortho_diff_px})"
    );
    println!(
        "[contract-2] total_chunks={} cap={} long_lens=(vis={}, shadow={}, res={}, evicted={}, moved={:.1}m, diff_px={}) ortho=(vis={}, shadow={}, res={}, evicted={}, moved={:.1}m, diff_px={})",
        stats_ll_a.total_chunks,
        MAX_CHUNKS,
        stats_ll_b.visible_camera_chunks,
        stats_ll_b.shadow_caster_chunks,
        stats_ll_b.resident_chunks,
        stats_ll_b.evicted_chunks,
        moved_ll,
        ll_diff_px,
        stats_ortho_b.visible_camera_chunks,
        stats_ortho_b.shadow_caster_chunks,
        stats_ortho_b.resident_chunks,
        stats_ortho_b.evicted_chunks,
        moved_ortho,
        ortho_diff_px
    );
}

#[test]
fn crpg_lightmap_static_vs_character_probe_split_and_roof_cutaway_flow() {
    const W: u32 = 320;
    const H: u32 = 200;
    const SIZE: f32 = 44.0;
    let aspect = W as f32 / H as f32;

    let mut terrain = build_coastal_terrain(SIZE, 64, true);
    let mut veg = VegetationField::crpg_coastal_meadow(SIZE, 6262);
    let kit = build_coastal_village_kit(&terrain, WATER_LEVEL, 6262);
    kit.apply_to_terrain_and_vegetation(&mut terrain, &mut veg);

    let cutaway = &kit.cottage.cutaway_bounds;
    let cottage_center = (cutaway.bounds_min + cutaway.bounds_max) * 0.5;
    let cottage_floor = Vec3::new(
        cottage_center.x,
        terrain.height_at(cottage_center.x, cottage_center.z),
        cottage_center.z,
    );
    let open_plaza = Vec3::new(
        kit.cottage_position.x + 6.0,
        terrain.height_at(kit.cottage_position.x + 6.0, kit.cottage_position.z + 4.5),
        kit.cottage_position.z + 4.5,
    );

    // 1. Static lightmap bake (architecture proxies + tree canopies) + dynamic SH character probes.
    let canopies = canopy_spheres(&scatter_vegetation(&terrain, &veg));
    let sun_light = Light {
        toward: Vec3::new(0.56, 0.68, 0.48).normalize(),
        color: Color::rgb(1.0, 0.96, 0.88),
        intensity: 1.5,
        ambient: 0.18,
        ..Light::default()
    };

    let mut bake_scene = Scene3d {
        light: sun_light,
        sky: Some(Sky::new(SkyKind::Day)),
        terrain: Some(terrain.clone()),
        ..Scene3d::default()
    };
    // Static cottage enclosure (overhead roof slab + 3 perimeter walls leaving floor probe open)
    // and bluff ruins arch piers so the raytraced lightmap bakes real contact AO & warm bounce.
    let cw = (cutaway.bounds_max.x - cutaway.bounds_min.x).max(3.6);
    let cd = (cutaway.bounds_max.z - cutaway.bounds_min.z).max(3.0);
    let ch = (cutaway.bounds_max.y - cutaway.bounds_min.y).max(2.6);
    bake_scene.cubes.push(Cube {
        position: Vec3::new(
            cottage_floor.x,
            cottage_floor.y + ch + 0.25,
            cottage_floor.z,
        ),
        scale: Vec3::new(cw + 1.2, 0.45, cd + 1.2),
        color: Color::rgb(0.68, 0.56, 0.34),
        ..Cube::default()
    });
    for (ox, oz, sx, sz) in [
        (-cw * 0.5, 0.0, 0.35, cd),
        (cw * 0.5, 0.0, 0.35, cd),
        (0.0, -cd * 0.5, cw, 0.35),
    ] {
        bake_scene.cubes.push(Cube {
            position: Vec3::new(
                cottage_floor.x + ox,
                cottage_floor.y + ch * 0.5,
                cottage_floor.z + oz,
            ),
            scale: Vec3::new(sx, ch, sz),
            color: Color::rgb(0.84, 0.78, 0.66),
            ..Cube::default()
        });
    }

    let lm_cfg = LightmapConfig {
        resolution: 48,
        samples_per_texel: 24,
        ao_radius: 5.5,
        ao_strength: 0.92,
        bounce_strength: 1.0,
        sun_bounce_intensity: 1.8,
        denoise_passes: 2,
        ..LightmapConfig::default()
    };
    let (lightmap, lm_stats) = bake_scene_lightmap_with_canopies(&bake_scene, &canopies, &lm_cfg);
    assert!(
        lightmap.is_active()
            && lm_stats.texels_baked == 48 * 48
            && lm_stats.occluder_boxes >= 4
            && lm_stats.occluder_canopies > 0,
        "baked lightmap must capture static architecture + canopies: {lm_stats:?}"
    );

    let indoor_lm = lightmap.sample_cpu(cottage_floor, Vec3::Y);
    let plaza_lm = lightmap.sample_cpu(open_plaza, Vec3::Y);
    assert!(
        indoor_lm.irradiance.is_finite()
            && plaza_lm.irradiance.is_finite()
            && indoor_lm.ao.is_finite()
            && plaza_lm.ao.is_finite(),
        "baked lightmap samples must be finite"
    );
    assert!(
        indoor_lm.ao + 0.18 < plaza_lm.ao,
        "cottage interior must have stronger contact occlusion than open plaza (indoor_ao={:.3}, plaza_ao={:.3})",
        indoor_lm.ao,
        plaza_lm.ao
    );
    assert!(
        (plaza_lm.irradiance - indoor_lm.irradiance).length() > 0.02
            && lm_stats.max_bounce_luma > lm_stats.mean_bounce_luma * 0.5,
        "baked lightmap must exhibit non-uniform bounce irradiance (indoor={:?}, plaza={:?})",
        indoor_lm.irradiance,
        plaza_lm.irradiance
    );

    let char_probes = extract_character_probes(&bake_scene, &lightmap, [4, 4], 1.2);
    assert!(
        !char_probes.is_empty() && char_probes.len() <= MAX_LOCAL_PROBES,
        "extract_character_probes must stay within MAX_LOCAL_PROBES (got {})",
        char_probes.len()
    );
    for probe in &char_probes {
        assert!(probe.position.is_finite() && probe.half_extents.is_finite());
        for band in probe.sh_irradiance {
            assert!(band.is_finite(), "SH irradiance band must be finite");
        }
    }
    let nearest_probe_luma = |target: Vec3| -> f32 {
        let best = char_probes
            .iter()
            .min_by(|a, b| {
                a.position
                    .distance_squared(target)
                    .total_cmp(&b.position.distance_squared(target))
            })
            .expect("probes non-empty");
        let e = eval_sh_l1(&best.sh_irradiance, Vec3::Y);
        assert!(e.is_finite());
        0.2126 * e.x + 0.7152 * e.y + 0.0722 * e.z
    };
    let indoor_probe_luma = nearest_probe_luma(cottage_floor);
    let plaza_probe_luma = nearest_probe_luma(open_plaza);
    assert!(
        (plaza_probe_luma - indoor_probe_luma).abs() > 0.015
            && indoor_probe_luma < plaza_probe_luma,
        "dynamic character SH probes must distinguish shaded cottage ({indoor_probe_luma:.4}) from open sunlit plaza ({plaza_probe_luma:.4})"
    );

    // 2. Assemble live Vulkan coastal village scene with baked lightmap + extracted probes.
    let mut scene = Scene3d {
        light: sun_light,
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
        lightmap: Some(lightmap),
        probes: char_probes,
        ao_strength: 0.48,
        camera_cut: true,
        ..Scene3d::default()
    };

    let cottage_roof_bone = mount_village_kit(&mut scene, &kit);
    let env_decals: Vec<WorldDecal> = kit.decals.iter().map(|d| d.to_world_decal()).collect();

    // 3. NavMesh covering village plaza + cottage interior, PartyController, OcclusionFadeController.
    let navmesh = NavMesh::from_terrain(&terrain, 1.0, 0.45, &[]);
    assert!(
        navmesh.find_path(open_plaza, cottage_floor).is_some(),
        "NavMesh must connect open plaza to cottage interior"
    );

    let mut party = PartyController::new(vec![
        PartyMember::ally(1, "Leader", open_plaza),
        PartyMember::ally(
            2,
            "Companion",
            Vec3::new(
                open_plaza.x + 1.6,
                terrain.height_at(open_plaza.x + 1.6, open_plaza.z + 0.8),
                open_plaza.z + 0.8,
            ),
        ),
    ]);
    party.members[0].selected = true;
    party.members[1].selected = false; // Move leader cleanly into the cottage interior.

    let hero_cube_idx = scene.cubes.len();
    scene.cubes.push(Cube {
        shape: Shape::Cylinder,
        position: open_plaza + Vec3::Y * 0.85,
        scale: Vec3::new(0.55, 1.7, 0.55),
        color: Color::rgb(0.16, 0.70, 0.52),
        look: Look::default(),
        ..Cube::default()
    });

    let mut occlusion = OcclusionFadeController::default();
    occlusion.add_roof_volume(RoofCutawayVolume::new(
        "village_cottage",
        cutaway.bounds_min,
        cutaway.bounds_max,
        vec![cottage_roof_bone],
    ));

    let focus_mid = (kit.cottage_position + open_plaza) * 0.5;
    let cam_focus = Vec3::new(
        focus_mid.x,
        terrain.height_at(focus_mid.x, focus_mid.z),
        focus_mid.z,
    );
    let mut tactical_cam = TacticalCamera::new(
        cam_focus,
        TacticalLensMode::LongLens { fov_degrees: 28.0 },
        TacticalCameraConfig {
            dof_aperture: 0.0,
            ..TacticalCameraConfig::default()
        },
    );
    tactical_cam.set_angles(0.30, 0.72);
    tactical_cam.set_zoom(16.0);
    tactical_cam.follow_party = false;

    let mut presentation = TacticalPresentation::new(tactical_cam, party, occlusion);
    let idle_input = TacticalCameraInput::default();

    let mut harness = HeadlessHarness::new(W, H);

    // Phase A: Leader outside on plaza -> roof bone opacity is 1.0.
    let rings_outside = presentation.step_and_apply(0.016, &idle_input, Some(&terrain), &mut scene);
    assert!(
        !presentation.occlusion.is_roof_cut_away("village_cottage"),
        "roof must not cut away while leader is on the open plaza"
    );
    assert!(
        (scene.cubes[cottage_roof_bone].look.opacity - 1.0).abs() < 1e-3,
        "roof opacity must start at 1.0 outside cottage, got {}",
        scene.cubes[cottage_roof_bone].look.opacity
    );
    scene.decals = env_decals
        .iter()
        .copied()
        .chain(ground_rings_to_decals(&rings_outside))
        .collect();
    let img_outside = harness.render(&scene);

    // Phase B: Pick cottage interior via `pick_terrain`, issue `click_to_move`, advance party inside.
    let orbit = presentation.camera.to_orbit_camera();
    let interior_uv = project_world_to_uv(&orbit, cottage_floor, aspect);
    let pick_hit = pick_terrain(&orbit, interior_uv, aspect, Some(&terrain), 0.0)
        .expect("pick_terrain must hit cottage floor from screen UV");
    assert!(
        pick_hit.hit_terrain && (pick_hit.point - cottage_floor).length() < 0.45,
        "pick_terrain hit must land accurately on cottage floor (hit={:?}, expected={:?})",
        pick_hit.point,
        cottage_floor
    );

    let ordered_pos = presentation
        .click_to_move(interior_uv, aspect, Some(&terrain), Some(&navmesh))
        .expect("click_to_move into cottage interior must succeed");
    assert!(
        (ordered_pos - cottage_floor).length() < 0.45
            && !presentation.party.members[0].waypoints.is_empty(),
        "click_to_move must queue NavMesh waypoints into cottage interior"
    );

    let mut rings_inside = Vec::new();
    for _ in 0..100 {
        rings_inside = presentation.step_and_apply(0.05, &idle_input, Some(&terrain), &mut scene);
        scene.cubes[hero_cube_idx].position =
            presentation.party.members[0].position + Vec3::Y * 0.85;
    }
    assert!(
        presentation.occlusion.is_roof_cut_away("village_cottage"),
        "leader reaching cottage interior via click_to_move must trigger roof cutaway (leader={:?}, bounds={:?}..{:?})",
        presentation.party.members[0].position,
        cutaway.bounds_min,
        cutaway.bounds_max
    );
    let cutaway_opacity = scene.cubes[cottage_roof_bone].look.opacity;
    assert!(
        cutaway_opacity < 0.15,
        "cottage roof opacity must transition below 0.15 when leader enters interior (got {cutaway_opacity})"
    );
    scene.decals = env_decals
        .iter()
        .copied()
        .chain(ground_rings_to_decals(&rings_inside))
        .collect();
    let img_cutaway = harness.render(&scene);

    // Measure pixel delta specifically inside the screen-space cottage roof footprint!
    let orbit_now = presentation.camera.to_orbit_camera();
    let roof_corners = [
        Vec3::new(
            cutaway.bounds_min.x - 0.8,
            cutaway.bounds_min.y,
            cutaway.bounds_min.z - 0.8,
        ),
        Vec3::new(
            cutaway.bounds_max.x + 0.8,
            cutaway.bounds_min.y,
            cutaway.bounds_min.z - 0.8,
        ),
        Vec3::new(
            cutaway.bounds_min.x - 0.8,
            cutaway.bounds_min.y,
            cutaway.bounds_max.z + 0.8,
        ),
        Vec3::new(
            cutaway.bounds_max.x + 0.8,
            cutaway.bounds_min.y,
            cutaway.bounds_max.z + 0.8,
        ),
        Vec3::new(
            cutaway.bounds_min.x - 0.8,
            cutaway.roof_elevation + 2.2,
            cutaway.bounds_min.z - 0.8,
        ),
        Vec3::new(
            cutaway.bounds_max.x + 0.8,
            cutaway.roof_elevation + 2.2,
            cutaway.bounds_min.z - 0.8,
        ),
        Vec3::new(
            cutaway.bounds_min.x - 0.8,
            cutaway.roof_elevation + 2.2,
            cutaway.bounds_max.z + 0.8,
        ),
        Vec3::new(
            cutaway.bounds_max.x + 0.8,
            cutaway.roof_elevation + 2.2,
            cutaway.bounds_max.z + 0.8,
        ),
    ];
    let (mut min_u, mut max_u) = (1.0_f32, 0.0_f32);
    let (mut min_v, mut max_v) = (1.0_f32, 0.0_f32);
    for corner in roof_corners {
        let [u, v] = project_world_to_uv(&orbit_now, corner, aspect);
        min_u = min_u.min(u);
        max_u = max_u.max(u);
        min_v = min_v.min(v);
        max_v = max_v.max(v);
    }
    let x0 = ((min_u.clamp(0.0, 1.0) * W as f32).floor() as u32).min(W - 1);
    let x1 = ((max_u.clamp(0.0, 1.0) * W as f32).ceil() as u32).min(W);
    let y0 = ((min_v.clamp(0.0, 1.0) * H as f32).floor() as u32).min(H - 1);
    let y1 = ((max_v.clamp(0.0, 1.0) * H as f32).ceil() as u32).min(H);

    let (out_px, rem_o) = img_outside.rgba.as_chunks::<4>();
    let (cut_px, rem_c) = img_cutaway.rgba.as_chunks::<4>();
    assert!(rem_o.is_empty() && rem_c.is_empty());

    let mut cottage_diff_px = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let idx = (y * W + x) as usize;
            let pa = out_px[idx];
            let pb = cut_px[idx];
            let d = u32::from(pa[0].abs_diff(pb[0]))
                + u32::from(pa[1].abs_diff(pb[1]))
                + u32::from(pa[2].abs_diff(pb[2]));
            if d > 18 {
                cottage_diff_px += 1;
            }
        }
    }
    assert!(
        cottage_diff_px > 500,
        "roof cutaway must visibly alter pixels over the cottage footprint (diff_px={cottage_diff_px}, bbox=[{x0}..{x1}, {y0}..{y1}])"
    );

    // Phase C: Command leader back outside -> roof opacity smoothly restores toward 1.0.
    let plaza_uv = project_world_to_uv(&orbit_now, open_plaza, aspect);
    let return_order = presentation
        .click_to_move(plaza_uv, aspect, Some(&terrain), Some(&navmesh))
        .expect("click_to_move back to open plaza must succeed");
    assert!(
        (return_order - open_plaza).length() < 0.45,
        "return click_to_move must target open plaza (got {return_order:?}, expected {open_plaza:?})"
    );

    let mut rings_returned = Vec::new();
    for _ in 0..100 {
        rings_returned = presentation.step_and_apply(0.05, &idle_input, Some(&terrain), &mut scene);
        scene.cubes[hero_cube_idx].position =
            presentation.party.members[0].position + Vec3::Y * 0.85;
    }
    assert!(
        !presentation.occlusion.is_roof_cut_away("village_cottage"),
        "returning leader outside cottage must disengage roof cutaway"
    );
    let restored_opacity = scene.cubes[cottage_roof_bone].look.opacity;
    assert!(
        restored_opacity > 0.90,
        "cottage roof opacity must restore smoothly back toward 1.0 (got {restored_opacity})"
    );
    scene.decals = env_decals
        .iter()
        .copied()
        .chain(ground_rings_to_decals(&rings_returned))
        .collect();
    let img_restored = harness.render(&scene);

    let (rest_px, rem_r) = img_restored.rgba.as_chunks::<4>();
    assert!(rem_r.is_empty());
    let mut restored_vs_outside_diff = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let idx = (y * W + x) as usize;
            let pa = out_px[idx];
            let pr = rest_px[idx];
            let d = u32::from(pa[0].abs_diff(pr[0]))
                + u32::from(pa[1].abs_diff(pr[1]))
                + u32::from(pa[2].abs_diff(pr[2]));
            if d > 18 {
                restored_vs_outside_diff += 1;
            }
        }
    }
    assert!(
        restored_vs_outside_diff < cottage_diff_px / 3,
        "restored roof pixels must match original intact roof closely (restored_diff={restored_vs_outside_diff}, cutaway_diff={cottage_diff_px})"
    );
    println!(
        "[contract-3] lightmap indoor_ao={:.3} plaza_ao={:.3} probe_indoor_luma={:.4} probe_plaza_luma={:.4} roof_opacity=1.0->{:.4}->{:.4} cottage_diff_px={} restored_diff_px={}",
        indoor_lm.ao,
        plaza_lm.ao,
        indoor_probe_luma,
        plaza_probe_luma,
        cutaway_opacity,
        restored_opacity,
        cottage_diff_px,
        restored_vs_outside_diff
    );
}

#[test]
fn crpg_env_kit_splines_sdf_halfedge_and_decals_integration_contract() {
    const SIZE: f32 = 44.0;

    let mut terrain = build_coastal_terrain(SIZE, 64, true);
    let mut veg = VegetationField::crpg_coastal_meadow(SIZE, 7373);
    let kit = build_coastal_village_kit(&terrain, WATER_LEVEL, 7373);

    // 1. Validate every cooked GLB across spline builders, SDF rocks, HalfEdge split cottage,
    //    timber market stall, and weathered stone ruins — plus exact 1:1 world-meter mounting.
    assert!(
        kit.rock_formations.len() >= 2,
        "coastal village kit must generate SDF rock formations"
    );

    let mut scene = Scene3d::default();
    let mut assets_to_verify: Vec<(&EnvAssetGlb, Vec3, f32)> = vec![
        (&kit.road.asset, Vec3::ZERO, 0.0),
        (&kit.cliff_stairs.asset, Vec3::ZERO, 0.0),
        (&kit.meadow_fence.asset, Vec3::ZERO, 0.0),
        (&kit.cove_dock.asset, Vec3::ZERO, 0.0),
        (&kit.cottage.body, kit.cottage_position, kit.cottage_yaw),
        (&kit.cottage.roof, kit.cottage_position, kit.cottage_yaw),
        (
            &kit.market_stall.asset,
            kit.market_stall_position,
            kit.market_stall_yaw,
        ),
        (
            &kit.stone_ruins.asset,
            kit.stone_ruins_position,
            kit.stone_ruins_yaw,
        ),
    ];
    for rock in &kit.rock_formations {
        assets_to_verify.push((&rock.asset, rock.position, rock.yaw));
    }

    for (asset, pos, yaw) in &assets_to_verify {
        assert!(
            asset.glb_bytes.len() > 12 && &asset.glb_bytes[0..4] == b"glTF",
            "asset '{}' must emit valid binary glTF 2.0 header",
            asset.name
        );
        assert!(
            asset.vertex_count > 0 && asset.triangle_count > 0,
            "asset '{}' must have non-empty geometry",
            asset.name
        );
        assert!(
            asset.bounds_min.is_finite()
                && asset.bounds_max.is_finite()
                && (asset.bounds_max - asset.bounds_min).min_element() > 0.0,
            "asset '{}' must have finite positive world-meter bounds ({:?}..{:?})",
            asset.name,
            asset.bounds_min,
            asset.bounds_max
        );

        let _parsed = Model::read(asset.glb_bytes.clone())
            .unwrap_or_else(|err| panic!("Model::read must parse '{}': {err}", asset.name));

        let skins_before = scene.skins.len();
        let bone_idx = asset
            .mount_in_scene(&mut scene, *pos, *yaw)
            .unwrap_or_else(|err| panic!("mount_in_scene must mount '{}': {err}", asset.name));
        let bone = &scene.cubes[bone_idx];
        assert!(matches!(bone.shape, Shape::Bone));
        let expected_extent = (asset.bounds_max - asset.bounds_min).max(Vec3::splat(1e-4));
        assert!(
            (bone.scale - expected_extent).length() < 1e-4,
            "asset '{}' must mount at exact 1:1 world meters (got {:?}, expected {:?})",
            asset.name,
            bone.scale,
            expected_extent
        );
        assert!(bone.position.is_finite() && bone.rotation.is_finite());
        assert_eq!(scene.skins.len(), skins_before + 1);
        assert_eq!(scene.skins[skins_before].bones, vec![bone_idx]);
    }

    // 2. Verify dock pilings extend cleanly below WATER_LEVEL into the seabed.
    assert!(
        kit.cove_dock.piling_count >= 4 && kit.cove_dock.plank_count > 0,
        "cove dock must generate pilings and planks"
    );
    assert!(
        kit.cove_dock.lowest_piling_y < WATER_LEVEL
            && kit.cove_dock.asset.bounds_min.y < WATER_LEVEL,
        "cove dock pilings must extend below WATER_LEVEL ({WATER_LEVEL}): lowest_piling_y={}, bounds_min.y={}",
        kit.cove_dock.lowest_piling_y,
        kit.cove_dock.asset.bounds_min.y
    );

    // 3. Verify `apply_to_terrain_and_vegetation` updates terrain splat weights along road spline
    //    AND prevents any respect-exclusion meadow species from spawning inside cottage/road cores.
    assert!(
        !kit.road.centerline_xz.is_empty(),
        "village road must record sampled centerline_xz"
    );
    let mid_pt = kit.road.centerline_xz[kit.road.centerline_xz.len() / 2];
    let u = ((mid_pt[0] / SIZE) + 0.5).clamp(0.0, 1.0);
    let v = ((mid_pt[1] / SIZE) + 0.5).clamp(0.0, 1.0);
    let road_layer = kit.road.road_layer;

    let road_weight_before = terrain
        .materials
        .as_deref()
        .expect("materials present")
        .splat
        .sample_weights(u, v)[road_layer];

    kit.apply_to_terrain_and_vegetation(&mut terrain, &mut veg);

    let road_weight_after = terrain
        .materials
        .as_deref()
        .expect("materials present")
        .splat
        .sample_weights(u, v)[road_layer];
    assert!(
        road_weight_after > road_weight_before + 0.5,
        "apply_to_terrain_and_vegetation must paint road splat layer along spline (before={road_weight_before:.3}, after={road_weight_after:.3})"
    );

    let chunks = scatter_vegetation(&terrain, &veg);
    let total_instances: usize = chunks.iter().map(|c| c.total_instances()).sum();
    assert!(
        total_instances > 200,
        "meadow outside exclusions must still scatter rich vegetation (got {total_instances})"
    );

    // Inner full-exclusion radii (well inside the soft feather margin):
    // Cottage: exclude_circle radius=4.2, falloff=0.35 -> inner full-exclusion radius = 2.73m.
    // Road: exclude_polyline_road half_width = road_half_width + dirt_border_width * 0.35.
    let cottage_core_r = 2.2_f32;
    let road_core_hw = (kit.road.road_half_width * 0.80).max(0.8);
    let mut cottage_violations = 0usize;
    let mut road_violations = 0usize;
    for chunk in &chunks {
        for batch in &chunk.batches {
            if !veg.species[batch.species_index].respect_exclusion {
                continue;
            }
            for inst in &batch.instances {
                let x = inst.position_scale[0];
                let z = inst.position_scale[2];
                let d_cottage = (x - kit.cottage_position.x).hypot(z - kit.cottage_position.z);
                if d_cottage < cottage_core_r {
                    cottage_violations += 1;
                }
                let d_road = distance_to_polyline_xz([x, z], &kit.road.centerline_xz);
                if d_road < road_core_hw {
                    road_violations += 1;
                }
            }
        }
    }
    assert_eq!(
        cottage_violations, 0,
        "zero respect_exclusion vegetation instances may spawn inside cottage exclusion core"
    );
    assert_eq!(
        road_violations, 0,
        "zero respect_exclusion vegetation instances may spawn inside road exclusion core"
    );

    // 4. Verify every EnvDecalSpec converts cleanly and combines with tactical ground rings
    //    across all five FormationKind variants without overlap or NaN.
    assert!(
        !kit.decals.is_empty(),
        "coastal village kit must emit world decals"
    );
    let env_decals: Vec<WorldDecal> = kit.decals.iter().map(|d| d.to_world_decal()).collect();
    for decal in &env_decals {
        assert!(
            decal.is_active()
                && decal.position.is_finite()
                && decal.rotation.is_finite()
                && decal.half_extents.is_finite()
                && decal.inverse_model().is_some(),
            "every EnvDecalSpec must convert to a finite, active WorldDecal"
        );
    }

    let all_formations = [
        FormationKind::Diamond,
        FormationKind::Wedge,
        FormationKind::Line,
        FormationKind::TwoByTwo,
        FormationKind::Circle,
    ];
    let formation_center = Vec3::new(0.0, terrain.height_at(0.0, 2.0), 2.0);
    let orbit = OrbitCamera::default();
    let inv_vp = orbit.view_projection(16.0 / 10.0).inverse();

    for kind in all_formations {
        let slots = compute_formation_slots(
            formation_center,
            Vec2::new(0.0, -1.0),
            4,
            kind,
            1.8,
            Some(&terrain),
        );
        assert_eq!(slots.len(), 4);
        for (i, &a) in slots.iter().enumerate() {
            assert!(a.is_finite(), "formation {kind:?} slot {i} must be finite");
            for (j, &b) in slots.iter().enumerate().skip(i + 1) {
                let d_xz = Vec2::new(a.x - b.x, a.z - b.z).length();
                assert!(
                    d_xz > 0.75,
                    "formation {kind:?} slots {i} & {j} must not overlap (dist={d_xz:.3})"
                );
            }
        }

        let mut party = PartyController::new(vec![
            PartyMember::ally(1, "Lead", slots[0]),
            PartyMember::ally(2, "FlankL", slots[1]),
            PartyMember::ally(3, "FlankR", slots[2]),
            PartyMember::ally(4, "Rear", slots[3]),
            PartyMember::hostile(5, "Raider", formation_center + Vec3::new(5.0, 0.0, -4.0)),
        ]);
        party.formation = kind;
        party.active_move_order = Some(formation_center + Vec3::new(0.0, 0.0, -3.5));

        let rings = party.ground_rings(0.45);
        assert!(
            rings.len() >= 6,
            "formation {kind:?} must emit rings for all 5 units + move waypoint"
        );
        let ring_decals = ground_rings_to_decals(&rings);
        for decal in &ring_decals {
            assert!(
                decal.is_active()
                    && decal.position.is_finite()
                    && decal.rotation.is_finite()
                    && decal.half_extents.is_finite()
                    && decal.inverse_model().is_some(),
                "formation {kind:?} ground ring decal must be finite and active"
            );
        }

        let combined: Vec<WorldDecal> = env_decals
            .iter()
            .copied()
            .chain(ring_decals.iter().copied())
            .collect();
        let packed = pack_decals_uniform(
            &combined,
            inv_vp,
            orbit.eye(),
            Vec3::new(0.5, 0.7, 0.5).normalize(),
            Vec3::splat(1.2),
            0.18,
            0.45,
        );
        assert_eq!(packed.len(), DECALS_UNIFORM_FLOATS);
        assert!(
            packed.iter().all(|v| v.is_finite()),
            "packed decal uniform for formation {kind:?} must contain zero NaN/Inf values"
        );
        let active_packed = packed[23].round() as usize;
        assert!(
            active_packed > 0 && active_packed <= MAX_WORLD_DECALS,
            "packed active decal count must be in 1..={MAX_WORLD_DECALS}, got {active_packed}"
        );
    }
    println!(
        "[contract-4] mounted_glbs={} dock_pilings={} dock_min_y={:.2} road_splat={:.3}->{:.3} veg_instances={} exclusions_violated=0 env_decals={} formations_verified={}",
        assets_to_verify.len(),
        kit.cove_dock.piling_count,
        kit.cove_dock.lowest_piling_y,
        road_weight_before,
        road_weight_after,
        total_instances,
        env_decals.len(),
        all_formations.len()
    );
}

#[test]
fn crpg_photoreal_finish_vulkan_contracts() {
    const W: u32 = 256;
    const H: u32 = 160;
    const SIZE: f32 = 44.0;

    let mut harness = HeadlessHarness::new(W, H);
    let sun_light = Light {
        toward: Vec3::new(0.76, 0.46, 0.46).normalize(),
        color: Color::rgb(1.0, 0.96, 0.88),
        intensity: 1.55,
        ambient: 0.20,
        ..Light::default()
    };

    // -----------------------------------------------------------------------
    // 1. Contact Shadows (`contact_shadow_strength: 0.0` vs `0.85`)
    //    Grounding contact occlusion measurably darkens object-ground seams
    //    around crate, boulder, and character boots while staying finite/non-black.
    // -----------------------------------------------------------------------
    let base_terrain = build_coastal_terrain(SIZE, 48, false);
    let ground_at = |x: f32, z: f32| base_terrain.height_at(x, z);
    let seam_focus = Vec3::new(0.0, ground_at(0.0, 0.0), 0.0);

    let contact_camera = OrbitCamera {
        target: seam_focus + Vec3::new(0.0, 0.45, 0.0),
        yaw: 0.22,
        pitch: 0.44,
        distance: 6.4,
        fov_y: 34.0_f32.to_radians(),
        fit: 0.0,
        ortho_height: None,
    };

    let mut contact_scene = Scene3d {
        camera: contact_camera,
        light: sun_light,
        floor: Floor::None,
        sky: Some(Sky::new(SkyKind::Day)),
        terrain: Some(base_terrain.clone()),
        ao_strength: 0.42,
        contact_shadow_strength: 0.0,
        shadow_map_resolution: 1024,
        tonemap: TonemapMode::PreserveSdr,
        camera_cut: true,
        ..Scene3d::default()
    };

    // Grounded crate, boulder, and articulated Knight resting directly on terrain.
    let crate_pos = Vec3::new(-1.25, ground_at(-1.25, 0.15) + 0.36, 0.15);
    contact_scene.cubes.push(Cube {
        shape: Shape::Cube,
        position: crate_pos,
        scale: Vec3::new(0.76, 0.72, 0.76),
        color: Color::rgb(0.56, 0.40, 0.24),
        look: Look {
            roughness: Some(0.84),
            ..Look::default()
        },
        ..Cube::default()
    });
    let boulder_pos = Vec3::new(1.25, ground_at(1.25, -0.10) + 0.32, -0.10);
    contact_scene.cubes.push(Cube {
        shape: Shape::Sphere,
        position: boulder_pos,
        scale: Vec3::new(0.95, 0.74, 0.88),
        color: Color::rgb(0.48, 0.47, 0.44),
        look: Look {
            roughness: Some(0.88),
            ..Look::default()
        },
        ..Cube::default()
    });
    let hero_anchor = Vec3::new(0.0, ground_at(0.0, 0.10), 0.10);
    let _contact_knight = mount_geared_character(
        &GearedCharacterSpec::new(
            "Contact Knight",
            HeroArchetype::Knight,
            CharacterStance::NaturalIdle,
            hero_anchor,
            0.25,
        ),
        &mut contact_scene,
    );

    let img_cs_off = harness.render(&contact_scene);
    contact_scene.contact_shadow_strength = 0.85;
    let img_cs_on = harness.render(&contact_scene);

    let (cs_off_non_black, cs_off_luma, cs_off_std) = frame_health_stats(&img_cs_off.rgba);
    let (cs_on_non_black, cs_on_luma, cs_on_std) = frame_health_stats(&img_cs_on.rgba);
    assert!(
        cs_off_non_black > (W * H) as usize * 95 / 100
            && cs_on_non_black > (W * H) as usize * 95 / 100
            && (20.0..=235.0).contains(&cs_on_luma)
            && cs_on_std > 10.0,
        "contact shadow frames must stay finite and non-black (off_luma={cs_off_luma:.2}, on_luma={cs_on_luma:.2}, off_std={cs_off_std:.2}, on_std={cs_on_std:.2})"
    );

    let (sx0, sx1, sy0, sy1) = project_world_aabb_to_rect(
        &contact_camera,
        Vec3::new(-2.1, seam_focus.y - 0.15, -0.9),
        Vec3::new(2.1, seam_focus.y + 0.55, 0.9),
        W,
        H,
    );
    let (seam_luma_off, seam_luma_on, seam_darker_px, seam_brighter_px, _) = rect_luma_comparison(
        &img_cs_off.rgba,
        &img_cs_on.rgba,
        W,
        sx0,
        sx1,
        sy0,
        sy1,
        2.0,
        6,
    );
    assert!(
        seam_luma_on < seam_luma_off && seam_darker_px >= 16 && seam_darker_px > seam_brighter_px * 2,
        "contact_shadow_strength=0.85 must measurably darken ground-contact seams (seam_luma={seam_luma_off:.2}->{seam_luma_on:.2}, darker_px={seam_darker_px}, brighter_px={seam_brighter_px}, rect=[{sx0}..{sx1}, {sy0}..{sy1}])"
    );

    // -----------------------------------------------------------------------
    // 2. Filmic Grading (`PreserveSdr` vs `AgxFilmic` vs `AcesFilmic`)
    //    All 3 TonemapMode variants render cleanly on the same Viewport and
    //    produce distinct pixel outputs.
    // -----------------------------------------------------------------------
    let mut grade_scene = contact_scene.clone();
    grade_scene.light.intensity = 2.15;

    grade_scene.tonemap = TonemapMode::PreserveSdr;
    let img_sdr = harness.render(&grade_scene);
    grade_scene.tonemap = TonemapMode::AgxFilmic;
    let img_agx = harness.render(&grade_scene);
    grade_scene.tonemap = TonemapMode::AcesFilmic;
    let img_aces = harness.render(&grade_scene);

    for (label, img) in [
        ("PreserveSdr", &img_sdr),
        ("AgxFilmic", &img_agx),
        ("AcesFilmic", &img_aces),
    ] {
        let (non_black, mean_luma, luma_std) = frame_health_stats(&img.rgba);
        assert!(
            non_black > (W * H) as usize * 95 / 100
                && (20.0..=235.0).contains(&mean_luma)
                && luma_std > 10.0,
            "{label} tonemap frame must stay finite, non-black, and well-contrasted (non_black={non_black}, mean_luma={mean_luma:.2}, std={luma_std:.2})"
        );
    }

    let (agx_vs_sdr_px, agx_vs_sdr_delta) = pixel_diff_stats(&img_sdr.rgba, &img_agx.rgba, 3);
    let (aces_vs_sdr_px, aces_vs_sdr_delta) = pixel_diff_stats(&img_sdr.rgba, &img_aces.rgba, 3);
    let (agx_vs_aces_px, agx_vs_aces_delta) = pixel_diff_stats(&img_agx.rgba, &img_aces.rgba, 3);
    assert!(
        img_agx.rgba != img_sdr.rgba && agx_vs_sdr_px > 500,
        "AgxFilmic must produce distinct output from PreserveSdr (diff_px={agx_vs_sdr_px}, mean_delta={agx_vs_sdr_delta:.2})"
    );
    assert!(
        img_aces.rgba != img_sdr.rgba && aces_vs_sdr_px > 500,
        "AcesFilmic must produce distinct output from PreserveSdr (diff_px={aces_vs_sdr_px}, mean_delta={aces_vs_sdr_delta:.2})"
    );
    assert!(
        img_agx.rgba != img_aces.rgba && agx_vs_aces_px > 500,
        "AgxFilmic and AcesFilmic must produce distinct filmic grades (diff_px={agx_vs_aces_px}, mean_delta={agx_vs_aces_delta:.2})"
    );

    // -----------------------------------------------------------------------
    // 3. 512px Terrain POM + Anti-Tiling
    //    TerrainMaterialStack::crpg_coastal_village(512) with
    //    `parallax_scale = 0.05, anti_tiling = 0.85` vs `0.0, 0.0` produces
    //    measurable pixel relief differences and zero NaN/black collapse.
    // -----------------------------------------------------------------------
    let mut splat_512 = TerrainSplatMap::from_terrain_rules(&base_terrain, 512);
    splat_512.paint_polyline_road(
        SIZE,
        &[[-10.0, -3.0], [-2.0, 0.0], [4.0, 2.5], [10.0, 5.0]],
        2.4,
        1.4,
        2,
        1,
    );

    let mut stack_flat = TerrainMaterialStack::crpg_coastal_village(512);
    stack_flat.tile_resolution = 512;
    stack_flat.splat = splat_512.clone();
    stack_flat.parallax_scale = 0.0;
    stack_flat.anti_tiling = 0.0;

    let mut stack_pom = TerrainMaterialStack::crpg_coastal_village(512);
    stack_pom.tile_resolution = 512;
    stack_pom.splat = splat_512;
    stack_pom.parallax_scale = 0.05;
    stack_pom.anti_tiling = 0.85;
    assert_eq!(stack_pom.effective_tile_resolution(), 512);
    assert_eq!(stack_pom.splat.resolution, 512);

    let terrain_flat = base_terrain.clone().with_materials(stack_flat);
    let terrain_pom = base_terrain.clone().with_materials(stack_pom);

    let pom_camera = OrbitCamera {
        target: Vec3::new(0.0, ground_at(0.0, 0.5), 0.5),
        yaw: 0.32,
        pitch: 0.38,
        distance: 9.5,
        fov_y: 34.0_f32.to_radians(),
        fit: 0.0,
        ortho_height: None,
    };
    let mut pom_scene = Scene3d {
        camera: pom_camera,
        light: sun_light,
        floor: Floor::None,
        sky: Some(Sky::new(SkyKind::Day)),
        terrain: Some(terrain_flat),
        ao_strength: 0.45,
        tonemap: TonemapMode::AgxFilmic,
        camera_cut: true,
        ..Scene3d::default()
    };

    let img_pom_off = harness.render(&pom_scene);
    pom_scene.terrain = Some(terrain_pom.clone());
    let img_pom_on = harness.render(&pom_scene);

    let (pom_off_non_black, pom_off_luma, pom_off_std) = frame_health_stats(&img_pom_off.rgba);
    let (pom_on_non_black, pom_on_luma, pom_on_std) = frame_health_stats(&img_pom_on.rgba);
    assert!(
        pom_off_non_black > (W * H) as usize * 95 / 100
            && pom_on_non_black > (W * H) as usize * 95 / 100
            && (20.0..=235.0).contains(&pom_on_luma)
            && pom_on_std > 10.0,
        "512px terrain POM frames must stay finite and non-black (off_luma={pom_off_luma:.2}, on_luma={pom_on_luma:.2}, off_std={pom_off_std:.2}, on_std={pom_on_std:.2})"
    );
    let (pom_diff_px, pom_mean_delta) = pixel_diff_stats(&img_pom_off.rgba, &img_pom_on.rgba, 4);
    assert!(
        pom_diff_px > 500 && pom_mean_delta > 1.2,
        "512px POM + anti-tiling must produce measurable pixel relief differences (diff_px={pom_diff_px}, mean_delta={pom_mean_delta:.2})"
    );

    // -----------------------------------------------------------------------
    // 4. Alpha-Cutout L-System Trees + 2048px Dappled Shadows + Declarative
    //    `scatter_clutter` (`seam`, `disc`, `dock`, `seabed`) + Geared
    //    Character Stances (`NaturalIdle` vs `CombatReady`)
    // -----------------------------------------------------------------------
    let clutter_script = r#"
        scatter_clutter {
            seed 9090;
            seam (-5.5, -2.5) -> (3.5, -2.5) offset 0.30 density 1.0 [SeamWeeds, ScatteredPebbles, MasonryRubble];
            disc (-1.5, 1.5) radius 3.4 density 0.35 [HoopedBarrel, SupplyCrate, WickerBasket, HayBale, FallenTwigs];
            dock (2.0, 0.60, 8.5) -> (2.0, 0.60, 14.0) half_width 1.15 count 6 [CoiledRope, HoopedBarrel, SupplyCrate];
            seabed (0.0, 13.0) radius 5.5 depth 0.15..2.5 count 12 [SubmergedPebbles, SubmergedSeaweed];
        }
    "#;
    let clutter_spec = ClutterScatterSpec::from_script(clutter_script)
        .expect("declarative clutter script must parse cleanly");
    assert_eq!(
        clutter_spec.zones.len(),
        4,
        "declarative clutter script must parse all 4 zone types (seam, disc, dock, seabed)"
    );
    let round_trip = ClutterScatterSpec::from_script(&clutter_spec.to_script())
        .expect("canonical clutter script must round-trip cleanly");
    assert_eq!(round_trip.zones.len(), clutter_spec.zones.len());

    let clutter_out = scatter_clutter(&clutter_spec, &terrain_pom, WATER_LEVEL);
    let seabed_count = clutter_out
        .instances
        .iter()
        .filter(|inst| {
            matches!(
                inst.kind,
                ClutterPropKind::SubmergedPebbles | ClutterPropKind::SubmergedSeaweed
            )
        })
        .count();
    let land_and_dock_count = clutter_out.instances.len().saturating_sub(seabed_count);
    assert!(
        land_and_dock_count > 0 && seabed_count > 0,
        "scatter_clutter must place both land/dock ({land_and_dock_count}) and seabed ({seabed_count}) props"
    );
    for inst in &clutter_out.instances {
        assert!(
            inst.position.is_finite() && inst.yaw.is_finite() && inst.scale.is_finite(),
            "scattered clutter transform must be finite: {inst:?}"
        );
        if matches!(
            inst.kind,
            ClutterPropKind::SubmergedPebbles | ClutterPropKind::SubmergedSeaweed
        ) {
            assert!(
                inst.position.y < WATER_LEVEL,
                "seabed clutter prop {:?} must sit strictly below WATER_LEVEL ({WATER_LEVEL}), got y={}",
                inst.kind,
                inst.position.y
            );
        }
    }

    let mut veg = VegetationField::crpg_coastal_meadow(SIZE, 8080);
    veg.chunk_size = 11.0;
    // Keep a compact clearing around the showcase hero so foreground pose stays unobstructed
    // while surrounding alpha-cutout L-system trees cast 2048px dappled shadows into the frame.
    let hero_pos = Vec3::new(0.0, ground_at(0.0, 1.0), 1.0);
    veg.mask
        .exclude_circle(SIZE, [hero_pos.x, hero_pos.z], 2.4, 0.35);
    let veg_chunks = scatter_vegetation(&terrain_pom, &veg);
    let tree_canopies = canopy_spheres(&veg_chunks);
    assert!(
        !tree_canopies.is_empty(),
        "crpg_coastal_meadow must scatter L-system trees for alpha-cutout canopy rendering"
    );

    let stance_camera = OrbitCamera {
        target: hero_pos + Vec3::new(0.0, 0.90, 0.0),
        yaw: 0.28,
        pitch: 0.30,
        distance: 5.4,
        fov_y: 34.0_f32.to_radians(),
        fit: 0.0,
        ortho_height: None,
    };

    let mut stance_base = Scene3d {
        camera: stance_camera,
        light: sun_light,
        floor: Floor::None,
        sky: Some(Sky::new(SkyKind::Day)),
        terrain: Some(terrain_pom),
        vegetation: Some(veg),
        water: Some({
            let mut w = WaterSurface::tropical_cove(WATER_LEVEL);
            w.bounds_min = [-22.0, 6.0];
            w.bounds_max = [22.0, 22.0];
            w
        }),
        ao_strength: 0.48,
        contact_shadow_strength: 0.78,
        shadow_map_resolution: 2048,
        tonemap: TonemapMode::AgxFilmic,
        camera_cut: true,
        ..Scene3d::default()
    };
    let mounted_clutter_parts = clutter_out.mount_in_scene(&mut stance_base);
    assert!(
        mounted_clutter_parts > 0,
        "scatter_clutter output must mount multi-part geometry into Scene3d"
    );

    let mut scene_idle = stance_base.clone();
    let idle_rig = mount_geared_character(
        &GearedCharacterSpec::new(
            "Sir Aldric",
            HeroArchetype::Knight,
            CharacterStance::NaturalIdle,
            hero_pos,
            0.35,
        ),
        &mut scene_idle,
    );
    let mut scene_combat = stance_base;
    let combat_rig = mount_geared_character(
        &GearedCharacterSpec::new(
            "Sir Aldric",
            HeroArchetype::Knight,
            CharacterStance::CombatReady,
            hero_pos,
            0.35,
        ),
        &mut scene_combat,
    );
    assert!(
        idle_rig.part_count() >= 26 && combat_rig.part_count() >= 26,
        "both geared character stances must mount articulated rigs (idle={}, combat={})",
        idle_rig.part_count(),
        combat_rig.part_count()
    );

    let img_idle = harness.render(&scene_idle);
    let img_combat = harness.render(&scene_combat);
    let veg_stats = harness.veg_stats();
    assert!(
        veg_stats.visible_camera_chunks > 0 && veg_stats.shadow_caster_chunks > 0,
        "L-system meadow vegetation must render visible and 2048px shadow-casting chunks: {veg_stats:?}"
    );

    let (idle_non_black, idle_luma, idle_std) = frame_health_stats(&img_idle.rgba);
    let (combat_non_black, combat_luma, combat_std) = frame_health_stats(&img_combat.rgba);
    assert!(
        idle_non_black > (W * H) as usize * 95 / 100
            && combat_non_black > (W * H) as usize * 95 / 100
            && (20.0..=235.0).contains(&idle_luma)
            && (20.0..=235.0).contains(&combat_luma)
            && idle_std > 10.0
            && combat_std > 10.0,
        "stance renders with 2048px dappled tree shadows must stay finite and non-black (idle_luma={idle_luma:.2}/{idle_std:.2}, combat_luma={combat_luma:.2}/{combat_std:.2})"
    );

    let (pose_diff_px, pose_mean_delta) = pixel_diff_stats(&img_idle.rgba, &img_combat.rgba, 8);
    let (hx0, hx1, hy0, hy1) = project_world_aabb_to_rect(
        &stance_camera,
        hero_pos + Vec3::new(-0.95, 0.0, -0.95),
        hero_pos + Vec3::new(0.95, 1.95, 0.95),
        W,
        H,
    );
    let (_, _, _, _, hero_rect_diff_px) = rect_luma_comparison(
        &img_idle.rgba,
        &img_combat.rgba,
        W,
        hx0,
        hx1,
        hy0,
        hy1,
        1.0,
        8,
    );
    assert!(
        pose_diff_px > 120 && hero_rect_diff_px > 100,
        "NaturalIdle vs CombatReady geared character stances must produce distinct Vulkan renders (frame_diff_px={pose_diff_px}, hero_rect_diff_px={hero_rect_diff_px}, mean_delta={pose_mean_delta:.2})"
    );

    println!(
        "[contract-5] contact_shadow_seam=({seam_luma_off:.2}->{seam_luma_on:.2}, darker_px={seam_darker_px}, brighter_px={seam_brighter_px}) tonemap_diff_px=(agx_vs_sdr={agx_vs_sdr_px}, aces_vs_sdr={aces_vs_sdr_px}, agx_vs_aces={agx_vs_aces_px}) pom_512_diff=(px={pom_diff_px}, delta={pom_mean_delta:.2}) clutter=(total={}, land_dock={land_and_dock_count}, seabed={seabed_count}, parts={mounted_clutter_parts}) trees=(canopies={}, vis_chunks={}, shadow_chunks={}) stance_diff=(frame_px={pose_diff_px}, hero_px={hero_rect_diff_px})",
        clutter_out.instances.len(),
        tree_canopies.len(),
        veg_stats.visible_camera_chunks,
        veg_stats.shadow_caster_chunks
    );
}
