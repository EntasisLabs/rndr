//! `AXLE_07` Cobalt-Blue & Graphite Faceted Mech Look-Dev Showcase.
//!
//! End-to-end 3D hard-surface look-dev pipeline built on `rndr_pipeline`,
//! `rndr_character`, `rndr_motion`, and headless Vulkan (`rndr_render`):
//!
//! 1. **Stage 1 (Faceted Half-Edge + ModifierStack + CAD `Form` Kitbash)**:
//!    - Sharp multi-beveled cobalt-blue armor modules (`HalfEdgeMesh` faceted
//!      trapezoidal/hexagonal breastplate, sweeping angled shoulder cowls,
//!      forearm armor guards, wheel-well fenders, and outer gripper shells)
//!    - Matte-graphite **Sensor Head** (angled rectangular chamfered housing
//!      with recessed optical bay, top-mounted precision cylindrical **optical
//!      scope / camera barrel** with `inset_faces` lens cavity, CAD `Form`
//!      rail clamps & hydraulic pistons, exposed shoulder pivots, waist swivel
//!      column, opposing mechanical arm grippers, and industrial drive-wheel
//!      leg assemblies)
//!    - Sharp faceted normals (`auto_smooth_deg = 28.0`) and coplanar support
//!      bevel loops keeping flat armor panels neutral (`curvature ≈ 0.50`) while
//!      every beveled ridge ignites with high convex curvature (`> 0.78`)
//! 2. **Stage 2–3 (Material-Split UV Pack + 512×512 BVH High-to-Low Ray Bake)**:
//!    - `unwrap_and_pack_uvs` (`angle_threshold_deg = 42.0`, `gutter_px = 4`,
//!      `atlas_size = 512`, `split_by_material = true`)
//!    - `bake_high_to_low` at `512×512` (`ao_samples = 14`, `thickness_samples = 6`,
//!      `dilation_px = 4`)
//! 3. **Stage 4 (Dual Finish Cook: Base Finish 0% vs Aged Finish 65%)**:
//!    - Cooks both `MaterialStack::cobalt_axle_mech(...)` (Slot 0: Cobalt
//!      Bodywork) and `Sensor Graphite` (Slot 1: Sensor Head, Scope & Chassis)
//!      at `patina_strength = 0.0` (Base Finish) and `patina_strength = 0.65`
//!      (Aged Finish), embedding real `512×512` PNG maps (`color`, Whiteout-
//!      blended `bumps`, `surface`, `shade`) + Slot 2 cyan optical glass lens
//! 4. **Stage 5–6 (20-Bone `AXLE_07` Rig + SkinnedLodChain + Dual GLB Export)**:
//!    - Assembles both `base.glb` and `aged.glb` via `CreatureBuilder`, builds
//!      `SkinnedLodChain` (`[1.0, 0.6, 0.35]`), writes both GLBs to `--out`,
//!      and verifies both via `rndr_motion::Model::read`
//! 5. **Stage 7 (4 Visually Verified Headless Vulkan Look-Dev PNGs)**:
//!    - `01_axle07_hero_aged.png` (`1280×720`)
//!    - `02_axle07_closeup_sensor_chamfers.png` (`1280×720`)
//!    - `03_axle07_base_vs_aged_split.png` (`1280×720`)
//!    - `04_axle07_512_maps_sheet.png` (`1024×560`)
//!
//! Run:
//! `cargo run --release -p rndr_pipeline_ui --features export --example axle_mech_studio -- --out out/axle_mech_studio`

use std::collections::HashMap;
use std::error::Error;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Quat, Vec2, Vec3};
use rndr_character::{BoneId, Character, Maps, Picture, PointId, Stuff};
use rndr_core::clock::ManualClock;
use rndr_core::{
    set_parent, Absolute, App, Color, EffectSlot, Input, Layout, Size, TextEngine,
    Viewport as WindowArea,
};
use rndr_motion::{
    BakedPbrMaps, Corner, Cube, Floor, Form, Light, LocalLight, Look, Make, Model,
    MorphTargetDelta, OrbitCamera, PostProcess, Project, Scene3d, Shape, SharedScene,
    SimplifyOptions, Sketch, SkinInfluence, SkinnedLodChain, SkinnedMeshInput,
    SkinnedSimplifyOptions, Sky, SkyKind, ViewMode, Viewport,
};
use rndr_pipeline::{
    bake_high_to_low, unwrap_and_pack_uvs, AssemblyNode, BakeConfig, BakeTriMesh, BakedMeshMaps,
    BoneSpec, CorrectiveShapeSpec, CreatureBaseMesh, CreatureBuilder, CreatureMaterialSpec, EdgeId,
    FaceId, HalfEdgeMesh, KitbashAssembly, KitbashPart, LayerSurface, LinearRgb, MaterialLayer,
    MaterialStack, Modifier, ModifierStack, SkeletonTemplate, SkinBindConfig, SmartMask,
    StackBlendMode, SymmetryAxis, UvUnwrapConfig,
};
use rndr_render::{encode_png, Exporter, GpuEffects, ParleyText, RgbaImage};

const VIEWPORT_ID: u64 = 1;
const BAKE_SIZE: u32 = 512;

const MAT_COBALT: u32 = 0;
const MAT_GRAPHITE: u32 = 1;
const MAT_OPTIC: u32 = 2;

struct CliOptions {
    out_dir: PathBuf,
    width: u32,
    height: u32,
}

fn parse_args() -> Result<CliOptions, Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut opts = CliOptions {
        out_dir: PathBuf::from("out/axle_mech_studio"),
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
                    "Usage: axle_mech_studio [--out <DIR>] [--width <W>] [--height <H>]\n\
                     Defaults: --out out/axle_mech_studio --width 1280 --height 720"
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
// Stage 1: High-Craft Faceted Half-Edge + ModifierStack + CAD Form Kitbash
// =============================================================================

fn set_mesh_material(mesh: &mut HalfEdgeMesh, slot: u32) {
    for face in mesh.faces_mut() {
        face.material_slot = slot;
    }
}

/// Bevels only convex interior edges whose dihedral angle exceeds `min_dihedral_deg`.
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

/// Inserts a coplanar support ring into every large planar armor face so its
/// interior vertices have strictly neutral `0.50` curvature while beveled
/// chamfers retain high convex curvature (`> 0.78`) for crisp steel edge wear.
fn add_flat_panel_support_loops(
    mesh: &mut HalfEdgeMesh,
    min_edge_len: f32,
    inset_amount: f32,
) -> Result<(), String> {
    let orig_faces = mesh.face_count();
    let mut main_faces = Vec::new();
    for fi in 0..orig_faces {
        let fid = FaceId(fi as u32);
        let verts = mesh.face_vertices(fid);
        if verts.len() < 4 {
            continue;
        }
        let mut shortest = f32::INFINITY;
        for i in 0..verts.len() {
            let a = mesh.vertices()[verts[i].0 as usize].position;
            let b = mesh.vertices()[verts[(i + 1) % verts.len()].0 as usize].position;
            shortest = shortest.min(a.distance(b));
        }
        if shortest >= min_edge_len {
            main_faces.push(fid);
        }
    }
    for fid in main_faces {
        mesh.inset_faces(&[fid], inset_amount, 0.0)?;
    }
    Ok(())
}

/// Builds a multi-faceted tapered polygonal armor prism along local Z,
/// beveling every convex ridge and inserting tight coplanar support loops
/// so broad armor faces stay flat (`curvature = 0.50`) while razor bevels
/// concentrate convex wear right along the chamfered edges.
fn make_faceted_prism(
    back_poly: &[[f32; 2]],
    front_poly: &[[f32; 2]],
    half_depth: f32,
    bevel_width: f32,
    mat_slot: u32,
) -> Result<HalfEdgeMesh, String> {
    let n = back_poly.len();
    if n < 3 || front_poly.len() != n {
        return Err("faceted prism requires matching polygons with >= 3 vertices".to_owned());
    }
    let mut positions = Vec::with_capacity(n * 2);
    for &[x, y] in back_poly {
        positions.push(Vec3::new(x, y, -half_depth));
    }
    for &[x, y] in front_poly {
        positions.push(Vec3::new(x, y, half_depth));
    }

    let mut faces = Vec::with_capacity(n + 2);
    // Back cap (-Z outward -> clockwise in XY).
    faces.push((0..n).rev().map(|i| i as u32).collect());
    // Front cap (+Z outward -> counter-clockwise in XY).
    faces.push((0..n).map(|i| (n + i) as u32).collect());
    // Tapered faceted side quads.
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
    bevel_convex_edges(&mut mesh, bevel_width, 20.0)?;
    add_flat_panel_support_loops(&mut mesh, bevel_width * 2.4, 0.085)?;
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
    bevel_convex_edges(&mut mesh, bevel_width, 30.0)?;
    add_flat_panel_support_loops(&mut mesh, bevel_width * 2.4, 0.085)?;
    set_mesh_material(&mut mesh, mat_slot);
    mesh.validate()?;
    Ok(mesh)
}

fn make_simple_beveled_box(
    half_extents: Vec3,
    bevel_width: f32,
    mat_slot: u32,
) -> Result<HalfEdgeMesh, String> {
    let mut mesh = HalfEdgeMesh::box_mesh(half_extents);
    bevel_convex_edges(&mut mesh, bevel_width, 35.0)?;
    set_mesh_material(&mut mesh, mat_slot);
    mesh.validate()?;
    Ok(mesh)
}

fn make_recessed_beveled_box(
    half_extents: Vec3,
    recess_axes: &[Vec3],
    inset_amount: f32,
    inset_depth: f32,
    bevel_width: f32,
    mat_slot: u32,
    recess_floor_slot: Option<u32>,
) -> Result<HalfEdgeMesh, String> {
    let mut mesh = HalfEdgeMesh::box_mesh(half_extents);
    set_mesh_material(&mut mesh, mat_slot);
    for &axis in recess_axes {
        if let Some(fid) = find_face_aligned(&mesh, axis) {
            let inner = mesh.inset_faces(&[fid], inset_amount, inset_depth)?;
            if let Some(floor_slot) = recess_floor_slot {
                for inner_fid in inner {
                    mesh.faces_mut()[inner_fid.0 as usize].material_slot = floor_slot;
                }
            }
        }
    }
    bevel_convex_edges(&mut mesh, bevel_width, 32.0)?;
    add_flat_panel_support_loops(&mut mesh, bevel_width * 2.4, 0.085)?;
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

/// Builds a cylindrical optical barrel / lens hood with a deep `inset_faces`
/// recessed cavity and an anti-reflective dark-cyan optical glass lens element.
fn make_optical_lens_hood(
    radius: f32,
    height: f32,
    segments: u32,
    bevel_width: f32,
    housing_slot: u32,
    lens_slot: u32,
) -> Result<HalfEdgeMesh, String> {
    let mut mesh = HalfEdgeMesh::cylinder_mesh(radius, height, segments);
    set_mesh_material(&mut mesh, housing_slot);
    if let Some(front_cap) = find_face_aligned(&mesh, Vec3::Y) {
        let rim_inner = mesh.inset_faces(&[front_cap], 0.22, 0.0)?;
        let cavity_floor = mesh.inset_faces(&rim_inner, 0.05, -height * 0.56)?;
        for fid in cavity_floor {
            mesh.faces_mut()[fid.0 as usize].material_slot = lens_slot;
        }
    }
    bevel_convex_edges(&mut mesh, bevel_width, 50.0)?;
    mesh.validate()?;
    Ok(mesh)
}

/// Builds an industrial drive-wheel drum with beveled tread shoulders and deep
/// twin-sided hub dishes for strong ambient occlusion and metallic rim wear.
fn make_drive_wheel_drum(
    radius: f32,
    width: f32,
    segments: u32,
    mat_slot: u32,
) -> Result<HalfEdgeMesh, String> {
    let mut mesh = HalfEdgeMesh::cylinder_mesh(radius, width, segments);
    set_mesh_material(&mut mesh, mat_slot);
    for axis in [Vec3::Y, Vec3::NEG_Y] {
        if let Some(cap) = find_face_aligned(&mesh, axis) {
            let rim = mesh.inset_faces(&[cap], 0.24, 0.0)?;
            let dish = mesh.inset_faces(&rim, 0.12, -width * 0.26)?;
            let _hub_boss = mesh.inset_faces(&dish, 0.48, width * 0.18)?;
        }
    }
    bevel_convex_edges(&mut mesh, 0.012, 48.0)?;
    mesh.validate()?;
    Ok(mesh)
}

/// Builds the iconic angled matte-graphite `AXLE_07` Sensor Head housing with
/// crisp longitudinal chamfers, stepped tapered nose shroud, and recessed dark
/// optical bay.
fn make_sensor_head_housing(housing_slot: u32) -> Result<HalfEdgeMesh, String> {
    let back_poly = [
        [-0.145, -0.105],
        [0.145, -0.105],
        [0.162, 0.035],
        [0.118, 0.128],
        [-0.118, 0.128],
        [-0.162, 0.035],
    ];
    let front_poly = [
        [-0.125, -0.095],
        [0.125, -0.095],
        [0.138, 0.028],
        [0.098, 0.112],
        [-0.098, 0.112],
        [-0.138, 0.028],
    ];
    let mut mesh = make_faceted_prism(&back_poly, &front_poly, 0.265, 0.013, housing_slot)?;
    if let Some(front_face) = find_face_aligned(&mesh, Vec3::Z) {
        mesh.inset_faces(&[front_face], 0.24, -0.055)?;
    }
    set_mesh_material(&mut mesh, housing_slot);
    mesh.validate()?;
    Ok(mesh)
}

/// Computes `(midpoint, rotation_from_Y, length)` aligning a Y-axis primitive from `a` to `b`.
fn orient_segment(a: Vec3, b: Vec3) -> (Vec3, Quat, f32) {
    let delta = b - a;
    let len = delta.length().max(1e-3);
    let dir = delta / len;
    let rot = Quat::from_rotation_arc(Vec3::Y, dir);
    ((a + b) * 0.5, rot, len)
}

fn make_cad_form(points: &[[f32; 2]], thick: f32) -> Result<Form, String> {
    let sketch = Sketch {
        outline: points.iter().copied().map(Corner::sharp).collect(),
        holes: Vec::new(),
        make: Make::Standing,
        thick,
        soft: 0.0,
    };
    Form::new(sketch).map_err(|e| format!("CAD Form build failed: {e:?}"))
}

fn add_form_part_with_material(
    assembly: &mut KitbashAssembly,
    name: &str,
    pivot: Vec3,
    form: &Form,
    mat_slot: u32,
) -> Result<(), String> {
    assembly.add_form_part(name, pivot, form)?;
    if let Some(part) = assembly.parts.get_mut(name) {
        set_mesh_material(&mut part.mesh, mat_slot);
    }
    Ok(())
}

/// Builds the complete `AXLE_07` Cobalt & Graphite Faceted Mech assembly.
fn build_axle07_mech_assembly() -> Result<KitbashAssembly, String> {
    let mut assembly = KitbashAssembly::new();

    // =========================================================================
    // 1. Cobalt Bodywork Faceted Armor Modules (MAT_COBALT = Slot 0)
    // =========================================================================

    // Sweeping faceted chest breastplate prism with recessed central armor vent bay.
    let mut chest_breastplate = make_faceted_prism(
        &[
            [-0.27, -0.24],
            [0.27, -0.24],
            [0.37, 0.04],
            [0.23, 0.28],
            [-0.23, 0.28],
            [-0.37, 0.04],
        ],
        &[
            [-0.19, -0.18],
            [0.19, -0.18],
            [0.26, 0.05],
            [0.16, 0.21],
            [-0.16, 0.21],
            [-0.26, 0.05],
        ],
        0.15,
        0.014,
        MAT_COBALT,
    )?;
    if let Some(front_hex) = find_face_aligned(&chest_breastplate, Vec3::Z) {
        let inner = chest_breastplate.inset_faces(&[front_hex], 0.34, -0.022)?;
        for fid in inner {
            chest_breastplate.faces_mut()[fid.0 as usize].material_slot = MAT_GRAPHITE;
        }
    }
    chest_breastplate.validate()?;
    assembly.add_part(KitbashPart {
        name: "cobalt_breastplate".to_owned(),
        pivot: Vec3::ZERO,
        mesh: chest_breastplate,
    });

    // Upper collar armor shroud framing the Sensor Head neck mount.
    let collar_shroud = make_faceted_prism(
        &[[-0.29, -0.06], [0.29, -0.06], [0.24, 0.09], [-0.24, 0.09]],
        &[[-0.22, -0.04], [0.22, -0.04], [0.18, 0.07], [-0.18, 0.07]],
        0.16,
        0.012,
        MAT_COBALT,
    )?;
    assembly.add_part(KitbashPart {
        name: "cobalt_collar".to_owned(),
        pivot: Vec3::ZERO,
        mesh: collar_shroud,
    });

    // Iconic razor-faceted sweeping shoulder cowl prism (mirrors photo-2.png!).
    let shoulder_cowl = make_faceted_prism(
        &[
            [-0.17, -0.26],
            [0.19, -0.22],
            [0.27, 0.06],
            [0.15, 0.31],
            [-0.15, 0.28],
            [-0.24, 0.02],
        ],
        &[
            [-0.09, -0.17],
            [0.12, -0.13],
            [0.17, 0.07],
            [0.08, 0.22],
            [-0.08, 0.19],
            [-0.15, 0.01],
        ],
        0.20,
        0.013,
        MAT_COBALT,
    )?;
    assembly.add_part(KitbashPart {
        name: "cobalt_shoulder_cowl".to_owned(),
        pivot: Vec3::ZERO,
        mesh: shoulder_cowl,
    });

    // Layered outer stealth shoulder winglet fin plate.
    let shoulder_winglet = make_faceted_prism(
        &[[-0.09, -0.23], [0.11, -0.19], [0.15, 0.15], [-0.06, 0.23]],
        &[[-0.05, -0.16], [0.06, -0.13], [0.08, 0.09], [-0.03, 0.16]],
        0.078,
        0.010,
        MAT_COBALT,
    )?;
    assembly.add_part(KitbashPart {
        name: "cobalt_shoulder_winglet".to_owned(),
        pivot: Vec3::ZERO,
        mesh: shoulder_winglet,
    });

    // Faceted cobalt forearm outer shield plate.
    let forearm_shield = make_faceted_prism(
        &[
            [-0.09, -0.19],
            [0.09, -0.19],
            [0.12, 0.02],
            [0.08, 0.20],
            [-0.08, 0.20],
            [-0.12, 0.02],
        ],
        &[
            [-0.055, -0.13],
            [0.055, -0.13],
            [0.075, 0.02],
            [0.05, 0.14],
            [-0.05, 0.14],
            [-0.075, 0.02],
        ],
        0.072,
        0.010,
        MAT_COBALT,
    )?;
    assembly.add_part(KitbashPart {
        name: "cobalt_forearm_shield".to_owned(),
        pivot: Vec3::ZERO,
        mesh: forearm_shield,
    });

    // Faceted cobalt outer gripper jaw armor shell.
    let gripper_outer_jaw = make_faceted_prism(
        &[
            [-0.042, -0.028],
            [0.042, -0.028],
            [0.036, 0.034],
            [-0.036, 0.034],
        ],
        &[
            [-0.026, -0.018],
            [0.026, -0.018],
            [0.022, 0.020],
            [-0.022, 0.020],
        ],
        0.135,
        0.007,
        MAT_COBALT,
    )?;
    assembly.add_part(KitbashPart {
        name: "cobalt_gripper_jaw".to_owned(),
        pivot: Vec3::ZERO,
        mesh: gripper_outer_jaw,
    });

    // Lower torso / pelvis beveled cobalt groin shield & dorsal cowl.
    assembly.add_part(KitbashPart {
        name: "cobalt_pelvis_shield".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_faceted_prism(
            &[
                [-0.14, -0.15],
                [0.14, -0.15],
                [0.21, 0.06],
                [0.16, 0.16],
                [-0.16, 0.16],
                [-0.21, 0.06],
            ],
            &[
                [-0.09, -0.10],
                [0.09, -0.10],
                [0.14, 0.05],
                [0.10, 0.11],
                [-0.10, 0.11],
                [-0.14, 0.05],
            ],
            0.095,
            0.012,
            MAT_COBALT,
        )?,
    });

    // Sweeping angled cobalt wheel-well fender arching over each drive wheel.
    assembly.add_part(KitbashPart {
        name: "cobalt_wheel_fender".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_faceted_prism(
            &[
                [-0.18, -0.12],
                [0.18, -0.12],
                [0.25, 0.04],
                [0.16, 0.16],
                [-0.16, 0.16],
                [-0.25, 0.04],
            ],
            &[
                [-0.13, -0.08],
                [0.13, -0.08],
                [0.18, 0.03],
                [0.11, 0.11],
                [-0.11, 0.11],
                [-0.18, 0.03],
            ],
            0.26,
            0.013,
            MAT_COBALT,
        )?,
    });

    // Faceted cobalt dorsal reactor shroud.
    assembly.add_part(KitbashPart {
        name: "cobalt_dorsal_cowl".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_faceted_prism(
            &[
                [-0.22, -0.22],
                [0.22, -0.22],
                [0.27, 0.04],
                [0.19, 0.24],
                [-0.19, 0.24],
                [-0.27, 0.04],
            ],
            &[
                [-0.16, -0.16],
                [0.16, -0.16],
                [0.20, 0.04],
                [0.13, 0.18],
                [-0.13, 0.18],
                [-0.20, 0.04],
            ],
            0.15,
            0.014,
            MAT_COBALT,
        )?,
    });

    // =========================================================================
    // 2. Sensor Graphite Head, Precision Optical Scope & Mechanical Parts (Slot 1)
    // =========================================================================

    // Iconic matte-graphite Sensor Head main housing.
    assembly.add_part(KitbashPart {
        name: "sensor_head_housing".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_sensor_head_housing(MAT_GRAPHITE)?,
    });

    // Stepped top graphite armor cover plate on Sensor Head.
    assembly.add_part(KitbashPart {
        name: "sensor_head_top_plate".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_box(Vec3::new(0.112, 0.024, 0.235), 0.007, MAT_GRAPHITE)?,
    });

    // Sensor Head chamfered front nose bezel brow with deep recessed dark sensor pocket.
    assembly.add_part(KitbashPart {
        name: "sensor_head_nose_bezel".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_recessed_beveled_box(
            Vec3::new(0.118, 0.088, 0.058),
            &[Vec3::Z],
            0.22,
            -0.036,
            0.009,
            MAT_GRAPHITE,
            None,
        )?,
    });

    // Side sensor rangefinder module flanking the right side of the Sensor Head.
    assembly.add_part(KitbashPart {
        name: "sensor_side_pod".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_recessed_beveled_box(
            Vec3::new(0.052, 0.068, 0.135),
            &[Vec3::Z],
            0.28,
            -0.024,
            0.008,
            MAT_GRAPHITE,
            None,
        )?,
    });

    // Top-mounted precision cylindrical optical scope / telephoto camera barrel!
    assembly.add_part(KitbashPart {
        name: "scope_eyepiece".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_cylinder(0.050, 0.13, 14, 0.006, MAT_GRAPHITE)?,
    });
    assembly.add_part(KitbashPart {
        name: "scope_tube".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_cylinder(0.041, 0.24, 14, 0.005, MAT_GRAPHITE)?,
    });
    assembly.add_part(KitbashPart {
        name: "scope_focus_ring".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_cylinder(0.056, 0.032, 14, 0.005, MAT_GRAPHITE)?,
    });
    assembly.add_part(KitbashPart {
        name: "scope_lens_hood".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_optical_lens_hood(0.062, 0.155, 16, 0.006, MAT_GRAPHITE, MAT_OPTIC)?,
    });

    // CAD Form parts: scope mounting rail clamp, neck swivel bracket, pelvis chassis, hydraulic pistons.
    let scope_mount_form = make_cad_form(
        &[
            [-0.045, -0.055],
            [0.045, -0.055],
            [0.058, 0.015],
            [0.032, 0.058],
            [-0.032, 0.058],
            [-0.058, 0.015],
        ],
        0.13,
    )?;
    add_form_part_with_material(
        &mut assembly,
        "scope_rail_clamp",
        Vec3::ZERO,
        &scope_mount_form,
        MAT_GRAPHITE,
    )?;

    let neck_bracket_form = make_cad_form(
        &[
            [-0.11, -0.09],
            [0.11, -0.09],
            [0.14, 0.02],
            [0.09, 0.10],
            [-0.09, 0.10],
            [-0.14, 0.02],
        ],
        0.18,
    )?;
    add_form_part_with_material(
        &mut assembly,
        "neck_swivel_bracket",
        Vec3::ZERO,
        &neck_bracket_form,
        MAT_GRAPHITE,
    )?;

    let pelvis_chassis_form = make_cad_form(
        &[
            [-0.24, -0.14],
            [0.24, -0.14],
            [0.34, -0.01],
            [0.27, 0.14],
            [-0.27, 0.14],
            [-0.34, -0.01],
        ],
        0.34,
    )?;
    add_form_part_with_material(
        &mut assembly,
        "pelvis_chassis",
        Vec3::ZERO,
        &pelvis_chassis_form,
        MAT_GRAPHITE,
    )?;

    let piston_clevis_form = make_cad_form(
        &[
            [-0.042, -0.14],
            [0.042, -0.14],
            [0.052, 0.0],
            [0.036, 0.14],
            [-0.036, 0.14],
            [-0.052, 0.0],
        ],
        0.075,
    )?;
    add_form_part_with_material(
        &mut assembly,
        "hydraulic_piston",
        Vec3::ZERO,
        &piston_clevis_form,
        MAT_GRAPHITE,
    )?;

    // Non-destructive ModifierStack: beveled + arrayed + mirrored dorsal cooling fin banks.
    let mut fin_base = HalfEdgeMesh::box_mesh(Vec3::new(0.048, 0.022, 0.11));
    for v in fin_base.vertices_mut() {
        v.position.x += 0.24;
    }
    let mut fin_stack = ModifierStack::new(fin_base);
    fin_stack.push(Modifier::Bevel {
        width: 0.008,
        only_weighted: false,
    });
    fin_stack.push(Modifier::LinearArray {
        count: 4,
        offset: Vec3::new(0.0, 0.076, -0.008),
    });
    fin_stack.push(Modifier::Mirror {
        axis: SymmetryAxis::X,
        weld_threshold: 0.0,
    });
    let mut cooling_fins = fin_stack.evaluate()?;
    set_mesh_material(&mut cooling_fins, MAT_GRAPHITE);
    assembly.add_part(KitbashPart {
        name: "dorsal_cooling_fins".to_owned(),
        pivot: Vec3::ZERO,
        mesh: cooling_fins,
    });

    // Core mechanical inner torso frame, waist swivel bearing & pivot drums.
    assembly.add_part(KitbashPart {
        name: "torso_inner_core".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_recessed_beveled_box(
            Vec3::new(0.30, 0.28, 0.23),
            &[Vec3::Z, Vec3::Y, Vec3::NEG_Z],
            0.26,
            -0.05,
            0.015,
            MAT_GRAPHITE,
            None,
        )?,
    });
    assembly.add_part(KitbashPart {
        name: "waist_swivel_column".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_cylinder(0.185, 0.30, 12, 0.012, MAT_GRAPHITE)?,
    });
    assembly.add_part(KitbashPart {
        name: "waist_gear_collar".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_cylinder(0.235, 0.085, 14, 0.009, MAT_GRAPHITE)?,
    });
    assembly.add_part(KitbashPart {
        name: "shoulder_pivot_drum".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_cylinder(0.135, 0.22, 12, 0.011, MAT_GRAPHITE)?,
    });
    assembly.add_part(KitbashPart {
        name: "joint_drum".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_cylinder(0.095, 0.19, 12, 0.010, MAT_GRAPHITE)?,
    });
    assembly.add_part(KitbashPart {
        name: "arm_strut".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_box(Vec3::new(0.078, 0.50, 0.088), 0.010, MAT_GRAPHITE)?,
    });
    assembly.add_part(KitbashPart {
        name: "wrist_palm_block".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_recessed_beveled_box(
            Vec3::new(0.092, 0.084, 0.105),
            &[Vec3::Z],
            0.28,
            -0.022,
            0.009,
            MAT_GRAPHITE,
            None,
        )?,
    });
    assembly.add_part(KitbashPart {
        name: "gripper_inner_pad".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_simple_beveled_box(Vec3::new(0.024, 0.022, 0.115), 0.005, MAT_GRAPHITE)?,
    });

    // Heavy industrial drive wheel drums, radial tread cleats & rear stabilizer caster.
    assembly.add_part(KitbashPart {
        name: "drive_wheel_drum".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_drive_wheel_drum(0.355, 0.26, 16, MAT_GRAPHITE)?,
    });
    assembly.add_part(KitbashPart {
        name: "wheel_tread_lug".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_simple_beveled_box(Vec3::new(0.028, 0.125, 0.036), 0.005, MAT_GRAPHITE)?,
    });
    assembly.add_part(KitbashPart {
        name: "rear_caster_wheel".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_drive_wheel_drum(0.16, 0.14, 12, MAT_GRAPHITE)?,
    });
    assembly.add_part(KitbashPart {
        name: "leg_swing_arm".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_box(Vec3::new(0.085, 0.50, 0.105), 0.010, MAT_GRAPHITE)?,
    });

    // =========================================================================
    // 3. Subtle Anti-Reflective Optical Sensor Glass Elements (MAT_OPTIC = Slot 2)
    // =========================================================================
    assembly.add_part(KitbashPart {
        name: "sensor_visor_optic".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_simple_beveled_box(Vec3::new(0.068, 0.014, 0.009), 0.003, MAT_OPTIC)?,
    });
    assembly.add_part(KitbashPart {
        name: "chest_telemetry_strip".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_simple_beveled_box(Vec3::new(0.056, 0.009, 0.008), 0.002, MAT_OPTIC)?,
    });

    // =========================================================================
    // 4. Hierarchical AXLE_07 Assembly (Grounded Flush at y = 0.0)
    // =========================================================================

    // Pelvis & Waist Swivel.
    let pelvis = assembly.add_node(AssemblyNode {
        name: "pelvis_chassis".to_owned(),
        part_name: "pelvis_chassis".to_owned(),
        parent: None,
        translation: Vec3::new(0.0, 0.88, 0.02),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "cobalt_pelvis_shield".to_owned(),
        part_name: "cobalt_pelvis_shield".to_owned(),
        parent: Some(pelvis),
        translation: Vec3::new(0.0, -0.01, 0.22),
        rotation: Quat::from_rotation_x(0.14),
        scale: Vec3::ONE,
    })?;

    let waist = assembly.add_node(AssemblyNode {
        name: "waist_swivel_column".to_owned(),
        part_name: "waist_swivel_column".to_owned(),
        parent: Some(pelvis),
        translation: Vec3::new(0.0, 0.24, 0.0),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "waist_gear_collar".to_owned(),
        part_name: "waist_gear_collar".to_owned(),
        parent: Some(waist),
        translation: Vec3::new(0.0, -0.04, 0.0),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;
    for (label, side) in [("left", 1.0_f32), ("right", -1.0_f32)] {
        assembly.add_node(AssemblyNode {
            name: format!("waist_piston_{label}"),
            part_name: "hydraulic_piston".to_owned(),
            parent: Some(waist),
            translation: Vec3::new(0.21 * side, 0.03, 0.11),
            rotation: Quat::from_rotation_z(-0.20 * side) * Quat::from_rotation_x(0.10),
            scale: Vec3::ONE,
        })?;
    }

    // Torso Core + Sweeping Faceted Cobalt Breastplate & Dorsal Pack.
    let torso = assembly.add_node(AssemblyNode {
        name: "torso_inner_core".to_owned(),
        part_name: "torso_inner_core".to_owned(),
        parent: Some(pelvis),
        translation: Vec3::new(0.0, 0.64, 0.03),
        rotation: Quat::from_rotation_x(0.06),
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "cobalt_breastplate".to_owned(),
        part_name: "cobalt_breastplate".to_owned(),
        parent: Some(torso),
        translation: Vec3::new(0.0, 0.02, 0.20),
        rotation: Quat::from_rotation_x(-0.10),
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "cobalt_collar".to_owned(),
        part_name: "cobalt_collar".to_owned(),
        parent: Some(torso),
        translation: Vec3::new(0.0, 0.29, 0.04),
        rotation: Quat::from_rotation_x(0.12),
        scale: Vec3::ONE,
    })?;
    // Subtle hairline telemetry indicator nestled inside the recessed breastplate vent.
    assembly.add_node(AssemblyNode {
        name: "chest_telemetry_strip".to_owned(),
        part_name: "chest_telemetry_strip".to_owned(),
        parent: Some(torso),
        translation: Vec3::new(0.0, 0.04, 0.335),
        rotation: Quat::from_rotation_x(-0.10),
        scale: Vec3::ONE,
    })?;

    let dorsal = assembly.add_node(AssemblyNode {
        name: "cobalt_dorsal_cowl".to_owned(),
        part_name: "cobalt_dorsal_cowl".to_owned(),
        parent: Some(torso),
        translation: Vec3::new(0.0, 0.04, -0.32),
        rotation: Quat::from_rotation_y(PI),
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "dorsal_cooling_fins".to_owned(),
        part_name: "dorsal_cooling_fins".to_owned(),
        parent: Some(dorsal),
        translation: Vec3::new(0.0, -0.11, 0.08),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;

    // Iconic Matte-Graphite Sensor Head + Top Cylindrical Optical Scope Barrel!
    let neck = assembly.add_node(AssemblyNode {
        name: "neck_swivel_bracket".to_owned(),
        part_name: "neck_swivel_bracket".to_owned(),
        parent: Some(torso),
        translation: Vec3::new(0.0, 0.37, 0.04),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;

    // Slight forward alert pitch & subtle yaw mirroring photo-2.png's Sensor Head stance.
    let head = assembly.add_node(AssemblyNode {
        name: "sensor_head_housing".to_owned(),
        part_name: "sensor_head_housing".to_owned(),
        parent: Some(neck),
        translation: Vec3::new(0.02, 0.16, 0.12),
        rotation: Quat::from_rotation_y(-0.10) * Quat::from_rotation_x(0.24),
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "sensor_head_top_plate".to_owned(),
        part_name: "sensor_head_top_plate".to_owned(),
        parent: Some(head),
        translation: Vec3::new(0.0, 0.126, -0.01),
        rotation: Quat::from_rotation_x(0.04),
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "sensor_head_nose_bezel".to_owned(),
        part_name: "sensor_head_nose_bezel".to_owned(),
        parent: Some(head),
        translation: Vec3::new(0.0, -0.005, 0.275),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "sensor_visor_optic".to_owned(),
        part_name: "sensor_visor_optic".to_owned(),
        parent: Some(head),
        translation: Vec3::new(0.0, 0.002, 0.289),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "sensor_side_pod".to_owned(),
        part_name: "sensor_side_pod".to_owned(),
        parent: Some(head),
        translation: Vec3::new(0.185, 0.015, -0.02),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;

    // Top-mounted precision cylindrical Optical Sight Scope / Camera Barrel.
    let scope_mount = assembly.add_node(AssemblyNode {
        name: "scope_rail_clamp".to_owned(),
        part_name: "scope_rail_clamp".to_owned(),
        parent: Some(head),
        translation: Vec3::new(-0.088, 0.165, -0.02),
        rotation: Quat::from_rotation_z(0.12),
        scale: Vec3::ONE,
    })?;
    let scope_rot = Quat::from_rotation_x(FRAC_PI_2);
    assembly.add_node(AssemblyNode {
        name: "scope_eyepiece".to_owned(),
        part_name: "scope_eyepiece".to_owned(),
        parent: Some(scope_mount),
        translation: Vec3::new(0.0, 0.072, -0.145),
        rotation: scope_rot,
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "scope_tube".to_owned(),
        part_name: "scope_tube".to_owned(),
        parent: Some(scope_mount),
        translation: Vec3::new(0.0, 0.072, 0.025),
        rotation: scope_rot,
        scale: Vec3::ONE,
    })?;
    for (ring_idx, z_ring) in [-0.045_f32, 0.085_f32].iter().enumerate() {
        assembly.add_node(AssemblyNode {
            name: format!("scope_focus_ring_{ring_idx}"),
            part_name: "scope_focus_ring".to_owned(),
            parent: Some(scope_mount),
            translation: Vec3::new(0.0, 0.072, *z_ring),
            rotation: scope_rot,
            scale: Vec3::ONE,
        })?;
    }
    assembly.add_node(AssemblyNode {
        name: "scope_lens_hood".to_owned(),
        part_name: "scope_lens_hood".to_owned(),
        parent: Some(scope_mount),
        translation: Vec3::new(0.0, 0.072, 0.210),
        rotation: scope_rot,
        scale: Vec3::ONE,
    })?;

    // Sweeping Faceted Cobalt Shoulder Shields & Exposed Graphite Shoulder Pivots.
    for (prefix, side) in [("left", 1.0_f32), ("right", -1.0_f32)] {
        let pivot_node = assembly.add_node(AssemblyNode {
            name: format!("{prefix}_shoulder_pivot"),
            part_name: "shoulder_pivot_drum".to_owned(),
            parent: Some(torso),
            translation: Vec3::new(0.42 * side, 0.14, 0.01),
            rotation: Quat::from_rotation_z(FRAC_PI_2),
            scale: Vec3::ONE,
        })?;

        // Massive angled faceted cobalt shoulder cowl prism (mirrors photo-2.png!).
        assembly.add_node(AssemblyNode {
            name: format!("{prefix}_cobalt_shoulder_cowl"),
            part_name: "cobalt_shoulder_cowl".to_owned(),
            parent: Some(torso),
            translation: Vec3::new(0.58 * side, 0.20, 0.05),
            rotation: Quat::from_rotation_y(0.28 * side)
                * Quat::from_rotation_z(-0.34 * side)
                * Quat::from_rotation_x(0.14),
            scale: Vec3::new(1.0, 1.06, 1.12),
        })?;
        assembly.add_node(AssemblyNode {
            name: format!("{prefix}_cobalt_shoulder_winglet"),
            part_name: "cobalt_shoulder_winglet".to_owned(),
            parent: Some(torso),
            translation: Vec3::new(0.74 * side, 0.27, 0.03),
            rotation: Quat::from_rotation_y(0.36 * side) * Quat::from_rotation_z(-0.46 * side),
            scale: Vec3::ONE,
        })?;
        let _ = pivot_node;
    }

    // Articulated Arms & Precision Opposing Mechanical Arm Grippers.
    let arm_configs = [
        // Left arm (+X): raised slightly forward for expressive gripper silhouette.
        (
            "left",
            1.0_f32,
            Vec3::new(0.52, 1.62, 0.05),
            Vec3::new(0.76, 1.32, 0.18),
            Vec3::new(0.62, 1.20, 0.56),
        ),
        // Right arm (-X): forward-braced utility stance (prominent in photo-2.png angle!).
        (
            "right",
            -1.0_f32,
            Vec3::new(-0.52, 1.62, 0.05),
            Vec3::new(-0.74, 1.34, 0.22),
            Vec3::new(-0.56, 1.24, 0.58),
        ),
    ];

    for (prefix, side, shoulder, elbow, wrist) in arm_configs {
        let (mid_ua, rot_ua, len_ua) = orient_segment(shoulder, elbow);
        assembly.add_node(AssemblyNode {
            name: format!("{prefix}_upper_arm"),
            part_name: "arm_strut".to_owned(),
            parent: None,
            translation: mid_ua,
            rotation: rot_ua,
            scale: Vec3::new(1.0, len_ua * 1.04, 1.0),
        })?;
        assembly.add_node(AssemblyNode {
            name: format!("{prefix}_elbow_drum"),
            part_name: "joint_drum".to_owned(),
            parent: None,
            translation: elbow,
            rotation: Quat::from_rotation_z(FRAC_PI_2),
            scale: Vec3::splat(1.05),
        })?;

        let (mid_fa, rot_fa, len_fa) = orient_segment(elbow, wrist);
        assembly.add_node(AssemblyNode {
            name: format!("{prefix}_forearm_strut"),
            part_name: "arm_strut".to_owned(),
            parent: None,
            translation: mid_fa,
            rotation: rot_fa,
            scale: Vec3::new(0.96, len_fa * 1.04, 0.96),
        })?;
        // Faceted cobalt forearm outer guard.
        assembly.add_node(AssemblyNode {
            name: format!("{prefix}_cobalt_forearm_shield"),
            part_name: "cobalt_forearm_shield".to_owned(),
            parent: None,
            translation: mid_fa + Vec3::new(0.085 * side, 0.03, 0.03),
            rotation: rot_fa * Quat::from_rotation_y(FRAC_PI_2 * side),
            scale: Vec3::new(1.0, len_fa * 2.15, 1.0),
        })?;

        // Wrist palm actuator + opposing precision mechanical gripper jaws.
        let palm_rot = Quat::from_rotation_y(-0.22 * side) * Quat::from_rotation_x(0.16);
        let palm = assembly.add_node(AssemblyNode {
            name: format!("{prefix}_wrist_palm"),
            part_name: "wrist_palm_block".to_owned(),
            parent: None,
            translation: wrist,
            rotation: palm_rot,
            scale: Vec3::ONE,
        })?;

        for (jaw_label, jaw_dir) in [("upper", 1.0_f32), ("lower", -1.0_f32)] {
            let jaw_rot = Quat::from_rotation_x(-0.22 * jaw_dir);
            assembly.add_node(AssemblyNode {
                name: format!("{prefix}_gripper_outer_{jaw_label}"),
                part_name: "cobalt_gripper_jaw".to_owned(),
                parent: Some(palm),
                translation: Vec3::new(0.0, 0.068 * jaw_dir, 0.165),
                rotation: jaw_rot,
                scale: Vec3::ONE,
            })?;
            assembly.add_node(AssemblyNode {
                name: format!("{prefix}_gripper_pad_{jaw_label}"),
                part_name: "gripper_inner_pad".to_owned(),
                parent: Some(palm),
                translation: Vec3::new(0.0, 0.038 * jaw_dir, 0.175),
                rotation: jaw_rot,
                scale: Vec3::ONE,
            })?;
        }
    }

    // Industrial Drive-Wheel Leg Assemblies (Left +X, Right -X, grounded at y = 0.0).
    for (prefix, side) in [("left", 1.0_f32), ("right", -1.0_f32)] {
        let hip_anchor = Vec3::new(0.32 * side, 0.86, 0.02);
        let knee_joint = Vec3::new(0.50 * side, 0.68, 0.14);
        let wheel_axle = Vec3::new(0.54 * side, 0.365, 0.04);

        assembly.add_node(AssemblyNode {
            name: format!("{prefix}_hip_drum"),
            part_name: "joint_drum".to_owned(),
            parent: None,
            translation: hip_anchor,
            rotation: Quat::from_rotation_z(FRAC_PI_2),
            scale: Vec3::new(1.12, 1.15, 1.12),
        })?;

        let (mid_up, rot_up, len_up) = orient_segment(hip_anchor, knee_joint);
        assembly.add_node(AssemblyNode {
            name: format!("{prefix}_upper_leg_arm"),
            part_name: "leg_swing_arm".to_owned(),
            parent: None,
            translation: mid_up,
            rotation: rot_up,
            scale: Vec3::new(1.0, len_up * 1.12, 1.0),
        })?;
        assembly.add_node(AssemblyNode {
            name: format!("{prefix}_knee_drum"),
            part_name: "joint_drum".to_owned(),
            parent: None,
            translation: knee_joint,
            rotation: Quat::from_rotation_z(FRAC_PI_2),
            scale: Vec3::splat(1.06),
        })?;

        let (mid_lo, rot_lo, len_lo) = orient_segment(knee_joint, wheel_axle);
        assembly.add_node(AssemblyNode {
            name: format!("{prefix}_lower_leg_arm"),
            part_name: "leg_swing_arm".to_owned(),
            parent: None,
            translation: mid_lo,
            rotation: rot_lo,
            scale: Vec3::new(0.95, len_lo * 1.10, 0.95),
        })?;

        // Hydraulic shock damper strut behind leg swing-arm.
        assembly.add_node(AssemblyNode {
            name: format!("{prefix}_leg_piston"),
            part_name: "hydraulic_piston".to_owned(),
            parent: None,
            translation: Vec3::new(0.41 * side, 0.60, -0.07),
            rotation: Quat::from_rotation_z(-0.32 * side) * Quat::from_rotation_x(-0.18),
            scale: Vec3::new(1.15, 1.45, 1.15),
        })?;

        // Sweeping faceted cobalt wheel-well fender arching over the drive wheel.
        assembly.add_node(AssemblyNode {
            name: format!("{prefix}_cobalt_wheel_fender"),
            part_name: "cobalt_wheel_fender".to_owned(),
            parent: None,
            translation: Vec3::new(0.56 * side, 0.72, 0.06),
            rotation: Quat::from_rotation_z(-0.22 * side) * Quat::from_rotation_x(-0.12),
            scale: Vec3::ONE,
        })?;

        // Heavy Industrial Drive Wheel Drum + 12 radial chamfered tread cleats.
        // Outer radius with lugs = 0.355 + 0.010 = 0.365 -> sits flush on y = 0.0!
        let wheel_node = assembly.add_node(AssemblyNode {
            name: format!("{prefix}_drive_wheel"),
            part_name: "drive_wheel_drum".to_owned(),
            parent: None,
            translation: wheel_axle,
            rotation: Quat::from_rotation_z(FRAC_PI_2),
            scale: Vec3::ONE,
        })?;
        const LUG_COUNT: usize = 10;
        for lug_i in 0..LUG_COUNT {
            let theta = (lug_i as f32 / LUG_COUNT as f32) * TAU;
            let (s, c) = theta.sin_cos();
            let r_lug = 0.342;
            assembly.add_node(AssemblyNode {
                name: format!("{prefix}_wheel_lug_{lug_i}"),
                part_name: "wheel_tread_lug".to_owned(),
                parent: Some(wheel_node),
                translation: Vec3::new(c * r_lug, 0.0, s * r_lug),
                rotation: Quat::from_rotation_y(-theta),
                scale: Vec3::ONE,
            })?;
        }
    }

    // Rear industrial stabilizer strut & omni-caster wheel (grounded flush at y = 0.0).
    let rear_top = Vec3::new(0.0, 0.84, -0.18);
    let rear_wheel_pos = Vec3::new(0.0, 0.16, -0.54);
    let (mid_rs, rot_rs, len_rs) = orient_segment(rear_top, rear_wheel_pos);
    assembly.add_node(AssemblyNode {
        name: "rear_stabilizer_strut".to_owned(),
        part_name: "leg_swing_arm".to_owned(),
        parent: None,
        translation: mid_rs,
        rotation: rot_rs,
        scale: Vec3::new(0.85, len_rs * 1.05, 0.85),
    })?;
    assembly.add_node(AssemblyNode {
        name: "rear_caster_wheel".to_owned(),
        part_name: "rear_caster_wheel".to_owned(),
        parent: None,
        translation: rear_wheel_pos,
        rotation: Quat::from_rotation_z(FRAC_PI_2),
        scale: Vec3::ONE,
    })?;

    Ok(assembly)
}

// =============================================================================
// Stage 4: Dual Finish Cook (Base Finish 0% vs Aged Finish 65%)
// =============================================================================

/// Builds the `AXLE_07` Cobalt Bodywork stack using `MaterialStack::cobalt_axle_mech(...)`
/// at the requested `patina_strength` (`0.0` = Base Finish, `0.65` = Aged Finish).
fn build_cobalt_bodywork_stack(patina_strength: f32) -> MaterialStack {
    let mut stack = MaterialStack::cobalt_axle_mech(
        // Deep anodized cobalt blue (#193568 family) tuned for crisp metallic sky reflections.
        LinearRgb::new(0.085, 0.185, 0.41),
        // Crisp brushed steel exposed along faceted chamfer bevels without chrome blowout.
        LinearRgb::new(0.72, 0.77, 0.84),
        // Deep soot & hydraulic oil buildup inside occluded joints & seams.
        LinearRgb::new(0.035, 0.04, 0.05),
        // Subtle warm bronze-olive hub tarnish near collars and recesses.
        LinearRgb::new(0.32, 0.27, 0.17),
        // Subtle pale industrial tread dust on lower wheel fenders & upward facets.
        LinearRgb::new(0.38, 0.37, 0.34),
    )
    .with_patina_strength(patina_strength);

    // Calibrate chamfer rub & fine scuffs thresholds so broad flat cobalt armor
    // panels stay rich metallic blue while broken-up steel edge wear hugs every
    // sharp faceted bevel just like photo-2.png.
    for layer in &mut stack.layers {
        match layer.name.as_str() {
            "Chamfer Rub" => {
                layer.opacity = 0.78;
                if let SmartMask::ChamferWear {
                    curvature_threshold,
                    sharpness,
                    scratch_scale,
                    scratch_contrast,
                    ..
                } = &mut layer.mask
                {
                    *curvature_threshold = 0.70;
                    *sharpness = 8.2;
                    *scratch_scale = 22.0;
                    *scratch_contrast = 0.70;
                }
            }
            "Fine Scuffs" => {
                layer.opacity = 0.44;
                if let SmartMask::ChamferWear {
                    curvature_threshold,
                    sharpness,
                    scratch_scale,
                    scratch_contrast,
                    ..
                } = &mut layer.mask
                {
                    *curvature_threshold = 0.74;
                    *sharpness = 9.2;
                    *scratch_scale = 38.0;
                    *scratch_contrast = 0.80;
                }
            }
            "Tread Dust" => {
                layer.opacity = 0.30;
            }
            _ => {}
        }
    }
    stack
}

/// Builds the `Sensor Graphite` look-dev stack matching `photo-2.png`'s material panel
/// (`metallic: 0.53`, `roughness: 0.29`, `Coating Variation`, `Chamfer Rub`,
/// `Recess Buildup`, warm olive-bronze `Hub Tarnish`, `Fine Scuffs`, `Tread Dust`).
fn build_sensor_graphite_stack(patina_strength: f32) -> MaterialStack {
    let graphite = LinearRgb::new(0.125, 0.132, 0.146);
    let steel_rub = LinearRgb::new(0.64, 0.68, 0.75);
    let recess_soot = LinearRgb::new(0.03, 0.034, 0.038);
    let warm_tarnish = LinearRgb::new(0.36, 0.31, 0.17);
    let tread_dust = LinearRgb::new(0.36, 0.35, 0.32);

    let dust_mask = SmartMask::HeightBand {
        min_y: -0.10,
        max_y: 0.38,
        softness: 0.20,
    }
    .max(SmartMask::TopDust {
        normal_threshold: 0.82,
        sharpness: 4.2,
        breakup_scale: 11.0,
        seed: 913,
    });

    MaterialStack::new("AXLE_07 Sensor Graphite")
        .with_bump_strength(1.45)
        .with_patina_strength(patina_strength)
        .with_layer(MaterialLayer::new(
            "Base Sensor Graphite",
            LayerSurface::solid(graphite, 0.29, 0.53)
                .with_height(0.08)
                .with_variation(0.04, 7.0, 901),
            SmartMask::Full,
        ))
        .with_layer(
            MaterialLayer::new(
                "Coating Variation",
                LayerSurface::solid(LinearRgb::new(0.17, 0.18, 0.20), 0.34, 0.48),
                SmartMask::TriplanarNoise {
                    scale: 12.0,
                    blend_sharpness: 2.6,
                    octaves: 4,
                    seed: 907,
                },
            )
            .with_opacity(0.34),
        )
        .with_layer(
            MaterialLayer::new(
                "Chamfer Rub",
                LayerSurface::solid(steel_rub, 0.20, 0.88)
                    .with_height(-0.12)
                    .with_variation(0.08, 22.0, 919),
                SmartMask::ChamferWear {
                    curvature_threshold: 0.77,
                    sharpness: 9.2,
                    scratch_scale: 24.0,
                    scratch_contrast: 0.74,
                    seed: 929,
                },
            )
            .with_opacity(0.62)
            .with_blend_mode(StackBlendMode::Screen),
        )
        .with_layer(
            MaterialLayer::new(
                "Recess Buildup",
                LayerSurface::solid(recess_soot, 0.88, 0.10).with_height(-0.08),
                SmartMask::RecessGrime {
                    ao_weight: 0.74,
                    curvature_weight: 0.26,
                    contrast: 1.85,
                    breakup_scale: 9.0,
                    seed: 937,
                },
            )
            .with_opacity(0.84)
            .with_blend_mode(StackBlendMode::Multiply),
        )
        .with_layer(
            MaterialLayer::new(
                "Hub Tarnish",
                LayerSurface::solid(warm_tarnish, 0.46, 0.44).with_height(-0.04),
                SmartMask::RecessGrime {
                    ao_weight: 0.48,
                    curvature_weight: 0.52,
                    contrast: 1.30,
                    breakup_scale: 13.0,
                    seed: 947,
                },
            )
            .with_opacity(0.66)
            .with_blend_mode(StackBlendMode::Overlay),
        )
        .with_layer(
            MaterialLayer::new(
                "Fine Scuffs",
                LayerSurface::solid(steel_rub, 0.22, 0.84).with_height(-0.08),
                SmartMask::ChamferWear {
                    curvature_threshold: 0.79,
                    sharpness: 10.2,
                    scratch_scale: 42.0,
                    scratch_contrast: 0.82,
                    seed: 953,
                },
            )
            .with_opacity(0.40)
            .with_blend_mode(StackBlendMode::Add),
        )
        .with_layer(
            MaterialLayer::new(
                "Tread Dust",
                LayerSurface::solid(tread_dust, 0.90, 0.04)
                    .with_height(0.06)
                    .with_variation(0.12, 10.0, 967),
                dust_mask,
            )
            .with_opacity(0.34),
        )
}

/// Blends high-to-low geometric tangent normals with Sobel micro-relief normals
/// derived from the material stack height field using Whiteout blending.
fn combine_tangent_normals(baked: &BakedMeshMaps, pbr: &BakedPbrMaps) -> Vec<u8> {
    let height_normals = pbr.bake_normal_map();
    let count = baked.tangent_normal.len();
    let mut out = Vec::with_capacity(count * 4);
    let (h_chunks, _) = height_normals.as_chunks::<4>();

    for (idx, &geo) in baked.tangent_normal.iter().enumerate() {
        let g = Vec3::from(geo).normalize_or(Vec3::Z);
        let h_px = h_chunks.get(idx).copied().unwrap_or([128, 128, 255, 255]);
        let h = Vec3::new(
            (h_px[0] as f32 / 255.0) * 2.0 - 1.0,
            (h_px[1] as f32 / 255.0) * 2.0 - 1.0,
            (h_px[2] as f32 / 255.0) * 2.0 - 1.0,
        )
        .normalize_or(Vec3::Z);

        let blended =
            Vec3::new(g.x + h.x * 0.75, g.y + h.y * 0.75, g.z * h.z).normalize_or(Vec3::Z);
        out.push(((blended.x * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8);
        out.push(((blended.y * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8);
        out.push(((blended.z * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8);
        out.push(255);
    }
    out
}

fn encode_picture(width: u32, height: u32, rgba: Vec<u8>) -> Result<Picture, Box<dyn Error>> {
    let png_bytes = encode_png(&RgbaImage {
        width,
        height,
        rgba,
    })?;
    Ok(Picture::new(png_bytes)?)
}

fn build_embedded_maps(
    baked: &BakedMeshMaps,
    pbr: &BakedPbrMaps,
    ao_rgba8: &[u8],
) -> Result<(Maps, Vec<u8>), Box<dyn Error>> {
    let combined_normals = combine_tangent_normals(baked, pbr);
    let maps = Maps {
        color: Some(encode_picture(
            baked.width,
            baked.height,
            pbr.albedo_rgba8.clone(),
        )?),
        bumps: Some(encode_picture(
            baked.width,
            baked.height,
            combined_normals.clone(),
        )?),
        surface: Some(encode_picture(
            baked.width,
            baked.height,
            pbr.metallic_roughness_rgba8.clone(),
        )?),
        shade: Some(encode_picture(
            baked.width,
            baked.height,
            ao_rgba8.to_vec(),
        )?),
        glow: None,
    };
    Ok((maps, combined_normals))
}

/// Rasterizes per-texel material slot IDs from the material-split UV atlas so
/// the 8-panel texture contact sheet displays cobalt islands in cobalt and
/// graphite islands in graphite.
fn rasterize_uv_material_map(mesh: &BakeTriMesh, width: u32, height: u32) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    let mut mat_map = vec![u8::MAX; w * h];

    let edge = |ax: f32, ay: f32, bx: f32, by: f32, px: f32, py: f32| -> f32 {
        (px - ax) * (by - ay) - (py - ay) * (bx - ax)
    };

    let (tris, _) = mesh.indices.as_chunks::<3>();
    for (ti, &[i0, i1, i2]) in tris.iter().enumerate() {
        let slot = mesh.triangle_materials.get(ti).copied().unwrap_or(0) as u8;
        let uv0 = mesh.uvs[i0 as usize];
        let uv1 = mesh.uvs[i1 as usize];
        let uv2 = mesh.uvs[i2 as usize];

        let ax = uv0[0] * width as f32;
        let ay = uv0[1] * height as f32;
        let bx = uv1[0] * width as f32;
        let by = uv1[1] * height as f32;
        let cx = uv2[0] * width as f32;
        let cy = uv2[1] * height as f32;

        let area = edge(ax, ay, bx, by, cx, cy);
        if area.abs() < 1e-6 {
            continue;
        }
        let min_x = ax.min(bx).min(cx).floor().max(0.0) as usize;
        let max_x = ax.max(bx).max(cx).ceil().min((w - 1) as f32) as usize;
        let min_y = ay.min(by).min(cy).floor().max(0.0) as usize;
        let max_y = ay.max(by).max(cy).ceil().min((h - 1) as f32) as usize;

        for y in min_y..=max_y {
            let py = y as f32 + 0.5;
            for x in min_x..=max_x {
                let px = x as f32 + 0.5;
                let w0 = edge(bx, by, cx, cy, px, py);
                let w1 = edge(cx, cy, ax, ay, px, py);
                let w2 = edge(ax, ay, bx, by, px, py);
                let inside = if area > 0.0 {
                    w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4
                } else {
                    w0 <= 1e-4 && w1 <= 1e-4 && w2 <= 1e-4
                };
                if inside {
                    mat_map[y * w + x] = slot;
                }
            }
        }
    }

    // 4px border dilation matching the bake config.
    for _ in 0..4 {
        let prev = mat_map.clone();
        for y in 0..h {
            for x in 0..w {
                let idx = y * w + x;
                if prev[idx] != u8::MAX {
                    continue;
                }
                let neighbors = [
                    (x.saturating_sub(1), y),
                    ((x + 1).min(w - 1), y),
                    (x, y.saturating_sub(1)),
                    (x, (y + 1).min(h - 1)),
                ];
                for (nx, ny) in neighbors {
                    let v = prev[ny * w + nx];
                    if v != u8::MAX {
                        mat_map[idx] = v;
                        break;
                    }
                }
            }
        }
    }

    mat_map
}

fn composite_rgba_by_material(
    mat_map: &[u8],
    cobalt_rgba: &[u8],
    graphite_rgba: &[u8],
    bg: [u8; 4],
) -> Vec<u8> {
    let mut out = vec![0u8; mat_map.len() * 4];
    let (out_px, _) = out.as_chunks_mut::<4>();
    let (cob_px, _) = cobalt_rgba.as_chunks::<4>();
    let (gra_px, _) = graphite_rgba.as_chunks::<4>();
    for (idx, &slot) in mat_map.iter().enumerate() {
        out_px[idx] = match slot {
            0 => cob_px[idx],
            1 => gra_px[idx],
            2 => [42, 206, 245, 255],
            _ => bg,
        };
    }
    out
}

fn composite_height_grayscale(
    mat_map: &[u8],
    cobalt_height: &[f32],
    graphite_height: &[f32],
) -> Vec<u8> {
    let mut out = vec![0u8; mat_map.len() * 4];
    let (out_px, _) = out.as_chunks_mut::<4>();
    for (idx, &slot) in mat_map.iter().enumerate() {
        let h = match slot {
            0 => cobalt_height[idx],
            1 => graphite_height[idx],
            2 => 0.15,
            _ => 0.0,
        };
        let v = ((h * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
        out_px[idx] = [v, v, v, 255];
    }
    out
}

// =============================================================================
// Stage 5–6: Custom 20-Bone `AXLE_07` Rig, Dual GLB Export & SkinnedLodChain
// =============================================================================

fn build_axle07_skeleton() -> SkeletonTemplate {
    let p = Vec3::new;
    SkeletonTemplate {
        name: "axle07_mech".to_owned(),
        bones: vec![
            BoneSpec::new("Pelvis", Option::<&str>::None, p(0.0, 0.88, 0.02)),
            BoneSpec::new("WaistSwivel", Some("Pelvis"), p(0.0, 1.12, 0.02)),
            BoneSpec::new("Torso", Some("WaistSwivel"), p(0.0, 1.52, 0.05)),
            BoneSpec::new("NeckSwivel", Some("Torso"), p(0.0, 1.89, 0.07)),
            BoneSpec::new("SensorHead", Some("NeckSwivel"), p(0.02, 2.05, 0.19)),
            BoneSpec::new("OpticalScope", Some("SensorHead"), p(-0.07, 2.24, 0.22)),
            BoneSpec::new("LeftShoulderPivot", Some("Torso"), p(0.42, 1.66, 0.06)),
            BoneSpec::new(
                "LeftUpperArm",
                Some("LeftShoulderPivot"),
                p(0.64, 1.47, 0.12),
            ),
            BoneSpec::new("LeftForearm", Some("LeftUpperArm"), p(0.76, 1.32, 0.18)),
            BoneSpec::new("LeftGripper", Some("LeftForearm"), p(0.62, 1.20, 0.56)),
            BoneSpec::new("RightShoulderPivot", Some("Torso"), p(-0.42, 1.66, 0.06)),
            BoneSpec::new(
                "RightUpperArm",
                Some("RightShoulderPivot"),
                p(-0.63, 1.48, 0.14),
            ),
            BoneSpec::new("RightForearm", Some("RightUpperArm"), p(-0.74, 1.34, 0.22)),
            BoneSpec::new("RightGripper", Some("RightForearm"), p(-0.56, 1.24, 0.58)),
            BoneSpec::new("LeftHipAxle", Some("Pelvis"), p(0.32, 0.86, 0.02)),
            BoneSpec::new("LeftLegStrut", Some("LeftHipAxle"), p(0.50, 0.68, 0.14)),
            BoneSpec::new("LeftDriveWheel", Some("LeftLegStrut"), p(0.54, 0.365, 0.04)),
            BoneSpec::new("RightHipAxle", Some("Pelvis"), p(-0.32, 0.86, 0.02)),
            BoneSpec::new("RightLegStrut", Some("RightHipAxle"), p(-0.50, 0.68, 0.14)),
            BoneSpec::new(
                "RightDriveWheel",
                Some("RightLegStrut"),
                p(-0.54, 0.365, 0.04),
            ),
            BoneSpec::new("RearStabilizer", Some("Pelvis"), p(0.0, 0.16, -0.54)),
        ],
    }
}

fn build_rigged_axle07_character(
    unwrapped_mesh: &BakeTriMesh,
    cobalt_maps: Maps,
    graphite_maps: Maps,
    finish_label: &str,
) -> Result<Character, String> {
    let skeleton = build_axle07_skeleton();

    let base_mesh = CreatureBaseMesh {
        positions: unwrapped_mesh.positions.clone(),
        normals: unwrapped_mesh.normals.clone(),
        uvs: unwrapped_mesh
            .uvs
            .iter()
            .map(|&[u, v]| Vec2::new(u, v))
            .collect(),
        indices: unwrapped_mesh.indices.clone(),
        triangle_materials: unwrapped_mesh
            .triangle_materials
            .iter()
            .map(|&m| m as usize)
            .collect(),
    };

    // Slot 0: Cobalt Bodywork (Color::WHITE + metallic/roughness 1.0 preserves baked PNG channels).
    let cobalt_mat = CreatureMaterialSpec::new(
        format!("CobaltBodywork_{finish_label}"),
        Color::WHITE,
        1.0,
        1.0,
    )
    .with_stuff(Stuff::Plain)
    .with_maps(cobalt_maps);

    // Slot 1: Sensor Graphite (Color::WHITE + metallic/roughness 1.0 preserves baked PNG channels).
    let graphite_mat = CreatureMaterialSpec::new(
        format!("SensorGraphite_{finish_label}"),
        Color::WHITE,
        1.0,
        1.0,
    )
    .with_stuff(Stuff::Plain)
    .with_maps(graphite_maps);

    // Slot 2: Subtle dark anti-reflective sapphire-cyan optical glass lens.
    let optic_mat = CreatureMaterialSpec::new(
        "OpticalCyanLens",
        Color::rgb(0.05, 0.28, 0.42), // design-lint: Showcase palette colour.
        0.06,
        0.22,
    )
    .with_stuff(Stuff::Plain);

    let builder = CreatureBuilder::new(skeleton)
        .with_base_mesh(base_mesh)
        .with_skin_bind(SkinBindConfig {
            max_influences: 2,
            falloff_power: 4.0,
        })
        .with_material(cobalt_mat)
        .with_material(graphite_mat)
        .with_material(optic_mat)
        .with_corrective_shape(CorrectiveShapeSpec {
            name: "gripper_clamp_flex".to_owned(),
            driven_bone: "LeftGripper".to_owned(),
            trigger_axis: Vec3::X,
            trigger_angle_rad: 0.85,
            bulge_direction: Vec3::Z,
            bulge_amplitude: 0.018,
            influence_extent: 0.34,
        });

    let mut character = builder.build()?;
    if let Some(optic) = character.materials.get_mut(MAT_OPTIC as usize) {
        optic.glow = Color::rgb(0.08, 0.44, 0.62); // design-lint: Showcase palette colour.
    }
    Ok(character)
}

fn character_to_skinned_mesh_input(character: &Character) -> SkinnedMeshInput {
    let mut bone_index: HashMap<BoneId, u16> = HashMap::new();
    for (idx, (bone_id, _)) in character.rig.bones().enumerate() {
        bone_index.insert(bone_id, idx as u16);
    }

    let mut point_index: HashMap<PointId, u32> = HashMap::new();
    let mut positions = Vec::new();
    let mut skin = Vec::new();

    for (point_id, point) in character.mesh.points() {
        let idx = positions.len() as u32;
        point_index.insert(point_id, idx);
        positions.push(point.at);

        let mut joints = [0u16; 4];
        let mut weights = [0.0f32; 4];
        for (slot, &(bone_id, w)) in point.weights.shares().iter().take(4).enumerate() {
            joints[slot] = bone_index.get(&bone_id).copied().unwrap_or(0);
            weights[slot] = w;
        }
        skin.push(SkinInfluence { joints, weights });
    }

    let vert_count = positions.len();
    let mut normals = vec![Vec3::ZERO; vert_count];
    let mut uvs = vec![[0.0f32; 2]; vert_count];
    let mut uv_assigned = vec![false; vert_count];
    let mut indices = Vec::new();
    let mut triangle_materials = Vec::new();

    for (_, face) in character.mesh.faces() {
        if face.corners.len() < 3 {
            continue;
        }
        for corner in &face.corners {
            if let Some(&vidx) = point_index.get(&corner.point) {
                let u = vidx as usize;
                if !uv_assigned[u] {
                    uvs[u] = [corner.uv.x, corner.uv.y];
                    uv_assigned[u] = true;
                }
            }
        }
        let Some(&i0) = point_index.get(&face.corners[0].point) else {
            continue;
        };
        for tri in face.corners[1..].windows(2) {
            let (Some(&i1), Some(&i2)) = (
                point_index.get(&tri[0].point),
                point_index.get(&tri[1].point),
            ) else {
                continue;
            };
            if i0 == i1 || i1 == i2 || i2 == i0 {
                continue;
            }
            let p0 = positions[i0 as usize];
            let p1 = positions[i1 as usize];
            let p2 = positions[i2 as usize];
            let face_n = (p1 - p0).cross(p2 - p0);
            normals[i0 as usize] += face_n;
            normals[i1 as usize] += face_n;
            normals[i2 as usize] += face_n;
            indices.extend_from_slice(&[i0, i1, i2]);
            triangle_materials.push(face.material as u32);
        }
    }

    for n in &mut normals {
        *n = n.normalize_or(Vec3::Y);
    }

    let morph_targets = character
        .mesh
        .shapes
        .iter()
        .map(|shape| {
            let mut position_deltas = vec![Vec3::ZERO; vert_count];
            for (&pid, &delta) in &shape.moves {
                if let Some(&vidx) = point_index.get(&pid) {
                    position_deltas[vidx as usize] = delta;
                }
            }
            MorphTargetDelta {
                name: shape.name.clone(),
                position_deltas,
                normal_deltas: vec![Vec3::ZERO; vert_count],
            }
        })
        .collect();

    SkinnedMeshInput {
        positions,
        normals,
        uvs,
        indices,
        skin,
        triangle_materials,
        morph_targets,
    }
}

// =============================================================================
// Stage 7: Blue-Sky Look-Dev Studio Scene & Headless Vulkan Rendering
// =============================================================================

fn build_lookdev_studio_scene(model: Arc<Model>) -> Result<Scene3d, Box<dyn Error>> {
    let mut project = Project::default();
    project
        .add_model(model, "AXLE_07", Vec3::ZERO)
        .map_err(|e| format!("failed to add AXLE_07 model to project: {e:?}"))?;

    let mut scene = project.document().scene(0.0, OrbitCamera::default());

    // Crisp daylight slate-blue look-dev studio sky matching photo-2.png!
    let mut sky = Sky::new(SkyKind::Day);
    sky.top = Color::rgb(0.30, 0.42, 0.60); // design-lint: Showcase palette colour.
    sky.horizon = Color::rgb(0.46, 0.58, 0.74); // design-lint: Showcase palette colour.
    sky.ground = Color::rgb(0.22, 0.27, 0.34); // design-lint: Showcase palette colour.
    sky.fog = 0.14;
    scene.sky = Some(sky);

    // Bright overhead cool daylight key sun that makes metallic cobalt facets & steel bevels pop.
    scene.light = Light {
        color: Color::rgb(0.95, 0.98, 1.0), // design-lint: Showcase palette colour.
        intensity: 1.55,
        ambient: 0.42,
        softness: 0.024,
        ..Light::default()
    }
    .at_angles([34.0, 56.0]);

    // Crisp 3-point studio look-dev lighting (key + sky rim + subtle studio bounce).
    scene.lights = vec![
        // Front-right studio softbox key igniting cobalt planar facets & steel chamfers.
        LocalLight::spot(
            Vec3::new(2.7, 4.9, 3.6),
            Vec3::new(0.0, 1.45, 0.12) - Vec3::new(2.7, 4.9, 3.6),
            Color::rgb(0.98, 0.99, 1.0), // design-lint: Showcase palette colour.
            26.0,
            15.0,
            0.40,
            0.86,
        ),
        // Cool daylight sky rim carving razor-sharp edges along shoulder shields & optical barrel.
        LocalLight::spot(
            Vec3::new(-3.1, 3.4, -2.6),
            Vec3::new(0.0, 1.55, 0.0) - Vec3::new(-3.1, 3.4, -2.6),
            Color::rgb(0.64, 0.84, 1.0), // design-lint: Showcase palette colour.
            24.0,
            13.0,
            0.38,
            0.86,
        ),
        // Subtle warm-neutral low bounce fill keeping graphite Sensor Head & mechanical joints legible.
        LocalLight::point(
            Vec3::new(-2.4, 1.15, 2.9),
            Color::rgb(0.92, 0.88, 0.82), // design-lint: Showcase palette colour.
            9.5,
            10.5,
        )
        .without_shadows(),
        // Soft overhead-front fill to catch top cylindrical scope collars and front chamfer lips.
        LocalLight::point(
            Vec3::new(0.4, 2.85, 2.8),
            Color::rgb(0.84, 0.91, 1.0), // design-lint: Showcase palette colour.
            7.5,
            10.0,
        )
        .without_shadows(),
    ];

    scene.floor = Floor::None;
    scene.ao_strength = 0.78;
    scene.ssr_strength = 0.42;
    scene.exposure = 0.14;
    scene.post = PostProcess::cinematic();

    // Seamless circular matte-slate studio cyclorama floor (top flush at y = 0.0).
    let studio_floor = Color::rgb(0.24, 0.29, 0.36); // design-lint: Showcase palette colour.
    scene.cubes.push(Cube {
        shape: Shape::Cylinder,
        position: Vec3::new(0.0, -0.05, 0.0),
        scale: Vec3::new(160.0, 0.10, 160.0),
        color: studio_floor,
        look: Look {
            metallic: 0.12,
            roughness: Some(0.38),
            shine: 0.58,
            ..Look::default()
        },
        ..Cube::default()
    });

    // Clean brushed-graphite look-dev turntable disc under AXLE_07 (top at y = 0.001).
    let plinth_outer = Color::rgb(0.18, 0.21, 0.26); // design-lint: Showcase palette colour.
    scene.cubes.push(Cube {
        shape: Shape::Cylinder,
        position: Vec3::new(0.0, -0.005, -0.04),
        scale: Vec3::new(2.75, 0.012, 2.75),
        color: plinth_outer,
        look: Look {
            metallic: 0.56,
            roughness: Some(0.28),
            shine: 0.74,
            ..Look::default()
        },
        ..Cube::default()
    });
    let plinth_inner = Color::rgb(0.13, 0.16, 0.21); // design-lint: Showcase palette colour.
    scene.cubes.push(Cube {
        shape: Shape::Cylinder,
        position: Vec3::new(0.0, -0.004, -0.04),
        scale: Vec3::new(2.42, 0.012, 2.42),
        color: plinth_inner,
        look: Look {
            metallic: 0.35,
            roughness: Some(0.34),
            shine: 0.64,
            ..Look::default()
        },
        ..Cube::default()
    });

    Ok(scene)
}

fn render_viewport_image(
    exporter: &mut Exporter,
    app: &mut App,
    width: u32,
    height: u32,
) -> Result<RgbaImage, Box<dyn Error>> {
    app.update();
    let painted = rndr_paint::frame(app);
    Ok(exporter.render_frame(Some(app.world()), &painted, width, height, 1.0)?)
}

fn save_rgba_png(image: &RgbaImage, out: &Path) -> Result<usize, Box<dyn Error>> {
    let png = encode_png(image)?;
    let len = png.len();
    std::fs::write(out, png)?;
    Ok(len)
}

// =============================================================================
// CPU-Composited Split-Screen Comparison & 512×512 Texture Contact Sheet
// =============================================================================

/// Complete 5×7 uppercase bitmap font glyph rows (bit 4 = leftmost pixel).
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
        '%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
        ':' => [0x00, 0x04, 0x04, 0x00, 0x04, 0x04, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        _ => [0x00; 7],
    }
}

fn draw_text_scaled(
    canvas: &mut [u8],
    canvas_w: usize,
    x0: usize,
    y0: usize,
    text: &str,
    color: [u8; 4],
    scale: usize,
) {
    let canvas_h = canvas.len() / (canvas_w * 4);
    let mut cx = x0;
    for ch in text.chars() {
        let rows = glyph_5x7(ch.to_ascii_uppercase());
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (bits & (1 << (4 - rx))) != 0 {
                    for sy in 0..scale {
                        let py = y0 + ry * scale + sy;
                        if py >= canvas_h {
                            continue;
                        }
                        for sx in 0..scale {
                            let px = cx + rx * scale + sx;
                            if px < canvas_w {
                                let dst = (py * canvas_w + px) * 4;
                                canvas[dst..dst + 4].copy_from_slice(&color);
                            }
                        }
                    }
                }
            }
        }
        cx += 6 * scale;
    }
}

fn draw_translucent_badge(
    canvas: &mut [u8],
    canvas_w: usize,
    rect: [usize; 4],
    bg_rgb: [u8; 3],
    alpha: f32,
    border_rgb: [u8; 3],
) {
    let [x0, y0, bw, bh] = rect;
    let canvas_h = canvas.len() / (canvas_w * 4);
    let inv = 1.0 - alpha;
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
            let dst = (py * canvas_w + px) * 4;
            let is_border = dy == 0 || dy + 1 == bh || dx == 0 || dx + 1 == bw;
            if is_border {
                canvas[dst] = border_rgb[0];
                canvas[dst + 1] = border_rgb[1];
                canvas[dst + 2] = border_rgb[2];
                canvas[dst + 3] = 255;
            } else {
                canvas[dst] = (canvas[dst] as f32 * inv + bg_rgb[0] as f32 * alpha).round() as u8;
                canvas[dst + 1] =
                    (canvas[dst + 1] as f32 * inv + bg_rgb[1] as f32 * alpha).round() as u8;
                canvas[dst + 2] =
                    (canvas[dst + 2] as f32 * inv + bg_rgb[2] as f32 * alpha).round() as u8;
                canvas[dst + 3] = 255;
            }
        }
    }
}

/// Composites `LEFT: BASE FINISH 0%` vs `RIGHT: AGED FINISH 65%` from two
/// identical-camera renders with a crisp cyan/white divider and readable badges.
fn compose_base_vs_aged_split(base_img: &RgbaImage, aged_img: &RgbaImage) -> RgbaImage {
    let w = base_img.width as usize;
    let h = base_img.height as usize;
    let split_x = w / 2;

    let mut rgba = vec![0u8; w * h * 4];
    let (dst_px, _) = rgba.as_chunks_mut::<4>();
    let (base_px, _) = base_img.rgba.as_chunks::<4>();
    let (aged_px, _) = aged_img.rgba.as_chunks::<4>();

    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let idx = row + x;
            if x + 1 == split_x || x == split_x + 1 {
                dst_px[idx] = [14, 24, 38, 255];
            } else if x == split_x {
                dst_px[idx] = [210, 244, 255, 255];
            } else if x < split_x {
                dst_px[idx] = base_px[idx];
            } else {
                dst_px[idx] = aged_px[idx];
            }
        }
    }

    let left_label = "LEFT: BASE FINISH 0%";
    let right_label = "RIGHT: AGED FINISH 65%";
    let scale = 2_usize;
    let pad_x = 14_usize;
    let pad_y = 10_usize;
    let left_w = left_label.len() * 6 * scale + pad_x * 2;
    let right_w = right_label.len() * 6 * scale + pad_x * 2;
    let badge_h = 7 * scale + pad_y * 2;

    draw_translucent_badge(
        &mut rgba,
        w,
        [24, 20, left_w, badge_h],
        [14, 20, 30],
        0.78,
        [132, 168, 212],
    );
    draw_text_scaled(
        &mut rgba,
        w,
        24 + pad_x,
        20 + pad_y,
        left_label,
        [228, 238, 248, 255],
        scale,
    );

    let right_x = w.saturating_sub(right_w + 24);
    draw_translucent_badge(
        &mut rgba,
        w,
        [right_x, 20, right_w, badge_h],
        [14, 20, 30],
        0.78,
        [110, 224, 255],
    );
    draw_text_scaled(
        &mut rgba,
        w,
        right_x + pad_x,
        20 + pad_y,
        right_label,
        [168, 236, 255, 255],
        scale,
    );

    RgbaImage {
        width: base_img.width,
        height: base_img.height,
        rgba,
    }
}

fn blit_scaled_panel(
    canvas: &mut [u8],
    canvas_w: usize,
    dst_x: usize,
    dst_y: usize,
    dst_size: usize,
    src_rgba: &[u8],
    src_size: usize,
) {
    let (src_chunks, _) = src_rgba.as_chunks::<4>();
    let border_color = [56_u8, 72, 94, 255];

    for dy in 0..(dst_size + 2) {
        for dx in 0..(dst_size + 2) {
            let is_border = dy == 0 || dy == dst_size + 1 || dx == 0 || dx == dst_size + 1;
            if is_border {
                let px = dst_x.saturating_sub(1) + dx;
                let py = dst_y.saturating_sub(1) + dy;
                let dst = (py * canvas_w + px) * 4;
                if dst + 4 <= canvas.len() {
                    canvas[dst..dst + 4].copy_from_slice(&border_color);
                }
            }
        }
    }

    for dy in 0..dst_size {
        let sy = (dy * src_size) / dst_size;
        for dx in 0..dst_size {
            let sx = (dx * src_size) / dst_size;
            let px = src_chunks[sy * src_size + sx];
            let dst = ((dst_y + dy) * canvas_w + (dst_x + dx)) * 4;
            canvas[dst..dst + 4].copy_from_slice(&px);
        }
    }
}

fn extract_channel_grayscale(rgba: &[u8], channel: usize) -> Vec<u8> {
    let (chunks, _) = rgba.as_chunks::<4>();
    let mut out = Vec::with_capacity(rgba.len());
    for px in chunks {
        let v = px[channel];
        out.extend_from_slice(&[v, v, v, 255]);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn compose_512_maps_sheet(
    baked: &BakedMeshMaps,
    aged_albedo_rgba8: &[u8],
    base_albedo_rgba8: &[u8],
    aged_normal_rgba8: &[u8],
    aged_mr_rgba8: &[u8],
    aged_height_rgba8: &[u8],
) -> Result<Vec<u8>, Box<dyn Error>> {
    const SHEET_W: usize = 1024;
    const SHEET_H: usize = 560;
    const TILE: usize = 236;
    const GAP_X: usize = 16;

    let mut rgba = vec![0u8; SHEET_W * SHEET_H * 4];
    let (pixels, _) = rgba.as_chunks_mut::<4>();
    for px in pixels {
        *px = [16, 21, 30, 255];
    }

    let curv_rgba = BakedMeshMaps::grayscale_rgba8(&baked.curvature);
    let ao_rgba = BakedMeshMaps::grayscale_rgba8(&baked.ambient_occlusion);
    let metallic_rgba = extract_channel_grayscale(aged_mr_rgba8, 2);
    let roughness_rgba = extract_channel_grayscale(aged_mr_rgba8, 1);

    let panels: [(&str, &[u8]); 8] = [
        ("AGED ALBEDO (65%)", aged_albedo_rgba8),
        ("BASE ALBEDO (0%)", base_albedo_rgba8),
        ("BAKED CURVATURE", &curv_rgba),
        ("AMBIENT OCCLUSION", &ao_rgba),
        ("TANGENT NORMAL", aged_normal_rgba8),
        ("METALLIC (B)", &metallic_rgba),
        ("ROUGHNESS (G)", &roughness_rgba),
        ("HEIGHT RELIEF", aged_height_rgba8),
    ];

    let label_color = [212_u8, 226, 242, 255];
    let accent_color = [118_u8, 216, 255, 255];

    let row_y = [32_usize, 304_usize];
    for (idx, (label, data)) in panels.iter().enumerate() {
        let row = idx / 4;
        let col = idx % 4;
        let x = GAP_X + col * (TILE + GAP_X);
        let y = row_y[row];

        let color = if row == 0 { accent_color } else { label_color };
        draw_text_scaled(&mut rgba, SHEET_W, x, y - 14, label, color, 1);
        blit_scaled_panel(&mut rgba, SHEET_W, x, y, TILE, data, baked.width as usize);
    }

    Ok(encode_png(&RgbaImage {
        width: SHEET_W as u32,
        height: SHEET_H as u32,
        rgba,
    })?)
}

// =============================================================================
// Main Entrypoint
// =============================================================================

fn main() -> Result<(), Box<dyn Error>> {
    let total_start = Instant::now();
    let opts = parse_args()?;
    std::fs::create_dir_all(&opts.out_dir)?;

    println!("=== AXLE_07 · Cobalt & Graphite Faceted Mech Look-Dev Showcase ===");

    // Stage 1: Faceted Half-Edge + ModifierStack + CAD Form Kitbash Assembly.
    let assembly = build_axle07_mech_assembly()?;
    let part_count = assembly.parts.len();
    let node_count = assembly.nodes.len();
    let flattened = assembly.flatten_to_mesh()?;
    let render_tris = flattened.to_render_triangles(28.0);
    let high_mesh = BakeTriMesh::from_render_tri_mesh(&render_tris);
    println!(
        "[Stage 1] AXLE_07 kitbash: {part_count} parts, {node_count} nodes -> {} tris, {} verts (auto_smooth = 28.0 deg)",
        high_mesh.triangle_count(),
        high_mesh.vertex_count()
    );

    // Stage 2: Material-Split Hard-Surface UV Unwrap & 512×512 Atlas Packing.
    let unwrapped = unwrap_and_pack_uvs(
        &high_mesh,
        &[],
        &UvUnwrapConfig {
            angle_threshold_deg: 42.0,
            gutter_px: 4,
            atlas_size: BAKE_SIZE,
            split_by_material: true,
        },
    )?;
    println!(
        "[Stage 2] Hard-surface UV pack: {} charts, {:.1}% efficiency ({}x{} atlas, split_by_material = true)",
        unwrapped.charts.len(),
        unwrapped.packing_efficiency * 100.0,
        BAKE_SIZE,
        BAKE_SIZE
    );

    // Stage 3: 512×512 BVH High-to-Low Ray Bake (Curvature, AO, Normals, Thickness).
    let bake_start = Instant::now();
    let baked = bake_high_to_low(
        &high_mesh,
        &unwrapped.mesh,
        &BakeConfig {
            width: BAKE_SIZE,
            height: BAKE_SIZE,
            cage_offset: 0.035,
            max_ray_distance: 0.20,
            ao_samples: 14,
            ao_max_distance: 0.85,
            thickness_samples: 6,
            thickness_max_distance: 0.90,
            dilation_px: 4,
        },
    )?;
    let (curv_min, curv_max) = baked
        .curvature
        .iter()
        .fold((1.0_f32, 0.0_f32), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    let (ao_min, ao_max) = baked
        .ambient_occlusion
        .iter()
        .fold((1.0_f32, 0.0_f32), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    println!(
        "[Stage 3] High-to-low ray bake ({BAKE_SIZE}x{BAKE_SIZE}) in {:.2}s: curvature [{curv_min:.2}, {curv_max:.2}], AO [{ao_min:.2}, {ao_max:.2}]",
        bake_start.elapsed().as_secs_f32()
    );

    // Stage 4: Dual Finish Cook (Base Finish 0% vs Aged Finish 65%).
    let geom_masks = baked.to_geometry_masks();
    let ao_rgba8 = BakedMeshMaps::grayscale_rgba8(&baked.ambient_occlusion);

    let cobalt_base_stack = build_cobalt_bodywork_stack(0.0);
    let cobalt_aged_stack = build_cobalt_bodywork_stack(0.65);
    let graphite_base_stack = build_sensor_graphite_stack(0.0);
    let graphite_aged_stack = build_sensor_graphite_stack(0.65);

    let cobalt_base_pbr = cobalt_base_stack.bake(BAKE_SIZE, BAKE_SIZE, &geom_masks)?;
    let cobalt_aged_pbr = cobalt_aged_stack.bake(BAKE_SIZE, BAKE_SIZE, &geom_masks)?;
    let graphite_base_pbr = graphite_base_stack.bake(BAKE_SIZE, BAKE_SIZE, &geom_masks)?;
    let graphite_aged_pbr = graphite_aged_stack.bake(BAKE_SIZE, BAKE_SIZE, &geom_masks)?;

    let (cobalt_base_maps, _) = build_embedded_maps(&baked, &cobalt_base_pbr, &ao_rgba8)?;
    let (cobalt_aged_maps, cobalt_aged_normals) =
        build_embedded_maps(&baked, &cobalt_aged_pbr, &ao_rgba8)?;
    let (graphite_base_maps, _) = build_embedded_maps(&baked, &graphite_base_pbr, &ao_rgba8)?;
    let (graphite_aged_maps, graphite_aged_normals) =
        build_embedded_maps(&baked, &graphite_aged_pbr, &ao_rgba8)?;

    println!(
        "[Stage 4] Dual finish cook: Base (0%) & Aged (65%) cooked across {} cobalt + {} graphite layers ({BAKE_SIZE}x{BAKE_SIZE} embedded PNGs)",
        cobalt_aged_stack.layers.len(),
        graphite_aged_stack.layers.len()
    );

    // Stage 5–6: Rigged Character Assembly, SkinnedLodChain & Verified Dual GLB Export.
    let base_character = build_rigged_axle07_character(
        &unwrapped.mesh,
        cobalt_base_maps,
        graphite_base_maps,
        "Base0",
    )?;
    let aged_character = build_rigged_axle07_character(
        &unwrapped.mesh,
        cobalt_aged_maps,
        graphite_aged_maps,
        "Aged65",
    )?;
    let bone_count = aged_character.rig.bones().count();
    let morph_count = aged_character.mesh.shapes.len();

    let skin_input = character_to_skinned_mesh_input(&aged_character);
    let lod_opts = SkinnedSimplifyOptions {
        base: SimplifyOptions {
            target_ratio: 1.0,
            ..SimplifyOptions::default()
        },
        preserve_material_boundaries: true,
        preserve_uv_seams: true,
        ..SkinnedSimplifyOptions::default()
    };
    let lod_chain = SkinnedLodChain::generate(
        &skin_input,
        &[1.0, 0.6, 0.35],
        &[12.0, 30.0, 75.0],
        &lod_opts,
    );
    let lod_tris: Vec<usize> = lod_chain
        .levels()
        .iter()
        .map(|lvl| lvl.mesh.triangle_count())
        .collect();

    let base_glb_bytes = base_character.to_glb()?;
    let aged_glb_bytes = aged_character.to_glb()?;
    let base_glb_path = opts.out_dir.join("base.glb");
    let aged_glb_path = opts.out_dir.join("aged.glb");
    std::fs::write(&base_glb_path, &base_glb_bytes)?;
    std::fs::write(&aged_glb_path, &aged_glb_bytes)?;

    let base_glb_kb = base_glb_bytes.len() as f64 / 1024.0;
    let aged_glb_kb = aged_glb_bytes.len() as f64 / 1024.0;

    let base_model =
        Arc::new(Model::read(base_glb_bytes).map_err(|e| format!("base.glb read failed: {e}"))?);
    let aged_model =
        Arc::new(Model::read(aged_glb_bytes).map_err(|e| format!("aged.glb read failed: {e}"))?);

    assert!(
        base_model.bone_names().len() >= 20 && aged_model.bone_names().len() >= 20,
        "expected >= 20 AXLE_07 bones in parsed GLBs"
    );
    assert!(
        aged_model.morph_names().contains(&"gripper_clamp_flex"),
        "expected PSD morph `gripper_clamp_flex` in parsed aged GLB"
    );
    println!(
        "[Stage 5-6] Rigged AXLE_07: {bone_count} bones, {morph_count} PSD morph, LOD0/1/2 tris = {lod_tris:?}, base.glb = {base_glb_kb:.1} KB, aged.glb = {aged_glb_kb:.1} KB"
    );

    // Stage 7: Headless Vulkan Blue-Sky Look-Dev Studio Rendering.
    let aged_scene = build_lookdev_studio_scene(Arc::clone(&aged_model))?;
    let base_scene = build_lookdev_studio_scene(Arc::clone(&base_model))?;

    let shared = SharedScene::default();
    *shared.lock().unwrap() = aged_scene;

    let mut app = App::new();
    let clock = Arc::new(ManualClock::new());
    app.set_clock(Arc::clone(&clock) as Arc<dyn rndr_core::clock::Clock>);
    {
        let world = app.world_mut();
        world.insert_resource::<Arc<dyn TextEngine>>(Arc::new(ParleyText::bundled()));
        let mut effects = GpuEffects::new();
        effects.insert(VIEWPORT_ID, Viewport::new(Arc::clone(&shared)));
        world.insert_resource(effects);
        world.insert_resource(WindowArea::new(opts.width as f32, opts.height as f32));
        world.insert_resource(Input::default());

        let fill = || Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        };
        let bg = Color::rgb(0.24, 0.34, 0.48); // design-lint: Showcase palette colour.
        let root = world.spawn((fill(), bg));
        let view = world.spawn((
            fill(),
            Absolute::fill(0.0),
            EffectSlot::new(VIEWPORT_ID).animated(),
        ));
        set_parent(world, view, root);
    }

    clock.advance(Duration::from_millis(16));
    app.update();

    let mut exporter = Exporter::new()?;

    // Hero 3/4 camera (~72% vertical frame fill).
    let hero_camera = OrbitCamera {
        target: Vec3::new(0.0, 1.16, 0.06),
        yaw: -0.50,
        pitch: 0.14,
        distance: 4.65,
        fov_y: 0.58,
        fit: 0.0,
        ortho_height: None,
    };

    // Shot 1: Hero 3/4 view of AXLE_07 in Aged Finish (65%).
    {
        let mut scene = shared.lock().unwrap();
        scene.view_mode = ViewMode::Lit;
        scene.post = PostProcess::cinematic();
        scene.camera_cut = true;
        scene.camera = hero_camera;
    }
    let aged_hero_img = render_viewport_image(&mut exporter, &mut app, opts.width, opts.height)?;
    let shot1_path = opts.out_dir.join("01_axle07_hero_aged.png");
    let shot1_bytes = save_rgba_png(&aged_hero_img, &shot1_path)?;

    // Shot 2: Tight photo-2.png-inspired close-up on faceted cobalt shoulder cowl,
    // graphite Sensor Head, full top cylindrical optical barrel, and arm gripper
    // framed cleanly against the crisp slate-blue daylight studio sky!
    {
        let mut scene = shared.lock().unwrap();
        scene.view_mode = ViewMode::Lit;
        scene.post = PostProcess::cinematic();
        scene.camera_cut = true;
        scene.camera = OrbitCamera {
            target: Vec3::new(-0.16, 1.82, 0.20),
            yaw: -0.54,
            pitch: 0.08,
            distance: 2.02,
            fov_y: 0.54,
            fit: 0.0,
            ortho_height: None,
        };
    }
    let closeup_img = render_viewport_image(&mut exporter, &mut app, opts.width, opts.height)?;
    let shot2_path = opts.out_dir.join("02_axle07_closeup_sensor_chamfers.png");
    let shot2_bytes = save_rgba_png(&closeup_img, &shot2_path)?;

    // Shot 3: Side-by-side split-screen (LEFT: BASE FINISH 0% vs RIGHT: AGED FINISH 65%)
    // rendered from the exact same centered hero 3/4 angle so the divider bisects AXLE_07.
    let split_camera = OrbitCamera {
        target: Vec3::new(0.0, 1.21, 0.08),
        yaw: -0.34,
        pitch: 0.14,
        distance: 4.32,
        fov_y: 0.58,
        fit: 0.0,
        ortho_height: None,
    };
    {
        let mut scene = shared.lock().unwrap();
        scene.view_mode = ViewMode::Lit;
        scene.post = PostProcess::cinematic();
        scene.camera_cut = true;
        scene.camera = split_camera;
    }
    let aged_split_img = render_viewport_image(&mut exporter, &mut app, opts.width, opts.height)?;

    {
        let mut scene = shared.lock().unwrap();
        *scene = base_scene;
        scene.view_mode = ViewMode::Lit;
        scene.post = PostProcess::cinematic();
        scene.camera_cut = true;
        scene.camera = split_camera;
    }
    let base_split_img = render_viewport_image(&mut exporter, &mut app, opts.width, opts.height)?;

    let split_composite = compose_base_vs_aged_split(&base_split_img, &aged_split_img);
    let shot3_path = opts.out_dir.join("03_axle07_base_vs_aged_split.png");
    let shot3_bytes = save_rgba_png(&split_composite, &shot3_path)?;

    // Shot 4: Clean 1024×560 8-panel contact sheet of the 512×512 baked textures.
    let mat_map = rasterize_uv_material_map(&unwrapped.mesh, BAKE_SIZE, BAKE_SIZE);
    let aged_albedo_comp = composite_rgba_by_material(
        &mat_map,
        &cobalt_aged_pbr.albedo_rgba8,
        &graphite_aged_pbr.albedo_rgba8,
        [18, 22, 30, 255],
    );
    let base_albedo_comp = composite_rgba_by_material(
        &mat_map,
        &cobalt_base_pbr.albedo_rgba8,
        &graphite_base_pbr.albedo_rgba8,
        [18, 22, 30, 255],
    );
    let aged_normal_comp = composite_rgba_by_material(
        &mat_map,
        &cobalt_aged_normals,
        &graphite_aged_normals,
        [128, 128, 255, 255],
    );
    let aged_mr_comp = composite_rgba_by_material(
        &mat_map,
        &cobalt_aged_pbr.metallic_roughness_rgba8,
        &graphite_aged_pbr.metallic_roughness_rgba8,
        [255, 128, 0, 255],
    );
    let aged_height_comp = composite_height_grayscale(
        &mat_map,
        &cobalt_aged_pbr.height_field,
        &graphite_aged_pbr.height_field,
    );

    let sheet_png = compose_512_maps_sheet(
        &baked,
        &aged_albedo_comp,
        &base_albedo_comp,
        &aged_normal_comp,
        &aged_mr_comp,
        &aged_height_comp,
    )?;
    let shot4_path = opts.out_dir.join("04_axle07_512_maps_sheet.png");
    let shot4_bytes = sheet_png.len();
    std::fs::write(&shot4_path, sheet_png)?;

    println!(
        "[Stage 7] Rendered 4 AXLE_07 look-dev PNGs in {:.2}s:",
        total_start.elapsed().as_secs_f32()
    );
    println!(
        "  1. {} ({:.1} KB)",
        shot1_path.display(),
        shot1_bytes as f64 / 1024.0
    );
    println!(
        "  2. {} ({:.1} KB)",
        shot2_path.display(),
        shot2_bytes as f64 / 1024.0
    );
    println!(
        "  3. {} ({:.1} KB)",
        shot3_path.display(),
        shot3_bytes as f64 / 1024.0
    );
    println!(
        "  4. {} ({:.1} KB)",
        shot4_path.display(),
        shot4_bytes as f64 / 1024.0
    );

    Ok(())
}
