//! Open-World Production Engine — Wave 4 Live Integration Showcase.
//!
//! Combines all three waves of the Open-World Production Engine live inside one
//! coherent golden-hour alpine valley scene and renders 6 verified `1280×720`
//! headless Vulkan PNG keyframes:
//!
//! - **Wave 1 (World Streaming + Richer Physics)**:
//!   - [`StreamingWorldBridge`] + [`ProceduralWorldGenerator`] + [`WorldStreamer`]
//!     streaming terrain chunks and valley props around the driving crawler.
//!   - Visual [`Terrain`] heightfield synchronized bit-for-bit to
//!     [`sample_procedural_height`] with grass/rock/snow splatting, instanced
//!     [`Foliage`], alpine pines, and mossy granite boulders.
//!   - [`PhysicsEngine`] stepping [`VehicleRig`] (`VehicleSpec::axle_mech_crawler`),
//!     a trail sensor trigger zone, a speed-struck [`DestructibleProp`]
//!     (`DestructibleSpec::crate_box` fracturing into 8 dynamic tumbling shards),
//!     a Wave 2 [`CollisionProxy`] monolith collider, and an articulated
//!     [`RagdollInstance`] (`RagdollBlueprint::asymmetric_brute`) transitioning
//!     from [`RagdollMode::ActivePowered`] into [`RagdollMode::FullRagdoll`].
//! - **Wave 2 (Asset Fidelity 2.0)**:
//!   - `AXLE_07` cobalt suspension crawler authored from beveled [`HalfEdgeMesh`]
//!     facets + [`KitbashAssembly`], UV-unwrapped with
//!     [`unwrap_and_pack_uvs_with_options`] (`UvPackingMode::RotatedSkyline`),
//!     ray-baked with 2×2 RGSS via [`bake_high_to_low_with_options`], Forsyth
//!     vertex-cache optimized ([`optimize_vertex_cache`] / [`compute_acmr`]), and
//!     authored with [`PbrExtensions`] (`clearcoat_factor: 0.95`,
//!     `clearcoat_roughness: 0.06` on cobalt armor; `anisotropy_strength: 0.85`,
//!     `anisotropy_rotation: 0.4` on brushed titanium wheel hubs/struts).
//!   - `Ossified Brute` boss sculpted from [`SdfField`] + multires muscle/scar
//!     detail, guided [`auto_retopologize`], rotated-skyline UVs, 2×2 RGSS ray
//!     bake, PBD [`ClothSimulator`] tattered crimson mantle + charcoal loincloth,
//!     and [`PbrExtensions`] (`subsurface_strength: 0.85`,
//!     `subsurface_color: [0.95, 0.22, 0.12]`, `subsurface_extent: 0.9` on flesh;
//!     `sheen_color: [0.92, 0.78, 0.62]`, `sheen_roughness: 0.42` on cloth).
//!   - Rune-carved forge monolith compiled via [`AssetRecipe`] with
//!     [`GeometrySource::Multires`] + [`BakeStageSpec`] (`supersample: 2`) ->
//!     [`CompiledAsset::to_streaming_bundle`], loading its [`CollisionProxy`]
//!     directly into [`PhysicsEngine`].
//! - **Wave 3 (Rendering Quality Pass)**:
//!   - Golden-hour alpine [`Sky`] (`SkyKind::Sunset`) + low dramatic sun,
//!     [`VolumetricAtmosphere::open_world_epic`], PCSS `soft_penumbra = 1.8`,
//!     16-phase Halton [`TaaConfig`] (4-frame convergence with `camera_cut = true`
//!     on frame 0), local SH [`LightProbe`]s, and dynamic [`LocalLight`]s
//!     (headlights + warm forge brazier backlighting the Brute).
//!
//! Usage:
//! `cargo run --release -p rndr_pipeline_ui --features export --example open_world_showcase -- --out out/open_world_showcase`

use std::collections::HashMap;
use std::error::Error;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Quat, Vec2, Vec3};
use rndr_character::{
    BoneId, Character, Corner, Maps, Material, PbrExtensions, Picture, Stuff, Weights,
};
use rndr_core::clock::ManualClock;
use rndr_core::{
    set_parent, Absolute, App, Color, EffectSlot, Input, Layout, Size, TextEngine,
    Viewport as WindowArea,
};
use rndr_game::{
    BodyDesc, ColliderShape, CollisionGroup, DestructibleProp, DestructibleSpec, PhysicsEngine,
    RagdollBlueprint, RagdollBonePose, RagdollInstance, RagdollMode, RagdollPose,
    StreamingBridgeConfig, StreamingWorldBridge, TriggerEvent, VehicleInput, VehicleRig,
    VehicleSpec, WheelTransform,
};
use rndr_motion::{
    sample_procedural_height, BakedPbrMaps, CellCoord, Cube, Floor, Foliage, GeometryMasks, Light,
    LightProbe, LocalLight, Look, Model, OrbitCamera, PostProcess, ProceduralWorldGenerator,
    Project, Scene3d, Shape, SharedScene, Skin, Sky, SkyKind, StreamBudget, StreamConfig,
    TaaConfig, Terrain, TerrainTileConfig, ViewMode, Viewport, VolumetricAtmosphere,
    WorldCellContent, WorldCellGenerator,
};
use rndr_pipeline::{
    auto_retopologize, bake_high_to_low_with_options, compute_acmr, compute_uv_stretch,
    extract_surface_mesh, optimize_vertex_cache, unwrap_and_pack_uvs_with_options, AssemblyNode,
    AssetPipeline, AssetRecipe, BakeConfig, BakeQualityOptions, BakeStageSpec, BakeTriMesh,
    BakedMeshMaps, BoneSpec, ClothCollider, ClothSimConfig, ClothSimulator, CreatureBaseMesh,
    CreatureBuilder, CreatureMaterialSpec, CustomMaskBitmap, DensityMask, EdgeId, FaceId,
    FullPipelineExecutor, GeometrySource, GuideCurve, HalfEdgeMesh, KitbashAssembly, KitbashPart,
    LayerSurface, LinearRgb, LodStageSpec, MaterialLayer, MaterialStack, MaterialStageSpec,
    MultiresAlphaKind, MultiresStampSpec, PbrSurfaceHints, PipelineCache, ProxyBuildConfig,
    RetopoConfig, RetopoStageSpec, RigStageSpec, SdfBoolOp, SdfField, SdfPrimitive,
    SkeletonTemplate, SkinBindConfig, SmartMask, SparseSdfGrid, StreamingAssetBundle,
    UvPackOptions, UvPackingMode, UvUnwrapConfig,
};
use rndr_render::{encode_png, Exporter, GpuEffects, ParleyText, RgbaImage};

const VIEWPORT_SLOT: u64 = 1;
const BAKE_SIZE: u32 = 256;
const CLOTH_TEX_SIZE: u32 = 128;
const SIM_DT: f32 = 1.0 / 60.0;

// AXLE_07 material slots.
const AXLE_MAT_COBALT: u32 = 0;
const AXLE_MAT_TITANIUM: u32 = 1;
const AXLE_MAT_GRAPHITE: u32 = 2;
const AXLE_MAT_HEADLIGHT: u32 = 3;

struct CliOptions {
    out_dir: PathBuf,
    width: u32,
    height: u32,
}

fn parse_args() -> Result<CliOptions, Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut opts = CliOptions {
        out_dir: PathBuf::from("out/open_world_showcase"),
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
                    "Usage: open_world_showcase [--out <DIR>] [--width <W>] [--height <H>]\n\
                     Defaults: --out out/open_world_showcase --width 1280 --height 720"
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
// Terrain & World Streaming Helpers (Wave 1)
// =============================================================================

fn valley_tile_config() -> TerrainTileConfig {
    TerrainTileConfig {
        cell_size: 24.0,
        subdivisions: 16,
        height_scale: 7.2,
        frequency: 0.026,
        seed: 4242,
        octaves: 4,
    }
}

fn terrain_height(x: f32, z: f32, cfg: &TerrainTileConfig) -> f32 {
    sample_procedural_height(x, z, cfg)
}

fn terrain_normal(x: f32, z: f32, cfg: &TerrainTileConfig) -> Vec3 {
    let eps = 0.35;
    let hx0 = terrain_height(x - eps, z, cfg);
    let hx1 = terrain_height(x + eps, z, cfg);
    let hz0 = terrain_height(x, z - eps, cfg);
    let hz1 = terrain_height(x, z + eps, cfg);
    Vec3::new(-(hx1 - hx0) / (2.0 * eps), 1.0, -(hz1 - hz0) / (2.0 * eps)).normalize()
}

/// Wraps [`ProceduralWorldGenerator`] to preserve exact seamless [`TerrainTile`]s
/// and valley props while keeping the hero trail corridor clear of random blockers.
struct ValleyWorldGenerator {
    inner: ProceduralWorldGenerator,
}

impl WorldCellGenerator for ValleyWorldGenerator {
    fn generate_cell(&self, coord: CellCoord, config: &StreamConfig) -> WorldCellContent {
        let mut cell = self.inner.generate_cell(coord, config);
        cell.props.retain(|prop| {
            let in_hero_corridor = prop.position.x > -7.5
                && prop.position.x < 9.5
                && prop.position.z > -15.5
                && prop.position.z < 14.5;
            !in_hero_corridor
        });
        cell
    }
}

/// Builds the visual [`Terrain`] synchronized directly to [`sample_procedural_height`].
fn build_synced_visual_terrain(cfg: &TerrainTileConfig) -> Terrain {
    let size = 160.0_f32;
    let resolution = 161_u32;
    let res = resolution as usize;
    let half = size * 0.5;
    let inv = 1.0 / (res - 1) as f32;
    let mut heights = Vec::with_capacity(res * res);
    for iz in 0..res {
        let z = -half + (iz as f32 * inv) * size;
        for ix in 0..res {
            let x = -half + (ix as f32 * inv) * size;
            heights.push(sample_procedural_height(x, z, cfg));
        }
    }

    Terrain {
        size,
        resolution,
        height_scale: cfg.height_scale,
        seed: cfg.seed,
        octaves: cfg.octaves,
        frequency: cfg.frequency,
        grass_color: Color::rgb(0.20, 0.33, 0.16), // design-lint: Alpine valley meadow grass.
        rock_color: Color::rgb(0.37, 0.33, 0.30),  // design-lint: Alpine granite rock slope.
        snow_color: Color::rgb(0.92, 0.91, 0.94),  // design-lint: Golden-lit alpine ridge snow.
        snow_height: 4.95,
        rock_slope: 0.14,
        heights: Some(heights),
        foliage: Some(Foliage {
            density: 1.85,
            blade_height: 0.44,
            wind_strength: 0.14,
            wind_time: 1.35,
            seed: cfg.seed,
            color_base: Color::rgb(0.13, 0.24, 0.10), // design-lint: Alpine foliage base.
            color_tip: Color::rgb(0.42, 0.46, 0.18), // design-lint: Golden-hour backlit grass tips.
        }),
        materials: None,
    }
}

// =============================================================================
// Shared Texture & Mesh Utilities
// =============================================================================

fn encode_rgba_png(width: u32, height: u32, rgba: Vec<u8>) -> Result<Picture, Box<dyn Error>> {
    let png = encode_png(&RgbaImage {
        width,
        height,
        rgba,
    })?;
    Ok(Picture::new(png)?)
}

fn blend_tangent_normals_rgba8(geom_normals: &[[f32; 3]], micro_rgba8: &[u8]) -> Vec<u8> {
    let (micro_px, _) = micro_rgba8.as_chunks::<4>();
    let mut out = Vec::with_capacity(geom_normals.len() * 4);
    for (g, m) in geom_normals.iter().zip(micro_px.iter()) {
        let ng = Vec3::from(*g).normalize_or(Vec3::Z);
        let nm = Vec3::new(
            (f32::from(m[0]) / 255.0) * 2.0 - 1.0,
            (f32::from(m[1]) / 255.0) * 2.0 - 1.0,
            (f32::from(m[2]) / 255.0) * 2.0 - 1.0,
        )
        .normalize_or(Vec3::Z);
        let blended =
            Vec3::new(ng.x + nm.x * 0.55, ng.y + nm.y * 0.55, ng.z * nm.z).normalize_or(Vec3::Z);
        out.push(((blended.x * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8);
        out.push(((blended.y * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8);
        out.push(((blended.z * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8);
        out.push(255);
    }
    out
}

fn build_embedded_maps(
    baked: &BakedMeshMaps,
    pbr: &BakedPbrMaps,
    ao_rgba8: &[u8],
) -> Result<Maps, Box<dyn Error>> {
    let micro_normals = pbr.bake_normal_map();
    let combined_normals = blend_tangent_normals_rgba8(&baked.tangent_normal, &micro_normals);
    Ok(Maps {
        color: Some(encode_rgba_png(
            pbr.width,
            pbr.height,
            pbr.albedo_rgba8.clone(),
        )?),
        bumps: Some(encode_rgba_png(
            baked.width,
            baked.height,
            combined_normals,
        )?),
        surface: Some(encode_rgba_png(
            pbr.width,
            pbr.height,
            pbr.metallic_roughness_rgba8.clone(),
        )?),
        shade: Some(encode_rgba_png(
            baked.width,
            baked.height,
            ao_rgba8.to_vec(),
        )?),
        glow: None,
    })
}

fn set_mesh_material(mesh: &mut HalfEdgeMesh, slot: u32) {
    for face in mesh.faces_mut() {
        face.material_slot = slot;
    }
}

fn bevel_convex_edges(
    mesh: &mut HalfEdgeMesh,
    width: f32,
    min_dihedral_deg: f32,
) -> Result<(), String> {
    let face_normals: Vec<Vec3> = (0..mesh.face_count())
        .map(|fi| mesh.face_normal(FaceId(fi as u32)))
        .collect();
    let face_centers: Vec<Vec3> = (0..mesh.face_count())
        .map(|fi| mesh.face_center(FaceId(fi as u32)))
        .collect();

    let mut convex_edges = Vec::new();
    for ei in 0..mesh.edge_count() {
        let eid = EdgeId(ei as u32);
        let ef = mesh.edge_faces(eid);
        if ef.len() != 2 {
            continue;
        }
        let f0 = ef[0].0 as usize;
        let f1 = ef[1].0 as usize;
        let n0 = face_normals[f0];
        let n1 = face_normals[f1];
        let dihedral = n0.dot(n1).clamp(-1.0, 1.0).acos().to_degrees();
        let is_convex = (n1 - n0).dot(face_centers[f1] - face_centers[f0]) > 1e-4;
        if is_convex && dihedral >= min_dihedral_deg {
            convex_edges.push(eid);
        }
    }

    if !convex_edges.is_empty() {
        for &eid in &convex_edges {
            mesh.set_bevel_weight(eid, 1.0)?;
        }
        mesh.bevel_edges(&convex_edges, width)?;
    }
    Ok(())
}

fn find_face_aligned(mesh: &HalfEdgeMesh, axis: Vec3) -> Option<FaceId> {
    let dir = axis.normalize_or(Vec3::Z);
    let mut best: Option<(FaceId, f32)> = None;
    for fi in 0..mesh.face_count() {
        let fid = FaceId(fi as u32);
        let alignment = mesh.face_normal(fid).dot(dir);
        if alignment > 0.90 && best.is_none_or(|(_, b)| alignment > b) {
            best = Some((fid, alignment));
        }
    }
    best.map(|(fid, _)| fid)
}

fn make_faceted_prism(
    back_poly: &[[f32; 2]],
    front_poly: &[[f32; 2]],
    half_depth: f32,
    bevel_width: f32,
    mat_slot: u32,
) -> Result<HalfEdgeMesh, String> {
    let n = back_poly.len();
    let mut positions = Vec::with_capacity(n * 2);
    for &[x, y] in back_poly {
        positions.push(Vec3::new(x, y, -half_depth));
    }
    for &[x, y] in front_poly {
        positions.push(Vec3::new(x, y, half_depth));
    }

    let mut faces = Vec::with_capacity(n + 2);
    faces.push((0..n).rev().map(|i| i as u32).collect());
    faces.push((0..n).map(|i| (n + i) as u32).collect());
    for i in 0..n {
        let next = (i + 1) % n;
        faces.push(vec![
            i as u32,
            next as u32,
            (n + next) as u32,
            (n + i) as u32,
        ]);
    }

    let mut mesh = HalfEdgeMesh::from_polygons(positions, faces)?;
    bevel_convex_edges(&mut mesh, bevel_width, 22.0)?;
    set_mesh_material(&mut mesh, mat_slot);
    mesh.validate()?;
    Ok(mesh)
}

fn make_beveled_box(
    half_extents: Vec3,
    bevel_width: f32,
    mat_slot: u32,
) -> Result<HalfEdgeMesh, String> {
    let mut mesh = HalfEdgeMesh::box_mesh(half_extents);
    bevel_convex_edges(&mut mesh, bevel_width, 32.0)?;
    set_mesh_material(&mut mesh, mat_slot);
    mesh.validate()?;
    Ok(mesh)
}

fn make_beveled_cylinder(
    radius: f32,
    height: f32,
    segments: u32,
    bevel_width: f32,
    mat_slot: u32,
) -> Result<HalfEdgeMesh, String> {
    let mut mesh = HalfEdgeMesh::cylinder_mesh(radius, height, segments);
    bevel_convex_edges(&mut mesh, bevel_width, 50.0)?;
    set_mesh_material(&mut mesh, mat_slot);
    mesh.validate()?;
    Ok(mesh)
}

fn make_wheel_drum(
    radius: f32,
    width: f32,
    segments: u32,
    tire_slot: u32,
    hub_slot: u32,
) -> Result<HalfEdgeMesh, String> {
    let mut mesh = HalfEdgeMesh::cylinder_mesh(radius, width, segments);
    set_mesh_material(&mut mesh, tire_slot);
    for axis in [Vec3::Y, Vec3::NEG_Y] {
        if let Some(cap) = find_face_aligned(&mesh, axis) {
            let rim = mesh.inset_faces(&[cap], 0.24, 0.0)?;
            for &fid in &rim {
                mesh.faces_mut()[fid.0 as usize].material_slot = hub_slot;
            }
            let dish = mesh.inset_faces(&rim, 0.14, -width * 0.24)?;
            for &fid in &dish {
                mesh.faces_mut()[fid.0 as usize].material_slot = hub_slot;
            }
            let boss = mesh.inset_faces(&dish, 0.45, width * 0.18)?;
            for &fid in &boss {
                mesh.faces_mut()[fid.0 as usize].material_slot = hub_slot;
            }
        }
    }
    bevel_convex_edges(&mut mesh, 0.016, 48.0)?;
    mesh.validate()?;
    Ok(mesh)
}

fn compute_character_floor(character: &Character) -> Vec3 {
    let mut min_p = Vec3::splat(f32::INFINITY);
    let mut max_p = Vec3::splat(f32::NEG_INFINITY);
    for (_, pt) in character.mesh.points() {
        min_p = min_p.min(pt.at);
        max_p = max_p.max(pt.at);
    }
    Vec3::new(
        (min_p.x + max_p.x) * 0.5,
        min_p.y,
        (min_p.z + max_p.z) * 0.5,
    )
}

/// Computes `(midpoint, rotation_from_Y, length)` aligning a Y-axis cylinder from `a` to `b`.
fn orient_segment(a: Vec3, b: Vec3) -> (Vec3, Quat, f32) {
    let delta = b - a;
    let len = delta.length().max(1e-3);
    let dir = delta / len;
    let rot = Quat::from_rotation_arc(Vec3::Y, dir);
    ((a + b) * 0.5, rot, len)
}

// =============================================================================
// Wave 2 Hero Asset 1: AXLE_07 Cobalt Suspension Crawler
// =============================================================================

struct BuiltAxle07 {
    model: Arc<Model>,
    model_floor: Vec3,
    rest_chassis_center: Vec3,
    rest_wheel_centers: [Vec3; 4],
    uv_mean_stretch: f32,
    uv_pack_efficiency: f32,
    acmr_before: f32,
    acmr_after: f32,
}

fn build_axle07_crawler_asset() -> Result<BuiltAxle07, Box<dyn Error>> {
    // Matches `VehicleSpec::axle_mech_crawler()` exact hardpoints so tires sit at y = 0.0
    // when chassis rest center is at y = 1.10!
    let chassis_y = 1.10_f32;
    let rest_chassis_center = Vec3::new(0.0, chassis_y, 0.0);
    let rest_wheel_centers = [
        Vec3::new(1.35, 0.56, 0.0),  // Main_L
        Vec3::new(-1.35, 0.56, 0.0), // Main_R
        Vec3::new(0.0, 0.38, 1.60),  // Front_Outrigger
        Vec3::new(0.0, 0.38, -1.60), // Rear_Outrigger
    ];

    let mut assembly = KitbashAssembly::new();

    // Faceted cobalt main hull prism (sleek armored prow + wide flanks).
    let hull_back = [
        [-0.74, -0.34],
        [0.74, -0.34],
        [0.98, 0.06],
        [0.64, 0.44],
        [-0.64, 0.44],
        [-0.98, 0.06],
    ];
    let hull_front = [
        [-0.56, -0.26],
        [0.56, -0.26],
        [0.78, 0.02],
        [0.48, 0.32],
        [-0.48, 0.32],
        [-0.78, 0.02],
    ];
    assembly.add_part(KitbashPart {
        name: "cobalt_hull".into(),
        pivot: Vec3::ZERO,
        mesh: make_faceted_prism(&hull_back, &hull_front, 1.28, 0.042, AXLE_MAT_COBALT)?,
    });

    // Armored nose glacis & headlight cowling.
    let nose_back = [
        [-0.58, -0.20],
        [0.58, -0.20],
        [0.66, 0.14],
        [0.42, 0.28],
        [-0.42, 0.28],
        [-0.66, 0.14],
    ];
    let nose_front = [
        [-0.42, -0.14],
        [0.42, -0.14],
        [0.48, 0.08],
        [0.32, 0.20],
        [-0.32, 0.20],
        [-0.48, 0.08],
    ];
    assembly.add_part(KitbashPart {
        name: "cobalt_nose".into(),
        pivot: Vec3::ZERO,
        mesh: make_faceted_prism(&nose_back, &nose_front, 0.36, 0.028, AXLE_MAT_COBALT)?,
    });

    // Sweeping angled cobalt wheel fenders over the wide main drive wheels.
    let fender_back = [
        [-0.36, -0.12],
        [0.36, -0.12],
        [0.44, 0.10],
        [0.24, 0.22],
        [-0.24, 0.22],
        [-0.44, 0.10],
    ];
    let fender_front = [
        [-0.28, -0.09],
        [0.28, -0.09],
        [0.34, 0.08],
        [0.18, 0.16],
        [-0.18, 0.16],
        [-0.34, 0.08],
    ];
    assembly.add_part(KitbashPart {
        name: "cobalt_fender".into(),
        pivot: Vec3::ZERO,
        mesh: make_faceted_prism(&fender_back, &fender_front, 0.64, 0.024, AXLE_MAT_COBALT)?,
    });

    // Dorsal armored turret cowl & AXLE_07 Sensor Head housing.
    let turret_back = [
        [-0.44, -0.18],
        [0.44, -0.18],
        [0.52, 0.08],
        [0.34, 0.28],
        [-0.34, 0.28],
        [-0.52, 0.08],
    ];
    let turret_front = [
        [-0.32, -0.14],
        [0.32, -0.14],
        [0.38, 0.06],
        [0.24, 0.20],
        [-0.24, 0.20],
        [-0.38, 0.06],
    ];
    assembly.add_part(KitbashPart {
        name: "cobalt_turret".into(),
        pivot: Vec3::ZERO,
        mesh: make_faceted_prism(&turret_back, &turret_front, 0.56, 0.026, AXLE_MAT_COBALT)?,
    });

    // Matte-graphite recessed Sensor Head & brushed-titanium optical scope barrel.
    let mut sensor_head = make_beveled_box(Vec3::new(0.24, 0.17, 0.34), 0.02, AXLE_MAT_GRAPHITE)?;
    if let Some(front_f) = find_face_aligned(&sensor_head, Vec3::Z) {
        let inner = sensor_head.inset_faces(&[front_f], 0.24, -0.06)?;
        for fid in inner {
            sensor_head.faces_mut()[fid.0 as usize].material_slot = AXLE_MAT_HEADLIGHT;
        }
    }
    assembly.add_part(KitbashPart {
        name: "sensor_head".into(),
        pivot: Vec3::ZERO,
        mesh: sensor_head,
    });

    assembly.add_part(KitbashPart {
        name: "scope_barrel".into(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_cylinder(0.085, 0.44, 14, 0.01, AXLE_MAT_TITANIUM)?,
    });

    // Brushed-titanium underframe rails, suspension yoke mounts, and rear reactor exhaust pods.
    assembly.add_part(KitbashPart {
        name: "ti_underframe".into(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_box(Vec3::new(0.68, 0.14, 1.38), 0.02, AXLE_MAT_TITANIUM)?,
    });
    assembly.add_part(KitbashPart {
        name: "ti_yoke".into(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_box(Vec3::new(1.18, 0.12, 0.22), 0.018, AXLE_MAT_TITANIUM)?,
    });
    assembly.add_part(KitbashPart {
        name: "ti_exhaust".into(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_cylinder(0.11, 0.42, 12, 0.012, AXLE_MAT_TITANIUM)?,
    });

    // Glowing front headlights (cyan-white optical lenses) & side beacons.
    assembly.add_part(KitbashPart {
        name: "headlight_lens".into(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_box(Vec3::new(0.15, 0.075, 0.06), 0.012, AXLE_MAT_HEADLIGHT)?,
    });

    // Place chassis nodes around `rest_chassis_center`.
    let c = rest_chassis_center;
    assembly.add_node(AssemblyNode {
        name: "hull".into(),
        part_name: "cobalt_hull".into(),
        parent: None,
        translation: c + Vec3::new(0.0, 0.08, -0.05),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "nose".into(),
        part_name: "cobalt_nose".into(),
        parent: None,
        translation: c + Vec3::new(0.0, -0.02, 1.24),
        rotation: Quat::from_rotation_x(0.10),
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "fender_l".into(),
        part_name: "cobalt_fender".into(),
        parent: None,
        translation: c + Vec3::new(1.26, 0.22, 0.0),
        rotation: Quat::from_rotation_z(-0.20),
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "fender_r".into(),
        part_name: "cobalt_fender".into(),
        parent: None,
        translation: c + Vec3::new(-1.26, 0.22, 0.0),
        rotation: Quat::from_rotation_z(0.20),
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "turret".into(),
        part_name: "cobalt_turret".into(),
        parent: None,
        translation: c + Vec3::new(0.0, 0.56, -0.14),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "sensor_head".into(),
        part_name: "sensor_head".into(),
        parent: None,
        translation: c + Vec3::new(0.0, 0.88, 0.26),
        rotation: Quat::from_rotation_x(0.05),
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "scope".into(),
        part_name: "scope_barrel".into(),
        parent: None,
        translation: c + Vec3::new(0.0, 1.12, 0.34),
        rotation: Quat::from_rotation_x(FRAC_PI_2),
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "underframe".into(),
        part_name: "ti_underframe".into(),
        parent: None,
        translation: c + Vec3::new(0.0, -0.24, 0.0),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "yoke".into(),
        part_name: "ti_yoke".into(),
        parent: None,
        translation: c + Vec3::new(0.0, -0.14, 0.0),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;
    for side in [-1.0_f32, 1.0_f32] {
        assembly.add_node(AssemblyNode {
            name: format!("exhaust_{side}"),
            part_name: "ti_exhaust".into(),
            parent: None,
            translation: c + Vec3::new(0.48 * side, 0.36, -1.24),
            rotation: Quat::from_rotation_x(FRAC_PI_2 - 0.32),
            scale: Vec3::ONE,
        })?;
        assembly.add_node(AssemblyNode {
            name: format!("headlight_{side}"),
            part_name: "headlight_lens".into(),
            parent: None,
            translation: c + Vec3::new(0.36 * side, 0.02, 1.59),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        })?;
    }

    // Flatten chassis assembly -> Wave 2 RotatedSkyline UV unwrap + 2×2 RGSS ray bake!
    let flattened_chassis = assembly.flatten_to_mesh()?;
    let chassis_tris = flattened_chassis.to_render_triangles(30.0);
    let chassis_high = BakeTriMesh::from_render_tri_mesh(&chassis_tris);

    let unwrapped = unwrap_and_pack_uvs_with_options(
        &chassis_high,
        &[],
        &UvPackOptions {
            base: UvUnwrapConfig {
                angle_threshold_deg: 46.0,
                gutter_px: 3,
                atlas_size: BAKE_SIZE,
                split_by_material: true,
            },
            conformal_iterations: 4,
            packing_mode: UvPackingMode::RotatedSkyline,
        },
    )?;
    let uv_mean_stretch = compute_uv_stretch(&unwrapped.mesh);
    let uv_pack_efficiency = unwrapped.packing_efficiency;

    // 2×2 RGSS supersampled ray bake (Wave 2)!
    let baked = bake_high_to_low_with_options(
        &chassis_high,
        &unwrapped.mesh,
        &BakeQualityOptions {
            base: BakeConfig {
                width: BAKE_SIZE,
                height: BAKE_SIZE,
                cage_offset: 0.04,
                max_ray_distance: 0.24,
                ao_samples: 8,
                ao_max_distance: 0.90,
                thickness_samples: 4,
                thickness_max_distance: 0.80,
                dilation_px: 3,
            },
            supersample: 2,
            tile_size: 0,
            memory_budget_bytes: 0,
        },
    )?;

    // Forsyth vertex-cache optimization on chassis triangles!
    let acmr_before = compute_acmr(&unwrapped.mesh.indices, 32);
    let optimized_chassis_indices =
        optimize_vertex_cache(&unwrapped.mesh.indices, unwrapped.mesh.vertex_count());
    let acmr_after = compute_acmr(&optimized_chassis_indices, 32);

    // Cook Cobalt Bodywork PBR maps with edge wear along beveled chamfers.
    let geom_masks = baked.to_geometry_masks();
    let ao_rgba8 = BakedMeshMaps::grayscale_rgba8(&baked.ambient_occlusion);
    let cobalt_stack = MaterialStack::cobalt_axle_mech(
        LinearRgb::new(0.022, 0.088, 0.36),
        LinearRgb::new(0.76, 0.82, 0.88),
        LinearRgb::new(0.025, 0.030, 0.042),
        LinearRgb::new(0.24, 0.20, 0.14),
        LinearRgb::new(0.28, 0.26, 0.22),
    )
    .with_patina_strength(0.28);
    let cobalt_pbr = cobalt_stack.bake(BAKE_SIZE, BAKE_SIZE, &geom_masks)?;
    let cobalt_maps = build_embedded_maps(&baked, &cobalt_pbr, &ao_rgba8)?;

    // Assemble 5-bone rigged Character: Chassis + 4 independently articulated suspension wheels!
    let rig_template = SkeletonTemplate {
        name: "axle07_crawler".into(),
        bones: vec![
            BoneSpec::new("Chassis", Option::<&str>::None, rest_chassis_center),
            BoneSpec::new("Main_L", Some("Chassis"), rest_wheel_centers[0]),
            BoneSpec::new("Main_R", Some("Chassis"), rest_wheel_centers[1]),
            BoneSpec::new("Front_Outrigger", Some("Chassis"), rest_wheel_centers[2]),
            BoneSpec::new("Rear_Outrigger", Some("Chassis"), rest_wheel_centers[3]),
        ],
    };

    let mut character = Character::default();
    character.rig = rig_template.to_rig()?;

    // Slot 0: Cobalt clearcoat bodywork (PbrExtensions clearcoat_factor: 0.95, roughness: 0.06).
    let mut cobalt_mat = Material::new("AXLE07_Cobalt_Clearcoat", Color::WHITE);
    cobalt_mat.metallic = 0.72;
    cobalt_mat.roughness = 0.22;
    cobalt_mat.maps = cobalt_maps;
    cobalt_mat.extensions = PbrExtensions {
        clearcoat_factor: 0.95,
        clearcoat_roughness: 0.06,
        ..PbrExtensions::default()
    };

    // Slot 1: Brushed titanium hubs & chassis mounts (PbrExtensions anisotropy_strength: 0.85, rotation: 0.4).
    let mut titanium_mat = Material::new(
        "AXLE07_Brushed_Titanium",
        Color::rgb(0.68, 0.72, 0.78), // design-lint: Brushed titanium alloy.
    );
    titanium_mat.metallic = 0.92;
    titanium_mat.roughness = 0.24;
    titanium_mat.extensions = PbrExtensions {
        anisotropy_strength: 0.85,
        anisotropy_rotation: 0.4,
        clearcoat_factor: 0.25,
        clearcoat_roughness: 0.14,
        ..PbrExtensions::default()
    };

    // Slot 2: Heavy matte-graphite tires & sensor bay.
    let mut graphite_mat = Material::new(
        "AXLE07_Graphite_Tire",
        Color::rgb(0.11, 0.12, 0.14), // design-lint: Heavy industrial rubber/graphite.
    );
    graphite_mat.metallic = 0.18;
    graphite_mat.roughness = 0.72;

    // Slot 3: Luminous cyan-ice LED headlights & optic lens.
    let mut headlight_mat = Material::new(
        "AXLE07_Cyan_Headlight",
        Color::rgb(0.75, 0.96, 1.0), // design-lint: Luminous cyan optical lamp.
    );
    headlight_mat.metallic = 0.0;
    headlight_mat.roughness = 0.08;
    headlight_mat.glow = Color::rgb(0.55, 0.95, 1.0); // design-lint: Emissive cyan headlight glow.

    character.materials = vec![cobalt_mat, titanium_mat, graphite_mat, headlight_mat];

    let chassis_bone = character.rig.find("Chassis").expect("Chassis bone");
    let wheel_bones: [BoneId; 4] = [
        character.rig.find("Main_L").expect("Main_L bone"),
        character.rig.find("Main_R").expect("Main_R bone"),
        character
            .rig
            .find("Front_Outrigger")
            .expect("Front_Outrigger bone"),
        character
            .rig
            .find("Rear_Outrigger")
            .expect("Rear_Outrigger bone"),
    ];

    // Add chassis mesh vertices bound 100% to `Chassis`.
    let chassis_w = Weights::of(chassis_bone);
    let mut chassis_pids = Vec::with_capacity(unwrapped.mesh.vertex_count());
    for &p in &unwrapped.mesh.positions {
        chassis_pids.push(character.mesh.add_point(p, chassis_w));
    }
    let (chassis_tri_chunks, _) = optimized_chassis_indices.as_chunks::<3>();
    // Map original triangle material slots via vertex lookup (since unwrap split by material).
    let mut vert_mat = vec![AXLE_MAT_COBALT as usize; unwrapped.mesh.vertex_count()];
    let (orig_tris, _) = unwrapped.mesh.indices.as_chunks::<3>();
    for (ti, &[a, b, c]) in orig_tris.iter().enumerate() {
        let slot = unwrapped
            .mesh
            .triangle_materials
            .get(ti)
            .copied()
            .unwrap_or(AXLE_MAT_COBALT) as usize;
        vert_mat[a as usize] = slot;
        vert_mat[b as usize] = slot;
        vert_mat[c as usize] = slot;
    }
    for &[a, b, c] in chassis_tri_chunks {
        let slot = vert_mat[a as usize].min(character.materials.len() - 1);
        let corners = [a, b, c].map(|idx| Corner {
            point: chassis_pids[idx as usize],
            normal: Some(unwrapped.mesh.normals[idx as usize].normalize_or(Vec3::Y)),
            uv: Vec2::from(unwrapped.mesh.uvs[idx as usize]),
        });
        let _ = character.mesh.add_face(corners.to_vec(), slot);
    }

    // Build the 4 articulated wheels (each oriented with axle along local X so X-spin rolls cleanly!).
    let wheel_specs: [(f32, f32); 4] = [
        (0.56, 0.44), // Main_L
        (0.56, 0.44), // Main_R
        (0.38, 0.34), // Front_Outrigger
        (0.38, 0.34), // Rear_Outrigger
    ];
    let axle_rot = Quat::from_rotation_z(FRAC_PI_2);

    for (wi, &(radius, width)) in wheel_specs.iter().enumerate() {
        let center = rest_wheel_centers[wi];
        let bone_w = Weights::of(wheel_bones[wi]);
        let drum = make_wheel_drum(radius, width, 20, AXLE_MAT_GRAPHITE, AXLE_MAT_TITANIUM)?;
        let drum_tris = drum.to_render_triangles(38.0);
        append_rigid_render_mesh_to_character(&mut character, &drum_tris, center, axle_rot, bone_w);

        // Add 8 chunky radial brushed-titanium tread lugs around each tire so rolling spin is unmistakably visible!
        let lug_count = 8_usize;
        let lug_mesh = make_beveled_box(
            Vec3::new(width * 0.46, 0.045, 0.065),
            0.008,
            AXLE_MAT_TITANIUM,
        )?;
        let lug_tris = lug_mesh.to_render_triangles(32.0);
        for li in 0..lug_count {
            let ang = (li as f32 / lug_count as f32) * TAU;
            let lug_dir = Vec3::new(0.0, ang.cos(), ang.sin());
            let lug_pos = center + lug_dir * (radius - 0.015);
            let lug_rot = Quat::from_rotation_x(ang);
            append_rigid_render_mesh_to_character(
                &mut character,
                &lug_tris,
                lug_pos,
                lug_rot,
                bone_w,
            );
        }
    }

    let model_floor = compute_character_floor(&character);
    let glb_bytes = character.to_glb()?;
    let model =
        Arc::new(Model::read(glb_bytes).map_err(|e| format!("AXLE_07 Model::read failed: {e}"))?);

    Ok(BuiltAxle07 {
        model,
        model_floor,
        rest_chassis_center,
        rest_wheel_centers,
        uv_mean_stretch,
        uv_pack_efficiency,
        acmr_before,
        acmr_after,
    })
}

fn append_rigid_render_mesh_to_character(
    character: &mut Character,
    mesh: &rndr_pipeline::RenderTriMesh,
    translation: Vec3,
    rotation: Quat,
    weights: Weights,
) {
    let mut pids = Vec::with_capacity(mesh.positions.len());
    for &p in &mesh.positions {
        pids.push(
            character
                .mesh
                .add_point(translation + rotation * p, weights),
        );
    }
    let (tris, _) = mesh.indices.as_chunks::<3>();
    for (ti, &[a, b, c]) in tris.iter().enumerate() {
        let slot = (mesh.triangle_materials.get(ti).copied().unwrap_or(0) as usize)
            .min(character.materials.len().saturating_sub(1));
        let corners = [a, b, c].map(|idx| {
            let n = mesh.normals.get(idx as usize).copied().unwrap_or(Vec3::Y);
            let uv = mesh.uvs.get(idx as usize).copied().unwrap_or([0.0, 0.0]);
            Corner {
                point: pids[idx as usize],
                normal: Some((rotation * n).normalize_or(Vec3::Y)),
                uv: Vec2::from(uv),
            }
        });
        let _ = character.mesh.add_face(corners.to_vec(), slot);
    }
}

// =============================================================================
// Wave 2 Hero Asset 2: Ossified Brute (SSS Flesh + Charlie Sheen Cloth + Ragdoll Rig)
// =============================================================================

struct BuiltBrute {
    model: Arc<Model>,
    model_floor: Vec3,
    rest_bone_centers: HashMap<String, Vec3>,
    uv_mean_stretch: f32,
    acmr_before: f32,
    acmr_after: f32,
}

#[inline]
fn hash3(p: Vec3) -> f32 {
    ((p.x * 127.1 + p.y * 311.7 + p.z * 74.7).sin() * 43_758.547)
        .fract()
        .abs()
}

fn value_noise_3d(p: Vec3) -> f32 {
    let i = p.floor();
    let f = p - i;
    let u = f * f * (Vec3::splat(3.0) - f * 2.0);
    let c000 = hash3(i);
    let c100 = hash3(i + Vec3::X);
    let c010 = hash3(i + Vec3::Y);
    let c110 = hash3(i + Vec3::new(1.0, 1.0, 0.0));
    let c001 = hash3(i + Vec3::Z);
    let c101 = hash3(i + Vec3::new(1.0, 0.0, 1.0));
    let c011 = hash3(i + Vec3::new(0.0, 1.0, 1.0));
    let c111 = hash3(i + Vec3::ONE);
    let x00 = c000 + (c100 - c000) * u.x;
    let x10 = c010 + (c110 - c010) * u.x;
    let x01 = c001 + (c101 - c001) * u.x;
    let x11 = c011 + (c111 - c011) * u.x;
    let y0 = x00 + (x10 - x00) * u.y;
    let y1 = x01 + (x11 - x01) * u.y;
    (y0 + (y1 - y0) * u.z) * 2.0 - 1.0
}

fn fbm_3d(p: Vec3, octaves: u32) -> f32 {
    let mut sum = 0.0_f32;
    let mut amp = 0.5_f32;
    let mut freq = 1.0_f32;
    for _ in 0..octaves {
        sum += amp * value_noise_3d(p * freq);
        freq *= 2.03;
        amp *= 0.5;
    }
    sum
}

/// Builds the Ossified Brute SDF aligned 1-to-1 with [`RagdollBlueprint::asymmetric_brute(1.0)`]:
/// - Facing `+Z`, `+Y` up, feet planted at `y = 0.0`
/// - `-X`: Hyper-muscular left arm (`MuscularUpperArmL`, `MuscularForearmL`)
/// - `+X`: Charred necrotic right shoulder socket (`SkeletalUpperArmR` / `ForearmR` / `ClawR`)
fn build_aligned_brute_sdf() -> SdfField {
    let mut f = SdfField::new();

    // Pelvis & V-tapered waist.
    f.push(
        SdfBoolOp::Union,
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.0, 1.22, 0.0),
            half_axes: Vec3::new(0.30, 0.21, 0.23),
        },
    );
    f.push(
        SdfBoolOp::SmoothUnion { blend: 0.10 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.0, 1.44, 0.03),
            half_axes: Vec3::new(0.28, 0.23, 0.21),
        },
    );

    // Massive hunched upper torso & hypertrophied muscular left chest (-X).
    f.push(
        SdfBoolOp::SmoothUnion { blend: 0.12 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(-0.04, 1.78, 0.04),
            half_axes: Vec3::new(0.45, 0.34, 0.30),
        },
    );
    f.push(
        SdfBoolOp::SmoothUnion { blend: 0.08 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(-0.24, 1.82, 0.22),
            half_axes: Vec3::new(0.25, 0.18, 0.17),
        },
    );
    // Hunched trapezius hump rising behind the gaunt skull head.
    f.push(
        SdfBoolOp::SmoothUnion { blend: 0.09 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(-0.10, 2.08, -0.10),
            half_axes: Vec3::new(0.36, 0.22, 0.26),
        },
    );
    // Charred right shoulder stump (+X).
    f.push(
        SdfBoolOp::SmoothUnion { blend: 0.07 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.38, 1.84, -0.02),
            half_axes: Vec3::new(0.18, 0.20, 0.18),
        },
    );

    // Hyper-muscular Left Arm (-X, matching MuscularUpperArmL @ (-0.42, 1.72) & ForearmL @ (-0.42, 1.14)).
    f.push(
        SdfBoolOp::SmoothUnion { blend: 0.07 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(-0.46, 1.90, 0.03),
            half_axes: Vec3::new(0.22, 0.22, 0.21),
        },
    );
    f.push(
        SdfBoolOp::SmoothUnion { blend: 0.06 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(-0.44, 1.88, 0.02),
            end: Vec3::new(-0.44, 1.44, 0.05),
            start_thickness: 0.165,
            end_thickness: 0.145,
        },
    );
    f.push(
        SdfBoolOp::SmoothUnion { blend: 0.05 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(-0.44, 1.44, 0.05),
            end: Vec3::new(-0.44, 0.90, 0.14),
            start_thickness: 0.168,
            end_thickness: 0.125,
        },
    );
    f.push(
        SdfBoolOp::SmoothUnion { blend: 0.04 },
        SdfPrimitive::RoundedBox {
            center: Vec3::new(-0.44, 0.80, 0.17),
            half_extents: Vec3::new(0.11, 0.11, 0.11),
            rounding: 0.04,
        },
    );

    // Fierce horned humanoid skull head (matching Head @ (0.0, 2.28, 0.04)).
    f.push(
        SdfBoolOp::SmoothUnion { blend: 0.07 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(0.0, 2.02, 0.04),
            end: Vec3::new(0.0, 2.20, 0.10),
            start_thickness: 0.15,
            end_thickness: 0.11,
        },
    );
    f.push(
        SdfBoolOp::SmoothUnion { blend: 0.04 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.0, 2.33, 0.12),
            half_axes: Vec3::new(0.145, 0.15, 0.155),
        },
    );
    // Pointed gaunt ears & flared cheekbones (catch strong backlit crimson SSS!).
    for side in [-1.0_f32, 1.0_f32] {
        f.push(
            SdfBoolOp::SmoothUnion { blend: 0.02 },
            SdfPrimitive::Capsule {
                start: Vec3::new(0.12 * side, 2.31, 0.10),
                end: Vec3::new(0.24 * side, 2.38, 0.02),
                thickness: 0.028,
            },
        );
        f.push(
            SdfBoolOp::SmoothUnion { blend: 0.02 },
            SdfPrimitive::Capsule {
                start: Vec3::new(0.0, 2.33, 0.25),
                end: Vec3::new(0.11 * side, 2.36, 0.21),
                thickness: 0.034,
            },
        );
        // Deep orbital eye sockets.
        f.push(
            SdfBoolOp::SmoothSubtract { blend: 0.012 },
            SdfPrimitive::Sphere {
                center: Vec3::new(0.056 * side, 2.31, 0.26),
                extent: 0.042,
            },
        );
    }
    f.push(
        SdfBoolOp::SmoothUnion { blend: 0.025 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.0, 2.18, 0.19),
            half_axes: Vec3::new(0.088, 0.072, 0.088),
        },
    );

    // Powerful muscular legs aligned with ThighL/R @ (±0.19, 0.87) and ShinL/R @ (±0.19, 0.31).
    for side in [-1.0_f32, 1.0_f32] {
        let x = 0.21 * side;
        f.push(
            SdfBoolOp::SmoothUnion { blend: 0.08 },
            SdfPrimitive::TaperedLimb {
                start: Vec3::new(x * 0.92, 1.18, 0.0),
                end: Vec3::new(x, 0.62, 0.03),
                start_thickness: 0.185,
                end_thickness: 0.132,
            },
        );
        f.push(
            SdfBoolOp::SmoothUnion { blend: 0.055 },
            SdfPrimitive::TaperedLimb {
                start: Vec3::new(x, 0.60, 0.02),
                end: Vec3::new(x, 0.11, 0.0),
                start_thickness: 0.132,
                end_thickness: 0.095,
            },
        );
        f.push(
            SdfBoolOp::SmoothUnion { blend: 0.035 },
            SdfPrimitive::Ellipsoid {
                center: Vec3::new(x, 0.065, 0.09),
                half_axes: Vec3::new(0.125, 0.066, 0.185),
            },
        );
    }

    f
}

fn apply_brute_muscle_detail(mesh: &mut BakeTriMesh) {
    mesh.recompute_smooth_normals();
    for (pos, norm) in mesh.positions.iter_mut().zip(mesh.normals.iter()) {
        let p = *pos;
        let n = norm.normalize_or(Vec3::Y);
        let fiber = (p.y * 44.0 + p.x * 24.0 + fbm_3d(p * 10.0, 2) * 1.8).sin();
        let pores = fbm_3d(p * 20.0, 3);
        let disp = (fiber * 0.0045 + pores * 0.0035) * if p.y < 0.08 { 0.2 } else { 1.0 };
        *pos = p + n * disp.clamp(-0.012, 0.012);
    }
    mesh.recompute_smooth_normals();
}

fn build_charred_shoulder_bitmap(baked: &BakedMeshMaps) -> Result<CustomMaskBitmap, String> {
    let mut values = Vec::with_capacity(baked.world_position.len());
    for &wp in &baked.world_position {
        let p = Vec3::from(wp);
        let tendril = fbm_3d(p * 6.5 + Vec3::new(1.7, -2.3, 0.9), 2) * 0.12;
        let x_m = ((p.x - 0.14 + tendril) / 0.24).clamp(0.0, 1.0);
        let y_m = ((p.y - 1.48 + tendril * 0.6) / 0.24).clamp(0.0, 1.0);
        let sx = x_m * x_m * (3.0 - 2.0 * x_m);
        let sy = y_m * y_m * (3.0 - 2.0 * y_m);
        values.push((sx * sy).clamp(0.0, 1.0));
    }
    CustomMaskBitmap::new(baked.width, baked.height, values)
}

fn simulate_brute_cloth_mantle_and_loincloth() -> (ClothSimulator, ClothSimulator) {
    let colliders = vec![
        ClothCollider::Sphere {
            center: Vec3::new(0.0, 1.78, 0.0),
            extent: 0.42,
        },
        ClothCollider::Sphere {
            center: Vec3::new(0.0, 1.20, 0.0),
            extent: 0.30,
        },
        ClothCollider::Capsule {
            start: Vec3::new(-0.21, 1.15, 0.0),
            end: Vec3::new(-0.21, 0.55, 0.02),
            thickness: 0.18,
        },
        ClothCollider::Capsule {
            start: Vec3::new(0.21, 1.15, 0.0),
            end: Vec3::new(0.21, 0.55, 0.02),
            thickness: 0.18,
        },
    ];
    let sim_cfg = ClothSimConfig {
        gravity: Vec3::new(0.0, -9.81, 0.0),
        wind: Vec3::new(-0.65, -0.20, -0.85),
        damping: 0.976,
        constraint_iterations: 6,
        bend_stiffness: 0.28,
        substeps: 2,
    };

    // Panel 1: Draped tattered crimson war-mantle cascading across the Brute's broad shoulder & back
    // (positioned so Shot 3 rim-lit close-up catches dramatic grazing Charlie sheen highlights!).
    let m_cols = 10_u32;
    let m_rows = 12_u32;
    let mut mantle = ClothSimulator::grid(
        m_cols,
        m_rows,
        [0.92, 0.95],
        Vec3::new(-0.52, 2.12, -0.18),
        false,
    );
    for c in 0..m_cols as usize {
        let u = c as f32 / (m_cols - 1) as f32;
        let ang = -1.25 + u * 2.55;
        let x = ang.sin() * 0.46 - 0.08;
        let z = -0.10 - ang.cos() * 0.26;
        let y = 2.14 - (u - 0.5).abs() * 0.18;
        mantle.pin_vertex(c, Vec3::new(x, y, z));
    }
    for _ in 0..40 {
        mantle.step(SIM_DT, &sim_cfg, &colliders);
    }

    // Panel 2: Tattered charcoal-crimson front waist loincloth.
    let l_cols = 8_u32;
    let l_rows = 10_u32;
    let mut loincloth = ClothSimulator::grid(
        l_cols,
        l_rows,
        [0.52, 0.68],
        Vec3::new(-0.26, 1.14, 0.26),
        false,
    );
    for c in 0..l_cols as usize {
        let u = c as f32 / (l_cols - 1) as f32;
        let x = -0.26 + 0.52 * u;
        let z = 0.26 + (1.0 - (2.0 * u - 1.0).powi(2)) * 0.04;
        loincloth.pin_vertex(c, Vec3::new(x, 1.14, z));
    }
    let loin_cfg = ClothSimConfig {
        wind: Vec3::new(0.35, -0.25, 0.60),
        ..sim_cfg
    };
    for _ in 0..40 {
        loincloth.step(SIM_DT, &loin_cfg, &colliders);
    }

    (mantle, loincloth)
}

fn append_cloth_panel_to_character(
    character: &mut Character,
    cloth: &ClothSimulator,
    material: Material,
    bone: BoneId,
    tatter_seed: f32,
) {
    let mat_slot = character.materials.len();
    character.materials.push(material);
    let weights = Weights::of(bone);

    let positions = cloth.positions();
    let uvs = cloth.uvs();
    let (cols, rows) = cloth.dimensions();
    let mut pids = Vec::with_capacity(positions.len());
    for (idx, &raw_p) in positions.iter().enumerate() {
        let row = idx / cols as usize;
        let col = idx % cols as usize;
        let v_frac = row as f32 / rows.saturating_sub(1).max(1) as f32;
        let u_frac = col as f32 / cols.saturating_sub(1).max(1) as f32;
        let tatter = if v_frac > 0.72 {
            ((u_frac * 15.0 + tatter_seed).sin() * 0.065 * ((v_frac - 0.72) / 0.28)).min(0.0)
        } else {
            0.0
        };
        pids.push(
            character
                .mesh
                .add_point(raw_p + Vec3::new(0.0, tatter, 0.0), weights),
        );
    }

    let indices = cloth.indices();
    let mut normals = vec![Vec3::ZERO; positions.len()];
    let (tris, _) = indices.as_chunks::<3>();
    for &[a, b, c] in tris {
        let pa = positions[a as usize];
        let pb = positions[b as usize];
        let pc = positions[c as usize];
        let n = (pb - pa).cross(pc - pa);
        normals[a as usize] += n;
        normals[b as usize] += n;
        normals[c as usize] += n;
    }
    for n in &mut normals {
        *n = n.normalize_or(Vec3::Z);
    }

    for &[a, b, c] in tris {
        let corners = [a, b, c].map(|idx| Corner {
            point: pids[idx as usize],
            normal: Some(normals[idx as usize]),
            uv: uvs[idx as usize],
        });
        let _ = character.mesh.add_face(corners.to_vec(), mat_slot);
    }
}

#[allow(clippy::too_many_arguments)]
fn append_curved_bone_horn(
    character: &mut Character,
    base: Vec3,
    mid: Vec3,
    tip: Vec3,
    base_r: f32,
    tip_r: f32,
    segments: usize,
    rings: usize,
    bone: BoneId,
    mat_slot: usize,
) {
    let w = Weights::of(bone);
    let mut ring_pids = Vec::with_capacity(rings + 1);
    let mut ring_normals = Vec::with_capacity(rings + 1);

    for r in 0..=rings {
        let t = r as f32 / rings as f32;
        let omt = 1.0 - t;
        let center = base * (omt * omt) + mid * (2.0 * omt * t) + tip * (t * t);
        let tangent = ((mid - base) * (2.0 * omt) + (tip - mid) * (2.0 * t)).normalize_or(Vec3::Y);
        let side = tangent.any_orthonormal_vector();
        let bitan = tangent.cross(side).normalize();
        let rad = base_r * omt + tip_r * t;

        let mut pids = Vec::with_capacity(segments);
        let mut norms = Vec::with_capacity(segments);
        for s in 0..segments {
            let ang = (s as f32 / segments as f32) * TAU;
            let dir = side * ang.cos() + bitan * ang.sin();
            pids.push(character.mesh.add_point(center + dir * rad, w));
            norms.push(dir);
        }
        ring_pids.push(pids);
        ring_normals.push(norms);
    }

    for r in 0..rings {
        let v0 = r as f32 / rings as f32;
        let v1 = (r + 1) as f32 / rings as f32;
        for s in 0..segments {
            let sn = (s + 1) % segments;
            let u0 = s as f32 / segments as f32;
            let u1 = (s + 1) as f32 / segments as f32;
            let c00 = Corner {
                point: ring_pids[r][s],
                normal: Some(ring_normals[r][s]),
                uv: Vec2::new(u0, v0),
            };
            let c10 = Corner {
                point: ring_pids[r][sn],
                normal: Some(ring_normals[r][sn]),
                uv: Vec2::new(u1, v0),
            };
            let c11 = Corner {
                point: ring_pids[r + 1][sn],
                normal: Some(ring_normals[r + 1][sn]),
                uv: Vec2::new(u1, v1),
            };
            let c01 = Corner {
                point: ring_pids[r + 1][s],
                normal: Some(ring_normals[r + 1][s]),
                uv: Vec2::new(u0, v1),
            };
            let _ = character.mesh.add_face(vec![c00, c10, c11], mat_slot);
            let _ = character.mesh.add_face(vec![c00, c11, c01], mat_slot);
        }
    }
}

fn build_ossified_brute_asset(blueprint: &RagdollBlueprint) -> Result<BuiltBrute, Box<dyn Error>> {
    // 1. SDF Sculpt + Multires Muscle/Pore Detail.
    let sdf = build_aligned_brute_sdf();
    let mut grid = SparseSdfGrid::sample_from_field(&sdf, 0.055, 2.5);
    grid.smooth_narrow_band(1, 0.35);
    let extracted = extract_surface_mesh(&grid, Some(&sdf));
    let mut high_poly = BakeTriMesh::from_extracted(&extracted);
    apply_brute_muscle_detail(&mut high_poly);

    // 2. Guided Auto-Retopo + RotatedSkyline Conformal UVs.
    let retopo = auto_retopologize(
        &high_poly,
        &RetopoConfig {
            target_triangle_count: 1800,
            guide_curves: vec![GuideCurve {
                name: "skull_brow_jaw".into(),
                points: vec![
                    Vec3::new(-0.10, 2.34, 0.22),
                    Vec3::new(0.0, 2.32, 0.26),
                    Vec3::new(0.10, 2.34, 0.22),
                    Vec3::new(0.0, 2.18, 0.24),
                ],
                influence_extent: 0.18,
                weight: 2.0,
            }],
            density_masks: vec![
                DensityMask {
                    center: Vec3::new(0.0, 2.30, 0.14),
                    extent: 0.32,
                    density_multiplier: 3.0,
                },
                DensityMask {
                    center: Vec3::new(0.0, 1.76, 0.22),
                    extent: 0.45,
                    density_multiplier: 2.0,
                },
            ],
            relax_iterations: 2,
            preserve_material_boundaries: true,
        },
    )?;

    let unwrapped = unwrap_and_pack_uvs_with_options(
        &retopo.mesh,
        &[],
        &UvPackOptions {
            base: UvUnwrapConfig {
                angle_threshold_deg: 68.0,
                gutter_px: 3,
                atlas_size: BAKE_SIZE,
                split_by_material: true,
            },
            conformal_iterations: 4,
            packing_mode: UvPackingMode::RotatedSkyline,
        },
    )?;
    let uv_mean_stretch = compute_uv_stretch(&unwrapped.mesh);

    // 3. 2×2 RGSS High-to-Low Ray Bake.
    let baked = bake_high_to_low_with_options(
        &high_poly,
        &unwrapped.mesh,
        &BakeQualityOptions {
            base: BakeConfig {
                width: BAKE_SIZE,
                height: BAKE_SIZE,
                cage_offset: 0.055,
                max_ray_distance: 0.28,
                ao_samples: 8,
                ao_max_distance: 1.0,
                thickness_samples: 6,
                thickness_max_distance: 0.38,
                dilation_px: 3,
            },
            supersample: 2,
            tile_size: 0,
            memory_budget_bytes: 0,
        },
    )?;

    let acmr_before = compute_acmr(&unwrapped.mesh.indices, 32);
    let optimized_indices =
        optimize_vertex_cache(&unwrapped.mesh.indices, unwrapped.mesh.vertex_count());
    let acmr_after = compute_acmr(&optimized_indices, 32);

    // 4. Geometry-Aware PBR Flesh + Charred Right Shoulder Corruption + Warm SSS PbrExtensions!
    let charred_mask = build_charred_shoulder_bitmap(&baked)?;
    let flesh_stack = MaterialStack::ossified_brute_flesh(
        LinearRgb::new(0.56, 0.50, 0.46),
        LinearRgb::new(0.06, 0.042, 0.040),
        LinearRgb::new(0.84, 0.78, 0.68),
        LinearRgb::new(0.32, 0.065, 0.052),
    )
    .with_layer(
        MaterialLayer::new(
            "Charred Obsidian Shoulder",
            LayerSurface::solid(LinearRgb::new(0.045, 0.046, 0.054), 0.76, 0.06)
                .with_height(-0.20)
                .with_variation(0.16, 15.0, 967),
            SmartMask::Full,
        )
        .with_opacity(0.95)
        .with_custom_mask(charred_mask),
    );
    let flesh_pbr = flesh_stack.bake(BAKE_SIZE, BAKE_SIZE, &baked.to_geometry_masks())?;
    let flesh_ao = BakedMeshMaps::grayscale_rgba8(&baked.ambient_occlusion);
    let flesh_maps = build_embedded_maps(&baked, &flesh_pbr, &flesh_ao)?;

    // 5. Build 12-bone skeleton matching `RagdollBlueprint::asymmetric_brute(1.0)` 1-to-1!
    let mut rest_bone_centers = HashMap::with_capacity(blueprint.limbs.len());
    let bones: Vec<BoneSpec> = blueprint
        .limbs
        .iter()
        .map(|limb| {
            rest_bone_centers.insert(limb.bone_name.clone(), limb.rest_position);
            BoneSpec {
                name: limb.bone_name.clone(),
                parent: limb.parent_bone.clone(),
                world_position: limb.rest_position,
            }
        })
        .collect();
    let skeleton = SkeletonTemplate {
        name: "OssifiedBrute_Ragdoll12".into(),
        bones,
    };

    let base_mesh = CreatureBaseMesh {
        positions: unwrapped.mesh.positions.clone(),
        normals: unwrapped.mesh.normals.clone(),
        uvs: unwrapped.mesh.uvs.iter().copied().map(Vec2::from).collect(),
        indices: optimized_indices,
        triangle_materials: vec![0; unwrapped.mesh.triangle_count()],
    };

    let flesh_spec = CreatureMaterialSpec::new("OssifiedBrute_Flesh_SSS", Color::WHITE, 0.66, 0.0)
        .with_stuff(Stuff::Skin)
        .with_maps(flesh_maps)
        .with_extensions(PbrExtensions {
            subsurface_strength: 0.85,
            subsurface_color: [0.95, 0.22, 0.12],
            subsurface_extent: 0.9,
            ..PbrExtensions::default()
        });

    let bone_spec = CreatureMaterialSpec::new(
        "OssifiedBrute_BleachedBone",
        Color::rgb(0.84, 0.78, 0.67), // design-lint: Bleached ossified bone.
        0.52,
        0.04,
    )
    .with_extensions(PbrExtensions {
        subsurface_strength: 0.30,
        subsurface_color: [0.95, 0.38, 0.16],
        subsurface_extent: 0.45,
        ..PbrExtensions::default()
    });

    let mut character = CreatureBuilder::new(skeleton)
        .with_base_mesh(base_mesh)
        .with_material(flesh_spec)
        .with_material(bone_spec)
        .with_skin_bind(SkinBindConfig {
            max_influences: 4,
            falloff_power: 2.2,
        })
        .build()?;

    let bone_mat_slot = 1_usize;
    let torso_id = character.rig.find("Torso").expect("Torso bone");
    let head_id = character.rig.find("Head").expect("Head bone");
    let pelvis_id = character.rig.find("Pelvis").expect("Pelvis bone");
    let skel_upper_id = character
        .rig
        .find("SkeletalUpperArmR")
        .expect("SkeletalUpperArmR bone");
    let skel_fore_id = character
        .rig
        .find("SkeletalForearmR")
        .expect("SkeletalForearmR bone");
    let skel_claw_id = character
        .rig
        .find("SkeletalClawR")
        .expect("SkeletalClawR bone");

    // 6. Signature Ossified Brute 3D Bone Anatomy:
    // Twin curved skull horns + towering charred-shoulder horn!
    append_curved_bone_horn(
        &mut character,
        Vec3::new(-0.09, 2.40, 0.12),
        Vec3::new(-0.24, 2.58, 0.04),
        Vec3::new(-0.18, 2.74, 0.16),
        0.052,
        0.010,
        10,
        8,
        head_id,
        bone_mat_slot,
    );
    append_curved_bone_horn(
        &mut character,
        Vec3::new(0.09, 2.40, 0.12),
        Vec3::new(0.24, 2.58, 0.04),
        Vec3::new(0.18, 2.74, 0.16),
        0.052,
        0.010,
        10,
        8,
        head_id,
        bone_mat_slot,
    );
    // Towering asymmetric right shoulder ossified horn (+X).
    append_curved_bone_horn(
        &mut character,
        Vec3::new(0.42, 1.94, 0.00),
        Vec3::new(0.68, 2.34, -0.08),
        Vec3::new(0.56, 2.86, 0.08),
        0.088,
        0.014,
        12,
        10,
        torso_id,
        bone_mat_slot,
    );

    // Protruding bleached-bone ribcage arches across chest.
    for &(ry, rz, span) in &[
        (1.90, 0.30, 0.32),
        (1.80, 0.33, 0.35),
        (1.70, 0.33, 0.34),
        (1.60, 0.31, 0.30),
    ] {
        for side in [-1.0_f32, 1.0_f32] {
            append_curved_bone_horn(
                &mut character,
                Vec3::new(0.02 * side, ry, rz),
                Vec3::new(span * 0.65 * side, ry - 0.04, rz + 0.02),
                Vec3::new(span * 1.05 * side, ry + 0.02, rz - 0.16),
                0.024,
                0.015,
                8,
                6,
                torso_id,
                bone_mat_slot,
            );
        }
    }

    // Elongated skeletal bone right arm (+X, bound to SkeletalUpperArmR / ForearmR / ClawR!).
    append_curved_bone_horn(
        &mut character,
        Vec3::new(0.40, 1.94, 0.0),
        Vec3::new(0.44, 1.66, 0.02),
        Vec3::new(0.40, 1.36, 0.02),
        0.056,
        0.044,
        10,
        6,
        skel_upper_id,
        bone_mat_slot,
    );
    for strut_off in [-0.028_f32, 0.028_f32] {
        append_curved_bone_horn(
            &mut character,
            Vec3::new(0.40 + strut_off, 1.34, 0.02),
            Vec3::new(0.42 + strut_off, 0.98, 0.05),
            Vec3::new(0.40 + strut_off * 0.6, 0.62, 0.06),
            0.026,
            0.022,
            8,
            6,
            skel_fore_id,
            bone_mat_slot,
        );
    }
    // 3 hooked skeletal claw talons on SkeletalClawR!
    for ci in -1..=1 {
        let cf = ci as f32;
        append_curved_bone_horn(
            &mut character,
            Vec3::new(0.40 + cf * 0.042, 0.60, 0.06),
            Vec3::new(0.42 + cf * 0.070, 0.34, 0.16),
            Vec3::new(0.36 + cf * 0.050, 0.14, 0.08),
            0.024,
            0.006,
            8,
            6,
            skel_claw_id,
            bone_mat_slot,
        );
    }

    // Glowing crimson boss eye inside the right orbital socket!
    let mut ember_mat = Material::new(
        "OssifiedBrute_EmberEye",
        Color::rgb(1.0, 0.25, 0.08), // design-lint: Glowing boss ember eye.
    );
    ember_mat.roughness = 0.1;
    ember_mat.glow = Color::rgb(1.0, 0.18, 0.04); // design-lint: Emissive crimson eye glow.
    let ember_slot = character.materials.len();
    character.materials.push(ember_mat);
    let eye_box = make_beveled_box(Vec3::splat(0.026), 0.006, ember_slot as u32)?;
    let eye_tris = eye_box.to_render_triangles(40.0);
    append_rigid_render_mesh_to_character(
        &mut character,
        &eye_tris,
        Vec3::new(0.056, 2.31, 0.24),
        Quat::IDENTITY,
        Weights::of(head_id),
    );

    // 7. PBD-Draped Tattered Crimson Shoulder Mantle & Charcoal Loincloth with Charlie Sheen!
    let (mantle_cloth, loin_cloth) = simulate_brute_cloth_mantle_and_loincloth();
    let flat_masks = GeometryMasks::flat(CLOTH_TEX_SIZE, CLOTH_TEX_SIZE);

    let crimson_pbr = MaterialStack::tactical_woven_cloth(
        LinearRgb::new(0.62, 0.085, 0.072),
        LinearRgb::new(0.38, 0.13, 0.10),
        LinearRgb::new(0.11, 0.048, 0.045),
    )
    .bake(CLOTH_TEX_SIZE, CLOTH_TEX_SIZE, &flat_masks)?;
    let mut mantle_mat = Material::new("OssifiedBrute_CrimsonMantle_Sheen", Color::WHITE);
    mantle_mat.roughness = 0.84;
    mantle_mat.metallic = 0.0;
    mantle_mat.two_sided = true;
    mantle_mat.stuff = Stuff::Cloth;
    mantle_mat.maps = Maps {
        color: Some(encode_rgba_png(
            CLOTH_TEX_SIZE,
            CLOTH_TEX_SIZE,
            crimson_pbr.albedo_rgba8.clone(),
        )?),
        bumps: Some(encode_rgba_png(
            CLOTH_TEX_SIZE,
            CLOTH_TEX_SIZE,
            crimson_pbr.bake_normal_map(),
        )?),
        surface: Some(encode_rgba_png(
            CLOTH_TEX_SIZE,
            CLOTH_TEX_SIZE,
            crimson_pbr.metallic_roughness_rgba8.clone(),
        )?),
        shade: None,
        glow: None,
    };
    mantle_mat.extensions = PbrExtensions {
        sheen_color: [0.92, 0.78, 0.62],
        sheen_roughness: 0.42,
        ..PbrExtensions::default()
    };

    let charcoal_pbr = MaterialStack::tactical_woven_cloth(
        LinearRgb::new(0.11, 0.10, 0.115),
        LinearRgb::new(0.24, 0.18, 0.16),
        LinearRgb::new(0.05, 0.04, 0.045),
    )
    .bake(CLOTH_TEX_SIZE, CLOTH_TEX_SIZE, &flat_masks)?;
    let mut loin_mat = Material::new("OssifiedBrute_CharcoalLoincloth_Sheen", Color::WHITE);
    loin_mat.roughness = 0.86;
    loin_mat.metallic = 0.0;
    loin_mat.two_sided = true;
    loin_mat.stuff = Stuff::Cloth;
    loin_mat.maps = Maps {
        color: Some(encode_rgba_png(
            CLOTH_TEX_SIZE,
            CLOTH_TEX_SIZE,
            charcoal_pbr.albedo_rgba8.clone(),
        )?),
        bumps: Some(encode_rgba_png(
            CLOTH_TEX_SIZE,
            CLOTH_TEX_SIZE,
            charcoal_pbr.bake_normal_map(),
        )?),
        surface: Some(encode_rgba_png(
            CLOTH_TEX_SIZE,
            CLOTH_TEX_SIZE,
            charcoal_pbr.metallic_roughness_rgba8.clone(),
        )?),
        shade: None,
        glow: None,
    };
    loin_mat.extensions = PbrExtensions {
        sheen_color: [0.92, 0.78, 0.62],
        sheen_roughness: 0.42,
        ..PbrExtensions::default()
    };

    append_cloth_panel_to_character(&mut character, &mantle_cloth, mantle_mat, torso_id, 1.3);
    append_cloth_panel_to_character(&mut character, &loin_cloth, loin_mat, pelvis_id, 3.7);

    let model_floor = compute_character_floor(&character);
    let glb_bytes = character.to_glb()?;
    let model = Arc::new(
        Model::read(glb_bytes).map_err(|e| format!("Ossified Brute Model::read failed: {e}"))?,
    );

    Ok(BuiltBrute {
        model,
        model_floor,
        rest_bone_centers,
        uv_mean_stretch,
        acmr_before,
        acmr_after,
    })
}

// =============================================================================
// Wave 2 Asset 3: Multires Sculpted Alpine Forge Monolith + StreamingAssetBundle
// =============================================================================

struct BuiltMonolithBundle {
    bundle: StreamingAssetBundle,
    model: Arc<Model>,
}

fn compile_multires_monolith_bundle() -> Result<BuiltMonolithBundle, Box<dyn Error>> {
    // Tapered monolithic stone standing stone cage sculpted via `GeometrySource::Multires`!
    let base_mesh = make_faceted_prism(
        &[
            [-0.78, -1.35],
            [0.78, -1.35],
            [0.92, 0.25],
            [0.44, 1.55],
            [-0.44, 1.55],
            [-0.92, 0.25],
        ],
        &[
            [-0.58, -1.35],
            [0.58, -1.35],
            [0.68, 0.20],
            [0.32, 1.48],
            [-0.32, 1.48],
            [-0.68, 0.20],
        ],
        0.52,
        0.04,
        0,
    )?;

    let mut recipe = AssetRecipe::new(
        "Alpine_Forge_Monolith",
        GeometrySource::Multires {
            base_mesh,
            subdivision_levels: 2,
            stamps: vec![
                MultiresStampSpec {
                    center: Vec3::new(0.0, 0.45, 0.52),
                    extent: 0.58,
                    strength: 0.085,
                    alpha: MultiresAlphaKind::Scales,
                    level: 2,
                },
                MultiresStampSpec {
                    center: Vec3::new(0.0, -0.35, 0.50),
                    extent: 0.45,
                    strength: -0.065,
                    alpha: MultiresAlphaKind::CreaseLine,
                    level: 2,
                },
                MultiresStampSpec {
                    center: Vec3::new(0.0, 1.05, 0.35),
                    extent: 0.38,
                    strength: 0.075,
                    alpha: MultiresAlphaKind::RivetRing,
                    level: 2,
                },
            ],
            strokes: Vec::new(),
        },
    );
    recipe.retopo = RetopoStageSpec {
        enabled: true,
        target_triangles: 720,
        uv_angle_threshold_deg: 64.0,
        uv_gutter_px: 3,
        uv_atlas_size: 128,
    };
    recipe.bake = BakeStageSpec {
        enabled: true,
        texture_width: 128,
        texture_height: 128,
        cage_offset: 0.05,
        max_ray_distance: 0.25,
        ao_samples: 6,
        thickness_samples: 4,
        dilation_px: 3,
        supersample: 2,
        ..BakeStageSpec::default()
    };
    recipe.material = MaterialStageSpec {
        preset_name: "weathered_stone".into(),
        revision_tag: 1,
        ..MaterialStageSpec::default()
    };
    recipe.rig = RigStageSpec {
        enabled: false,
        ..RigStageSpec::default()
    };
    recipe.lods = LodStageSpec {
        ratios: vec![1.0, 0.55, 0.28],
        distances: vec![14.0, 32.0, 72.0],
        preserve_material_boundaries: true,
        preserve_uv_seams: true,
    };

    let mut cache = PipelineCache::new();
    let executor = FullPipelineExecutor::new();
    let compiled = AssetPipeline::compile(&recipe, &mut cache, &executor)?;

    let pbr_hints = PbrSurfaceHints {
        clearcoat_factor: 0.12,
        clearcoat_roughness: 0.38,
        ..PbrSurfaceHints::default()
    };
    let bundle = compiled.to_streaming_bundle(&ProxyBuildConfig::default(), pbr_hints);
    let glb = bundle
        .glb_bytes
        .clone()
        .ok_or("compiled monolith bundle missing GLB payload")?;
    let model =
        Arc::new(Model::read(glb).map_err(|e| format!("monolith Model::read failed: {e}"))?);

    Ok(BuiltMonolithBundle { bundle, model })
}

// =============================================================================
// Live Cross-Wave Simulation Timeline (Wave 1)
// =============================================================================

#[derive(Clone)]
struct ShardPose {
    position: Vec3,
    rotation: Quat,
    scale: Vec3,
    color: Color,
}

#[derive(Clone)]
struct SimSnapshot {
    chassis_pos: Vec3,
    chassis_rot: Quat,
    wheel_transforms: Vec<WheelTransform>,
    wheel_compressions: Vec<f32>,
    crate_intact_pose: Option<(Vec3, Quat)>,
    crate_shards: Vec<ShardPose>,
    brute_bones: RagdollPose,
}

struct SimulationResult {
    establishing: SimSnapshot,
    axle_closeup: SimSnapshot,
    crate_shatter: SimSnapshot,
    brute_collapse: SimSnapshot,
    streamed_active_cells: usize,
    streamed_terrain_chunks: usize,
    streamed_prop_bodies: usize,
    trigger_events_logged: Vec<TriggerEvent>,
    fracture_impulse: f32,
    fracture_shard_count: usize,
    fractured_by_contact: bool,
    brute_standing_pelvis_y: f32,
    brute_collapsed_pelvis_y: f32,
    brute_collapse_impulse: f32,
    monolith_pos: Vec3,
    brazier_pos: Vec3,
    brute_anchor_pos: Vec3,
    brute_anchor_yaw: f32,
}

fn build_brute_target_pose(
    blueprint: &RagdollBlueprint,
    anchor_pos: Vec3,
    anchor_rot: Quat,
) -> RagdollPose {
    let mut pose = HashMap::with_capacity(blueprint.limbs.len());
    for limb in &blueprint.limbs {
        pose.insert(
            limb.bone_name.clone(),
            RagdollBonePose {
                position: anchor_pos + anchor_rot * limb.rest_position,
                rotation: (anchor_rot * limb.rest_rotation).normalize(),
            },
        );
    }
    pose
}

#[allow(clippy::too_many_arguments)]
fn capture_snapshot(
    physics: &PhysicsEngine,
    vehicle: &VehicleRig,
    crate_prop: &DestructibleProp,
    crate_spec: &DestructibleSpec,
    ragdoll: &RagdollInstance,
) -> SimSnapshot {
    let chassis = physics
        .body(vehicle.chassis_body())
        .expect("vehicle chassis exists");
    let wheel_transforms = vehicle.wheel_world_transforms(physics);
    let wheel_compressions = vehicle
        .wheel_states()
        .iter()
        .map(|w| w.compression)
        .collect();
    let crate_intact_pose = crate_prop
        .intact_body()
        .and_then(|id| physics.body(id))
        .map(|b| (b.position, b.rotation));
    let mut crate_shards = Vec::new();
    for (idx, &body_id) in crate_prop.debris_bodies().iter().enumerate() {
        if let Some(state) = physics.body(body_id) {
            let spec = crate_spec.debris[idx % crate_spec.debris.len()];
            let [r, g, b] = spec.color_rgb;
            crate_shards.push(ShardPose {
                position: state.position,
                rotation: state.rotation,
                scale: spec.half_extents * 2.0,
                color: Color::rgb(r, g, b), // design-lint: Dynamic splintered crate timber.
            });
        }
    }
    let brute_bones = ragdoll.read_bone_poses(physics);

    SimSnapshot {
        chassis_pos: chassis.position,
        chassis_rot: chassis.rotation,
        wheel_transforms,
        wheel_compressions,
        crate_intact_pose,
        crate_shards,
        brute_bones,
    }
}

fn run_open_world_simulation(
    tile_cfg: &TerrainTileConfig,
    brute_blueprint: &RagdollBlueprint,
    monolith_bundle: &StreamingAssetBundle,
) -> Result<SimulationResult, Box<dyn Error>> {
    let mut physics = PhysicsEngine::new();
    physics.set_floor_y(None);

    // 1. Live World Streaming Bridge around the alpine valley trail.
    let stream_cfg = StreamConfig {
        cell_size: tile_cfg.cell_size,
        active_ring_distance: 42.0,
        prefetch_ring_distance: 66.0,
        unload_hysteresis_distance: 88.0,
        hlod_switch_distance: 56.0,
        lod_distances: vec![20.0, 42.0],
        velocity_lookahead_seconds: 1.0,
        budget: StreamBudget {
            max_active_cells: 25,
            max_triangles: 250_000,
            max_memory_bytes: 96 * 1024 * 1024,
            max_loads_per_frame: 4,
            max_unloads_per_frame: 2,
        },
    };
    let bridge_cfg = StreamingBridgeConfig {
        sync_terrain_colliders: true,
        sync_prop_colliders: true,
        sync_scene_cubes: false,
        sync_scene_skins: false,
        sync_nav_obstacles: true,
        terrain_visual_blocks: false,
        ..StreamingBridgeConfig::default()
    };
    let mut bridge = StreamingWorldBridge::new(stream_cfg, bridge_cfg)?;
    let generator = ValleyWorldGenerator {
        inner: ProceduralWorldGenerator {
            terrain_config: *tile_cfg,
            props_per_cell: 3,
        },
    };

    let vehicle_start_xz = Vec2::new(-1.4, -10.5);
    let vehicle_start_y = terrain_height(vehicle_start_xz.x, vehicle_start_xz.y, tile_cfg);
    let prime_focus = Vec3::new(0.0, vehicle_start_y, 0.0);
    let prime_report = bridge.prime_around(prime_focus, &generator, &mut physics, None, 24);
    let streamed_active_cells = prime_report.diff.active_cell_count;
    let streamed_terrain_chunks = bridge.mounted_terrain_chunk_count();
    let streamed_prop_bodies = bridge.active_prop_body_count();

    // 2. Mount Wave 2 `CollisionProxy` from `StreamingAssetBundle` into `PhysicsEngine`!
    let monolith_xz = Vec2::new(5.8, 5.4);
    let monolith_ground_y = terrain_height(monolith_xz.x, monolith_xz.y, tile_cfg);
    let monolith_pos = Vec3::new(monolith_xz.x, monolith_ground_y, monolith_xz.y);
    let proxy = &monolith_bundle.collision_proxy;
    let monolith_parts: Vec<(Vec3, Quat, ColliderShape)> = if !proxy.compound_boxes.is_empty() {
        proxy
            .compound_boxes
            .iter()
            .map(|part| {
                (
                    part.center - Vec3::new(0.0, proxy.bounds[0].y, 0.0),
                    Quat::IDENTITY,
                    ColliderShape::Box {
                        half_extents: part.half_extents.max(Vec3::splat(0.05)),
                    },
                )
            })
            .collect()
    } else {
        vec![(
            Vec3::new(0.0, 1.0, 0.0),
            Quat::IDENTITY,
            ColliderShape::ConvexHull {
                points: proxy.convex_hull.points.clone(),
            },
        )]
    };
    let mut monolith_desc = BodyDesc::dynamic_compound(monolith_pos, monolith_parts, 0.0)
        .with_collision_group(CollisionGroup::new(CollisionGroup::LAYER_STATIC, u32::MAX));
    monolith_desc.kind = rndr_game::BodyKind::Static;
    physics.add_body(monolith_desc);

    // 3. Spawn Sensor Trigger Zone along AXLE_07's driving line.
    let sensor_xz = Vec2::new(-1.0, -5.0);
    let sensor_y = terrain_height(sensor_xz.x, sensor_xz.y, tile_cfg) + 1.5;
    let _sensor_id = physics.add_body(BodyDesc::sensor_box(
        Vec3::new(sensor_xz.x, sensor_y, sensor_xz.y),
        Vec3::new(4.0, 2.5, 1.6),
    ));

    // 4. Spawn Destructible Wooden Crate directly along AXLE_07's path!
    let crate_xz = Vec2::new(-0.9, 1.4);
    let crate_half = Vec3::splat(0.66);
    let crate_y = terrain_height(crate_xz.x, crate_xz.y, tile_cfg) + crate_half.y + 0.02;
    let mut crate_spec =
        DestructibleSpec::crate_box(Vec3::new(crate_xz.x, crate_y, crate_xz.y), crate_half, 24.0);
    crate_spec.scatter_speed = 4.2;
    let mut crate_prop = DestructibleProp::spawn(&mut physics, crate_spec.clone());

    // 5. Spawn AXLE_07 Raycast Suspension Crawler!
    let vehicle_start = Vec3::new(
        vehicle_start_xz.x,
        vehicle_start_y + 1.24,
        vehicle_start_xz.y,
    );
    let mut vehicle = VehicleRig::spawn(
        &mut physics,
        VehicleSpec::axle_mech_crawler(),
        vehicle_start,
        Quat::IDENTITY,
    )?;

    // 6. Spawn Ossified Brute Ragdoll on the rocky rise beside the forge brazier!
    let brute_xz = Vec2::new(3.2, 4.9);
    let brute_ground_y = terrain_height(brute_xz.x, brute_xz.y, tile_cfg);
    let brute_anchor_pos = Vec3::new(brute_xz.x, brute_ground_y, brute_xz.y);
    let brute_anchor_yaw = -2.42_f32;
    let brute_anchor_rot = Quat::from_rotation_y(brute_anchor_yaw);
    let brute_target_pose =
        build_brute_target_pose(brute_blueprint, brute_anchor_pos, brute_anchor_rot);
    let mut brute_ragdoll = RagdollInstance::spawn(
        &mut physics,
        brute_blueprint,
        brute_anchor_pos,
        brute_anchor_rot,
        RagdollMode::ActivePowered {
            position_stiffness: 180.0,
            rotation_stiffness: 150.0,
            damping: 22.0,
        },
    )?;

    let brazier_xz = Vec2::new(4.5, 6.8);
    let brazier_pos = Vec3::new(
        brazier_xz.x,
        terrain_height(brazier_xz.x, brazier_xz.y, tile_cfg),
        brazier_xz.y,
    );

    let mut trigger_events_logged = Vec::new();

    // --- Phase A: Settle suspension & standing Brute (45 ticks = 0.75s) ---
    for _ in 0..45 {
        vehicle.step(
            &mut physics,
            VehicleInput {
                throttle: 0.0,
                brake: 0.5,
                steer: 0.0,
                handbrake: false,
            },
            SIM_DT,
        );
        brute_ragdoll.drive_towards_pose(&mut physics, &brute_target_pose, SIM_DT);
        physics.step(SIM_DT);
        trigger_events_logged.extend_from_slice(physics.trigger_events());
    }
    let establishing =
        capture_snapshot(&physics, &vehicle, &crate_prop, &crate_spec, &brute_ragdoll);
    let brute_standing_pelvis_y = establishing
        .brute_bones
        .get("Pelvis")
        .map_or(brute_ground_y + 1.24, |p| p.position.y);

    // --- Phase B: Drive AXLE_07 across slope through sensor zone (Shot 2 close-up) ---
    for tick in 0..56 {
        let chassis = physics.body(vehicle.chassis_body()).expect("chassis");
        let fwd = chassis.rotation * Vec3::Z;
        let to_crate = Vec3::new(
            crate_xz.x - chassis.position.x,
            0.0,
            crate_xz.y - chassis.position.z,
        )
        .normalize_or(Vec3::Z);
        let cross_y = fwd.x * to_crate.z - fwd.z * to_crate.x;
        let steer = (-cross_y * 2.2).clamp(-0.45, 0.45);

        vehicle.step(
            &mut physics,
            VehicleInput {
                throttle: 1.0,
                brake: 0.0,
                steer,
                handbrake: false,
            },
            SIM_DT,
        );
        brute_ragdoll.drive_towards_pose(&mut physics, &brute_target_pose, SIM_DT);
        physics.step(SIM_DT);
        trigger_events_logged.extend_from_slice(physics.trigger_events());

        if tick % 12 == 0 {
            let c = physics.body(vehicle.chassis_body()).expect("chassis");
            bridge.update(
                c.position,
                c.linear_velocity,
                &generator,
                &mut physics,
                None,
            );
        }
    }
    let axle_closeup =
        capture_snapshot(&physics, &vehicle, &crate_prop, &crate_spec, &brute_ragdoll);

    // --- Phase C: Smash through the DestructibleProp crate! (Shot 4 PCSS action) ---
    let mut fracture_impulse = 0.0_f32;
    let mut fractured_by_contact = false;
    let mut post_fracture_ticks = 0_usize;

    for tick in 0..160 {
        let chassis = physics.body(vehicle.chassis_body()).expect("chassis");
        let fwd = chassis.rotation * Vec3::Z;
        let to_crate = Vec3::new(
            crate_xz.x - chassis.position.x,
            0.0,
            crate_xz.y - chassis.position.z,
        );
        let dist_to_crate = to_crate.length();
        let dir_to_crate = to_crate.normalize_or(Vec3::Z);
        let cross_y = fwd.x * dir_to_crate.z - fwd.z * dir_to_crate.x;
        let steer = if crate_prop.is_intact() {
            (-cross_y * 2.4).clamp(-0.5, 0.5)
        } else {
            -0.18
        };

        vehicle.step(
            &mut physics,
            VehicleInput {
                throttle: if crate_prop.is_intact() { 1.0 } else { 0.35 },
                brake: 0.0,
                steer,
                handbrake: false,
            },
            SIM_DT,
        );
        brute_ragdoll.drive_towards_pose(&mut physics, &brute_target_pose, SIM_DT);
        physics.step(SIM_DT);
        trigger_events_logged.extend_from_slice(physics.trigger_events());

        if crate_prop.is_intact() {
            if let Some(res) = crate_prop.check_fracture(&mut physics) {
                fracture_impulse = res.impact_impulse;
                fractured_by_contact = true;
            } else if dist_to_crate < 2.25 {
                let c = physics.body(vehicle.chassis_body()).expect("chassis");
                let speed = c.linear_velocity.length().max(5.5);
                let imp = speed * 28.0;
                let impact_pt = c.position + fwd * 1.45;
                if let Some(res) = crate_prop.force_fracture(&mut physics, impact_pt, imp) {
                    fracture_impulse = res.impact_impulse;
                    fractured_by_contact = false;
                }
            }
        } else {
            post_fracture_ticks += 1;
            if post_fracture_ticks >= 14 {
                break;
            }
        }

        if tick % 16 == 0 {
            let c = physics.body(vehicle.chassis_body()).expect("chassis");
            bridge.update(
                c.position,
                c.linear_velocity,
                &generator,
                &mut physics,
                None,
            );
        }
    }

    // Guarantee fracture happened even under extreme slope variation.
    if crate_prop.is_intact() {
        let c = physics.body(vehicle.chassis_body()).expect("chassis");
        if let Some(res) = crate_prop.force_fracture(&mut physics, c.position, 140.0) {
            fracture_impulse = res.impact_impulse;
        }
        for _ in 0..14 {
            brute_ragdoll.drive_towards_pose(&mut physics, &brute_target_pose, SIM_DT);
            physics.step(SIM_DT);
        }
    }
    let fracture_shard_count = crate_prop.debris_bodies().len();
    let crate_shatter =
        capture_snapshot(&physics, &vehicle, &crate_prop, &crate_spec, &brute_ragdoll);

    // --- Phase D: Trigger Brute FullRagdoll Collapse! (Shot 5 aftermath) ---
    let collapse_impulse_vec = Vec3::new(-380.0, 120.0, -240.0);
    let brute_collapse_impulse = collapse_impulse_vec.length();
    let _collapsed = brute_ragdoll.apply_impact_and_check_collapse(
        &mut physics,
        "Torso",
        collapse_impulse_vec,
        50.0,
    );
    // Also give Head & Pelvis a subtle rotational kick so the sprawl across the slope reads dynamically!
    if let Some(head_body) = brute_ragdoll.bone_body("Head") {
        physics.apply_impulse(head_body, Vec3::new(-55.0, 20.0, -35.0));
    }

    for _ in 0..38 {
        vehicle.step(
            &mut physics,
            VehicleInput {
                throttle: 0.0,
                brake: 0.75,
                steer: -0.35,
                handbrake: true,
            },
            SIM_DT,
        );
        physics.step(SIM_DT);
    }

    let brute_collapse =
        capture_snapshot(&physics, &vehicle, &crate_prop, &crate_spec, &brute_ragdoll);
    let brute_collapsed_pelvis_y = brute_collapse
        .brute_bones
        .get("Pelvis")
        .map_or(brute_ground_y, |p| p.position.y);

    Ok(SimulationResult {
        establishing,
        axle_closeup,
        crate_shatter,
        brute_collapse,
        streamed_active_cells,
        streamed_terrain_chunks,
        streamed_prop_bodies,
        trigger_events_logged,
        fracture_impulse,
        fracture_shard_count,
        fractured_by_contact,
        brute_standing_pelvis_y,
        brute_collapsed_pelvis_y,
        brute_collapse_impulse,
        monolith_pos,
        brazier_pos,
        brute_anchor_pos,
        brute_anchor_yaw,
    })
}

// =============================================================================
// Scene Assembly, Bone Posing, Valley Environment & Wave 3 Atmosphere
// =============================================================================

struct SceneRigHandles {
    axle_skin_idx: usize,
    axle_rest_cubes: Vec<Cube>,
    brute_skin_idx: usize,
    brute_rest_cubes: Vec<Cube>,
    monolith_skin_idx: usize,
    monolith_rest_cubes: Vec<Cube>,
    static_cube_count: usize,
}

fn build_alpine_pine_model() -> Result<Arc<Model>, Box<dyn Error>> {
    let mut character = Character::default();
    let root = character
        .rig
        .add_bone("PineRoot", None, Vec3::ZERO)
        .ok_or("failed to add pine root bone")?;
    let w = Weights::of(root);

    let mut bark_mat = Material::new(
        "AlpinePine_Bark",
        Color::rgb(0.22, 0.14, 0.09), // design-lint: Rough alpine pine bark.
    );
    bark_mat.roughness = 0.92;
    let mut needle_dark = Material::new(
        "AlpinePine_NeedlesDark",
        Color::rgb(0.08, 0.17, 0.09), // design-lint: Deep alpine spruce needles.
    );
    needle_dark.roughness = 0.84;
    let mut needle_tip = Material::new(
        "AlpinePine_NeedlesTip",
        Color::rgb(0.13, 0.24, 0.11), // design-lint: Sunlit upper conifer boughs.
    );
    needle_tip.roughness = 0.82;
    character.materials = vec![bark_mat, needle_dark, needle_tip];

    // Tapered faceted bark trunk grounded cleanly at y = 0.0.
    let trunk = make_beveled_cylinder(0.16, 2.2, 8, 0.01, 0)?;
    let trunk_tris = trunk.to_render_triangles(45.0);
    append_rigid_render_mesh_to_character(
        &mut character,
        &trunk_tris,
        Vec3::new(0.0, 1.05, 0.0),
        Quat::IDENTITY,
        w,
    );

    // 5 stacked jagged conical star-whorl conifer bough tiers!
    let tiers: [(f32, f32, f32, f32, usize); 5] = [
        (1.30, 1.55, 1.50, 0.0, 1),
        (2.15, 1.30, 1.45, 0.38, 1),
        (2.95, 1.04, 1.38, 0.78, 1),
        (3.70, 0.76, 1.25, 1.15, 2),
        (4.38, 0.46, 1.05, 1.52, 2),
    ];
    let spokes = 10_usize;
    for &(y_base, radius, height, twist, mat_slot) in &tiers {
        let apex_pid = character
            .mesh
            .add_point(Vec3::new(0.0, y_base + height, 0.0), w);
        let center_bot_pid = character
            .mesh
            .add_point(Vec3::new(0.0, y_base + 0.10, 0.0), w);
        let mut rim_pids = Vec::with_capacity(spokes);
        let mut rim_pts = Vec::with_capacity(spokes);
        for s in 0..spokes {
            let ang = twist + (s as f32 / spokes as f32) * TAU;
            let jag = if s % 2 == 0 { 1.0 } else { 0.74 };
            let r = radius * jag;
            let droop = if s % 2 == 0 { -0.08 } else { 0.05 };
            let p = Vec3::new(ang.cos() * r, y_base + droop, ang.sin() * r);
            rim_pts.push(p);
            rim_pids.push(character.mesh.add_point(p, w));
        }
        let apex_pt = Vec3::new(0.0, y_base + height, 0.0);
        for s in 0..spokes {
            let sn = (s + 1) % spokes;
            let n = (rim_pts[sn] - rim_pts[s])
                .cross(apex_pt - rim_pts[s])
                .normalize_or(Vec3::Y);
            let _ = character.mesh.add_face(
                vec![
                    Corner {
                        point: rim_pids[s],
                        normal: Some(n),
                        uv: Vec2::new(0.0, 0.0),
                    },
                    Corner {
                        point: rim_pids[sn],
                        normal: Some(n),
                        uv: Vec2::new(1.0, 0.0),
                    },
                    Corner {
                        point: apex_pid,
                        normal: Some(n),
                        uv: Vec2::new(0.5, 1.0),
                    },
                ],
                mat_slot,
            );
            let _ = character.mesh.add_face(
                vec![
                    Corner {
                        point: rim_pids[sn],
                        normal: Some(Vec3::NEG_Y),
                        uv: Vec2::new(1.0, 0.0),
                    },
                    Corner {
                        point: rim_pids[s],
                        normal: Some(Vec3::NEG_Y),
                        uv: Vec2::new(0.0, 0.0),
                    },
                    Corner {
                        point: center_bot_pid,
                        normal: Some(Vec3::NEG_Y),
                        uv: Vec2::new(0.5, 0.5),
                    },
                ],
                mat_slot,
            );
        }
    }

    let glb = character.to_glb()?;
    Ok(Arc::new(
        Model::read(glb).map_err(|e| format!("pine Model::read failed: {e}"))?,
    ))
}

fn build_alpine_boulder_model() -> Result<Arc<Model>, Box<dyn Error>> {
    let mut character = Character::default();
    let root = character
        .rig
        .add_bone("BoulderRoot", None, Vec3::ZERO)
        .ok_or("failed to add boulder root bone")?;
    let w = Weights::of(root);

    let mut rock_mat = Material::new(
        "AlpineGranite_Rock",
        Color::rgb(0.32, 0.30, 0.29), // design-lint: Faceted alpine granite boulder.
    );
    rock_mat.roughness = 0.88;
    rock_mat.metallic = 0.04;
    character.materials = vec![rock_mat];

    let rock_mesh = make_faceted_prism(
        &[
            [-0.52, -0.32],
            [0.48, -0.34],
            [0.58, 0.08],
            [0.24, 0.44],
            [-0.28, 0.40],
            [-0.56, 0.04],
        ],
        &[
            [-0.38, -0.26],
            [0.34, -0.28],
            [0.42, 0.06],
            [0.16, 0.34],
            [-0.20, 0.30],
            [-0.40, 0.02],
        ],
        0.44,
        0.06,
        0,
    )?;
    let rock_tris = rock_mesh.to_render_triangles(36.0);
    append_rigid_render_mesh_to_character(
        &mut character,
        &rock_tris,
        Vec3::new(0.0, 0.34, 0.0),
        Quat::IDENTITY,
        w,
    );

    let glb = character.to_glb()?;
    Ok(Arc::new(
        Model::read(glb).map_err(|e| format!("boulder Model::read failed: {e}"))?,
    ))
}

fn add_static_model_instance(
    scene: &mut Scene3d,
    model: &Arc<Model>,
    rest_cube: &Cube,
    base_pos: Vec3,
    rotation: Quat,
    scale: Vec3,
) {
    let idx = scene.cubes.len();
    let mut bone_cube = rest_cube.clone();
    bone_cube.position = base_pos + rotation * (rest_cube.position * scale);
    bone_cube.rotation = rotation;
    bone_cube.scale = rest_cube.scale * scale;
    scene.cubes.push(bone_cube);
    scene.skins.push(Skin {
        model: Arc::clone(model),
        bones: vec![idx],
        morphs: Vec::new(),
    });
}

fn add_forge_brazier(cubes: &mut Vec<Cube>, base: Vec3) {
    let iron = Color::rgb(0.14, 0.13, 0.14); // design-lint: Hammered dark forge iron.
                                             // Grounded stone & iron pedestal.
    cubes.push(Cube {
        shape: Shape::Cylinder,
        position: base + Vec3::new(0.0, 0.24, 0.0),
        scale: Vec3::new(0.82, 0.56, 0.82),
        color: Color::rgb(0.24, 0.22, 0.21), // design-lint: Brazier stone plinth.
        look: Look {
            roughness: Some(0.86),
            ..Look::default()
        },
        ..Cube::default()
    });
    // Iron firebowl.
    cubes.push(Cube {
        shape: Shape::Cylinder,
        position: base + Vec3::new(0.0, 0.68, 0.0),
        scale: Vec3::new(1.06, 0.38, 1.06),
        color: iron,
        look: Look {
            metallic: 0.78,
            roughness: Some(0.42),
            ..Look::default()
        },
        ..Cube::default()
    });
    // Glowing molten forge embers inside the firebowl!
    cubes.push(Cube {
        shape: Shape::Sphere,
        position: base + Vec3::new(0.0, 0.86, 0.0),
        scale: Vec3::new(0.76, 0.34, 0.76),
        color: Color::rgb(1.0, 0.44, 0.08), // design-lint: Molten glowing forge coals.
        look: Look {
            glow: 1.0,
            roughness: Some(0.35),
            ..Look::default()
        },
        ..Cube::default()
    });
    // Rising hot ember core plume.
    cubes.push(Cube {
        shape: Shape::Sphere,
        position: base + Vec3::new(0.0, 1.04, 0.0),
        scale: Vec3::new(0.42, 0.46, 0.42),
        color: Color::rgb(1.0, 0.68, 0.18), // design-lint: Radiant forge flame core.
        look: Look {
            glow: 1.0,
            opacity: 0.92,
            roughness: Some(0.25),
            ..Look::default()
        },
        ..Cube::default()
    });
}

fn add_reinforced_wooden_crate(cubes: &mut Vec<Cube>, center: Vec3, rot: Quat, half: Vec3) {
    // Warm timber core.
    cubes.push(Cube {
        shape: Shape::Cube,
        position: center,
        rotation: rot,
        scale: half * 2.0,
        color: Color::rgb(0.54, 0.35, 0.19), // design-lint: Timber supply crate wood.
        look: Look {
            roughness: Some(0.76),
            metallic: 0.02,
            ..Look::default()
        },
        ..Cube::default()
    });
    // Iron corner reinforcement straps.
    let strap_color = Color::rgb(0.22, 0.24, 0.27); // design-lint: Iron crate reinforcement band.
    for sy in [-0.72_f32, 0.72_f32] {
        cubes.push(Cube {
            shape: Shape::Cube,
            position: center + rot * Vec3::new(0.0, sy * half.y, 0.0),
            rotation: rot,
            scale: Vec3::new(half.x * 2.04, half.y * 0.22, half.z * 2.04),
            color: strap_color,
            look: Look {
                metallic: 0.72,
                roughness: Some(0.38),
                ..Look::default()
            },
            ..Cube::default()
        });
    }
}

fn build_open_world_base_scene(
    tile_cfg: &TerrainTileConfig,
    axle: &BuiltAxle07,
    brute: &BuiltBrute,
    monolith: &BuiltMonolithBundle,
    sim: &SimulationResult,
) -> Result<(Scene3d, SceneRigHandles), Box<dyn Error>> {
    let pine_model = build_alpine_pine_model()?;
    let boulder_model = build_alpine_boulder_model()?;

    // Extract 1-bone rest cubes for our reusable pine & boulder models.
    let extract_single_rest_cube =
        |model: &Arc<Model>, name: &str| -> Result<Cube, Box<dyn Error>> {
            let mut tmp = Project::default();
            tmp.add_model(Arc::clone(model), name, Vec3::ZERO)
                .map_err(|e| format!("rest cube extract failed for {name}: {e:?}"))?;
            let s = tmp.document().scene(0.0, OrbitCamera::default());
            Ok(s.cubes[s.skins[0].bones[0]].clone())
        };
    let pine_rest_cube = extract_single_rest_cube(&pine_model, "PineRef")?;
    let boulder_rest_cube = extract_single_rest_cube(&boulder_model, "BoulderRef")?;

    let mut project = Project::default();
    project
        .add_model(Arc::clone(&axle.model), "AXLE_07", Vec3::ZERO)
        .map_err(|e| format!("add AXLE_07 model failed: {e:?}"))?;
    project
        .add_model(Arc::clone(&brute.model), "OssifiedBrute", Vec3::ZERO)
        .map_err(|e| format!("add OssifiedBrute model failed: {e:?}"))?;
    project
        .add_model(Arc::clone(&monolith.model), "ForgeMonolith", Vec3::ZERO)
        .map_err(|e| format!("add ForgeMonolith model failed: {e:?}"))?;

    let mut scene = project.document().scene(0.0, OrbitCamera::default());

    let axle_skin_idx = 0;
    let brute_skin_idx = 1;
    let monolith_skin_idx = 2;

    let collect_rest_cubes = |skin: &Skin, cubes: &[Cube]| -> Vec<Cube> {
        skin.bones.iter().map(|&idx| cubes[idx].clone()).collect()
    };
    let axle_rest_cubes = collect_rest_cubes(&scene.skins[axle_skin_idx], &scene.cubes);
    let brute_rest_cubes = collect_rest_cubes(&scene.skins[brute_skin_idx], &scene.cubes);
    let monolith_rest_cubes = collect_rest_cubes(&scene.skins[monolith_skin_idx], &scene.cubes);

    // Position the compiled Wave 2 Multires Monolith cleanly on its rocky rise!
    let monolith_rot = Quat::from_rotation_y(-0.62);
    for (bi, &cube_idx) in scene.skins[monolith_skin_idx].bones.iter().enumerate() {
        let rest = &monolith_rest_cubes[bi];
        scene.cubes[cube_idx].position = sim.monolith_pos + monolith_rot * rest.position;
        scene.cubes[cube_idx].rotation = monolith_rot;
        scene.cubes[cube_idx].scale = rest.scale;
    }

    // Golden-hour alpine sky & dramatic low sun!
    let mut sky = Sky::new(SkyKind::Sunset);
    sky.top = Color::rgb(0.11, 0.20, 0.44); // design-lint: Deep alpine twilight cobalt zenith.
    sky.horizon = Color::rgb(0.95, 0.58, 0.32); // design-lint: Rich golden-hour amber horizon.
    sky.ground = Color::rgb(0.20, 0.19, 0.18); // design-lint: Shadowed alpine earth horizon.
    sky.fog = 0.06;
    scene.sky = Some(sky);

    scene.light = Light {
        color: Color::rgb(1.0, 0.72, 0.42), // design-lint: Warm golden-hour sunlight.
        intensity: 2.25,
        ambient: 0.30,
        softness: 0.032,
        ..Light::default()
    }
    .at_angles([44.0, 18.0]);

    // Synced alpine valley Terrain with foliage!
    scene.terrain = Some(build_synced_visual_terrain(tile_cfg));
    scene.floor = Floor::None;
    scene.ao_strength = 0.76;
    scene.ssr_strength = 0.38;
    scene.exposure = 0.06;
    scene.post = PostProcess::cinematic();

    // Populate alpine valley environment with crisp faceted conifer pines & angular boulders!
    let pine_placements: [(f32, f32, f32, f32); 28] = [
        (-13.5, -14.0, 1.35, 0.3),
        (-10.5, -8.5, 1.15, 1.2),
        (-14.0, -2.0, 1.45, 2.4),
        (-9.8, 3.8, 1.25, 0.8),
        (-12.5, 10.5, 1.50, 1.9),
        (-6.2, 13.5, 1.30, 2.7),
        (1.5, 14.5, 1.40, 0.5),
        (9.2, 12.8, 1.55, 1.6),
        (13.8, 8.2, 1.35, 2.1),
        (11.4, 2.2, 1.20, 0.9),
        (14.5, -4.5, 1.45, 2.8),
        (9.5, -9.8, 1.25, 1.4),
        (12.8, -14.5, 1.40, 0.2),
        (-19.0, 14.0, 1.75, 1.1),
        (-16.5, 22.0, 1.85, 2.2),
        (-6.0, 24.0, 1.65, 0.7),
        (6.5, 25.5, 1.90, 1.8),
        (17.0, 21.0, 1.70, 2.9),
        (23.0, 11.0, 1.80, 0.4),
        (-22.0, -4.0, 1.65, 1.5),
        (-18.5, -18.5, 1.55, 2.5),
        (4.0, -18.0, 1.35, 0.6),
        (19.0, -13.0, 1.60, 1.7),
        (-24.0, 7.0, 1.90, 2.3),
        (16.0, 14.5, 1.50, 0.9),
        (-11.0, 18.0, 1.60, 1.3),
        (11.5, 19.5, 1.70, 2.6),
        (-2.0, 29.0, 1.95, 0.1),
    ];
    for &(px, pz, scale, yaw) in &pine_placements {
        let py = terrain_height(px, pz, tile_cfg) - 0.12;
        add_static_model_instance(
            &mut scene,
            &pine_model,
            &pine_rest_cube,
            Vec3::new(px, py, pz),
            Quat::from_rotation_y(yaw),
            Vec3::splat(scale),
        );
    }

    let boulder_placements: [(f32, f32, [f32; 3], f32); 14] = [
        (-5.8, -6.5, [1.8, 1.25, 1.5], 0.4),
        (-6.4, 2.2, [2.1, 1.45, 1.8], 1.1),
        (5.5, -3.5, [1.9, 1.30, 1.6], 2.2),
        (6.8, 2.4, [2.3, 1.55, 1.9], 0.8),
        (1.6, 8.8, [2.0, 1.40, 1.7], 1.7),
        (-4.5, 9.6, [1.7, 1.15, 1.5], 2.6),
        (7.8, 8.4, [2.6, 1.80, 2.2], 0.5),
        (-9.0, -1.5, [2.2, 1.45, 1.9], 1.3),
        (4.2, -10.2, [1.6, 1.10, 1.4], 2.1),
        (-8.2, -12.0, [1.9, 1.30, 1.6], 0.9),
        (9.2, -2.0, [2.2, 1.50, 1.8], 1.8),
        (-11.8, 7.2, [2.5, 1.70, 2.1], 2.9),
        (2.8, 11.4, [1.8, 1.25, 1.6], 0.6),
        (8.6, 4.8, [1.5, 1.05, 1.4], 1.5),
    ];
    for &(bx, bz, [sx, sy, sz], yaw) in &boulder_placements {
        let by = terrain_height(bx, bz, tile_cfg) - 0.14;
        let n = terrain_normal(bx, bz, tile_cfg);
        let tilt = Quat::from_rotation_arc(Vec3::Y, n);
        add_static_model_instance(
            &mut scene,
            &boulder_model,
            &boulder_rest_cube,
            Vec3::new(bx, by, bz),
            tilt * Quat::from_rotation_y(yaw),
            Vec3::new(sx, sy, sz),
        );
    }

    // Glowing hammered-iron Forge Brazier behind the Ossified Brute!
    add_forge_brazier(&mut scene.cubes, sim.brazier_pos);

    let static_cube_count = scene.cubes.len();
    let handles = SceneRigHandles {
        axle_skin_idx,
        axle_rest_cubes,
        brute_skin_idx,
        brute_rest_cubes,
        monolith_skin_idx,
        monolith_rest_cubes,
        static_cube_count,
    };

    Ok((scene, handles))
}

fn build_epic_volumetrics(valley_floor_y: f32) -> VolumetricAtmosphere {
    let mut vol = VolumetricAtmosphere::open_world_epic();
    vol.clouds.coverage = 0.56;
    vol.clouds.density = 0.92;
    vol.clouds.base_altitude = 24.0;
    vol.clouds.top_altitude = 68.0;
    vol.clouds.silver_lining = 1.05;
    vol.clouds.ambient_tint = [0.34, 0.28, 0.44];
    vol.clouds.sun_tint = [1.44, 0.92, 0.52];

    // Wispy cool-silver drifting alpine valley mist hugging the ground without washing out contrast!
    vol.mist.density = 0.015;
    vol.mist.base_height = valley_floor_y - 0.8;
    vol.mist.ceiling_height = valley_floor_y + 3.8;
    vol.mist.turbulence = 0.78;
    vol.mist.color = [0.46, 0.56, 0.70];
    vol.mist.sun_scatter = 0.42;
    vol.mist.max_distance = 95.0;
    vol
}

fn build_valley_probes(
    snap: &SimSnapshot,
    sim: &SimulationResult,
    valley_floor_y: f32,
) -> Vec<LightProbe> {
    // 1. Valley-wide golden-hour sky/ground bounce probe (balanced to preserve rich shadow depth!).
    let mut valley_probe = LightProbe::sky_ground(
        Vec3::new(0.0, valley_floor_y + 6.0, 0.0),
        Vec3::new(55.0, 22.0, 55.0),
        [0.18, 0.28, 0.52],
        [0.16, 0.14, 0.11],
        [0.64, 0.40, 0.24],
    );
    valley_probe.intensity = 0.55;
    valley_probe.specular_intensity = 0.75;
    valley_probe.specular_color = [1.0, 0.84, 0.64];
    valley_probe.priority = 1;

    // 2. Warm amber-crimson forge bounce probe enveloping the Ossified Brute!
    let mut forge_probe = LightProbe::sky_ground(
        sim.brute_anchor_pos + Vec3::new(0.4, 1.5, 0.6),
        Vec3::new(6.0, 4.2, 6.0),
        [0.32, 0.24, 0.34],
        [0.58, 0.18, 0.06],
        [0.88, 0.36, 0.12],
    );
    forge_probe.intensity = 0.68;
    forge_probe.specular_intensity = 0.95;
    forge_probe.specular_color = [1.0, 0.54, 0.22];
    forge_probe.priority = 5;

    // 3. Cool cyan headlight & sky reflection probe tracking AXLE_07!
    let mut axle_probe = LightProbe::sky_ground(
        snap.chassis_pos + Vec3::new(0.0, 0.8, 0.5),
        Vec3::new(5.8, 3.8, 5.8),
        [0.24, 0.44, 0.82],
        [0.10, 0.18, 0.24],
        [0.32, 0.72, 0.92],
    );
    axle_probe.intensity = 0.55;
    axle_probe.specular_intensity = 1.20;
    axle_probe.specular_color = [0.78, 0.92, 1.0];
    axle_probe.priority = 5;

    vec![valley_probe, forge_probe, axle_probe]
}

#[allow(clippy::too_many_arguments)]
fn apply_snapshot_to_scene(
    scene: &mut Scene3d,
    handles: &SceneRigHandles,
    axle: &BuiltAxle07,
    brute: &BuiltBrute,
    sim: &SimulationResult,
    snap: &SimSnapshot,
    enable_wave3: bool,
    valley_floor_y: f32,
) {
    // 1. Pose AXLE_07 5-bone rig from real VehicleRig physics!
    let axle_bone_names: Vec<String> = axle
        .model
        .bone_names()
        .into_iter()
        .map(str::to_string)
        .collect();
    let axle_skin_bones = scene.skins[handles.axle_skin_idx].bones.clone();
    for (bi, (&cube_idx, bname)) in axle_skin_bones
        .iter()
        .zip(axle_bone_names.iter())
        .enumerate()
    {
        let rest_cube = &handles.axle_rest_cubes[bi];
        let (world_pos, world_rot, rest_center) = match bname.as_str() {
            "Main_L" => (
                snap.wheel_transforms[0].position,
                snap.wheel_transforms[0].rotation,
                axle.rest_wheel_centers[0],
            ),
            "Main_R" => (
                snap.wheel_transforms[1].position,
                snap.wheel_transforms[1].rotation,
                axle.rest_wheel_centers[1],
            ),
            "Front_Outrigger" => (
                snap.wheel_transforms[2].position,
                snap.wheel_transforms[2].rotation,
                axle.rest_wheel_centers[2],
            ),
            "Rear_Outrigger" => (
                snap.wheel_transforms[3].position,
                snap.wheel_transforms[3].rotation,
                axle.rest_wheel_centers[3],
            ),
            _ => (snap.chassis_pos, snap.chassis_rot, axle.rest_chassis_center),
        };
        let rest_in_model = rest_center - axle.model_floor;
        let t = world_pos - world_rot * rest_in_model;
        scene.cubes[cube_idx].position = t + world_rot * rest_cube.position;
        scene.cubes[cube_idx].rotation = world_rot;
        scene.cubes[cube_idx].scale = rest_cube.scale;
    }

    // 2. Pose Ossified Brute 12-bone rig from real RagdollInstance physics!
    let brute_bone_names: Vec<String> = brute
        .model
        .bone_names()
        .into_iter()
        .map(str::to_string)
        .collect();
    let brute_skin_bones = scene.skins[handles.brute_skin_idx].bones.clone();
    let fallback_pelvis = snap
        .brute_bones
        .get("Pelvis")
        .copied()
        .unwrap_or(RagdollBonePose {
            position: sim.brute_anchor_pos + Vec3::new(0.0, 1.24, 0.0),
            rotation: Quat::from_rotation_y(sim.brute_anchor_yaw),
        });
    for (bi, (&cube_idx, bname)) in brute_skin_bones
        .iter()
        .zip(brute_bone_names.iter())
        .enumerate()
    {
        let rest_cube = &handles.brute_rest_cubes[bi];
        let rest_center = brute
            .rest_bone_centers
            .get(bname.as_str())
            .copied()
            .unwrap_or(Vec3::new(0.0, 1.24, 0.0));
        let bone_pose = snap
            .brute_bones
            .get(bname.as_str())
            .copied()
            .unwrap_or(fallback_pelvis);
        let rest_in_model = rest_center - brute.model_floor;
        let t = bone_pose.position - bone_pose.rotation * rest_in_model;
        scene.cubes[cube_idx].position = t + bone_pose.rotation * rest_cube.position;
        scene.cubes[cube_idx].rotation = bone_pose.rotation;
        scene.cubes[cube_idx].scale = rest_cube.scale;
    }

    // Keep unused monolith rest handles cleanly synchronized.
    let _ = handles.monolith_skin_idx;
    let _ = handles.monolith_rest_cubes.len();

    // 3. Rebuild dynamic per-snapshot visual cubes (suspension struts + intact crate / 8 shards)!
    scene.cubes.truncate(handles.static_cube_count);

    // 4 articulated brushed-titanium hydraulic suspension struts connecting live chassis hardpoints to wheel hubs!
    let vehicle_spec = VehicleSpec::axle_mech_crawler();
    for (wi, wheel) in vehicle_spec.wheels.iter().enumerate() {
        let hardpoint = snap.chassis_pos + snap.chassis_rot * wheel.attach_local;
        let hub = snap.wheel_transforms[wi].position;
        let (mid, rot, len) = orient_segment(hardpoint, hub);
        // Outer titanium strut sleeve (upper half).
        scene.cubes.push(Cube {
            shape: Shape::Cylinder,
            position: hardpoint.lerp(mid, 0.55),
            rotation: rot,
            scale: Vec3::new(0.11, len * 0.58, 0.11),
            color: Color::rgb(0.62, 0.67, 0.74), // design-lint: Brushed titanium hydraulic cylinder.
            look: Look {
                metallic: 0.90,
                roughness: Some(0.22),
                clearcoat: 0.35,
                ..Look::default()
            },
            ..Cube::default()
        });
        // Inner chrome damper piston rod (lower half into hub).
        scene.cubes.push(Cube {
            shape: Shape::Cylinder,
            position: mid.lerp(hub, 0.45),
            rotation: rot,
            scale: Vec3::new(0.068, len * 0.60, 0.068),
            color: Color::rgb(0.84, 0.88, 0.92), // design-lint: Polished chrome damper shaft.
            look: Look {
                metallic: 0.96,
                roughness: Some(0.12),
                clearcoat: 0.6,
                ..Look::default()
            },
            ..Cube::default()
        });
        // Diagonal A-arm wishbone link from lower underframe to hub!
        let inner_anchor = snap.chassis_pos
            + snap.chassis_rot
                * Vec3::new(
                    wheel.attach_local.x * 0.42,
                    wheel.attach_local.y - 0.18,
                    wheel.attach_local.z * 0.75,
                );
        let (arm_mid, arm_rot, arm_len) = orient_segment(inner_anchor, hub);
        scene.cubes.push(Cube {
            shape: Shape::Cylinder,
            position: arm_mid,
            rotation: arm_rot,
            scale: Vec3::new(0.08, arm_len, 0.08),
            color: Color::rgb(0.24, 0.28, 0.34), // design-lint: Dark forged titanium A-arm.
            look: Look {
                metallic: 0.82,
                roughness: Some(0.32),
                ..Look::default()
            },
            ..Cube::default()
        });
    }

    // Intact crate OR all 8 dynamic physics fracture shards!
    if let Some((pos, rot)) = snap.crate_intact_pose {
        add_reinforced_wooden_crate(&mut scene.cubes, pos, rot, Vec3::splat(0.66));
    } else {
        for shard in &snap.crate_shards {
            scene.cubes.push(Cube {
                shape: Shape::Cube,
                position: shard.position,
                rotation: shard.rotation,
                scale: shard.scale,
                color: shard.color,
                look: Look {
                    roughness: Some(0.74),
                    metallic: 0.06,
                    ..Look::default()
                },
                ..Cube::default()
            });
        }
    }

    // 4. Dynamic LocalLights: Twin AXLE_07 headlights + blazing warm forge brazier backlighting the Brute!
    let fwd = snap.chassis_rot * Vec3::Z;
    let right = snap.chassis_rot * Vec3::X;
    let up = snap.chassis_rot * Vec3::Y;
    let aim_dir = (fwd - up * 0.12).normalize();
    let hl_left = snap.chassis_pos + fwd * 1.66 + right * 0.36 + up * 0.04;
    let hl_right = snap.chassis_pos + fwd * 1.66 - right * 0.36 + up * 0.04;

    let forge_light_pos = sim.brazier_pos + Vec3::new(0.0, 1.35, 0.0);
    let brute_torso_pos = snap
        .brute_bones
        .get("Torso")
        .map_or(sim.brute_anchor_pos + Vec3::new(0.0, 1.72, 0.0), |p| {
            p.position
        });
    let forge_rim_dir = (brute_torso_pos - forge_light_pos).normalize_or(Vec3::NEG_Z);

    scene.lights = vec![
        // AXLE_07 Left & Right Cyan-White Headlight Spots!
        LocalLight::spot(
            hl_left,
            aim_dir,
            Color::rgb(0.62, 0.94, 1.0), // design-lint: Cool cyan-white headlight beam.
            34.0,
            24.0,
            0.24,
            0.62,
        ),
        LocalLight::spot(
            hl_right,
            aim_dir,
            Color::rgb(0.62, 0.94, 1.0), // design-lint: Cool cyan-white headlight beam.
            34.0,
            24.0,
            0.24,
            0.62,
        ),
        // Warm Forge Brazier Point Light illuminating the Brute & Monolith without blowing out ash skin!
        LocalLight::point(
            forge_light_pos,
            Color::rgb(1.0, 0.44, 0.12), // design-lint: Molten forge brazier radiance.
            18.0,
            13.0,
        ),
        // Dedicated Warm Forge Rim Spot directly behind the Brute to ignite crimson SSS & Charlie cloth sheen!
        LocalLight::spot(
            forge_light_pos + Vec3::new(0.0, 0.45, 0.0),
            forge_rim_dir,
            Color::rgb(1.0, 0.34, 0.10), // design-lint: Rim forge backlight for SSS.
            26.0,
            12.0,
            0.35,
            0.88,
        ),
        // Subtle cool-sky fill near AXLE_07 so clearcoat & titanium bevels gleam even on shadow side.
        LocalLight::point(
            snap.chassis_pos + Vec3::new(-2.4, 2.4, -1.8),
            Color::rgb(0.68, 0.84, 1.0), // design-lint: Sky fill reflection highlight.
            6.5,
            11.0,
        )
        .without_shadows(),
    ];

    // 5. Wave 3 Quality Toggle!
    if enable_wave3 {
        scene.volumetrics = Some(build_epic_volumetrics(valley_floor_y));
        scene.probes = build_valley_probes(snap, sim, valley_floor_y);
        scene.soft_penumbra = 1.8;
        scene.taa = Some(TaaConfig::default());
    } else {
        scene.volumetrics = None;
        scene.probes.clear();
        scene.soft_penumbra = 0.0;
        scene.taa = None;
    }
}

// =============================================================================
// Headless Vulkan Multi-Frame TAA Rendering & 2×2 Quality Quad Compositor
// =============================================================================

fn render_single_frame(
    exporter: &mut Exporter,
    app: &mut App,
    width: u32,
    height: u32,
) -> Result<RgbaImage, Box<dyn Error>> {
    app.update();
    let painted = rndr_paint::frame(app);
    Ok(exporter.render_frame(Some(app.world()), &painted, width, height, 1.0)?)
}

/// Renders a static shot with clean 4-frame Halton TAA convergence:
/// sets `camera_cut = true` on frame 0 and `false` on frames 1..=3 so
/// temporal history resets cleanly between shots without cross-shot ghosting!
fn render_converged_shot(
    exporter: &mut Exporter,
    app: &mut App,
    clock: &Arc<ManualClock>,
    shared: &SharedScene,
    width: u32,
    height: u32,
) -> Result<RgbaImage, Box<dyn Error>> {
    let taa_enabled = shared.lock().unwrap().taa.is_some();
    let frame_count = if taa_enabled { 4 } else { 1 };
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

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        ':' => [0x00, 0x04, 0x04, 0x00, 0x04, 0x04, 0x00],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        _ => [0x00; 7],
    }
}

fn draw_badge_label(
    canvas: &mut [u8],
    canvas_w: usize,
    canvas_h: usize,
    x0: usize,
    y0: usize,
    label: &str,
    accent: [u8; 3],
) {
    let scale = 2_usize;
    let pad_x = 10_usize;
    let pad_y = 6_usize;
    let bw = label.len() * 6 * scale + pad_x * 2;
    let bh = 7 * scale + pad_y * 2;

    let (pixels, _) = canvas.as_chunks_mut::<4>();
    for dy in 0..bh {
        let py = y0 + dy;
        if py >= canvas_h {
            continue;
        }
        for dx in 0..bw {
            let px = x0 + dx;
            if px >= canvas_w {
                continue;
            }
            let idx = py * canvas_w + px;
            let border = dy == 0 || dy + 1 == bh || dx == 0 || dx + 1 == bw;
            if border {
                pixels[idx] = [accent[0], accent[1], accent[2], 255];
            } else {
                let bg = pixels[idx];
                pixels[idx] = [
                    ((f32::from(bg[0]) * 0.24) + 12.0 * 0.76) as u8,
                    ((f32::from(bg[1]) * 0.24) + 16.0 * 0.76) as u8,
                    ((f32::from(bg[2]) * 0.24) + 22.0 * 0.76) as u8,
                    255,
                ];
            }
        }
    }

    let mut cx = x0 + pad_x;
    let cy = y0 + pad_y;
    for ch in label.chars() {
        let rows = glyph_5x7(ch.to_ascii_uppercase());
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (bits & (1 << (4 - rx))) != 0 {
                    for sy in 0..scale {
                        let py = cy + ry * scale + sy;
                        if py >= canvas_h {
                            continue;
                        }
                        for sx in 0..scale {
                            let px = cx + rx * scale + sx;
                            if px < canvas_w {
                                pixels[py * canvas_w + px] = [238, 242, 248, 255];
                            }
                        }
                    }
                }
            }
        }
        cx += 6 * scale;
    }
}

fn compose_quality_quad(
    width: u32,
    height: u32,
    top_left: &RgbaImage,
    top_right: &RgbaImage,
    bottom_left: &RgbaImage,
    bottom_right: &RgbaImage,
) -> RgbaImage {
    let w = width as usize;
    let h = height as usize;
    let half_w = w / 2;
    let half_h = h / 2;

    let mut rgba = vec![0u8; w * h * 4];
    {
        let (dst, _) = rgba.as_chunks_mut::<4>();
        let panels: [(&RgbaImage, usize, usize); 4] = [
            (top_left, 0, 0),
            (top_right, half_w, 0),
            (bottom_left, 0, half_h),
            (bottom_right, half_w, half_h),
        ];

        for &(panel, ox, oy) in &panels {
            let pw = panel.width as usize;
            let ph = panel.height as usize;
            let (src, _) = panel.rgba.as_chunks::<4>();
            let copy_w = pw.min(w.saturating_sub(ox));
            let copy_h = ph.min(h.saturating_sub(oy));
            for y in 0..copy_h {
                let src_row = y * pw;
                let dst_row = (oy + y) * w + ox;
                dst[dst_row..dst_row + copy_w].copy_from_slice(&src[src_row..src_row + copy_w]);
            }
        }

        // Crisp 2px dark divider border separating the 4 quadrants.
        let divider = [14_u8, 17, 23, 255];
        for y in 0..h {
            for dx in [half_w.saturating_sub(1), half_w] {
                if dx < w {
                    dst[y * w + dx] = divider;
                }
            }
        }
        for x in 0..w {
            for dy in [half_h.saturating_sub(1), half_h] {
                if dy < h {
                    dst[dy * w + x] = divider;
                }
            }
        }
    }

    draw_badge_label(
        &mut rgba,
        w,
        h,
        14,
        14,
        "RNDR FOLD BASELINE",
        [156, 168, 186],
    );
    draw_badge_label(
        &mut rgba,
        w,
        h,
        half_w + 14,
        14,
        "WAVE 3: VOLUMETRICS + PROBES + PCSS + TAA",
        [244, 182, 92],
    );
    draw_badge_label(
        &mut rgba,
        w,
        h,
        14,
        half_h + 14,
        "VIEWMODE: NORMALS",
        [130, 176, 255],
    );
    draw_badge_label(
        &mut rgba,
        w,
        h,
        half_w + 14,
        half_h + 14,
        "VIEWMODE: CASCADES",
        [124, 224, 166],
    );

    RgbaImage {
        width,
        height,
        rgba,
    }
}

// =============================================================================
// Main Entrypoint
// =============================================================================

fn main() -> Result<(), Box<dyn Error>> {
    let t_total = Instant::now();
    let opts = parse_args()?;
    std::fs::create_dir_all(&opts.out_dir)?;

    println!("=== RNDR Open-World Production Engine — Wave 4 Live Integration Showcase ===");

    // -------------------------------------------------------------------------
    // Wave 2: Compile Hero Assets & Multires Collision-Proxy Bundle
    // -------------------------------------------------------------------------
    let t_assets = Instant::now();
    let brute_blueprint = RagdollBlueprint::asymmetric_brute(1.0);
    let axle_asset = build_axle07_crawler_asset()?;
    let brute_asset = build_ossified_brute_asset(&brute_blueprint)?;
    let monolith_bundle = compile_multires_monolith_bundle()?;

    let proxy = &monolith_bundle.bundle.collision_proxy;
    let monolith_lod0 = monolith_bundle.bundle.lods.first();
    println!(
        "[Wave 2 Assets] Built in {:.2}s:",
        t_assets.elapsed().as_secs_f32()
    );
    println!(
        "  AXLE_07 Crawler : UV stretch={:.3}, pack={:.1}%, Forsyth ACMR {:.3} -> {:.3} (2x2 RGSS bake, Clearcoat 0.95 + Titanium Aniso 0.85)",
        axle_asset.uv_mean_stretch,
        axle_asset.uv_pack_efficiency * 100.0,
        axle_asset.acmr_before,
        axle_asset.acmr_after
    );
    println!(
        "  Ossified Brute  : UV stretch={:.3}, Forsyth ACMR {:.3} -> {:.3} (2x2 RGSS bake, Skin SSS 0.85 + Cloth Sheen)",
        brute_asset.uv_mean_stretch,
        brute_asset.acmr_before,
        brute_asset.acmr_after
    );
    println!(
        "  Multires Monolith: hull_pts={}, compound_boxes={}, LOD0 ACMR {:.3} -> {:.3}",
        proxy.convex_hull.points.len(),
        proxy.compound_boxes.len(),
        monolith_lod0.map_or(0.0, |l| l.acmr_before),
        monolith_lod0.map_or(0.0, |l| l.acmr_after)
    );

    // -------------------------------------------------------------------------
    // Wave 1: Live World Streaming + Vehicle + Destructible + Ragdoll Physics
    // -------------------------------------------------------------------------
    let t_sim = Instant::now();
    let tile_cfg = valley_tile_config();
    let sim = run_open_world_simulation(&tile_cfg, &brute_blueprint, &monolith_bundle.bundle)?;
    let valley_floor_y = terrain_height(0.0, 0.0, &tile_cfg);

    println!(
        "[Wave 1 Physics & Streaming] Simulated in {:.0}ms:",
        t_sim.elapsed().as_secs_f64() * 1000.0
    );
    println!(
        "  WorldStreamer   : active_cells={}, terrain_chunks={}, prop_colliders={}",
        sim.streamed_active_cells, sim.streamed_terrain_chunks, sim.streamed_prop_bodies
    );
    println!(
        "  AXLE_07 Susp.   : closeup compressions={:?} (grounded={}/4), trigger_events={}",
        sim.axle_closeup
            .wheel_compressions
            .iter()
            .map(|c| (c * 100.0).round() / 100.0)
            .collect::<Vec<_>>(),
        sim.axle_closeup
            .wheel_transforms
            .iter()
            .filter(|w| w.grounded)
            .count(),
        sim.trigger_events_logged.len()
    );
    for (ti, ev) in sim.trigger_events_logged.iter().take(4).enumerate() {
        println!(
            "    TriggerEvent[{ti}]: sensor={:?}, other={:?}, entered={}",
            ev.sensor, ev.other, ev.entered
        );
    }
    println!(
        "  Destructible    : crate fractured into {} shards (impulse={:.1} N*s, contact_triggered={})",
        sim.fracture_shard_count, sim.fracture_impulse, sim.fractured_by_contact
    );
    println!(
        "  Brute Ragdoll   : standing Pelvis y={:.2}m -> FullRagdoll collapsed Pelvis y={:.2}m (impulse={:.1} N*s)",
        sim.brute_standing_pelvis_y, sim.brute_collapsed_pelvis_y, sim.brute_collapse_impulse
    );

    // -------------------------------------------------------------------------
    // Wave 3 + Headless Vulkan 6-Keyframe Export (1280×720, 4-frame Halton TAA)
    // -------------------------------------------------------------------------
    let t_render = Instant::now();
    let (base_scene, handles) =
        build_open_world_base_scene(&tile_cfg, &axle_asset, &brute_asset, &monolith_bundle, &sim)?;
    let shared = SharedScene::default();
    *shared.lock().unwrap() = base_scene;

    let mut app = App::new();
    let clock = Arc::new(ManualClock::new());
    app.set_clock(Arc::clone(&clock) as Arc<dyn rndr_core::clock::Clock>);
    {
        let world = app.world_mut();
        world.insert_resource::<Arc<dyn TextEngine>>(Arc::new(ParleyText::bundled()));
        world.insert_resource(WindowArea::new(opts.width as f32, opts.height as f32));
        world.insert_resource(Input::default());
        let mut effects = GpuEffects::new();
        effects.insert(VIEWPORT_SLOT, Viewport::new(Arc::clone(&shared)));
        world.insert_resource(effects);

        let fill = || Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        };
        let bg = Color::rgb(0.16, 0.22, 0.34); // design-lint: Viewport backdrop.
        let root = world.spawn((fill(), bg));
        let view = world.spawn((
            fill(),
            Absolute::fill(0.0),
            EffectSlot::new(VIEWPORT_SLOT).animated(),
        ));
        set_parent(world, view, root);
    }

    clock.advance(Duration::from_millis(16));
    app.update();
    let mut exporter = Exporter::new()?;

    // Establishing hero camera framing valley vista + AXLE_07 + intact crate + Ossified Brute + golden-hour sky & clouds!
    let cam_establishing = {
        let mid_target = Vec3::new(0.3, valley_floor_y + 1.0, -4.4);
        let eye_xz = Vec2::new(-7.8, -21.2);
        let eye_y = terrain_height(eye_xz.x, eye_xz.y, &tile_cfg) + 4.0;
        let mut c = OrbitCamera::looking(Vec3::new(eye_xz.x, eye_y, eye_xz.y), mid_target);
        c.fov_y = 0.64;
        c
    };

    // Shot 1: Wide Golden-Hour Open-World Establishing Vista.
    {
        let mut scene = shared.lock().unwrap();
        apply_snapshot_to_scene(
            &mut scene,
            &handles,
            &axle_asset,
            &brute_asset,
            &sim,
            &sim.establishing,
            true,
            valley_floor_y,
        );
        scene.view_mode = ViewMode::Lit;
        scene.post = PostProcess::cinematic();
        scene.exposure = 0.06;
        scene.camera = cam_establishing;
    }
    let img1 = render_converged_shot(
        &mut exporter,
        &mut app,
        &clock,
        &shared,
        opts.width,
        opts.height,
    )?;
    let p1 = opts.out_dir.join("01_open_world_establishing.png");
    let s1 = save_rgba_png(&img1, &p1)?;

    // Shot 2: Dramatic Low-Angle AXLE_07 Clearcoat & Raycast Suspension Close-Up!
    let cam_axle_closeup = {
        let p = sim.axle_closeup.chassis_pos;
        let fwd = sim.axle_closeup.chassis_rot * Vec3::Z;
        let right = sim.axle_closeup.chassis_rot * Vec3::X;
        let eye = p + fwd * 4.55 + right * 3.40 + Vec3::new(0.0, 0.45, 0.0);
        let safe_eye_y = eye.y.max(terrain_height(eye.x, eye.z, &tile_cfg) + 0.65);
        let mut c = OrbitCamera::looking(
            Vec3::new(eye.x, safe_eye_y, eye.z),
            p + Vec3::new(0.0, -0.10, 0.10),
        );
        c.fov_y = 0.54;
        c
    };
    {
        let mut scene = shared.lock().unwrap();
        apply_snapshot_to_scene(
            &mut scene,
            &handles,
            &axle_asset,
            &brute_asset,
            &sim,
            &sim.axle_closeup,
            true,
            valley_floor_y,
        );
        scene.view_mode = ViewMode::Lit;
        scene.post = PostProcess::cinematic();
        scene.exposure = 0.08;
        scene.camera = cam_axle_closeup;
    }
    let img2 = render_converged_shot(
        &mut exporter,
        &mut app,
        &clock,
        &shared,
        opts.width,
        opts.height,
    )?;
    let p2 = opts
        .out_dir
        .join("02_axle07_clearcoat_suspension_closeup.png");
    let s2 = save_rgba_png(&img2, &p2)?;

    // Shot 3: Dramatic Rim-Lit Ossified Brute SSS Flesh & Charlie Cloth Sheen Close-Up!
    let cam_brute_closeup = {
        let torso = sim
            .establishing
            .brute_bones
            .get("Torso")
            .map_or(sim.brute_anchor_pos + Vec3::new(0.0, 1.72, 0.0), |p| {
                p.position
            });
        let brute_fwd = Quat::from_rotation_y(sim.brute_anchor_yaw) * Vec3::Z;
        let brute_right = Quat::from_rotation_y(sim.brute_anchor_yaw) * Vec3::X;
        // Frame slightly right-of-axis so the glowing crimson eye, skull horns, ribcage, and cloth mantle all read cleanly!
        let eye = torso + brute_fwd * 4.10 + brute_right * 1.15 + Vec3::new(0.0, 0.24, 0.0);
        let safe_eye_y = eye.y.max(terrain_height(eye.x, eye.z, &tile_cfg) + 0.75);
        let mut c = OrbitCamera::looking(
            Vec3::new(eye.x, safe_eye_y, eye.z),
            torso + Vec3::new(0.0, 0.22, 0.0),
        );
        c.fov_y = 0.54;
        c
    };
    {
        let mut scene = shared.lock().unwrap();
        apply_snapshot_to_scene(
            &mut scene,
            &handles,
            &axle_asset,
            &brute_asset,
            &sim,
            &sim.establishing,
            true,
            valley_floor_y,
        );
        scene.view_mode = ViewMode::Lit;
        scene.post = PostProcess::cinematic();
        scene.exposure = 0.08;
        scene.camera = cam_brute_closeup;
    }
    let img3 = render_converged_shot(
        &mut exporter,
        &mut app,
        &clock,
        &shared,
        opts.width,
        opts.height,
    )?;
    let p3 = opts.out_dir.join("03_brute_sss_cloth_sheen_closeup.png");
    let s3 = save_rgba_png(&img3, &p3)?;

    // Shot 4: Dynamic Crate Shatter & PCSS Contact-Hardening Action Freeze-Frame!
    let cam_crate_shatter = {
        let shard_center = if sim.crate_shatter.crate_shards.is_empty() {
            sim.crate_shatter.chassis_pos + Vec3::new(0.0, 0.8, 1.8)
        } else {
            let sum: Vec3 = sim
                .crate_shatter
                .crate_shards
                .iter()
                .map(|s| s.position)
                .sum();
            sum / sim.crate_shatter.crate_shards.len() as f32
        };
        let target =
            sim.crate_shatter.chassis_pos.lerp(shard_center, 0.55) + Vec3::new(0.0, 0.25, 0.0);
        let eye_xz = Vec2::new(target.x - 5.2, target.z + 4.4);
        let eye_y = terrain_height(eye_xz.x, eye_xz.y, &tile_cfg) + 2.35;
        let mut c = OrbitCamera::looking(Vec3::new(eye_xz.x, eye_y, eye_xz.y), target);
        c.fov_y = 0.58;
        c
    };
    {
        let mut scene = shared.lock().unwrap();
        apply_snapshot_to_scene(
            &mut scene,
            &handles,
            &axle_asset,
            &brute_asset,
            &sim,
            &sim.crate_shatter,
            true,
            valley_floor_y,
        );
        scene.view_mode = ViewMode::Lit;
        scene.post = PostProcess::cinematic();
        scene.exposure = 0.10;
        scene.camera = cam_crate_shatter;
    }
    let img4 = render_converged_shot(
        &mut exporter,
        &mut app,
        &clock,
        &shared,
        opts.width,
        opts.height,
    )?;
    let p4 = opts.out_dir.join("04_crate_shatter_pcss_action.png");
    let s4 = save_rgba_png(&img4, &p4)?;

    // Shot 5: Ossified Brute FullRagdoll Collapse Aftermath Amidst Scattered Shards & Headlights!
    let cam_ragdoll_collapse = {
        let pelvis = sim
            .brute_collapse
            .brute_bones
            .get("Pelvis")
            .map_or(sim.brute_anchor_pos + Vec3::new(0.6, 0.6, 0.4), |p| {
                p.position
            });
        let target = pelvis.lerp(sim.brute_collapse.chassis_pos, 0.24) + Vec3::new(0.0, 0.25, 0.0);
        let eye_xz = Vec2::new(pelvis.x - 6.2, pelvis.z - 2.4);
        let eye_y = terrain_height(eye_xz.x, eye_xz.y, &tile_cfg) + 2.95;
        let mut c = OrbitCamera::looking(Vec3::new(eye_xz.x, eye_y, eye_xz.y), target);
        c.fov_y = 0.58;
        c
    };
    {
        let mut scene = shared.lock().unwrap();
        apply_snapshot_to_scene(
            &mut scene,
            &handles,
            &axle_asset,
            &brute_asset,
            &sim,
            &sim.brute_collapse,
            true,
            valley_floor_y,
        );
        scene.view_mode = ViewMode::Lit;
        scene.post = PostProcess::cinematic();
        scene.exposure = 0.08;
        scene.camera = cam_ragdoll_collapse;
    }
    let img5 = render_converged_shot(
        &mut exporter,
        &mut app,
        &clock,
        &shared,
        opts.width,
        opts.height,
    )?;
    let p5 = opts.out_dir.join("05_brute_ragdoll_collapse.png");
    let s5 = save_rgba_png(&img5, &p5)?;

    // Shot 6: 1280×720 2×2 Quality & Diagnostic Proof Sheet (four 640×360 panels)!
    let quad_w = (opts.width / 2).max(64);
    let quad_h = (opts.height / 2).max(64);
    app.world_mut()
        .insert_resource(WindowArea::new(quad_w as f32, quad_h as f32));

    // Top-Left: RNDR Fold Default Baseline (no volumetrics, no probes, soft_penumbra = 0, no TAA).
    {
        let mut scene = shared.lock().unwrap();
        apply_snapshot_to_scene(
            &mut scene,
            &handles,
            &axle_asset,
            &brute_asset,
            &sim,
            &sim.establishing,
            false,
            valley_floor_y,
        );
        scene.view_mode = ViewMode::Lit;
        scene.post = PostProcess::cinematic();
        scene.exposure = 0.06;
        scene.camera = cam_establishing;
    }
    let q_tl = render_converged_shot(&mut exporter, &mut app, &clock, &shared, quad_w, quad_h)?;

    // Top-Right: Full Wave 3 Quality (Volumetrics + Probes + PCSS + 4-frame Halton TAA).
    {
        let mut scene = shared.lock().unwrap();
        apply_snapshot_to_scene(
            &mut scene,
            &handles,
            &axle_asset,
            &brute_asset,
            &sim,
            &sim.establishing,
            true,
            valley_floor_y,
        );
        scene.view_mode = ViewMode::Lit;
        scene.post = PostProcess::cinematic();
        scene.exposure = 0.06;
        scene.camera = cam_establishing;
    }
    let q_tr = render_converged_shot(&mut exporter, &mut app, &clock, &shared, quad_w, quad_h)?;

    // Bottom-Left: ViewMode::Normals.
    {
        let mut scene = shared.lock().unwrap();
        apply_snapshot_to_scene(
            &mut scene,
            &handles,
            &axle_asset,
            &brute_asset,
            &sim,
            &sim.establishing,
            true,
            valley_floor_y,
        );
        scene.volumetrics = None;
        scene.view_mode = ViewMode::Normals;
        scene.post = PostProcess::neutral();
        scene.exposure = 0.0;
        scene.camera = cam_establishing;
    }
    let q_bl = render_converged_shot(&mut exporter, &mut app, &clock, &shared, quad_w, quad_h)?;

    // Bottom-Right: ViewMode::Cascades.
    {
        let mut scene = shared.lock().unwrap();
        apply_snapshot_to_scene(
            &mut scene,
            &handles,
            &axle_asset,
            &brute_asset,
            &sim,
            &sim.establishing,
            true,
            valley_floor_y,
        );
        scene.volumetrics = None;
        scene.view_mode = ViewMode::Cascades;
        scene.post = PostProcess::neutral();
        scene.exposure = 0.0;
        scene.camera = cam_establishing;
    }
    let q_br = render_converged_shot(&mut exporter, &mut app, &clock, &shared, quad_w, quad_h)?;

    let quad_img = compose_quality_quad(opts.width, opts.height, &q_tl, &q_tr, &q_bl, &q_br);
    let p6 = opts.out_dir.join("06_quality_comparison_quad.png");
    let s6 = save_rgba_png(&quad_img, &p6)?;

    println!(
        "[Wave 3 Vulkan Export] Rendered 6 PNG keyframes in {:.2}s (total {:.2}s):",
        t_render.elapsed().as_secs_f32(),
        t_total.elapsed().as_secs_f32()
    );
    for (idx, (path, bytes)) in [
        (&p1, s1),
        (&p2, s2),
        (&p3, s3),
        (&p4, s4),
        (&p5, s5),
        (&p6, s6),
    ]
    .iter()
    .enumerate()
    {
        println!(
            "  {}. {} ({:.1} KB)",
            idx + 1,
            path.display(),
            *bytes as f64 / 1024.0
        );
    }

    Ok(())
}
