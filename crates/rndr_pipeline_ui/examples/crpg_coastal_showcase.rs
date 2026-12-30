//! CRPG & High-Craft Environment Production — Photoreal Coastal Showcase.
//!
//! Exercises all photoreal environment, foliage, terrain, water, clutter, character,
//! and filmic rendering systems live inside a single cohesive sunlit coastal headland,
//! thatched village, ruins plaza, cliff overlook, and tropical sandy cove world,
//! rendering 6 verified keyframes plus a 2×3 side-by-side contact sheet via headless Vulkan:
//!
//! - **Photogrammetry Terrain + POM + Anti-Tiling (`rndr_motion`)**:
//!   - Sculpted `96×96` (`64m × 64m`) [`Terrain`] with `512px`
//!     [`TerrainMaterialStack::crpg_coastal_village`] (`parallax_scale = 0.048`,
//!     `anti_tiling = 0.85`), height-blended running-bond granite cobblestones, ochre dirt,
//!     mossy meadow grass, triplanar stratified cliff rock, and golden sandy cove beach.
//!   - [`WaterSurface::tropical_cove`] with Beer-Lambert turquoise depth absorption, Gerstner+FBM
//!     waves, Fresnel reflection/refraction, Voronoi seabed caustics, lacy noise-eroded
//!     shoreline/boulder/piling foam, darkened glistening wet sand, and physical 3D seabed clutter.
//! - **Alpha-Cutout Foliage, L-System Trees & Baked GI (`rndr_motion`)**:
//!   - [`VegetationField::crpg_coastal_meadow`] with recursive L-system branching coastal trees
//!     casting dappled leaf-shaped 2048px CSM shadows, 7-blade grass cards, pinnate ferns,
//!     branching shrubs, wildflowers, dead leaves, moss, wind sway, and leaf transmission.
//!   - [`bake_scene_lightmap_with_canopies`] + [`extract_character_probes`] baking static contact AO
//!     and 1-bounce indirect sky/stone/canopy irradiance while dynamic party heroes sample SH probes.
//! - **Voronoi Rocks, Modular Architecture, Declarative Clutter & Posed Heroes (`rndr_pipeline`, `rndr_game`)**:
//!   - Terrain-conforming spline roads, chipped granite cliff stairs, wooden pasture fences,
//!     gapped driftwood coastal docks, Voronoi-fractured stratified rock formations, ragged-eave
//!     HalfEdge thatched cottages with live [`RoofCutawayVolume`] interior cutaway, structural
//!     timber market stall & pergola, and weathered stone ruins.
//!   - Declarative `scatter_clutter { ... }` (`ClutterScatterSpec::from_script`) dressing wall/curb
//!     seams, village squares, cliff ledges, timber dock planks, and shallow cove seabeds.
//!   - Posed, geared medieval heroes and coastal raiders (`rndr_pipeline::party_gear`) in
//!     shot-matched [`CharacterStance`] poses, plus [`TonemapMode::AgxFilmic`], screen-space
//!     contact shadows (`0.78`), 2048px CSM, and filmic grading.
//!
//! Usage:
//! `cargo run --release -p rndr_pipeline_ui --features export --example crpg_coastal_showcase -- --out keyframes_crpg_photoreal`

use std::error::Error;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{EulerRot, Quat, Vec2, Vec3};
use rndr_core::clock::ManualClock;
use rndr_core::{App, Color, EffectSlot, Layout, Size, Viewport as WindowArea};
use rndr_game::{
    compute_formation_slots, ground_rings_to_decals, FormationKind, OcclusionFadeController,
    PartyController, PartyMember, RoofCutawayVolume, TacticalCamera, TacticalCameraConfig,
    TacticalCameraInput, TacticalLensMode, TacticalPresentation,
};
use rndr_motion::{
    bake_scene_lightmap_with_canopies, canopy_spheres, extract_character_probes,
    scatter_vegetation, Cube, Floor, Light, LightmapConfig, LocalLight, Look, PostProcess, Scene3d,
    Shape, SharedScene, Sky, SkyKind, Spark, Speck, TaaConfig, Terrain, TerrainMaterialStack,
    TerrainSplatMap, TonemapMode, VegetationField, ViewMode, Viewport, WaterSurface, WorldDecal,
};
use rndr_pipeline::{
    build_rock_formation, build_spline_dock, build_spline_fence, build_spline_road,
    build_spline_stairs, build_stone_ruins, build_thatch_cottage, build_timber_structure,
    mount_geared_character, reposition_geared_character, scatter_clutter, CharacterStance,
    ClutterScatterSpec, EnvAssetGlb, GearedCharacterSpec, HeroArchetype, MountedCharacterRig,
    RockFormationSpec, RuinsKind, SplineDockSpec, SplineFenceSpec, SplineRoadSpec,
    SplineStairsSpec, StoneRuinsSpec, ThatchCottageSpec, TimberStructureKind, TimberStructureSpec,
    WorldSpline,
};
use rndr_render::{encode_png, Exporter, GpuEffects, RgbaImage};

const VIEWPORT_SLOT: u64 = 1;
const WORLD_SIZE: f32 = 64.0;
const TERRAIN_RES: u32 = 96;
const WATER_LEVEL: f32 = 0.0;
const DOCK_DECK_Y: f32 = WATER_LEVEL + 0.88;

struct CliOptions {
    out_dir: PathBuf,
    width: u32,
    height: u32,
}

fn parse_args() -> Result<CliOptions, Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut opts = CliOptions {
        out_dir: PathBuf::from("crpg_wave4_keyframes"),
        width: 1280,
        height: 720,
    };

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--out" => {
                i += 1;
                let dir = args.get(i).ok_or("--out requires a directory path")?;
                opts.out_dir = PathBuf::from(dir);
            }
            "--width" => {
                i += 1;
                let raw = args.get(i).ok_or("--width requires a pixel width")?;
                opts.width = raw.parse::<u32>()?.max(64);
            }
            "--height" => {
                i += 1;
                let raw = args.get(i).ok_or("--height requires a pixel height")?;
                opts.height = raw.parse::<u32>()?.max(64);
            }
            "-h" | "--help" => {
                println!(
                    "Usage: crpg_coastal_showcase [--out <DIR>] [--width <W>] [--height <H>]\n\
                     Defaults: --out crpg_wave4_keyframes --width 1280 --height 720"
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown option `{other}`").into()),
        }
        i += 1;
    }

    Ok(opts)
}

// =============================================================================
// Math & Terrain Sculpting Helpers (Wave 1)
// =============================================================================

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Signed distance from the diagonal curved cove shoreline (`> 0` dry beach, `< 0` cove water).
fn cove_shore_signed_dist(x: f32, z: f32) -> f32 {
    let wave = 0.72 * (z * 0.28).sin() + 0.35 * (x * 0.22).cos();
    (x - 14.5) * 0.68 - (z - 10.5) * 0.73 + wave
}

/// Cohesive 64×64 m coastal headland terrain height function uniting:
/// - SW coastal village terrace (`y ≈ 1.90 m`)
/// - Center-north steep stair slope climbing from village to ruins (`1.90 m -> 5.70 m`)
/// - North-center sunlit stone ruins plaza (`y ≈ 5.70 m`) with NE cliff backdrop (`8.2 m`)
/// - NW cliffside ruin overlook promontory (`y ≈ 7.80 m`)
/// - NE coastal headland cliff (`y ≈ 6.75 m`) plunging sheerly into deep eastern ocean (`-4.4 m`)
/// - SE sunlit tropical sandy cove (golden beach -> wet sand -> turquoise shallows -> deep bay)
fn coastal_height(x: f32, z: f32) -> f32 {
    // Base lower coastal village meadow elevation.
    let mut h = 1.90_f32;

    // Gentle organic meadow rolling hills outside flat architectural pads.
    let micro = 0.18 * (x * 0.14).sin() * (z * 0.13).cos()
        + 0.10 * ((x + z) * 0.24).cos()
        + 0.06 * (x * 0.42 - z * 0.31).sin();
    h += micro;

    // 1. Northern Ruins Plateau (z < -4 transitions cleanly up to y = 5.70 by z = -11.5).
    //    Skewed slightly along the diagonal stone staircase (-7.2,-3.6) -> (-3.0,-11.2).
    let ramp_coord = -(z + 0.38 * (x + 5.2));
    let north_plateau = smoothstep(3.4, 11.4, ramp_coord);
    h = lerp(h, 5.70 + micro * 0.28, north_plateau);

    // Flatten the central Ruins Plaza (2.5, -16.5) so medallion, dais, and cobbles sit flush.
    let plaza_dist = ((x - 2.5) * 0.85).hypot(z + 16.5);
    let plaza_flat = 1.0 - smoothstep(6.2, 10.0, plaza_dist);
    h = lerp(h, 5.70, plaza_flat);

    // Rocky stratified cliff backdrop behind the NE corner of the Ruins Plaza.
    let ne_backdrop =
        smoothstep(6.0, 10.8, x) * smoothstep(-17.0, -22.5, z) * (1.0 - smoothstep(14.5, 19.5, x));
    h += ne_backdrop * 2.45;
    let far_north_ridge = smoothstep(-21.8, -28.0, z) * (1.0 - smoothstep(15.0, 21.0, x));
    h += far_north_ridge * 2.10;

    // 2. NW Elevated Ruin Overlook Promontory around (-15.5, -16.8) at y = 7.80 m.
    let nw_mask = smoothstep(-9.0, -13.0, x) * smoothstep(-10.5, -14.2, z);
    let nw_target = 7.80 + 0.14 * (x * 0.3).sin() * (z * 0.3).cos();
    h = lerp(h, nw_target, nw_mask);
    // Flatten circular overlook terrace right at (-15.5, -16.8).
    let overlook_d = (x + 15.5).hypot(z + 16.8);
    let overlook_flat = 1.0 - smoothstep(2.8, 5.2, overlook_d);
    h = lerp(h, 7.80, overlook_flat);
    // Slight raised parapet shelf immediately north of overlook (-15.0, -19.8) for DoF foreground!
    let parapet_d = ((x + 15.0) * 0.72).hypot(z + 20.2);
    let parapet_lift = (1.0 - smoothstep(1.8, 3.8, parapet_d)) * 0.85;
    h += parapet_lift;

    // 3. NE Coastal Headland Cliff around (+15.5, -7.2) at y = 6.75 m.
    //    Organic wave-carved coastline edge around x ≈ 19.0.
    let cliff_edge_x = 19.0 + 1.25 * (z * 0.34).sin() + 0.55 * (z * 0.72).cos();
    let headland_x =
        smoothstep(8.2, 12.2, x) * (1.0 - smoothstep(cliff_edge_x - 0.3, cliff_edge_x + 2.8, x));
    let headland_z = smoothstep(4.2, -1.2, z) * (1.0 - smoothstep(-19.0, -25.0, z));
    let headland_mask = headland_x * headland_z;
    h = lerp(h, 6.75 + micro * 0.35, headland_mask);
    // Flatten the cliff-edge tactical overlook shelf around (+15.5, -7.2).
    let cliff_top_d = ((x - 15.4) * 0.95).hypot((z + 7.4) * 0.78);
    let cliff_top_flat = (1.0 - smoothstep(3.6, 6.2, cliff_top_d))
        * (1.0 - smoothstep(cliff_edge_x - 0.8, cliff_edge_x + 0.8, x));
    h = lerp(h, 6.75, cliff_top_flat);

    // 4. Eastern Sheer Stratified Cliff Drop into Deep Ocean (x > cliff_edge_x, z < +4.2).
    let east_ocean_z = 1.0 - smoothstep(2.0, 5.5, z);
    let east_cliff_drop = smoothstep(cliff_edge_x - 0.2, cliff_edge_x + 2.9, x) * east_ocean_z;
    h = lerp(h, -4.40, east_cliff_drop);

    // Dramatic rocky Sea Stack rising out of the deep eastern ocean at (+25.2, -10.5)!
    let stack_d = ((x - 25.2) * 0.92).hypot((z + 10.5) * 0.82);
    let stack_rise = (1.0 - smoothstep(1.3, 3.6, stack_d)) * 7.6;
    h += stack_rise * east_ocean_z;

    // 5. SE Tropical Sandy Cove (x > +0.5, z > +3.5).
    let cove_region = smoothstep(-2.0, 4.2, x) * smoothstep(2.6, 6.8, z);
    if cove_region > 0.001 {
        let sd = cove_shore_signed_dist(x, z);
        let cove_h = if sd >= 0.0 {
            // Dry golden beach rising gently up to a coastal palm & shrub berm.
            let dry = (sd * 0.26).clamp(0.0, 2.45);
            dry + 0.08 * (x * 0.35 + z * 0.22).sin()
        } else {
            // Smooth luminous turquoise shallows sloping down to deep cerulean cove.
            let d = -sd;
            let shallow = -0.22 * d;
            let deep = -1.60 - 0.32 * (d - 6.0).max(0.0);
            let mix_deep = smoothstep(4.2, 8.8, d);
            lerp(shallow, deep, mix_deep).max(-4.15)
        };
        h = lerp(h, cove_h, cove_region);
    }

    // Gentle lush coastal berm closing the back-right horizon behind the cove beach (z ∈ [4, 9], x > 22).
    let cove_berm = smoothstep(20.0, 26.5, x) * smoothstep(11.5, 6.5, z) * smoothstep(2.2, 5.8, z);
    h += cove_berm * 1.65;

    // 6. Flatten Village Building & Crossroads Pads in SW (-13.5, +4.8) so zero cottages float.
    let village_d = ((x + 13.8) * 0.65).hypot((z - 4.8) * 0.72);
    let village_flat = 1.0 - smoothstep(5.4, 8.8, village_d);
    h = lerp(h, 1.90, village_flat);

    // Subtle scenic hill framing the far west edge of the village.
    let west_rim = smoothstep(-23.0, -30.5, x) * smoothstep(-6.0, 6.0, z);
    h += west_rim * 1.9;

    h
}

/// Builds the 96×96 coastal terrain with `TerrainMaterialStack::crpg_coastal_village(512)`
/// (POM + stochastic hex-grid anti-tiling) and paints the plazas, village crossroads,
/// overlook terrace, and tropical beach sand.
fn build_coastal_terrain() -> Terrain {
    let res = TERRAIN_RES as usize;
    let half = WORLD_SIZE * 0.5;
    let inv = 1.0 / (res - 1) as f32;
    let mut heights = Vec::with_capacity(res * res);

    for iz in 0..res {
        let z = -half + (iz as f32 * inv) * WORLD_SIZE;
        for ix in 0..res {
            let x = -half + (ix as f32 * inv) * WORLD_SIZE;
            heights.push(coastal_height(x, z));
        }
    }

    let mut terrain = Terrain {
        size: WORLD_SIZE,
        resolution: TERRAIN_RES,
        height_scale: 9.0,
        seed: 4040,
        octaves: 5,
        frequency: 0.05,
        grass_color: Color::rgb(0.24, 0.42, 0.17), // design-lint: Sunlit Mediterranean coastal meadow grass.
        rock_color: Color::rgb(0.42, 0.39, 0.34), // design-lint: Coastal stratified limestone cliff rock.
        snow_color: Color::rgb(0.92, 0.90, 0.84), // design-lint: High-altitude limestone highlight (unused).
        snow_height: 30.0,
        rock_slope: 0.30,
        heights: Some(heights),
        foliage: None,
        materials: None,
    };

    let mut stack = TerrainMaterialStack::crpg_coastal_village(512);
    stack.tile_resolution = 512;
    stack.parallax_scale = 0.048;
    stack.anti_tiling = 0.85;
    stack.blend_sharpness = 0.10;
    stack.cliff_slope_start = 0.23;
    stack.cliff_slope_end = 0.45;
    stack.triplanar_sharpness = 4.6;
    // Warm sunlit Mediterranean golden sand/ochre tint for Layer 1 (roadsides + tropical beach!).
    stack.layers[1].tint = [1.22, 1.12, 0.92];
    // Natural earthy Mediterranean olive-moss grass tint for Layer 0.
    stack.layers[0].tint = [0.80, 0.86, 0.70];
    // Warm weathered running-bond granite cobblestone tint for Layer 2.
    stack.layers[2].tint = [1.02, 0.99, 0.94];
    stack.splat = TerrainSplatMap::from_terrain_rules(&terrain, 512);

    // Paint Ruins Plaza cobblestones (Layer 2) with organic earthy transition (Layer 1).
    stack
        .splat
        .paint_circle(WORLD_SIZE, [2.4, -16.2], 7.4, 0.35, 1, 0.72);
    stack
        .splat
        .paint_circle(WORLD_SIZE, [2.4, -16.2], 6.0, 0.28, 2, 0.92);
    stack
        .splat
        .paint_circle(WORLD_SIZE, [0.4, -15.8], 3.8, 0.22, 2, 1.0);
    // Keep organic mossy grass creeping onto the plaza borders.
    stack
        .splat
        .paint_circle(WORLD_SIZE, [-2.4, -12.6], 2.5, 0.65, 0, 0.68);
    stack
        .splat
        .paint_circle(WORLD_SIZE, [5.8, -11.4], 2.6, 0.65, 0, 0.72);

    // Paint NW Overlook circular cobblestone terrace.
    stack
        .splat
        .paint_circle(WORLD_SIZE, [-15.5, -16.5], 3.8, 0.42, 1, 0.65);
    stack
        .splat
        .paint_circle(WORLD_SIZE, [-15.5, -16.5], 3.0, 0.28, 2, 0.96);

    // Paint Village Square earthy crossroads & cobble accents.
    stack
        .splat
        .paint_circle(WORLD_SIZE, [-13.2, 5.2], 5.8, 0.55, 1, 0.84);
    stack
        .splat
        .paint_circle(WORLD_SIZE, [-13.2, 5.2], 3.2, 0.52, 2, 0.48);
    stack
        .splat
        .paint_circle(WORLD_SIZE, [-16.2, 1.4], 3.8, 0.42, 1, 0.78);
    stack
        .splat
        .paint_circle(WORLD_SIZE, [-8.4, 2.2], 3.6, 0.45, 1, 0.72);
    stack
        .splat
        .paint_circle(WORLD_SIZE, [-11.4, 8.4], 3.0, 0.55, 1, 0.75);

    // Paint NE Headland coastal dirt trail near the cliff brink & banner.
    stack
        .splat
        .paint_circle(WORLD_SIZE, [13.2, -9.2], 3.2, 0.58, 1, 0.72);
    stack
        .splat
        .paint_circle(WORLD_SIZE, [15.5, -6.4], 2.4, 0.62, 1, 0.48);

    // Paint warm golden beach sand (Layer 1) across the entire SE tropical cove beach & seabed!
    for &(cx, cz, r, falloff, strength) in &[
        (19.0_f32, 10.5_f32, 9.8_f32, 0.42_f32, 0.98_f32),
        (12.5, 16.5, 11.8, 0.35, 1.0),
        (22.5, 15.5, 9.0, 0.40, 0.98),
        (8.5, 22.0, 10.5, 0.35, 1.0),
        (17.5, 22.5, 10.5, 0.35, 1.0),
        (24.5, 9.5, 6.2, 0.55, 0.85),
    ] {
        stack
            .splat
            .paint_circle(WORLD_SIZE, [cx, cz], r, falloff, 1, strength);
    }

    // Reinforce cliff rock (Layer 3) along the curved NE coastal cliff face and sea stack.
    for z_step in -20..=2 {
        let zf = z_step as f32;
        let cx = 20.1 + 1.25 * (zf * 0.34).sin() + 0.55 * (zf * 0.72).cos();
        stack
            .splat
            .paint_circle(WORLD_SIZE, [cx, zf], 2.2, 0.45, 3, 0.95);
    }
    stack
        .splat
        .paint_circle(WORLD_SIZE, [25.2, -10.5], 3.2, 0.40, 3, 0.95);

    terrain = terrain.with_materials(stack);
    terrain
}

// =============================================================================
// Alpha-Cutout Foliage & Recursive L-System Coastal Trees
// =============================================================================

fn build_coastal_vegetation() -> VegetationField {
    let mut veg = VegetationField::crpg_coastal_meadow(WORLD_SIZE, 4040);
    veg.wind_time = 1.65;
    veg.wind_strength = 0.24;
    veg.transmission_strength = 0.74;
    veg.max_resident_chunks = 64;
    veg.max_resident_instances = 32_000;

    // Allow recursive L-system branching trees across village borders, stair flanks,
    // ruins plaza ridge, NW overlook rim, and NE cliff brink with natural Mediterranean
    // olive-emerald foliage tones while keeping all tactical clearings & camera sightlines clear!
    for rule in &mut veg.species {
        match rule.kind {
            rndr_motion::VegetationSpeciesKind::Tree => {
                rule.min_elevation = 1.35;
                rule.max_elevation = 10.5;
                rule.max_slope = 0.27;
                rule.density = 1.75;
                rule.min_scale = 2.00;
                rule.max_scale = 3.25;
                rule.color_secondary = Color::rgb(0.20, 0.36, 0.14); // design-lint: Natural Mediterranean olive-oak canopy.
                rule.color_accent = Color::rgb(0.42, 0.52, 0.18); // design-lint: Sunlit warm olive leaf tip.
            }
            rndr_motion::VegetationSpeciesKind::GrassClump => {
                rule.min_elevation = 0.72;
                rule.max_elevation = 12.0;
                rule.density = 205.0;
                rule.color_primary = Color::rgb(0.15, 0.28, 0.10); // design-lint: Grounded olive meadow grass base.
                rule.color_secondary = Color::rgb(0.26, 0.42, 0.14); // design-lint: Natural coastal grass blade.
                rule.color_accent = Color::rgb(0.50, 0.56, 0.20); // design-lint: Warm sun-tipped meadow grass.
            }
            rndr_motion::VegetationSpeciesKind::Fern => {
                rule.min_elevation = 0.72;
                rule.max_elevation = 12.0;
                rule.density = 18.0;
                rule.color_secondary = Color::rgb(0.18, 0.38, 0.14); // design-lint: Natural woodland fern frond.
                rule.color_accent = Color::rgb(0.38, 0.52, 0.18); // design-lint: Sunlit fern tip.
            }
            rndr_motion::VegetationSpeciesKind::Shrub => {
                rule.min_elevation = 0.72;
                rule.max_elevation = 12.0;
                rule.density = 8.0;
                rule.color_secondary = Color::rgb(0.17, 0.31, 0.14); // design-lint: Natural coastal shrub foliage.
                rule.color_accent = Color::rgb(0.34, 0.44, 0.20); // design-lint: Sunlit coastal heather tip.
            }
            _ => {
                rule.min_elevation = 0.72;
                rule.max_elevation = 12.0;
            }
        }
    }

    // Exclude Ruins Plaza central flagstones, dais, eastern gate, and Shot 2 waypoint foreground.
    veg.mask.exclude_circle(WORLD_SIZE, [2.4, -16.2], 6.4, 0.25);
    veg.mask.exclude_circle(WORLD_SIZE, [1.0, -21.2], 3.4, 0.25);
    veg.mask.exclude_circle(WORLD_SIZE, [8.8, -15.6], 2.8, 0.30);
    veg.mask.exclude_circle(WORLD_SIZE, [2.0, -10.8], 2.9, 0.32);
    // Exclude stone staircase corridor & Shot 1 camera sightline cleanly.
    veg.mask.exclude_polyline_road(
        WORLD_SIZE,
        &[[-7.4, -3.4], [-5.2, -7.4], [-3.0, -11.4]],
        2.45,
        0.85,
    );
    // Exclude NW Overlook cobblestone circle, parapet DoF foreground & Shot 3 camera corridor.
    veg.mask
        .exclude_circle(WORLD_SIZE, [-15.5, -16.5], 3.6, 0.28);
    veg.mask
        .exclude_circle(WORLD_SIZE, [-15.1, -20.0], 3.6, 0.25);
    veg.mask
        .exclude_circle(WORLD_SIZE, [-15.0, -23.6], 4.6, 0.28);
    // Exclude Village cottages, market stall, square center & Shot 4 foreground sightline!
    veg.mask.exclude_circle(WORLD_SIZE, [-16.2, 1.4], 4.3, 0.22);
    veg.mask.exclude_circle(WORLD_SIZE, [-8.4, 2.2], 4.1, 0.22);
    veg.mask.exclude_circle(WORLD_SIZE, [-20.2, 9.4], 3.9, 0.22);
    veg.mask.exclude_circle(WORLD_SIZE, [-11.4, 8.4], 3.2, 0.28);
    veg.mask.exclude_circle(WORLD_SIZE, [-13.2, 5.2], 4.2, 0.38);
    veg.mask.exclude_circle(WORLD_SIZE, [-13.6, 9.4], 4.8, 0.30);
    veg.mask.exclude_circle(WORLD_SIZE, [-9.6, 11.2], 4.0, 0.30);
    // Exclude NE cliff tactical party & cairn clearing (Shot 5) while keeping coastal brink trees nearby!
    veg.mask.exclude_circle(WORLD_SIZE, [15.4, -7.4], 3.9, 0.32);
    veg.mask.exclude_circle(WORLD_SIZE, [14.6, -4.6], 3.3, 0.32);
    veg.mask
        .exclude_circle(WORLD_SIZE, [12.0, -10.5], 2.7, 0.35);
    // Exclude the entire SE tropical sandy beach & cove water basin.
    veg.mask
        .exclude_circle(WORLD_SIZE, [15.0, 14.5], 13.5, 0.22);
    veg.mask.exclude_circle(WORLD_SIZE, [21.5, 11.5], 6.5, 0.30);

    // Boost lush foliage & L-system tree framing along scenic borders, stair flanks,
    // ruins backdrop, village perimeter, and coastal headland rims.
    veg.mask
        .paint_density_circle(WORLD_SIZE, [-9.6, -7.4], 5.8, 1.0, 0.45);
    veg.mask
        .paint_density_circle(WORLD_SIZE, [-0.8, -7.2], 5.2, 1.0, 0.45);
    veg.mask
        .paint_density_circle(WORLD_SIZE, [-14.0, -11.5], 5.8, 1.0, 0.45);
    veg.mask
        .paint_density_circle(WORLD_SIZE, [17.4, -1.5], 4.2, 1.0, 0.45);
    veg.mask
        .paint_density_circle(WORLD_SIZE, [16.8, -13.6], 4.5, 1.0, 0.45);
    veg.mask
        .paint_density_circle(WORLD_SIZE, [-4.5, -24.5], 6.0, 1.0, 0.45);
    veg.mask
        .paint_density_circle(WORLD_SIZE, [-22.0, 3.0], 5.0, 1.0, 0.45);

    veg
}

// =============================================================================
// Scene Mounting & PBR Primitive Helpers
// =============================================================================

fn mount_env_glb(
    scene: &mut Scene3d,
    asset: &EnvAssetGlb,
    anchor: Vec3,
    yaw: f32,
) -> Result<usize, Box<dyn Error>> {
    asset
        .mount_in_scene(scene, anchor, yaw)
        .map_err(|err| format!("failed to mount env_kit GLB '{}': {err}", asset.name).into())
}

#[inline]
fn matte(roughness: f32) -> Look {
    Look {
        roughness: Some(roughness),
        ..Look::default()
    }
}

#[inline]
fn metallic_look(metallic: f32, roughness: f32) -> Look {
    Look {
        metallic,
        roughness: Some(roughness),
        ..Look::default()
    }
}

#[inline]
fn emissive_look(glow: f32, roughness: f32) -> Look {
    Look {
        glow,
        roughness: Some(roughness),
        ..Look::default()
    }
}

fn push_part(
    scene: &mut Scene3d,
    shape: Shape,
    position: Vec3,
    rotation: Quat,
    scale: Vec3,
    color: Color,
    look: Look,
) -> usize {
    let idx = scene.cubes.len();
    scene.cubes.push(Cube {
        shape,
        position,
        rotation,
        scale,
        color,
        look,
        ..Cube::default()
    });
    idx
}

// =============================================================================
// Bespoke CRPG Architectural & Environmental Props
// =============================================================================

/// Builds the hollow open-top stone-plinth + plaster + oak-framed cottage body and
/// warm lived-in wooden interior furniture directly beneath `hero_cottage.roof`.
/// When `OcclusionFadeController` fades the thatch roof away, the camera looks
/// straight down into the illuminated interior and the hero's ground selection ring!
fn add_hollow_furnished_cottage_interior(scene: &mut Scene3d, origin: Vec3) {
    let width = 5.4_f32;
    let depth = 4.2_f32;
    let wall_h = 2.55_f32;
    let plinth_h = 0.56_f32;
    let hx = width * 0.5;
    let hz = depth * 0.5;
    let wall_t = 0.24_f32;

    let col_plinth = Color::rgb(0.40, 0.38, 0.34); // design-lint: Cottage stone foundation plinth.
    let col_plaster = Color::rgb(0.65, 0.60, 0.50); // design-lint: Weathered sunlit warm lime plaster walls.
    let col_oak = Color::rgb(0.28, 0.19, 0.12); // design-lint: Structural dark oak beams & posts.
    let col_floor = Color::rgb(0.45, 0.32, 0.20); // design-lint: Warm interior wooden floorboards.
    let col_rug = Color::rgb(0.56, 0.18, 0.16); // design-lint: Woven cottage interior rug.
    let col_rug_trim = Color::rgb(0.78, 0.62, 0.28); // design-lint: Gold woven rug border.
    let col_table = Color::rgb(0.38, 0.25, 0.15); // design-lint: Oak dining table wood.

    // Interior plank floor slab (grounded flush on terrain, receives hero selection ring cleanly).
    push_part(
        scene,
        Shape::Cube,
        origin + Vec3::new(0.0, 0.04, 0.0),
        Quat::IDENTITY,
        Vec3::new(width + 0.18, 0.22, depth + 0.18),
        col_plinth,
        matte(0.88),
    );
    push_part(
        scene,
        Shape::Cube,
        origin + Vec3::new(0.0, 0.16, 0.0),
        Quat::IDENTITY,
        Vec3::new(width - 0.34, 0.06, depth - 0.34),
        col_floor,
        matte(0.76),
    );

    // 4 perimeter walls (back -Z, left -X, right +X, and front +Z with open doorway gap!).
    let upper_h = wall_h - plinth_h;
    let upper_cy = plinth_h + upper_h * 0.5;
    let plinth_cy = plinth_h * 0.5 - 0.06;

    // Back wall (-Z)
    push_part(
        scene,
        Shape::Cube,
        origin + Vec3::new(0.0, plinth_cy, -hz + wall_t * 0.5),
        Quat::IDENTITY,
        Vec3::new(width + 0.12, plinth_h + 0.18, wall_t + 0.08),
        col_plinth,
        matte(0.90),
    );
    push_part(
        scene,
        Shape::Cube,
        origin + Vec3::new(0.0, upper_cy, -hz + wall_t * 0.5),
        Quat::IDENTITY,
        Vec3::new(width, upper_h, wall_t),
        col_plaster,
        matte(0.86),
    );

    // Left (-X) & Right (+X) walls
    for sx in [-1.0_f32, 1.0_f32] {
        push_part(
            scene,
            Shape::Cube,
            origin + Vec3::new(sx * (hx - wall_t * 0.5), plinth_cy, 0.0),
            Quat::IDENTITY,
            Vec3::new(wall_t + 0.08, plinth_h + 0.18, depth + 0.12),
            col_plinth,
            matte(0.90),
        );
        push_part(
            scene,
            Shape::Cube,
            origin + Vec3::new(sx * (hx - wall_t * 0.5), upper_cy, 0.0),
            Quat::IDENTITY,
            Vec3::new(wall_t, upper_h, depth),
            col_plaster,
            matte(0.86),
        );
    }

    // Front (+Z) wall left & right wing segments leaving an inviting 1.25 m doorway opening!
    let door_half_w = 0.62_f32;
    let wing_w = (hx - door_half_w).max(0.5);
    for sx in [-1.0_f32, 1.0_f32] {
        let wx = sx * (door_half_w + wing_w * 0.5);
        push_part(
            scene,
            Shape::Cube,
            origin + Vec3::new(wx, plinth_cy, hz - wall_t * 0.5),
            Quat::IDENTITY,
            Vec3::new(wing_w + 0.08, plinth_h + 0.18, wall_t + 0.08),
            col_plinth,
            matte(0.90),
        );
        push_part(
            scene,
            Shape::Cube,
            origin + Vec3::new(wx, upper_cy, hz - wall_t * 0.5),
            Quat::IDENTITY,
            Vec3::new(wing_w, upper_h, wall_t),
            col_plaster,
            matte(0.86),
        );
    }
    // Front doorway header lintel & stone threshold step.
    push_part(
        scene,
        Shape::Cube,
        origin + Vec3::new(0.0, wall_h - 0.24, hz - wall_t * 0.5),
        Quat::IDENTITY,
        Vec3::new(door_half_w * 2.0 + 0.30, 0.44, wall_t + 0.04),
        col_oak,
        matte(0.78),
    );
    push_part(
        scene,
        Shape::Cube,
        origin + Vec3::new(0.0, 0.08, hz + 0.24),
        Quat::IDENTITY,
        Vec3::new(1.55, 0.18, 0.52),
        col_plinth,
        matte(0.90),
    );

    // Timber corner posts & top wall plates (framing the open cutaway cleanly!).
    for sx in [-1.0_f32, 1.0_f32] {
        for sz in [-1.0_f32, 1.0_f32] {
            push_part(
                scene,
                Shape::Cube,
                origin + Vec3::new(sx * hx, wall_h * 0.5, sz * hz),
                Quat::IDENTITY,
                Vec3::new(0.22, wall_h + 0.06, 0.22),
                col_oak,
                matte(0.80),
            );
        }
    }
    for sz in [-1.0_f32, 1.0_f32] {
        push_part(
            scene,
            Shape::Cube,
            origin + Vec3::new(0.0, wall_h - 0.05, sz * (hz - 0.04)),
            Quat::IDENTITY,
            Vec3::new(width + 0.18, 0.16, 0.26),
            col_oak,
            matte(0.80),
        );
    }
    for sx in [-1.0_f32, 1.0_f32] {
        push_part(
            scene,
            Shape::Cube,
            origin + Vec3::new(sx * (hx - 0.04), wall_h - 0.05, 0.0),
            Quat::IDENTITY,
            Vec3::new(0.26, 0.16, depth + 0.18),
            col_oak,
            matte(0.80),
        );
    }

    // Exterior stone chimney + interior warm glowing hearth on the -X wall.
    push_part(
        scene,
        Shape::Cube,
        origin + Vec3::new(-hx - 0.18, 2.35, -0.35),
        Quat::IDENTITY,
        Vec3::new(0.76, 4.9, 0.96),
        col_plinth,
        matte(0.92),
    );
    push_part(
        scene,
        Shape::Cube,
        origin + Vec3::new(-hx + 0.42, 0.58, -0.35),
        Quat::IDENTITY,
        Vec3::new(0.55, 0.85, 1.12),
        Color::rgb(0.34, 0.32, 0.30), // design-lint: Interior stone hearth surround.
        matte(0.90),
    );
    // Glowing hearth embers + warm interior point light!
    let hearth_pos = origin + Vec3::new(-hx + 0.56, 0.36, -0.35);
    push_part(
        scene,
        Shape::Sphere,
        hearth_pos,
        Quat::IDENTITY,
        Vec3::new(0.30, 0.22, 0.46),
        Color::rgb(1.0, 0.52, 0.12), // design-lint: Warm hearth glowing embers.
        emissive_look(0.95, 0.35),
    );
    scene.lights.push(LocalLight::point(
        origin + Vec3::new(-0.35, 1.65, -0.15),
        Color::rgb(1.0, 0.72, 0.36), // design-lint: Warm interior hearth bounce light.
        3.4,
        6.5,
    ));

    // Woven crimson-and-gold rug on the cottage floorboards.
    push_part(
        scene,
        Shape::Cube,
        origin + Vec3::new(0.25, 0.205, 0.15),
        Quat::IDENTITY,
        Vec3::new(2.35, 0.025, 1.75),
        col_rug_trim,
        matte(0.92),
    );
    push_part(
        scene,
        Shape::Cube,
        origin + Vec3::new(0.25, 0.215, 0.15),
        Quat::IDENTITY,
        Vec3::new(2.05, 0.025, 1.48),
        col_rug,
        matte(0.92),
    );

    // Rustic oak dining table on the east side (+X) with warm loaf, candle, and brass goblet!
    let table_pos = origin + Vec3::new(1.15, 0.0, -0.35);
    push_part(
        scene,
        Shape::Cube,
        table_pos + Vec3::new(0.0, 0.84, 0.0),
        Quat::IDENTITY,
        Vec3::new(1.35, 0.09, 0.92),
        col_table,
        matte(0.70),
    );
    for lx in [-0.54_f32, 0.54] {
        for lz in [-0.34_f32, 0.34] {
            push_part(
                scene,
                Shape::Cube,
                table_pos + Vec3::new(lx, 0.48, lz),
                Quat::IDENTITY,
                Vec3::new(0.09, 0.68, 0.09),
                col_oak,
                matte(0.76),
            );
        }
    }
    // Bread loaf, glowing beeswax candle, and ceramic mug on the table.
    push_part(
        scene,
        Shape::Sphere,
        table_pos + Vec3::new(-0.24, 0.95, 0.08),
        Quat::IDENTITY,
        Vec3::new(0.32, 0.15, 0.20),
        Color::rgb(0.76, 0.54, 0.28), // design-lint: Fresh crusty bread loaf.
        matte(0.84),
    );
    push_part(
        scene,
        Shape::Cylinder,
        table_pos + Vec3::new(0.25, 0.97, -0.10),
        Quat::IDENTITY,
        Vec3::new(0.08, 0.18, 0.08),
        Color::rgb(0.96, 0.88, 0.66), // design-lint: Beeswax table candle.
        emissive_look(0.65, 0.45),
    );
    push_part(
        scene,
        Shape::Cylinder,
        table_pos + Vec3::new(0.32, 0.95, 0.20),
        Quat::IDENTITY,
        Vec3::new(0.11, 0.14, 0.11),
        Color::rgb(0.68, 0.48, 0.20), // design-lint: Brass tavern goblet.
        metallic_look(0.75, 0.28),
    );

    // Two wooden stools tucked beside the table.
    for &(sx, sz) in &[(1.15_f32, -1.05_f32), (1.15, 0.38)] {
        push_part(
            scene,
            Shape::Cylinder,
            origin + Vec3::new(sx, 0.54, sz),
            Quat::IDENTITY,
            Vec3::new(0.38, 0.07, 0.38),
            col_table,
            matte(0.74),
        );
        push_part(
            scene,
            Shape::Cylinder,
            origin + Vec3::new(sx, 0.34, sz),
            Quat::IDENTITY,
            Vec3::new(0.14, 0.36, 0.14),
            col_oak,
            matte(0.80),
        );
    }

    // Iron-banded wooden storage chest & supply barrels along the back wall.
    push_part(
        scene,
        Shape::Cube,
        origin + Vec3::new(-0.85, 0.48, -1.42),
        Quat::IDENTITY,
        Vec3::new(1.05, 0.58, 0.56),
        Color::rgb(0.34, 0.22, 0.13), // design-lint: Iron-banded oak storage chest.
        matte(0.72),
    );
    push_part(
        scene,
        Shape::Cube,
        origin + Vec3::new(-0.85, 0.50, -1.13),
        Quat::IDENTITY,
        Vec3::new(0.16, 0.16, 0.05),
        Color::rgb(0.78, 0.62, 0.24), // design-lint: Brass chest lock clasp.
        metallic_look(0.85, 0.25),
    );
    add_wooden_barrel(scene, origin + Vec3::new(1.98, 0.18, -1.35), 0.30, 0.72);
    add_wooden_barrel(scene, origin + Vec3::new(1.98, 0.18, 1.25), 0.28, 0.66);
}

/// Adds a coopered wooden barrel with dark forged-iron hoops resting at `base`.
fn add_wooden_barrel(scene: &mut Scene3d, base: Vec3, radius: f32, height: f32) {
    let wood = Color::rgb(0.40, 0.27, 0.16); // design-lint: Coopered oak barrel staves.
    let iron = Color::rgb(0.18, 0.19, 0.21); // design-lint: Forged iron barrel hoops.
    push_part(
        scene,
        Shape::Cylinder,
        base + Vec3::Y * (height * 0.5),
        Quat::IDENTITY,
        Vec3::new(radius * 2.0, height, radius * 2.0),
        wood,
        matte(0.78),
    );
    for frac in [0.22_f32, 0.78] {
        push_part(
            scene,
            Shape::Cylinder,
            base + Vec3::Y * (height * frac),
            Quat::IDENTITY,
            Vec3::new(radius * 2.08, height * 0.09, radius * 2.08),
            iron,
            metallic_look(0.72, 0.42),
        );
    }
}

/// Adds a strapped wooden cargo crate resting at `base` rotated by `yaw`.
fn add_wooden_crate(scene: &mut Scene3d, base: Vec3, size: Vec3, yaw: f32) {
    let rot = Quat::from_rotation_y(yaw);
    let crate_wood = Color::rgb(0.49, 0.35, 0.21); // design-lint: Sunlit weathered cargo crate planks.
    let trim_wood = Color::rgb(0.35, 0.24, 0.14); // design-lint: Cargo crate corner framing battens.
    push_part(
        scene,
        Shape::Cube,
        base + Vec3::Y * (size.y * 0.5),
        rot,
        size,
        crate_wood,
        matte(0.82),
    );
    push_part(
        scene,
        Shape::Cube,
        base + Vec3::Y * (size.y * 0.5),
        rot,
        Vec3::new(size.x * 1.04, size.y * 0.16, size.z * 1.04),
        trim_wood,
        matte(0.80),
    );
}

/// Builds the iconic carved circular stone plaza medallion with radial beveled stone wedges
/// surrounding a sunken glowing amber/orange fire brazier pit (top-right reference panel!).
fn add_plaza_medallion(scene: &mut Scene3d, center: Vec3) {
    let outer_wedges = 12usize;
    let inner_wedges = 8usize;

    // Dark recessed mortar stone disc sitting just proud of the terrain flagstones.
    push_part(
        scene,
        Shape::Cylinder,
        center + Vec3::Y * 0.03,
        Quat::IDENTITY,
        Vec3::new(6.35, 0.10, 6.35),
        Color::rgb(0.24, 0.23, 0.21), // design-lint: Recessed dark stone medallion mortar base.
        matte(0.92),
    );

    // Outer ring of 12 carved radial ashlar stone slabs.
    for i in 0..outer_wedges {
        let angle = (i as f32 / outer_wedges as f32) * TAU + 0.12;
        let radial = Vec3::new(angle.sin(), 0.0, angle.cos());
        let tone = 0.56 + ((i * 7) % 5) as f32 * 0.022;
        push_part(
            scene,
            Shape::Cube,
            center + radial * 2.28 + Vec3::Y * 0.08,
            Quat::from_rotation_y(angle),
            Vec3::new(1.02, 0.12, 1.38),
            Color::rgb(tone, tone * 0.98, tone * 0.94), // design-lint: Weathered carved limestone radial slab.
            matte(0.84),
        );
    }

    // Inner ring of 8 stone slabs encircling the central brazier pit.
    for i in 0..inner_wedges {
        let angle = (i as f32 / inner_wedges as f32) * TAU + 0.28;
        let radial = Vec3::new(angle.sin(), 0.0, angle.cos());
        let tone = 0.52 + ((i * 5) % 4) as f32 * 0.025;
        push_part(
            scene,
            Shape::Cube,
            center + radial * 1.08 + Vec3::Y * 0.095,
            Quat::from_rotation_y(angle),
            Vec3::new(0.72, 0.13, 0.78),
            Color::rgb(tone, tone * 0.97, tone * 0.93), // design-lint: Inner medallion carved limestone slab.
            matte(0.84),
        );
    }

    // Central sunken firepit ring + glowing orange-amber embers & flames!
    push_part(
        scene,
        Shape::Cylinder,
        center + Vec3::Y * 0.10,
        Quat::IDENTITY,
        Vec3::new(1.18, 0.16, 1.18),
        Color::rgb(0.20, 0.18, 0.17), // design-lint: Charred stone firepit rim.
        matte(0.90),
    );
    push_part(
        scene,
        Shape::Sphere,
        center + Vec3::Y * 0.18,
        Quat::IDENTITY,
        Vec3::new(0.82, 0.30, 0.82),
        Color::rgb(1.0, 0.44, 0.06), // design-lint: Glowing plaza firepit ember bed.
        emissive_look(1.0, 0.30),
    );
    push_part(
        scene,
        Shape::Sphere,
        center + Vec3::Y * 0.34,
        Quat::IDENTITY,
        Vec3::new(0.46, 0.44, 0.46),
        Color::rgb(1.0, 0.74, 0.18), // design-lint: Bright golden brazier flame core.
        emissive_look(1.0, 0.20),
    );

    scene.lights.push(LocalLight::point(
        center + Vec3::Y * 0.95,
        Color::rgb(1.0, 0.56, 0.16), // design-lint: Warm plaza brazier local point light.
        5.5,
        9.5,
    ));

    for k in 0..7 {
        let a = k as f32 * 0.92;
        scene.sparks.push(Spark {
            at: center + Vec3::new(a.cos() * 0.24, 0.45 + k as f32 * 0.14, a.sin() * 0.24),
            size: 0.09 + (k % 3) as f32 * 0.03,
            color: Color::rgb(1.0, 0.62, 0.16), // design-lint: Rising brazier fire embers.
            glow: 1.0,
            speck: if k % 2 == 0 { Speck::Soft } else { Speck::Star },
            turn: a,
        });
    }
}

/// Adds a stone altar dais with two flaming corner braziers and local warm point lights.
fn add_stone_dais_and_braziers(scene: &mut Scene3d, center: Vec3, yaw: f32) {
    let rot = Quat::from_rotation_y(yaw);
    let stone_a = Color::rgb(0.54, 0.52, 0.49); // design-lint: Weathered ashlar stone dais base.
    let stone_b = Color::rgb(0.60, 0.58, 0.54); // design-lint: Sunlit upper dais stone tier.

    // 3 stepped masonry tiers.
    push_part(
        scene,
        Shape::Cube,
        center + Vec3::Y * 0.16,
        rot,
        Vec3::new(4.8, 0.48, 3.0),
        stone_a,
        matte(0.88),
    );
    push_part(
        scene,
        Shape::Cube,
        center + Vec3::Y * 0.44,
        rot,
        Vec3::new(4.1, 0.34, 2.35),
        stone_b,
        matte(0.86),
    );
    push_part(
        scene,
        Shape::Cube,
        center + Vec3::Y * 0.68,
        rot,
        Vec3::new(3.4, 0.24, 1.75),
        stone_a,
        matte(0.84),
    );

    // Flanking stone fire braziers on the front left & right corners of the dais!
    for sx in [-1.85_f32, 1.85] {
        let bp = center + rot * Vec3::new(sx, 0.46, 0.92);
        push_part(
            scene,
            Shape::Cylinder,
            bp + Vec3::Y * 0.24,
            Quat::IDENTITY,
            Vec3::new(0.62, 0.48, 0.62),
            Color::rgb(0.28, 0.27, 0.25), // design-lint: Charred stone brazier bowl.
            matte(0.86),
        );
        push_part(
            scene,
            Shape::Sphere,
            bp + Vec3::Y * 0.58,
            Quat::IDENTITY,
            Vec3::new(0.50, 0.56, 0.50),
            Color::rgb(1.0, 0.52, 0.08), // design-lint: Flaming dais brazier outer flame.
            emissive_look(1.0, 0.22),
        );
        push_part(
            scene,
            Shape::Sphere,
            bp + Vec3::Y * 0.72,
            Quat::IDENTITY,
            Vec3::new(0.28, 0.46, 0.28),
            Color::rgb(1.0, 0.86, 0.32), // design-lint: Bright incandescent brazier core.
            emissive_look(1.0, 0.15),
        );
        scene.lights.push(LocalLight::point(
            bp + Vec3::Y * 1.05,
            Color::rgb(1.0, 0.60, 0.18), // design-lint: Warm dais torch brazier light.
            4.6,
            8.2,
        ));
        for k in 0..4 {
            scene.sparks.push(Spark {
                at: bp + Vec3::new((k as f32 - 1.5) * 0.08, 0.82 + k as f32 * 0.18, 0.0),
                size: 0.10,
                color: Color::rgb(1.0, 0.68, 0.20), // design-lint: Rising torch embers.
                glow: 1.0,
                speck: Speck::Soft,
                turn: k as f32,
            });
        }
    }
}

/// Adds a tall medieval dark-blue banner on a wooden cross-pole with a golden-ivory
/// heraldic diamond/eye emblem (matching the dark-blue banners across panels 2, 3, and 5!).
fn add_medieval_banner(scene: &mut Scene3d, base: Vec3, yaw: f32, height: f32) {
    let rot = Quat::from_rotation_y(yaw);
    let pole_wood = Color::rgb(0.32, 0.23, 0.15); // design-lint: Weathered timber banner pole.
    let navy = Color::rgb(0.10, 0.15, 0.34); // design-lint: Medieval dark-blue heraldic cloth.
    let gold = Color::rgb(0.86, 0.74, 0.40); // design-lint: Heraldic banner gold emblem trim.
    let pupil = Color::rgb(0.08, 0.11, 0.24); // design-lint: Heraldic eye emblem inner pupil.

    // Vertical pole driven into the earth + horizontal crossbar + spear finial.
    push_part(
        scene,
        Shape::Cylinder,
        base + Vec3::Y * (height * 0.5 - 0.15),
        rot,
        Vec3::new(0.11, height + 0.30, 0.11),
        pole_wood,
        matte(0.82),
    );
    push_part(
        scene,
        Shape::Cube,
        base + Vec3::Y * (height - 0.34),
        rot,
        Vec3::new(0.96, 0.08, 0.08),
        pole_wood,
        matte(0.80),
    );
    push_part(
        scene,
        Shape::Sphere,
        base + Vec3::Y * (height + 0.04),
        rot,
        Vec3::new(0.15, 0.24, 0.15),
        gold,
        metallic_look(0.70, 0.32),
    );

    // Hanging navy cloth pennant + golden heraldic eye/diamond emblem on both faces.
    let cloth_y = height - 1.06;
    push_part(
        scene,
        Shape::Cube,
        base + rot * Vec3::new(0.0, cloth_y, 0.05),
        rot,
        Vec3::new(0.78, 1.38, 0.04),
        navy,
        matte(0.86),
    );
    // Pointed bottom tail accent.
    push_part(
        scene,
        Shape::Cube,
        base + rot * Vec3::new(0.0, cloth_y - 0.68, 0.05),
        rot * Quat::from_rotation_z(PI * 0.25),
        Vec3::new(0.52, 0.52, 0.038),
        navy,
        matte(0.86),
    );
    // Heraldic golden eye/diamond crest visible from front and back!
    push_part(
        scene,
        Shape::Sphere,
        base + rot * Vec3::new(0.0, cloth_y + 0.08, 0.05),
        rot,
        Vec3::new(0.46, 0.26, 0.075),
        gold,
        matte(0.60),
    );
    push_part(
        scene,
        Shape::Sphere,
        base + rot * Vec3::new(0.0, cloth_y + 0.08, 0.05),
        rot,
        Vec3::new(0.16, 0.16, 0.092),
        pupil,
        matte(0.50),
    );
}

/// Adds a glowing amber/orange faceted beacon crystal cluster nestled in mossy dark stone
/// (featured in Shot 3's DoF foreground parapet and Shot 5's coastal cliff cairn!).
fn add_amber_crystal_cluster(scene: &mut Scene3d, base: Vec3, scale: f32, emit_light: bool) {
    let crystal_bright = Color::rgb(1.0, 0.56, 0.08); // design-lint: Glowing amber beacon crystal.
    let crystal_core = Color::rgb(1.0, 0.78, 0.24); // design-lint: Bright golden crystal heart.
    let stone_base = Color::rgb(0.32, 0.33, 0.29); // design-lint: Mossy stone crystal socket.

    push_part(
        scene,
        Shape::Sphere,
        base + Vec3::Y * (0.18 * scale),
        Quat::IDENTITY,
        Vec3::new(0.88, 0.45, 0.82) * scale,
        stone_base,
        matte(0.90),
    );

    let shards: [(Vec3, Vec3, Vec3, bool); 6] = [
        (
            Vec3::new(0.0, 0.58, 0.0),
            Vec3::new(0.10, 0.20, -0.14),
            Vec3::new(0.28, 1.10, 0.26),
            true,
        ),
        (
            Vec3::new(0.22, 0.44, 0.12),
            Vec3::new(0.32, 0.70, -0.38),
            Vec3::new(0.22, 0.82, 0.22),
            false,
        ),
        (
            Vec3::new(-0.24, 0.42, 0.10),
            Vec3::new(-0.24, 1.2, 0.42),
            Vec3::new(0.22, 0.78, 0.20),
            false,
        ),
        (
            Vec3::new(0.08, 0.38, -0.24),
            Vec3::new(-0.42, 0.35, -0.18),
            Vec3::new(0.20, 0.72, 0.20),
            false,
        ),
        (
            Vec3::new(-0.14, 0.36, -0.18),
            Vec3::new(-0.34, 2.1, 0.32),
            Vec3::new(0.18, 0.65, 0.18),
            false,
        ),
        (
            Vec3::new(0.28, 0.32, -0.06),
            Vec3::new(0.18, -0.8, -0.58),
            Vec3::new(0.17, 0.62, 0.17),
            true,
        ),
    ];

    for (offset, euler, sz, bright) in shards {
        let rot = Quat::from_euler(glam::EulerRot::YXZ, euler.y, euler.x, euler.z);
        push_part(
            scene,
            Shape::Cube,
            base + offset * scale,
            rot,
            sz * scale,
            if bright { crystal_core } else { crystal_bright },
            emissive_look(0.95, 0.18),
        );
    }

    if emit_light {
        scene.lights.push(LocalLight::point(
            base + Vec3::Y * (0.85 * scale),
            Color::rgb(1.0, 0.58, 0.16), // design-lint: Warm amber crystal beacon glow.
            4.2,
            7.5,
        ));
    }
}

/// Adds a graceful leaning tropical coconut palm tree over the sandy cove beach
/// with a ringed curved trunk, coconuts, and 13 arching pinnate feathery fronds,
/// returning its canopy sphere `(center, radius, bounce_rgb)` for lightmap baking!
fn add_beach_palm(
    scene: &mut Scene3d,
    base: Vec3,
    lean_yaw: f32,
    height: f32,
) -> (Vec3, f32, [f32; 3]) {
    let bark = Color::rgb(0.42, 0.34, 0.24); // design-lint: Sun-bleached tropical palm trunk bark.
    let bark_ring = Color::rgb(0.32, 0.25, 0.17); // design-lint: Palm trunk annular bark ring collar.
    let rachis_col = Color::rgb(0.28, 0.44, 0.15); // design-lint: Palm frond central spine rib.
    let frond_dark = Color::rgb(0.14, 0.38, 0.12); // design-lint: Tropical palm frond shaded pinnae.
    let frond_mid = Color::rgb(0.22, 0.48, 0.15); // design-lint: Tropical palm frond mid green.
    let frond_sun = Color::rgb(0.34, 0.58, 0.18); // design-lint: Sunlit arching tropical palm tip.
    let coconut = Color::rgb(0.33, 0.21, 0.11); // design-lint: Ripe coastal palm coconuts.
    let lean_dir = Vec3::new(lean_yaw.sin(), 0.0, lean_yaw.cos());

    // Flared root collar rooted cleanly into the golden cove sand.
    push_part(
        scene,
        Shape::Cylinder,
        base + Vec3::Y * 0.06,
        Quat::IDENTITY,
        Vec3::new(0.56, 0.30, 0.56),
        bark_ring,
        matte(0.92),
    );

    let segments = 10usize;
    let mut crown = base;
    for i in 0..segments {
        let t0 = i as f32 / segments as f32;
        let t1 = (i + 1) as f32 / segments as f32;
        let p0 = base + Vec3::Y * (t0 * height) + lean_dir * (t0 * t0 * 1.65);
        let p1 = base + Vec3::Y * (t1 * height) + lean_dir * (t1 * t1 * 1.65);
        let mid = (p0 + p1) * 0.5;
        let dir = (p1 - p0).normalize_or(Vec3::Y);
        let seg_len = p0.distance(p1) + 0.06;
        let rad = lerp(0.21, 0.095, t0);
        let rot = Quat::from_rotation_arc(Vec3::Y, dir);
        push_part(
            scene,
            Shape::Cylinder,
            mid,
            rot,
            Vec3::new(rad * 2.0, seg_len, rad * 2.0),
            if i % 2 == 0 { bark } else { bark_ring },
            matte(0.88),
        );
        crown = p1;
    }

    // Fibrous crownshaft & nestled coconut cluster beneath the frond whorl.
    push_part(
        scene,
        Shape::Cylinder,
        crown + Vec3::Y * 0.05,
        Quat::IDENTITY,
        Vec3::new(0.24, 0.30, 0.24),
        bark_ring,
        matte(0.86),
    );
    for k in 0..4 {
        let ca = k as f32 * (TAU / 4.0) + 0.35;
        push_part(
            scene,
            Shape::Sphere,
            crown + Vec3::new(ca.cos() * 0.16, -0.14, ca.sin() * 0.16),
            Quat::IDENTITY,
            Vec3::new(0.18, 0.21, 0.18),
            coconut,
            matte(0.80),
        );
    }

    // 13 feathery multi-tier arching coconut palm fronds with curved rachis ribs
    // and paired drooping lance-shaped pinnae (casting authentic feathered palm shadows!).
    let frond_count = 13usize;
    for i in 0..frond_count {
        let tier_upper = i % 2 == 0;
        let a = (i as f32 / frond_count as f32) * TAU + if tier_upper { 0.14 } else { 0.32 };
        let yaw = Quat::from_rotation_y(a);
        let frond_len = if tier_upper { 2.05 } else { 2.35 };
        let rise_amp = if tier_upper { 0.56 } else { 0.26 };
        let droop_amp = if tier_upper { 0.62 } else { 1.02 };

        let arch_pt = |s: f32| -> Vec3 {
            let z = s * frond_len;
            let y = rise_amp * (s * PI * 0.72).sin() - droop_amp * s * s;
            crown + yaw * Vec3::new(0.0, y + 0.08, z)
        };

        // 3 slender curving rachis spine segments.
        for seg in 0..3 {
            let s0 = seg as f32 / 3.0;
            let s1 = (seg + 1) as f32 / 3.0;
            let p0 = arch_pt(s0);
            let p1 = arch_pt(s1);
            let dir = (p1 - p0).normalize_or(Vec3::Z);
            let len = p0.distance(p1) + 0.04;
            let thick = lerp(0.048, 0.020, s0);
            push_part(
                scene,
                Shape::Cylinder,
                (p0 + p1) * 0.5,
                Quat::from_rotation_arc(Vec3::Y, dir),
                Vec3::new(thick, len, thick),
                rachis_col,
                matte(0.76),
            );
        }

        // 7 pairs of feathery angled pinnae along the curving frond spine.
        let pairs = 7usize;
        for p in 0..pairs {
            let s = 0.18 + (p as f32 / (pairs - 1) as f32) * 0.78;
            let anchor = arch_pt(s);
            let tangent = (arch_pt((s + 0.04).min(1.0)) - arch_pt((s - 0.04).max(0.0)))
                .normalize_or(yaw * Vec3::Z);
            let side_axis = tangent.cross(Vec3::Y).normalize_or(yaw * Vec3::X);
            // Taper leaflet length smoothly from mid-frond to narrow feathered tip.
            let profile = (s * PI).sin().max(0.32);
            let leaf_len = (0.48 + 0.24 * profile) * if tier_upper { 0.92 } else { 1.05 };
            let leaf_w = 0.075 + 0.032 * profile;
            let leaf_col = if p >= 5 {
                frond_sun
            } else if tier_upper {
                frond_mid
            } else {
                frond_dark
            };

            for side in [-1.0_f32, 1.0_f32] {
                let sweep = (side_axis * (side * 0.86) + tangent * 0.42
                    - Vec3::Y * (0.28 + s * 0.34))
                    .normalize_or(Vec3::X);
                let leaf_center = anchor + sweep * (leaf_len * 0.48);
                let leaf_rot = Quat::from_rotation_arc(Vec3::X, sweep)
                    * Quat::from_euler(EulerRot::YXZ, 0.0, 0.12 * side, -0.22 * side);
                push_part(
                    scene,
                    Shape::Cube,
                    leaf_center,
                    leaf_rot,
                    Vec3::new(leaf_len, 0.018, leaf_w),
                    leaf_col,
                    matte(0.64),
                );
            }
        }
    }

    (crown, 1.85, [0.22, 0.44, 0.16])
}

/// Adds weathered coastal dock railings, cargo crates, coopered barrels, burlap sacks,
/// and the iconic triangular burgundy-red cloth market awning on the seaward cargo pier!
fn add_dock_dressing(scene: &mut Scene3d) {
    let rail_wood = Color::rgb(0.42, 0.32, 0.22); // design-lint: Salt-bleached dock timber handrail.
    let awning_red = Color::rgb(0.56, 0.13, 0.14); // design-lint: Sunlit crimson-burgundy pier awning.
    let burlap = Color::rgb(0.62, 0.52, 0.35); // design-lint: Woven burlap cargo sacks.

    // Timber guard railing along the south side of the main cove boardwalk.
    let rail_pts = [
        Vec3::new(6.0, DOCK_DECK_Y, 22.1),
        Vec3::new(9.5, DOCK_DECK_Y, 21.1),
        Vec3::new(13.0, DOCK_DECK_Y, 20.1),
        Vec3::new(16.6, DOCK_DECK_Y, 19.1),
        Vec3::new(20.2, DOCK_DECK_Y, 18.1),
    ];
    for p in rail_pts {
        push_part(
            scene,
            Shape::Cube,
            p + Vec3::Y * 0.44,
            Quat::IDENTITY,
            Vec3::new(0.14, 0.94, 0.14),
            rail_wood,
            matte(0.84),
        );
    }
    for win in rail_pts.windows(2) {
        let a = win[0];
        let b = win[1];
        let mid = (a + b) * 0.5;
        let d = b - a;
        let len = d.length();
        let yaw = d.x.atan2(d.z);
        for ry in [0.42_f32, 0.80] {
            push_part(
                scene,
                Shape::Cube,
                mid + Vec3::Y * ry,
                Quat::from_rotation_y(yaw),
                Vec3::new(0.08, 0.09, len + 0.12),
                rail_wood,
                matte(0.84),
            );
        }
    }

    // Seaward cargo pier awning + barrels/crates around (+9.2, +11.6) (matches bottom-right panel!).
    let pier_end = Vec3::new(9.2, DOCK_DECK_Y + 0.02, 11.7);
    let pier_yaw = -0.30_f32;
    let prot = Quat::from_rotation_y(pier_yaw);

    // 3 weathered awning poles supporting a sloped burgundy-red cloth sail canopy!
    let pole_a = pier_end + prot * Vec3::new(-1.15, 0.0, -0.85);
    let pole_b = pier_end + prot * Vec3::new(1.15, 0.0, -0.85);
    let pole_c = pier_end + prot * Vec3::new(-0.95, 0.0, 0.85);
    push_part(
        scene,
        Shape::Cylinder,
        pole_a + Vec3::Y * 1.18,
        Quat::from_rotation_z(0.08),
        Vec3::new(0.11, 2.38, 0.11),
        rail_wood,
        matte(0.84),
    );
    push_part(
        scene,
        Shape::Cylinder,
        pole_b + Vec3::Y * 1.24,
        Quat::from_rotation_z(-0.07),
        Vec3::new(0.11, 2.50, 0.11),
        rail_wood,
        matte(0.84),
    );
    push_part(
        scene,
        Shape::Cylinder,
        pole_c + Vec3::Y * 0.82,
        Quat::from_rotation_x(0.06),
        Vec3::new(0.10, 1.66, 0.10),
        rail_wood,
        matte(0.84),
    );
    // Draped angled crimson-burgundy cloth awning + ridge crossbar.
    push_part(
        scene,
        Shape::Cube,
        pier_end + prot * Vec3::new(0.0, 2.28, -0.82),
        prot,
        Vec3::new(2.55, 0.08, 0.08),
        rail_wood,
        matte(0.84),
    );
    push_part(
        scene,
        Shape::Cube,
        pier_end + prot * Vec3::new(-0.15, 1.98, -0.15),
        prot * Quat::from_euler(glam::EulerRot::YXZ, 0.12, 0.34, -0.16),
        Vec3::new(2.45, 0.055, 1.75),
        awning_red,
        matte(0.82),
    );

    // Clustered barrels, crates, and sacks on the seaward pier & dock junction.
    add_wooden_barrel(
        scene,
        pier_end + prot * Vec3::new(-0.78, 0.0, 0.45),
        0.31,
        0.78,
    );
    add_wooden_barrel(
        scene,
        pier_end + prot * Vec3::new(-0.22, 0.0, 0.65),
        0.29,
        0.72,
    );
    add_wooden_barrel(
        scene,
        pier_end + prot * Vec3::new(-0.52, 0.0, -0.12),
        0.30,
        0.74,
    );
    add_wooden_crate(
        scene,
        pier_end + prot * Vec3::new(0.68, 0.0, 0.20),
        Vec3::new(0.76, 0.66, 0.70),
        pier_yaw + 0.18,
    );
    add_wooden_crate(
        scene,
        pier_end + prot * Vec3::new(0.72, 0.66, 0.22),
        Vec3::new(0.52, 0.46, 0.50),
        pier_yaw - 0.22,
    );
    // Burlap sacks piled near the pier edge.
    push_part(
        scene,
        Shape::Sphere,
        pier_end + prot * Vec3::new(0.35, 0.24, 0.92),
        Quat::IDENTITY,
        Vec3::new(0.54, 0.46, 0.44),
        burlap,
        matte(0.90),
    );
    // Mid-dock crates and barrels right along the boardwalk (matching bottom-right reference!).
    add_wooden_crate(
        scene,
        Vec3::new(10.6, DOCK_DECK_Y + 0.02, 16.5),
        Vec3::new(0.74, 0.68, 0.68),
        0.24,
    );
    add_wooden_barrel(scene, Vec3::new(15.4, DOCK_DECK_Y + 0.02, 19.0), 0.30, 0.76);
    add_wooden_crate(
        scene,
        Vec3::new(20.6, DOCK_DECK_Y + 0.02, 16.8),
        Vec3::new(0.72, 0.60, 0.64),
        -0.30,
    );
    add_wooden_barrel(scene, Vec3::new(21.4, DOCK_DECK_Y + 0.02, 17.3), 0.28, 0.70);
}

/// Adds rustic village square props (firewood logs, cooking cauldron over embers,
/// clay amphorae, timber worktable, and supply crates) around the thatched cottages.
fn add_village_dressing(scene: &mut Scene3d, terrain: &Terrain) {
    let log_col = Color::rgb(0.46, 0.33, 0.20); // design-lint: Split firewood timber logs.
    let iron = Color::rgb(0.16, 0.17, 0.19); // design-lint: Cast-iron village cooking cauldron.
    let clay = Color::rgb(0.62, 0.36, 0.22); // design-lint: Terracotta coastal amphora jar.

    // Stacked firewood & work bench between the cottages (-12.5, +3.3).
    let bench_y = terrain.height_at(-12.5, 3.3);
    add_wooden_crate(
        scene,
        Vec3::new(-12.5, bench_y, 3.3),
        Vec3::new(1.35, 0.56, 0.64),
        0.15,
    );
    for k in 0..4 {
        push_part(
            scene,
            Shape::Cylinder,
            Vec3::new(-11.4 + k as f32 * 0.24, bench_y + 0.14, 3.45),
            Quat::from_rotation_x(FRAC_PI_2),
            Vec3::new(0.22, 1.05, 0.22),
            log_col,
            matte(0.86),
        );
    }

    // Iron tripod cooking cauldron + warm glowing fire ring in the lower square (-13.6, +7.6).
    let pot_pos = Vec3::new(-13.6, terrain.height_at(-13.6, 7.6), 7.6);
    push_part(
        scene,
        Shape::Sphere,
        pot_pos + Vec3::Y * 0.12,
        Quat::IDENTITY,
        Vec3::new(0.55, 0.18, 0.55),
        Color::rgb(1.0, 0.48, 0.10), // design-lint: Campfire cooking embers.
        emissive_look(0.90, 0.30),
    );
    push_part(
        scene,
        Shape::Sphere,
        pot_pos + Vec3::Y * 0.46,
        Quat::IDENTITY,
        Vec3::new(0.56, 0.48, 0.56),
        iron,
        metallic_look(0.65, 0.48),
    );
    for k in 0..3 {
        let a = k as f32 * (TAU / 3.0) + 0.3;
        push_part(
            scene,
            Shape::Cylinder,
            pot_pos + Vec3::new(a.cos() * 0.28, 0.58, a.sin() * 0.28),
            Quat::from_rotation_y(-a) * Quat::from_rotation_z(0.26),
            Vec3::new(0.06, 1.32, 0.06),
            log_col,
            matte(0.84),
        );
    }

    // Terracotta clay jars & crates beside the market stall.
    let jar_y = terrain.height_at(-12.5, 8.2);
    push_part(
        scene,
        Shape::Sphere,
        Vec3::new(-12.6, jar_y + 0.28, 8.2),
        Quat::IDENTITY,
        Vec3::new(0.36, 0.52, 0.36),
        clay,
        matte(0.66),
    );
    push_part(
        scene,
        Shape::Sphere,
        Vec3::new(-12.1, jar_y + 0.22, 8.5),
        Quat::IDENTITY,
        Vec3::new(0.28, 0.40, 0.28),
        clay,
        matte(0.66),
    );
    add_wooden_barrel(
        scene,
        Vec3::new(-10.1, terrain.height_at(-10.1, 7.8), 7.8),
        0.28,
        0.72,
    );
    add_wooden_crate(
        scene,
        Vec3::new(-9.6, terrain.height_at(-9.6, 8.3), 8.3),
        Vec3::new(0.62, 0.56, 0.58),
        -0.42,
    );
}

// =============================================================================
// Declarative Micro-Clutter & Architectural Seam Dressing (`scatter_clutter`)
// =============================================================================

/// Declarative `rndr-script`-style micro-clutter specification parsed via
/// [`ClutterScatterSpec::from_script`] and mounted across all 6 coastal zones.
const COASTAL_CLUTTER_SCRIPT: &str = r#"
scatter_clutter {
    seed 404077;

    // Shot 1: Stone staircase flanking kerbs, fence base, and upper/lower landings
    seam (-7.3, -3.5) -> (-3.1, -11.3) offset 1.92 density 1.15 [seam_weeds, masonry_rubble, scattered_pebbles];
    seam (-7.3, -3.5) -> (-3.1, -11.3) offset -1.92 density 1.15 [seam_weeds, masonry_rubble, scattered_pebbles];
    seam (-11.4, -1.8) -> (-9.6, -9.8) offset 0.35 density 1.10 [seam_weeds, fallen_twigs, scattered_pebbles];
    disc (-8.4, -2.5) radius 2.2 density 0.65 [scattered_pebbles, fallen_twigs, masonry_rubble];
    disc (-2.0, -12.0) radius 2.1 density 0.65 [scattered_pebbles, masonry_rubble, fallen_twigs];

    // Shot 2: Ruins Plaza archway, broken colonnade, eastern palisade gate & verges
    seam (-1.6, -22.2) -> (3.6, -22.2) offset 0.45 density 1.25 [seam_weeds, masonry_rubble, scattered_pebbles];
    seam (-7.0, -17.2) -> (-2.6, -19.8) offset 0.55 density 1.20 [masonry_rubble, seam_weeds, scattered_pebbles];
    seam (8.5, -20.2) -> (8.1, -11.4) offset 0.55 density 1.05 [seam_weeds, masonry_rubble, fallen_twigs];
    disc (6.4, -12.4) radius 2.0 density 0.60 [scattered_pebbles, fallen_twigs, masonry_rubble];
    disc (-1.8, -13.6) radius 2.0 density 0.55 [scattered_pebbles, fallen_twigs];

    // Shot 3: NW Headland Overlook ruined parapet seam & rocky rim
    seam (-17.2, -20.6) -> (-12.4, -20.3) offset 0.55 density 1.20 [masonry_rubble, seam_weeds, scattered_pebbles];
    disc (-18.4, -14.8) radius 2.2 density 0.60 [scattered_pebbles, fallen_twigs, seam_weeds];

    // Shot 4: Thatched Village cottage wall seams, market stall, fences & workyard props
    seam (-18.8, 3.65) -> (-13.6, 3.65) offset 0.28 density 1.35 [seam_weeds, scattered_pebbles];
    seam (-13.4, -0.6) -> (-13.4, 3.4) offset -0.28 density 1.25 [seam_weeds, scattered_pebbles, fallen_twigs];
    seam (-10.8, 3.85) -> (-6.1, 4.55) offset 0.35 density 1.25 [seam_weeds, scattered_pebbles, fallen_twigs];
    seam (-21.8, 7.2) -> (-17.8, 8.8) offset -0.35 density 1.25 [seam_weeds, scattered_pebbles];
    seam (-13.0, 7.6) -> (-9.8, 9.2) offset 0.45 density 1.10 [wicker_basket, seam_weeds, scattered_pebbles];
    seam (-19.5, 4.2) -> (-14.6, 9.6) offset 0.32 density 1.05 [seam_weeds, fallen_twigs];
    seam (-8.2, 5.8) -> (-8.8, 11.4) offset 0.32 density 1.05 [seam_weeds, fallen_twigs];
    disc (-11.9, 3.8) radius 1.8 density 0.55 [wicker_basket, hay_bale, hooped_barrel, supply_crate];
    disc (-15.3, 7.3) radius 1.9 density 0.55 [iron_cauldron, wicker_basket, fallen_twigs, scattered_pebbles];
    disc (-10.3, 6.2) radius 1.8 density 0.55 [hay_bale, hooped_barrel, wicker_basket, fallen_twigs];
    disc (-16.8, 5.6) radius 2.2 density 0.60 [scattered_pebbles, fallen_twigs, seam_weeds];

    // Shot 5: NE Headland Cliff Overlook watchpost wall seam & cliff ledges
    seam (10.4, -11.4) -> (14.0, -12.1) offset 0.48 density 1.25 [seam_weeds, masonry_rubble, scattered_pebbles, fallen_twigs];
    disc (14.8, -5.0) radius 2.2 density 0.65 [masonry_rubble, scattered_pebbles, seam_weeds, fallen_twigs];
    disc (17.2, -8.8) radius 2.0 density 0.60 [scattered_pebbles, masonry_rubble, seam_weeds];
    disc (12.6, -8.5) radius 2.1 density 0.55 [scattered_pebbles, fallen_twigs, masonry_rubble];

    // Shot 6: Weathered coastal timber dock cargo & mooring ropes (keeping hero stance lane clear!)
    dock (5.2, 0.90, 21.3) -> (9.8, 0.90, 20.0) half_width 1.15 count 5 [coiled_rope, hooped_barrel, supply_crate, wicker_basket];
    dock (16.0, 0.90, 18.2) -> (21.6, 0.90, 16.7) half_width 1.15 count 6 [coiled_rope, hooped_barrel, supply_crate, wicker_basket];
    dock (10.5, 0.92, 16.0) -> (9.5, 0.92, 12.6) half_width 1.15 count 4 [coiled_rope, hooped_barrel, supply_crate, wicker_basket];
    dock (18.0, 0.88, 18.6) -> (20.8, 0.88, 23.4) half_width 0.95 count 4 [coiled_rope, wicker_basket, hooped_barrel];

    // Shot 6: Cove beach shore camp & shallow turquoise seabed pebbles/seaweed
    disc (22.8, 11.8) radius 2.2 density 0.50 [wicker_basket, hooped_barrel, supply_crate, coiled_rope];
    disc (17.2, 11.4) radius 2.0 density 0.55 [scattered_pebbles, fallen_twigs];
    seabed (14.5, 15.2) radius 4.6 depth 0.18..1.25 count 24 [submerged_pebbles];
    seabed (13.6, 15.8) radius 4.8 depth 0.62..1.65 count 18 [submerged_seaweed];
    seabed (10.8, 17.0) radius 4.4 depth 0.65..1.85 count 18 [submerged_pebbles, submerged_seaweed];
    seabed (17.0, 15.6) radius 3.4 depth 0.18..1.10 count 14 [submerged_pebbles];
}
"#;

// =============================================================================
// Posed, Geared Medieval CRPG Party Rig Manager (`rndr_pipeline::party_gear`)
// =============================================================================

const PARTY_HERO_DEFS: [(&str, HeroArchetype); 4] = [
    ("Aldric", HeroArchetype::Knight),
    ("Lyra", HeroArchetype::Ranger),
    ("Seraphina", HeroArchetype::Mage),
    ("Doran", HeroArchetype::Rogue),
];

/// Manages the 4 dynamic [`MountedCharacterRig`]s appended at `cubes_start` in `scene.cubes`,
/// smoothly swapping articulated [`CharacterStance`] poses between shots and reusing
/// [`reposition_geared_character`] whenever consecutive shots share a stance.
struct PartyGearState {
    cubes_start: usize,
    active_stance: Option<CharacterStance>,
    rigs: Vec<MountedCharacterRig>,
}

impl PartyGearState {
    fn new(cubes_start: usize) -> Self {
        Self {
            cubes_start,
            active_stance: None,
            rigs: Vec::with_capacity(4),
        }
    }

    fn place_party(
        &mut self,
        presentation: &mut TacticalPresentation,
        scene: &mut Scene3d,
        stance: CharacterStance,
        poses: [(Vec3, f32); 4],
        move_order: Option<Vec3>,
    ) {
        if self.active_stance != Some(stance) || self.rigs.len() != 4 {
            scene.cubes.truncate(self.cubes_start);
            self.rigs.clear();
            for (i, (pos, yaw)) in poses.into_iter().enumerate() {
                let (name, archetype) = PARTY_HERO_DEFS[i];
                let spec = GearedCharacterSpec::new(name, archetype, stance, pos, yaw);
                let rig = mount_geared_character(&spec, scene);
                self.rigs.push(rig);
            }
            self.active_stance = Some(stance);
        } else {
            for (i, (pos, yaw)) in poses.into_iter().enumerate() {
                reposition_geared_character(&self.rigs[i], scene, pos, yaw);
            }
        }

        for (i, (pos, facing)) in poses.into_iter().enumerate() {
            presentation.party.members[i].position = pos;
            presentation.party.members[i].facing = facing;
            presentation.party.members[i].waypoints.clear();
        }
        presentation.party.active_move_order = move_order;
    }

    fn total_parts(&self) -> usize {
        self.rigs.iter().map(MountedCharacterRig::part_count).sum()
    }
}

// =============================================================================
// Headless Vulkan Rendering & 2×3 Contact Sheet Compositor
// =============================================================================

fn render_single_frame(
    exporter: &mut Exporter,
    app: &mut App,
    width: u32,
    height: u32,
) -> Result<RgbaImage, Box<dyn Error>> {
    app.update();
    let frame = rndr_paint::frame(app);
    Ok(exporter.render_frame(Some(app.world()), &frame, width, height, 1.0)?)
}

fn render_converged_shot(
    exporter: &mut Exporter,
    app: &mut App,
    clock: &Arc<ManualClock>,
    shared: &SharedScene,
    width: u32,
    height: u32,
) -> Result<RgbaImage, Box<dyn Error>> {
    let taa_enabled = shared.lock().unwrap().taa.is_some();
    let frame_count = if taa_enabled { 2 } else { 1 };
    let mut last_img = None;

    for frame_idx in 0..frame_count {
        {
            let mut scene = shared.lock().unwrap();
            scene.camera_cut = frame_idx == 0;
        }
        clock.advance(Duration::from_millis(16));
        last_img = Some(render_single_frame(exporter, app, width, height)?);
    }

    Ok(last_img.expect("at least one rendered frame"))
}

fn save_rgba_png(image: &RgbaImage, out: &Path) -> Result<usize, Box<dyn Error>> {
    let png = encode_png(image)?;
    let len = png.len();
    std::fs::write(out, png)?;
    Ok(len)
}

/// Downsamples an RGBA image by 2×2 box filtering (or exact copy if tiny) into `dst_w × dst_h`.
fn downsample_box(src: &RgbaImage, dst_w: u32, dst_h: u32) -> RgbaImage {
    let mut rgba = vec![0u8; (dst_w * dst_h * 4) as usize];
    let (dst_px, _) = rgba.as_chunks_mut::<4>();
    let (src_px, _) = src.rgba.as_chunks::<4>();
    let sw = src.width as usize;
    let sh = src.height as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;

    for dy in 0..dh {
        let y0 = (dy * sh) / dh;
        let y1 = (((dy + 1) * sh) / dh).max(y0 + 1).min(sh);
        for dx in 0..dw {
            let x0 = (dx * sw) / dw;
            let x1 = (((dx + 1) * sw) / dw).max(x0 + 1).min(sw);
            let mut sum = [0u32; 4];
            let mut count = 0u32;
            for sy in y0..y1 {
                let row = sy * sw;
                for sx in x0..x1 {
                    let p = src_px[row + sx];
                    sum[0] += u32::from(p[0]);
                    sum[1] += u32::from(p[1]);
                    sum[2] += u32::from(p[2]);
                    sum[3] += u32::from(p[3]);
                    count += 1;
                }
            }
            let c = count.max(1);
            dst_px[dy * dw + dx] = [
                (sum[0] / c) as u8,
                (sum[1] / c) as u8,
                (sum[2] / c) as u8,
                (sum[3] / c) as u8,
            ];
        }
    }

    RgbaImage {
        width: dst_w,
        height: dst_h,
        rgba,
    }
}

/// Composites the 6 rendered keyframes into a crisp 2-column × 3-row contact sheet
/// with thin dark slate dividers matching the 2×3 portrait reference layout.
fn build_six_panel_contact_sheet(panels: [&RgbaImage; 6]) -> RgbaImage {
    let pw = (panels[0].width / 2).max(64);
    let ph = (panels[0].height / 2).max(64);
    let gap = 4u32;
    let sheet_w = pw * 2 + gap * 3;
    let sheet_h = ph * 3 + gap * 4;

    let mut rgba = vec![0u8; (sheet_w * sheet_h * 4) as usize];
    let (sheet_px, _) = rgba.as_chunks_mut::<4>();
    // Clean dark charcoal divider background (#13171e).
    for px in sheet_px.iter_mut() {
        *px = [19, 23, 30, 255];
    }

    for (idx, panel) in panels.iter().enumerate() {
        let col = (idx % 2) as u32;
        let row = (idx / 2) as u32;
        let thumb = downsample_box(panel, pw, ph);
        let (thumb_px, _) = thumb.rgba.as_chunks::<4>();
        let ox = gap + col * (pw + gap);
        let oy = gap + row * (ph + gap);
        for y in 0..ph {
            let dst_row = ((oy + y) * sheet_w + ox) as usize;
            let src_row = (y * pw) as usize;
            sheet_px[dst_row..dst_row + pw as usize]
                .copy_from_slice(&thumb_px[src_row..src_row + pw as usize]);
        }
    }

    RgbaImage {
        width: sheet_w,
        height: sheet_h,
        rgba,
    }
}

// =============================================================================
// World Construction & 6-Shot Showcase Driver
// =============================================================================

fn main() -> Result<(), Box<dyn Error>> {
    let opts = parse_args()?;
    std::fs::create_dir_all(&opts.out_dir)?;
    let t_total = Instant::now();

    println!(
        "Building CRPG Coastal Showcase (Wave 1 + Wave 2 + Wave 3 live) at {}×{} -> {}",
        opts.width,
        opts.height,
        opts.out_dir.display()
    );

    // 1. Wave 1: Sculpt 96×96 coastal terrain with TerrainMaterialStack::crpg_coastal_village(256)
    //    and configure WaterSurface::tropical_cove(0.0).
    let t_world = Instant::now();
    let mut terrain = build_coastal_terrain();
    let mut veg = build_coastal_vegetation();

    // 2. Wave 3: Construct Environment Construction Kit spline & modular GLB assets!
    // 2a. Winding cobblestone roads (Village -> Stairs, Stairs -> Ruins Plaza, Village -> Cove).
    let road_village_to_stairs = build_spline_road(
        &SplineRoadSpec {
            width: 2.9,
            curb_width: 0.24,
            curb_height: 0.09,
            dirt_border_width: 1.35,
            texture_size: 128,
            seed: 4101,
            ..SplineRoadSpec::new(
                "road_village_to_stairs",
                WorldSpline::new(
                    vec![
                        Vec3::new(-16.5, 0.0, 6.2),
                        Vec3::new(-12.6, 0.0, 4.6),
                        Vec3::new(-9.6, 0.0, 0.8),
                        Vec3::new(-7.4, 0.0, -3.5),
                    ],
                    false,
                ),
            )
        },
        Some(&terrain),
    );
    road_village_to_stairs.apply_to_terrain_and_vegetation(&mut terrain, &mut veg);

    let road_upper_plaza = build_spline_road(
        &SplineRoadSpec {
            width: 3.1,
            curb_width: 0.24,
            curb_height: 0.08,
            dirt_border_width: 1.25,
            texture_size: 128,
            seed: 4102,
            ..SplineRoadSpec::new(
                "road_upper_plaza",
                WorldSpline::new(
                    vec![
                        Vec3::new(-3.0, 0.0, -11.3),
                        Vec3::new(-1.5, 0.0, -13.2),
                        Vec3::new(0.2, 0.0, -15.0),
                    ],
                    false,
                ),
            )
        },
        Some(&terrain),
    );
    road_upper_plaza.apply_to_terrain_and_vegetation(&mut terrain, &mut veg);

    let road_to_cove = build_spline_road(
        &SplineRoadSpec {
            width: 2.3,
            curb_width: 0.20,
            curb_height: 0.07,
            dirt_border_width: 1.20,
            texture_size: 128,
            seed: 4103,
            ..SplineRoadSpec::new(
                "road_village_to_cove",
                WorldSpline::new(
                    vec![
                        Vec3::new(-10.2, 0.0, 5.4),
                        Vec3::new(-5.4, 0.0, 8.2),
                        Vec3::new(-0.8, 0.0, 11.4),
                    ],
                    false,
                ),
            )
        },
        Some(&terrain),
    );
    road_to_cove.apply_to_terrain_and_vegetation(&mut terrain, &mut veg);

    // 2b. Steep Stepped Stone Cliff Staircase climbing village -> ruins terrace (Shot 1 hero!).
    let cliff_stairs = build_spline_stairs(
        &SplineStairsSpec {
            width: 2.55,
            step_rise: 0.23,
            step_run: 0.44,
            cheek_wall_width: 0.34,
            cheek_wall_height: 0.42,
            embed_depth: 0.85,
            texture_size: 128,
            seed: 4201,
            ..SplineStairsSpec::new(
                "cliff_stone_stairs",
                WorldSpline::new(
                    vec![
                        Vec3::new(-7.3, 0.0, -3.5),
                        Vec3::new(-5.2, 0.0, -7.4),
                        Vec3::new(-3.1, 0.0, -11.3),
                    ],
                    false,
                ),
            )
        },
        Some(&terrain),
    );

    // 2c. Rustic Wooden Pasture Fences & Ruins Palisade Gate.
    let fence_stairs_left = build_spline_fence(
        &SplineFenceSpec {
            post_spacing: 1.85,
            post_height: 1.18,
            texture_size: 128,
            seed: 4301,
            ..SplineFenceSpec::new(
                "fence_stairs_left",
                WorldSpline::new(
                    vec![
                        Vec3::new(-11.4, 0.0, -1.8),
                        Vec3::new(-10.6, 0.0, -5.8),
                        Vec3::new(-9.6, 0.0, -9.8),
                    ],
                    false,
                ),
            )
        },
        Some(&terrain),
    );

    let fence_plaza_gate = build_spline_fence(
        &SplineFenceSpec {
            post_spacing: 1.65,
            post_height: 1.45,
            rail_height_lower: 0.48,
            rail_height_upper: 1.08,
            gate_ranges: vec![[0.38, 0.62]],
            texture_size: 128,
            seed: 4302,
            ..SplineFenceSpec::new(
                "fence_plaza_gate",
                WorldSpline::new(
                    vec![
                        Vec3::new(8.5, 0.0, -20.2),
                        Vec3::new(8.8, 0.0, -15.8),
                        Vec3::new(8.1, 0.0, -11.4),
                    ],
                    false,
                ),
            )
        },
        Some(&terrain),
    );

    let fence_village_yard = build_spline_fence(
        &SplineFenceSpec {
            post_spacing: 1.85,
            post_height: 1.06,
            gate_ranges: vec![[0.44, 0.58]],
            texture_size: 128,
            seed: 4303,
            ..SplineFenceSpec::new(
                "fence_village_yard",
                WorldSpline::new(
                    vec![
                        Vec3::new(-19.5, 0.0, 4.2),
                        Vec3::new(-16.2, 0.0, 6.2),
                        Vec3::new(-14.6, 0.0, 9.6),
                    ],
                    false,
                ),
            )
        },
        Some(&terrain),
    );

    let fence_village_east = build_spline_fence(
        &SplineFenceSpec {
            post_spacing: 1.9,
            post_height: 1.05,
            texture_size: 128,
            seed: 4304,
            ..SplineFenceSpec::new(
                "fence_village_east",
                WorldSpline::new(
                    vec![
                        Vec3::new(-8.2, 0.0, 5.8),
                        Vec3::new(-7.4, 0.0, 8.8),
                        Vec3::new(-8.8, 0.0, 11.4),
                    ],
                    false,
                ),
            )
        },
        Some(&terrain),
    );

    // 2d. Branching Weathered Coastal Timber Dock over the Tropical Cove (Shot 6 hero!).
    let dock_main = build_spline_dock(
        &SplineDockSpec {
            deck_width: 2.85,
            deck_elevation: DOCK_DECK_Y - WATER_LEVEL,
            piling_spacing: 2.4,
            piling_diameter: 0.28,
            texture_size: 128,
            seed: 4401,
            ..SplineDockSpec::new(
                "cove_dock_main",
                WorldSpline::new(
                    vec![
                        Vec3::new(4.8, 0.0, 21.4),
                        Vec3::new(13.2, 0.0, 19.0),
                        Vec3::new(22.4, 0.0, 16.5),
                    ],
                    false,
                ),
                WATER_LEVEL,
            )
        },
        Some(&terrain),
    );

    let dock_cargo_pier = build_spline_dock(
        &SplineDockSpec {
            deck_width: 3.05,
            deck_elevation: DOCK_DECK_Y - WATER_LEVEL + 0.02,
            piling_spacing: 2.3,
            piling_diameter: 0.28,
            texture_size: 128,
            seed: 4402,
            ..SplineDockSpec::new(
                "cove_dock_cargo_pier",
                WorldSpline::new(
                    vec![
                        Vec3::new(11.6, 0.0, 19.3),
                        Vec3::new(10.3, 0.0, 15.2),
                        Vec3::new(9.2, 0.0, 11.4),
                    ],
                    false,
                ),
                WATER_LEVEL,
            )
        },
        Some(&terrain),
    );

    let dock_spur = build_spline_dock(
        &SplineDockSpec {
            deck_width: 2.35,
            deck_elevation: DOCK_DECK_Y - WATER_LEVEL - 0.02,
            piling_spacing: 2.2,
            piling_diameter: 0.26,
            texture_size: 128,
            seed: 4403,
            ..SplineDockSpec::new(
                "cove_dock_spur",
                WorldSpline::new(
                    vec![
                        Vec3::new(17.5, 0.0, 17.8),
                        Vec3::new(19.6, 0.0, 21.4),
                        Vec3::new(21.4, 0.0, 24.4),
                    ],
                    false,
                ),
                WATER_LEVEL,
            )
        },
        Some(&terrain),
    );

    // 2e. Modular Voronoi-Fractured Stratified Rock Formation Library (sharp angular strata!).
    let rock_tall = build_rock_formation(&RockFormationSpec {
        extent: Vec3::new(2.35, 2.15, 2.05),
        boulder_count: 7,
        strata_layers: 4,
        voxel_size: 0.19,
        smooth_blend: 0.25,
        moss_amount: 0.78,
        texture_size: 256,
        ..RockFormationSpec::new("rock_mossy_tall", 4501)
    });
    let rock_broad = build_rock_formation(&RockFormationSpec {
        extent: Vec3::new(2.65, 1.45, 2.10),
        boulder_count: 6,
        strata_layers: 3,
        voxel_size: 0.19,
        smooth_blend: 0.24,
        moss_amount: 0.74,
        texture_size: 256,
        ..RockFormationSpec::new("rock_mossy_broad", 4502)
    });
    let rock_cove = build_rock_formation(&RockFormationSpec {
        extent: Vec3::new(1.85, 1.25, 1.65),
        boulder_count: 5,
        strata_layers: 3,
        voxel_size: 0.18,
        smooth_blend: 0.24,
        moss_amount: 0.42,
        texture_size: 256,
        ..RockFormationSpec::new("rock_cove_boulder", 4503)
    });
    let rock_cliff = build_rock_formation(&RockFormationSpec {
        extent: Vec3::new(2.80, 2.50, 2.25),
        boulder_count: 8,
        strata_layers: 4,
        voxel_size: 0.21,
        smooth_blend: 0.28,
        moss_amount: 0.66,
        texture_size: 256,
        ..RockFormationSpec::new("rock_cliff_buttress", 4504)
    });

    // 2f. HalfEdge Thatched Cottages (Hero Cutaway Cottage + Two Intact Neighbor Cottages!).
    let hero_cottage_pos = Vec3::new(-16.2, terrain.height_at(-16.2, 1.4), 1.4);
    let hero_cottage = build_thatch_cottage(&ThatchCottageSpec {
        origin: hero_cottage_pos,
        width: 5.4,
        depth: 4.2,
        wall_height: 2.55,
        plinth_height: 0.56,
        roof_pitch_height: 2.25,
        roof_overhang: 0.56,
        thatch_thickness: 0.36,
        texture_size: 256,
        ..ThatchCottageSpec::new("cottage_hero", 4601)
    });

    let cottage_east_pos = Vec3::new(-8.4, terrain.height_at(-8.4, 2.2), 2.2);
    let cottage_east = build_thatch_cottage(&ThatchCottageSpec {
        origin: cottage_east_pos,
        width: 4.8,
        depth: 3.9,
        wall_height: 2.40,
        roof_pitch_height: 2.10,
        texture_size: 256,
        ..ThatchCottageSpec::new("cottage_east", 4602)
    });

    let cottage_sw_pos = Vec3::new(-20.2, terrain.height_at(-20.2, 9.4), 9.4);
    let cottage_sw = build_thatch_cottage(&ThatchCottageSpec {
        origin: cottage_sw_pos,
        width: 4.6,
        depth: 3.7,
        wall_height: 2.35,
        roof_pitch_height: 2.05,
        texture_size: 256,
        ..ThatchCottageSpec::new("cottage_sw", 4603)
    });

    // 2g. Structural Timber Market Stall (Village) & Beach Pergola Shelter (Cove).
    let market_stall_pos = Vec3::new(-11.4, terrain.height_at(-11.4, 8.4), 8.4);
    let market_stall = build_timber_structure(&TimberStructureSpec {
        origin: market_stall_pos,
        texture_size: 256,
        ..TimberStructureSpec::new(
            "village_market_stall",
            TimberStructureKind::MarketStall,
            4701,
        )
    });

    let beach_pergola_pos = Vec3::new(23.6, terrain.height_at(23.6, 10.6), 10.6);
    let beach_pergola = build_timber_structure(&TimberStructureSpec {
        origin: beach_pergola_pos,
        width: 3.4,
        depth: 2.4,
        height: 2.45,
        texture_size: 256,
        ..TimberStructureSpec::new("cove_beach_pergola", TimberStructureKind::Pergola, 4702)
    });

    // 2h. Weathered Stone Ruins (Plaza Archway, Terrace Colonnade, NW Overlook DoF Parapet).
    let plaza_arch_pos = Vec3::new(1.0, terrain.height_at(1.0, -23.0), -23.0);
    let plaza_arch = build_stone_ruins(&StoneRuinsSpec {
        origin: plaza_arch_pos,
        width: 4.8,
        height: 4.0,
        depth: 1.15,
        texture_size: 256,
        ..StoneRuinsSpec::new("plaza_ruins_archway", RuinsKind::Archway, 4801)
    });

    let terrace_colonnade_pos = Vec3::new(-4.8, terrain.height_at(-4.8, -18.5), -18.5);
    let terrace_colonnade = build_stone_ruins(&StoneRuinsSpec {
        origin: terrace_colonnade_pos,
        width: 5.2,
        height: 3.3,
        texture_size: 256,
        ..StoneRuinsSpec::new("terrace_colonnade", RuinsKind::BrokenColonnade, 4802)
    });

    let overlook_parapet_pos = Vec3::new(-14.8, terrain.height_at(-14.8, -21.2), -21.2);
    let overlook_parapet = build_stone_ruins(&StoneRuinsSpec {
        origin: overlook_parapet_pos,
        width: 4.8,
        height: 1.65,
        depth: 0.95,
        weathering: 0.80,
        texture_size: 256,
        ..StoneRuinsSpec::new("overlook_parapet_wall", RuinsKind::RuinedWall, 4803)
    });

    println!(
        "  [1/5] Built 512px POM terrain, L-system vegetation & Voronoi env_kit GLBs in {:.2}s",
        t_world.elapsed().as_secs_f32()
    );

    // 3. Assemble Unified Sunlit Coastal Scene3d (AgX Filmic + 2048px CSM + Contact Shadows)!
    let mut water = WaterSurface::tropical_cove(WATER_LEVEL);
    water.bounds_min = [0.0, -32.0];
    water.bounds_max = [32.0, 32.0];
    water.time = 2.40;
    water.caustics_intensity = 1.24;
    water.caustics_scale = 0.85;
    water.foam_width = 0.72;
    water.foam_intensity = 1.18;
    water.wet_band_height = 0.58;
    water.wet_darkening = 0.46;
    water.refraction_strength = 0.026;
    water.shallow_color = [0.04, 0.68, 0.65];
    water.deep_color = [0.01, 0.11, 0.28];

    let mut sky = Sky::new(SkyKind::Day);
    sky.top = Color::rgb(0.15, 0.43, 0.84); // design-lint: Sunlit Mediterranean coastal azure sky.
    sky.horizon = Color::rgb(0.75, 0.87, 0.96); // design-lint: Bright sea-breeze coastal horizon.
    sky.fog = 0.14;

    let mut scene = Scene3d {
        light: Light {
            toward: Vec3::new(0.52, 0.64, 0.56).normalize(),
            color: Color::rgb(1.0, 0.94, 0.83), // design-lint: Warm golden-afternoon Mediterranean sunlight.
            intensity: 1.88,
            ambient: 0.13,
            softness: 0.024,
        },
        floor: Floor::None,
        sky: Some(sky),
        terrain: Some(terrain.clone()),
        vegetation: Some(veg.clone()),
        water: Some(water),
        ao_strength: 0.68,
        contact_shadow_strength: 0.82,
        shadow_map_resolution: 2048,
        tonemap: TonemapMode::AgxFilmic,
        exposure: 0.02,
        soft_penumbra: 1.35,
        taa: Some(TaaConfig::default()),
        camera_cut: true,
        ..Scene3d::default()
    };

    // Mount all spline GLBs at world origin (their vertex coordinates are already in world meters!).
    mount_env_glb(&mut scene, &road_village_to_stairs.asset, Vec3::ZERO, 0.0)?;
    mount_env_glb(&mut scene, &road_upper_plaza.asset, Vec3::ZERO, 0.0)?;
    mount_env_glb(&mut scene, &road_to_cove.asset, Vec3::ZERO, 0.0)?;
    mount_env_glb(&mut scene, &cliff_stairs.asset, Vec3::ZERO, 0.0)?;
    mount_env_glb(&mut scene, &fence_stairs_left.asset, Vec3::ZERO, 0.0)?;
    mount_env_glb(&mut scene, &fence_plaza_gate.asset, Vec3::ZERO, 0.0)?;
    mount_env_glb(&mut scene, &fence_village_yard.asset, Vec3::ZERO, 0.0)?;
    mount_env_glb(&mut scene, &fence_village_east.asset, Vec3::ZERO, 0.0)?;
    mount_env_glb(&mut scene, &dock_main.asset, Vec3::ZERO, 0.0)?;
    mount_env_glb(&mut scene, &dock_cargo_pier.asset, Vec3::ZERO, 0.0)?;
    mount_env_glb(&mut scene, &dock_spur.asset, Vec3::ZERO, 0.0)?;

    // Mount modular Voronoi-fractured rock formations across all 6 scenic zones!
    let rock_placements: [(&EnvAssetGlb, f32, f32, f32, f32); 18] = [
        // Shot 1: Chunky mossy boulders flanking BOTH sides of the stepped stone staircase.
        (&rock_tall.asset, -8.8, -5.6, -0.35, 0.45),
        (&rock_broad.asset, -7.6, -9.8, -0.30, 1.35),
        (&rock_tall.asset, -2.5, -5.8, -0.38, -0.60),
        (&rock_cliff.asset, -1.6, -9.2, -0.40, 0.90),
        (&rock_broad.asset, -5.4, -14.2, -0.35, 2.10),
        // Shot 2: Stratified rocky cliff backdrop behind Ruins Plaza NE corner.
        (&rock_cliff.asset, 9.6, -21.2, -0.40, 0.25),
        (&rock_tall.asset, 6.2, -22.8, -0.35, -0.80),
        (&rock_broad.asset, 11.4, -17.5, -0.35, 1.15),
        // Shot 3: Mossy boulders framing the NW Overlook cliff edge.
        (&rock_broad.asset, -19.2, -15.4, -0.32, 0.65),
        (&rock_tall.asset, -12.0, -14.8, -0.35, -0.45),
        // Shot 5: NE Headland cliff brink outcrops & foreground boulder ledges.
        (&rock_broad.asset, 13.6, -4.4, -0.30, 0.42),
        (&rock_tall.asset, 17.8, -4.6, -0.35, -0.75),
        (&rock_cliff.asset, 18.4, -11.4, -0.45, 0.30),
        (&rock_broad.asset, 10.8, -9.8, -0.30, 1.85),
        // Shot 6: Emergent mossy boulders rising out of the shallow turquoise cove water!
        (&rock_cove.asset, 6.8, 17.4, -0.25, 0.35),
        (&rock_cove.asset, 12.6, 13.4, -0.35, 1.60),
        (&rock_cove.asset, 13.8, 8.0, -0.28, -0.85),
        (&rock_broad.asset, 10.2, 6.8, -0.32, 0.50),
    ];
    for (asset, rx, rz, sink, yaw) in rock_placements {
        let ry = terrain.height_at(rx, rz) + sink;
        mount_env_glb(&mut scene, asset, Vec3::new(rx, ry, rz), yaw)?;
    }

    // Mount Thatched Cottages:
    // - Hero Cutaway Cottage uses hollow furnished walls + cooked `hero_cottage.roof` GLB!
    add_hollow_furnished_cottage_interior(&mut scene, hero_cottage_pos);
    let hero_cottage_roof_bone =
        mount_env_glb(&mut scene, &hero_cottage.roof, hero_cottage_pos, 0.0)?;

    // - Neighbor cottages mount both cooked `body` and `roof` GLBs intact!
    mount_env_glb(&mut scene, &cottage_east.body, cottage_east_pos, -0.28)?;
    mount_env_glb(&mut scene, &cottage_east.roof, cottage_east_pos, -0.28)?;
    mount_env_glb(&mut scene, &cottage_sw.body, cottage_sw_pos, 0.42)?;
    mount_env_glb(&mut scene, &cottage_sw.roof, cottage_sw_pos, 0.42)?;

    // Mount Market Stall, Beach Pergola, and Stone Ruins GLBs!
    mount_env_glb(&mut scene, &market_stall.asset, market_stall_pos, -0.35)?;
    mount_env_glb(&mut scene, &beach_pergola.asset, beach_pergola_pos, -0.75)?;
    mount_env_glb(&mut scene, &plaza_arch.asset, plaza_arch_pos, 0.08)?;
    mount_env_glb(
        &mut scene,
        &terrace_colonnade.asset,
        terrace_colonnade_pos,
        0.55,
    )?;
    mount_env_glb(
        &mut scene,
        &overlook_parapet.asset,
        overlook_parapet_pos,
        0.12,
    )?;

    // 4. Add Bespoke Hero CRPG Props (Medallion, Dais & Braziers, Banners, Amber Crystals,
    //    Dock Awning & Railings, Village Campfire, and Feathered Beach Palm — NO cube-stacked trees!).
    let medallion_center = Vec3::new(0.4, terrain.height_at(0.4, -15.8), -15.8);
    add_plaza_medallion(&mut scene, medallion_center);
    let dais_center = Vec3::new(1.0, terrain.height_at(1.0, -20.8), -20.8);
    add_stone_dais_and_braziers(&mut scene, dais_center, 0.06);
    for &(bx, bz, yaw) in &[
        (-0.5_f32, -22.2_f32, 0.10_f32),
        (1.0, -22.4, 0.06),
        (2.5, -22.2, 0.02),
        (8.8, -16.8, -1.25),
    ] {
        add_medieval_banner(
            &mut scene,
            Vec3::new(bx, terrain.height_at(bx, bz), bz),
            yaw,
            3.6,
        );
    }
    // Plaza timber gate posts + crates on lower-right of plaza.
    for &(gx, gz) in &[(8.75_f32, -16.8_f32), (8.45, -14.2)] {
        let gy = terrain.height_at(gx, gz);
        push_part(
            &mut scene,
            Shape::Cube,
            Vec3::new(gx, gy + 1.15, gz),
            Quat::IDENTITY,
            Vec3::new(0.24, 2.50, 0.24),
            Color::rgb(0.34, 0.24, 0.15), // design-lint: Heavy timber plaza gate king-post.
            matte(0.84),
        );
    }
    push_part(
        &mut scene,
        Shape::Cube,
        Vec3::new(8.60, terrain.height_at(8.60, -15.5) + 2.35, -15.5),
        Quat::from_rotation_y(0.11),
        Vec3::new(0.22, 0.22, 3.10),
        Color::rgb(0.34, 0.24, 0.15), // design-lint: Timber plaza gate overhead beam.
        matte(0.84),
    );
    add_wooden_crate(
        &mut scene,
        Vec3::new(5.8, terrain.height_at(5.8, -12.6), -12.6),
        Vec3::new(0.75, 0.62, 0.68),
        0.35,
    );
    add_wooden_barrel(
        &mut scene,
        Vec3::new(6.6, terrain.height_at(6.6, -13.1), -13.1),
        0.28,
        0.70,
    );

    // NW Overlook foreground DoF glowing amber crystal perched atop the ruined parapet + banners!
    add_amber_crystal_cluster(
        &mut scene,
        overlook_parapet_pos + Vec3::new(-0.25, 1.55, 0.25),
        1.25,
        true,
    );
    add_medieval_banner(
        &mut scene,
        Vec3::new(-18.2, terrain.height_at(-18.2, -15.8), -15.8),
        2.90,
        3.4,
    );
    add_medieval_banner(
        &mut scene,
        Vec3::new(-12.9, terrain.height_at(-12.9, -15.2), -15.2),
        3.15,
        3.2,
    );

    // NE Headland Cliff Overlook dressing (Shot 5): framed timber watchpost wall, dark-blue banner,
    // glowing amber cairn, and second beacon crystal (surrounded by real L-system coastal trees!).
    let cliff_wall_y = terrain.height_at(12.2, -11.8);
    let wall_rot = Quat::from_rotation_y(0.24);
    let wall_center = Vec3::new(12.2, cliff_wall_y, -11.8);
    push_part(
        &mut scene,
        Shape::Cube,
        wall_center + Vec3::Y * 1.05,
        wall_rot,
        Vec3::new(3.6, 2.2, 0.24),
        Color::rgb(0.42, 0.34, 0.25), // design-lint: Weathered cliff watchpost plank wall.
        matte(0.86),
    );
    for sx in [-1.65_f32, -0.55, 0.55, 1.65] {
        push_part(
            &mut scene,
            Shape::Cube,
            wall_center + wall_rot * Vec3::new(sx, 1.15, 0.12),
            wall_rot,
            Vec3::new(0.18, 2.45, 0.20),
            Color::rgb(0.28, 0.20, 0.13), // design-lint: Watchpost vertical oak timber studs.
            matte(0.84),
        );
    }
    add_medieval_banner(
        &mut scene,
        Vec3::new(14.0, terrain.height_at(14.0, -11.2), -11.2),
        0.18,
        3.4,
    );
    add_amber_crystal_cluster(
        &mut scene,
        Vec3::new(10.8, terrain.height_at(10.8, -9.8) + 1.25, -9.8),
        1.25,
        true,
    );
    add_amber_crystal_cluster(
        &mut scene,
        Vec3::new(15.2, terrain.height_at(15.2, -9.4) + 0.15, -9.4),
        0.74,
        false,
    );

    // Tropical Cove Feathered Beach Palm (leaning gracefully over golden sand without occluding raiders!)
    // + Bespoke Dock Awning/Railings + Bespoke Village Campfire/Amphorae!
    let palm_pos = Vec3::new(17.5, terrain.height_at(17.5, 12.4), 12.4);
    let hero_canopies = vec![add_beach_palm(&mut scene, palm_pos, -2.65, 3.60)];
    add_dock_dressing(&mut scene);
    add_village_dressing(&mut scene, &terrain);

    // 5. Bake Static Scene Lightmap (Contact AO + 1-Bounce Indirect Irradiance +
    //    L-System Tree Canopy Shadows) & Extract Dynamic L0+L1 Character SH Probes!
    let t_bake = Instant::now();
    let veg_chunks = scatter_vegetation(&terrain, &veg);
    let mut all_canopies = canopy_spheres(&veg_chunks);
    let lsystem_tree_count = all_canopies.len();
    all_canopies.extend(hero_canopies);

    let lm_cfg = LightmapConfig {
        resolution: 96,
        samples_per_texel: 24,
        ao_radius: 4.5,
        ao_strength: 0.76,
        bounce_strength: 0.90,
        intensity: 1.0,
        sun_bounce_intensity: 1.32,
        sky_intensity: 0.50,
        local_light_bounce: 0.90,
        denoise_passes: 2,
        hdr_scale: 4.0,
        padding: 1.5,
        seed: 4040,
    };
    let (lightmap, lm_stats) = bake_scene_lightmap_with_canopies(&scene, &all_canopies, &lm_cfg);
    let probes = extract_character_probes(&scene, &lightmap, [4, 4], 1.35);
    println!(
        "  [2/5] Baked {}×{} lightmap ({} rays, {} L-system trees / {} total canopies, mean_ao={:.2}, min_ao={:.2}, max_bounce={:.2}) + {} SH probes in {:.2}s",
        lm_stats.width,
        lm_stats.height,
        lm_stats.rays_cast,
        lsystem_tree_count,
        lm_stats.occluder_canopies,
        lm_stats.mean_ao,
        lm_stats.min_ao,
        lm_stats.max_bounce_luma,
        probes.len(),
        t_bake.elapsed().as_secs_f32()
    );
    scene.lightmap = Some(lightmap);
    scene.probes = probes;

    // 5b. Gap 7: Parse & Mount Declarative `scatter_clutter { ... }` Micro-Clutter Across All 6 Zones!
    let t_clutter = Instant::now();
    let clutter_spec = ClutterScatterSpec::from_script(COASTAL_CLUTTER_SCRIPT)
        .map_err(|err| format!("failed to parse COASTAL_CLUTTER_SCRIPT: {err}"))?;
    let clutter_out = scatter_clutter(&clutter_spec, &terrain, WATER_LEVEL);
    let seabed_clutter_count = clutter_out
        .instances
        .iter()
        .filter(|inst| inst.position.y < WATER_LEVEL)
        .count();
    let clutter_parts = clutter_out.mount_in_scene(&mut scene);
    println!(
        "        Mounted declarative scatter_clutter: {} zones -> {} grounded instances ({} submerged seabed), {} PBR parts in {:.2}s",
        clutter_spec.zones.len(),
        clutter_out.instances.len(),
        seabed_clutter_count,
        clutter_parts,
        t_clutter.elapsed().as_secs_f32()
    );

    // 6. Collect World-Space PBR Environment Decals (dirt ruts, cobble wear, wall moss,
    //    cracked plaza flagstones, dock dampness) to combine with live tactical ground rings!
    let mut env_decals: Vec<WorldDecal> = Vec::new();
    for d in road_village_to_stairs
        .decals
        .iter()
        .chain(&road_upper_plaza.decals)
        .chain(&road_to_cove.decals)
        .chain(&cliff_stairs.decals)
        .chain(&dock_main.decals)
        .chain(&dock_cargo_pier.decals)
        .chain(&hero_cottage.decals)
        .chain(&cottage_east.decals)
        .chain(&market_stall.decals)
        .chain(&plaza_arch.decals)
        .chain(&overlook_parapet.decals)
    {
        env_decals.push(d.to_world_decal());
    }
    // Hand-authored hero decals: cracked plaza flagstones, village dirt wear, dock puddles, moss.
    env_decals.push(WorldDecal::cracked_stone(
        Vec3::new(3.8, terrain.height_at(3.8, -15.4), -15.4),
        Vec3::new(1.6, 0.5, 1.5),
    ));
    env_decals.push(WorldDecal::moss(
        Vec3::new(-1.8, terrain.height_at(-1.8, -18.2), -18.2),
        Vec3::new(1.4, 0.5, 1.3),
    ));
    env_decals.push(WorldDecal::dirt(
        Vec3::new(-13.4, terrain.height_at(-13.4, 5.2), 5.2),
        Vec3::new(2.2, 0.5, 1.8),
    ));
    env_decals.push(WorldDecal::wear(
        Vec3::new(-14.6, terrain.height_at(-14.6, 3.8), 3.8),
        Vec3::new(1.4, 0.5, 1.2),
    ));
    env_decals.push(WorldDecal::puddle(
        Vec3::new(11.4, DOCK_DECK_Y + 0.02, 18.8),
        Vec3::new(1.1, 0.4, 1.0),
    ));
    env_decals.push(WorldDecal::moss(
        Vec3::new(15.2, terrain.height_at(15.2, -5.8), -5.8),
        Vec3::new(1.3, 0.5, 1.2),
    ));

    // 7. Gap 4: Mount Posed, Geared Coastal Raiders (`CombatReady` facing the dock!)
    //    and Initialize Shot-Matched `PartyGearState` + `TacticalPresentation`!
    let raider_positions = [
        (
            "Cove Raider I",
            Vec3::new(20.1, terrain.height_at(20.1, 10.6), 10.6),
            -0.82_f32,
        ),
        (
            "Cove Raider II",
            Vec3::new(21.9, terrain.height_at(21.9, 11.4), 11.4),
            -0.94_f32,
        ),
        (
            "Cove Raider III",
            Vec3::new(21.2, terrain.height_at(21.2, 9.2), 9.2),
            -0.74_f32,
        ),
    ];
    let mut raider_parts_total = 0usize;
    for &(rname, rpos, rfacing) in &raider_positions {
        let rspec = GearedCharacterSpec::new(
            rname,
            HeroArchetype::CoastalRaider,
            CharacterStance::CombatReady,
            rpos,
            rfacing,
        );
        let rrig = mount_geared_character(&rspec, &mut scene);
        raider_parts_total += rrig.part_count();
    }
    let mut party_gear = PartyGearState::new(scene.cubes.len());

    let mut party = PartyController::new(vec![
        PartyMember::ally(1, "Aldric", Vec3::ZERO),
        PartyMember::ally(2, "Lyra", Vec3::ZERO),
        PartyMember::ally(3, "Seraphina", Vec3::ZERO),
        PartyMember::ally(4, "Doran", Vec3::ZERO),
        PartyMember::hostile(101, "Cove Raider I", raider_positions[0].1),
        PartyMember::hostile(102, "Cove Raider II", raider_positions[1].1),
        PartyMember::hostile(103, "Cove Raider III", raider_positions[2].1),
    ]);
    party.formation = FormationKind::Diamond;
    party.formation_spacing = 1.55;
    for member in party.members.iter_mut().take(4) {
        member.ring_radius = 0.68;
        member.selected = true;
    }
    for i in 4..7 {
        party.members[i].ring_radius = 0.68;
        party.members[i].facing = raider_positions[i - 4].2;
    }

    let mut occlusion = OcclusionFadeController::default();
    let hero_cutaway = hero_cottage.cutaway_bounds.clone();
    occlusion.add_roof_volume(RoofCutawayVolume::new(
        "hero_village_cottage",
        hero_cutaway.bounds_min,
        hero_cutaway.bounds_max,
        vec![hero_cottage_roof_bone],
    ));

    let cam_cfg = TacticalCameraConfig {
        min_zoom: 5.0,
        max_zoom: 38.0,
        min_pitch: 0.35,
        max_pitch: 1.25,
        world_bounds_min: [-32.0, -32.0],
        world_bounds_max: [32.0, 32.0],
        dof_aperture: 0.0,
        smoothing: 80.0,
        ..TacticalCameraConfig::default()
    };
    let tactical_cam = TacticalCamera::new(Vec3::ZERO, TacticalLensMode::long_lens(), cam_cfg);
    let mut presentation = TacticalPresentation::new(tactical_cam, party, occlusion);

    // 8. Initialize Headless Vulkan App & Exporter!
    let shared = SharedScene::default();
    let clock = Arc::new(ManualClock::new());
    let mut app = App::new();
    {
        let world = app.world_mut();
        world.insert_resource(WindowArea::new(opts.width as f32, opts.height as f32));
        let mut effects = GpuEffects::new();
        effects.insert(VIEWPORT_SLOT, Viewport::new(Arc::clone(&shared)));
        world.insert_resource(effects);
        world.spawn((
            Layout {
                width: Size::Fill,
                height: Size::Fill,
                ..Layout::column()
            },
            EffectSlot::new(VIEWPORT_SLOT),
        ));
    }
    let mut exporter = Exporter::new()?;
    println!(
        "  [3/5] Initialized headless Vulkan Exporter (3 CombatReady raiders = {} parts); rendering 6 keyframes...",
        raider_parts_total
    );

    // Helper to configure camera, step TacticalPresentation, merge env+ring decals, and render PNG!
    // `snap_terrain` is `None` when standing on elevated structures (wooden docks / stairs) so
    // ground rings stay at deck height rather than snapping down to the seabed!
    #[allow(clippy::too_many_arguments)]
    let mut shoot = |filename: &str,
                     stance_label: &str,
                     party_parts: usize,
                     target: Vec3,
                     lens: TacticalLensMode,
                     yaw: f32,
                     pitch: f32,
                     zoom: f32,
                     dof_aperture: f32,
                     dof_max_blur: f32,
                     step_count: usize,
                     snap_terrain: Option<&Terrain>,
                     keep_move_order: Option<Vec3>,
                     presentation: &mut TacticalPresentation,
                     scene: &mut Scene3d|
     -> Result<RgbaImage, Box<dyn Error>> {
        let mut cfg = cam_cfg;
        cfg.dof_aperture = dof_aperture;
        let mut cam = TacticalCamera::new(target, lens, cfg);
        cam.set_angles(yaw, pitch);
        cam.set_zoom(zoom);
        cam.follow_party = false;
        presentation.camera = cam;

        let input = TacticalCameraInput::default();
        let mut rings = Vec::new();
        for _ in 0..step_count.max(1) {
            rings = presentation.step_and_apply(0.033, &input, snap_terrain, scene);
        }
        // When a click-to-move destination waypoint is showcased, preserve it cleanly in ground_rings!
        if let Some(goal) = keep_move_order {
            presentation.party.active_move_order = Some(goal);
            rings = presentation.party.ground_rings(presentation.elapsed_time);
        }

        // Preserve requested exact target Y (including elevated stairs, docks, or cliff ledges).
        scene.camera.target = target;
        if dof_aperture > 1e-4 {
            scene.post = PostProcess {
                dof_focus_distance: scene.camera.distance,
                dof_aperture,
                dof_max_blur,
                vignette: 0.22,
                contrast: 1.09,
                saturation: 1.03,
                temperature: 0.09,
                ..PostProcess::neutral()
            };
        } else {
            scene.post = PostProcess {
                vignette: 0.18,
                contrast: 1.09,
                saturation: 1.03,
                temperature: 0.09,
                ..PostProcess::neutral()
            };
        }
        scene.view_mode = ViewMode::Lit;
        scene.decals = env_decals
            .iter()
            .copied()
            .chain(ground_rings_to_decals(&rings))
            .collect();

        *shared.lock().unwrap() = scene.clone();
        let t_shot = Instant::now();
        let img = render_converged_shot(
            &mut exporter,
            &mut app,
            &clock,
            &shared,
            opts.width,
            opts.height,
        )?;
        let out_path = opts.out_dir.join(filename);
        let bytes = save_rgba_png(&img, &out_path)?;
        println!(
            "    -> {:34} ({:6.1} KiB, {:.2}s, stance={:11}, party_parts={}, rings={}, roof_opacity={:.2})",
            filename,
            bytes as f32 / 1024.0,
            t_shot.elapsed().as_secs_f32(),
            stance_label,
            party_parts,
            rings.len(),
            scene.cubes[hero_cottage_roof_bone].look.opacity
        );
        Ok(img)
    };

    // =========================================================================
    // SHOT 1: Steep Stepped Stone Staircase -> Sunlit Cobblestone Road & Plaza
    // =========================================================================
    let stair_poses = [
        (
            Vec3::new(-4.8, terrain.height_at(-4.8, -8.0) + 0.12, -8.0),
            2.62_f32,
        ),
        (
            Vec3::new(-5.7, terrain.height_at(-5.7, -7.2) + 0.12, -7.2),
            2.65_f32,
        ),
        (
            Vec3::new(-5.1, terrain.height_at(-5.1, -6.5) + 0.12, -6.5),
            2.58_f32,
        ),
        (
            Vec3::new(-6.0, terrain.height_at(-6.0, -5.8) + 0.12, -5.8),
            2.62_f32,
        ),
    ];
    party_gear.place_party(
        &mut presentation,
        &mut scene,
        CharacterStance::StairClimb,
        stair_poses,
        None,
    );
    let img_01 = shoot(
        "01_stone_stairs_road.png",
        "StairClimb",
        party_gear.total_parts(),
        Vec3::new(-4.5, 4.15, -8.6),
        TacticalLensMode::LongLens { fov_degrees: 28.0 },
        -0.50,
        0.72,
        13.0,
        0.0,
        0.0,
        12,
        Some(&terrain),
        None,
        &mut presentation,
        &mut scene,
    )?;

    // =========================================================================
    // SHOT 2: Sunlit Stone Ruins Plaza, Carved Medallion, Braziers & Waypoint
    // =========================================================================
    let plaza_center = Vec3::new(4.3, terrain.height_at(4.3, -15.8), -15.8);
    let plaza_slots = compute_formation_slots(
        plaza_center,
        Vec2::new(-0.85, -0.52).normalize(),
        4,
        FormationKind::Diamond,
        1.25,
        Some(&terrain),
    );
    let plaza_poses = [
        (plaza_slots[0], -1.45_f32),
        (plaza_slots[1], -1.62_f32),
        (plaza_slots[2], -1.28_f32),
        (plaza_slots[3], -1.50_f32),
    ];
    let waypoint_pt = Vec3::new(2.5, terrain.height_at(2.5, -13.0), -13.0);
    party_gear.place_party(
        &mut presentation,
        &mut scene,
        CharacterStance::NaturalIdle,
        plaza_poses,
        Some(waypoint_pt),
    );
    let img_02 = shoot(
        "02_ruins_plaza_brazier.png",
        "NaturalIdle",
        party_gear.total_parts(),
        Vec3::new(2.7, 5.75, -16.8),
        TacticalLensMode::LongLens { fov_degrees: 27.0 },
        -0.18,
        0.78,
        14.8,
        0.0,
        0.0,
        12,
        Some(&terrain),
        Some(waypoint_pt),
        &mut presentation,
        &mut scene,
    )?;

    // =========================================================================
    // SHOT 3: Elevated Cliffside Ruin Parapet Overlook with Tilt-Shift LongLens DoF
    // =========================================================================
    let overlook_slots = compute_formation_slots(
        Vec3::new(-15.5, terrain.height_at(-15.5, -16.4), -16.4),
        Vec2::new(0.0, 1.0),
        4,
        FormationKind::Diamond,
        1.15,
        Some(&terrain),
    );
    let overlook_poses = [
        (overlook_slots[0], 0.15_f32),
        (overlook_slots[1], -0.12_f32),
        (overlook_slots[2], 0.25_f32),
        (overlook_slots[3], 0.05_f32),
    ];
    party_gear.place_party(
        &mut presentation,
        &mut scene,
        CharacterStance::NaturalIdle,
        overlook_poses,
        None,
    );
    let img_03 = shoot(
        "03_headland_overlook_dof.png",
        "NaturalIdle",
        party_gear.total_parts(),
        Vec3::new(-15.4, 7.9, -15.8),
        TacticalLensMode::LongLens { fov_degrees: 24.0 },
        3.04,
        0.68,
        11.4,
        0.48,
        9.0,
        12,
        Some(&terrain),
        None,
        &mut presentation,
        &mut scene,
    )?;

    // =========================================================================
    // SHOT 4: Sunlit Thatched Village with Live OcclusionFadeController Roof Cutaway!
    // =========================================================================
    // Leader steps right inside `hero_cottage.cutaway_bounds`, triggering live smooth
    // roof cutaway revealing the furnished wooden cottage interior + ground selection ring!
    let inside_leader = Vec3::new(
        hero_cottage_pos.x - 0.15,
        hero_cottage_pos.y + 0.19,
        hero_cottage_pos.z + 0.35,
    );
    let village_poses = [
        (inside_leader, 0.35_f32),
        (
            Vec3::new(-14.0, terrain.height_at(-14.0, 4.6), 4.6),
            -0.55_f32,
        ),
        (
            Vec3::new(-12.5, terrain.height_at(-12.5, 4.8), 4.8),
            -0.75_f32,
        ),
        (
            Vec3::new(-15.2, terrain.height_at(-15.2, 5.4), 5.4),
            -0.35_f32,
        ),
    ];
    party_gear.place_party(
        &mut presentation,
        &mut scene,
        CharacterStance::NaturalIdle,
        village_poses,
        None,
    );
    let img_04 = shoot(
        "04_thatched_village_cutaway.png",
        "NaturalIdle",
        party_gear.total_parts(),
        Vec3::new(-13.8, 2.25, 4.8),
        TacticalLensMode::LongLens { fov_degrees: 28.0 },
        0.24,
        0.78,
        15.0,
        0.0,
        0.0,
        45,
        Some(&terrain),
        None,
        &mut presentation,
        &mut scene,
    )?;
    if !presentation
        .occlusion
        .is_roof_cut_away("hero_village_cottage")
        || scene.cubes[hero_cottage_roof_bone].look.opacity >= 0.05
    {
        return Err(format!(
            "Shot 4 expected live roof cutaway (cut_away={}, opacity={})",
            presentation
                .occlusion
                .is_roof_cut_away("hero_village_cottage"),
            scene.cubes[hero_cottage_roof_bone].look.opacity
        )
        .into());
    }

    // =========================================================================
    // SHOT 5: Coastal Headland Cliff Overlook — TRUE ORTHOGRAPHIC Tactical Camera!
    // =========================================================================
    let cliff_slots = compute_formation_slots(
        Vec3::new(15.4, terrain.height_at(15.4, -7.8), -7.8),
        Vec2::new(0.85, -0.50).normalize(),
        4,
        FormationKind::Diamond,
        1.10,
        Some(&terrain),
    );
    let cliff_poses = [
        (cliff_slots[0], 1.25_f32),
        (cliff_slots[1], 1.40_f32),
        (cliff_slots[2], 1.15_f32),
        (cliff_slots[3], 1.30_f32),
    ];
    party_gear.place_party(
        &mut presentation,
        &mut scene,
        CharacterStance::DockGuard,
        cliff_poses,
        None,
    );
    let img_05 = shoot(
        "05_coastal_cliff_ortho.png",
        "DockGuard",
        party_gear.total_parts(),
        Vec3::new(16.6, 6.4, -7.8),
        TacticalLensMode::Orthographic { height: 14.2 },
        0.22,
        0.75,
        14.2,
        0.0,
        0.0,
        45,
        Some(&terrain),
        None,
        &mut presentation,
        &mut scene,
    )?;
    assert!(
        scene.camera.ortho_height.is_some(),
        "Shot 5 must render in true Orthographic mode"
    );

    // =========================================================================
    // SHOT 6: Sunlit Tropical Turquoise Cove, Weathered Spline Dock & Raiders!
    // =========================================================================
    // Party braces in CombatReady stance on the weathered dock planks facing the 3 CombatReady
    // CoastalRaiders on the sandy beach! Pass `snap_terrain = None` so rings sit on deck planks!
    let dock_poses = [
        (Vec3::new(13.2, DOCK_DECK_Y + 0.02, 18.0), 2.34_f32),
        (Vec3::new(12.1, DOCK_DECK_Y + 0.02, 18.8), 2.28_f32),
        (Vec3::new(14.4, DOCK_DECK_Y + 0.02, 18.6), 2.40_f32),
        (Vec3::new(11.1, DOCK_DECK_Y + 0.02, 17.5), 2.22_f32),
    ];
    party_gear.place_party(
        &mut presentation,
        &mut scene,
        CharacterStance::CombatReady,
        dock_poses,
        None,
    );
    let img_06 = shoot(
        "06_tropical_cove_dock.png",
        "CombatReady",
        party_gear.total_parts(),
        Vec3::new(14.2, 0.55, 15.6),
        TacticalLensMode::LongLens { fov_degrees: 28.0 },
        -0.34,
        0.75,
        14.6,
        0.0,
        0.0,
        12,
        None,
        None,
        &mut presentation,
        &mut scene,
    )?;

    // =========================================================================
    // SHOT 7: Clean 2×3 Side-by-Side Contact Sheet!
    // =========================================================================
    println!("  [4/5] Compositing 2×3 contact sheet...");
    let sheet =
        build_six_panel_contact_sheet([&img_01, &img_02, &img_03, &img_04, &img_05, &img_06]);
    let sheet_path = opts.out_dir.join("07_crpg_six_panel_sheet.png");
    let sheet_bytes = save_rgba_png(&sheet, &sheet_path)?;
    println!(
        "    -> {:34} ({}×{}, {:6.1} KiB)",
        "07_crpg_six_panel_sheet.png",
        sheet.width,
        sheet.height,
        sheet_bytes as f32 / 1024.0
    );

    println!(
        "  [5/5] Done! Rendered all 7 Photoreal CRPG coastal showcase PNGs in {:.2}s -> {}",
        t_total.elapsed().as_secs_f32(),
        opts.out_dir.display()
    );

    Ok(())
}
