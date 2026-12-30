//! "THE ROBOT" — End-to-End 3D Vulkan Production Pipeline Showcase.
//!
//! Executes the complete hard-surface `rndr_pipeline` workflow for the
//! **Vanguard Mk-IV** asymmetric heavy industrial-military combat mech:
//!
//! 1. **Stage 1 (Half-Edge + ModifierStack + CAD `Form` Kitbash)**:
//!    - Recessed, chamfer-beveled armored chassis & turret head (`HalfEdgeMesh`,
//!      `inset_faces`, `bevel_edges`)
//!    - Non-destructive `ModifierStack` (`Modifier::Bevel`, `Modifier::LinearArray`,
//!      `Modifier::Mirror`) for dorsal radiator cooling fins
//!    - Parametric CAD solids via `rndr_motion::Form` (`Sketch`, `Form::new`,
//!      `KitbashAssembly::add_form_part`) for the shoulder turret housing,
//!      pelvis hydraulic block, and dorsal reactor pack
//!    - Hierarchical pivot-based `KitbashAssembly` covering torso, turret,
//!      right heavy twin-barrel cannon, left articulated claw arm, and
//!      reverse-jointed digitigrade legs
//! 2. **Stage 2–3 (UV Unwrap & Pack + High-to-Low Ray Bake)**:
//!    - Hard-surface chart unwrapping & shelf packing (`unwrap_and_pack_uvs`)
//!    - BVH-accelerated 256×256 ray bake (`bake_high_to_low`) capturing bright
//!      convex curvature along chamfers and dark ambient occlusion in recesses
//! 3. **Stage 4 (Geometry-Aware PBR Material Stack -> Embedded glTF Textures)**:
//!    - `MaterialStack::worn_robot_armor` with chamfer edge wear, chipped paint
//!      flakes, recess rust & oil grime, subtle top dust, and amber hazard stripes
//!    - Encodes real 256×256 PNGs (`albedo`, `normal`, `metallic-roughness`, `ao`)
//!      into `rndr_character::Maps` embedded directly in the exported `.glb`
//! 4. **Stage 5–6 (20-Bone `asymmetric_mech` Rig + Attachments + PSD + LODs)**:
//!    - `CreatureBuilder` with beveled `ArmorPlate` attachments, industrial
//!      `Claw` pincers, glowing sensor accents, and `CorrectiveShapeSpec` morph
//!    - `SkinnedLodChain` (`[1.0, 0.6, 0.35]`) and verified `Model::read` parse
//! 5. **Headless Vulkan Industrial Mech Bay Rendering (4 PNGs)**:
//!    - `01_robot_hero_3q.png` (Hero 3/4 combat stance)
//!    - `02_robot_chamfer_wear_closeup.png` (Beveled chest, turret & cannon close-up)
//!    - `03_robot_diagnostics_material.png` (Opposite 3/4 asymmetric normals pass)
//!    - `04_robot_baked_maps_sheet.png` (1024×560 baked PBR texture contact sheet)
//!
//! Run:
//! `cargo run -p rndr_pipeline_ui --features export --example robot_showcase -- --out out/robot_showcase`

use std::collections::HashMap;
use std::error::Error;
use std::f32::consts::FRAC_PI_2;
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
    bake_high_to_low, unwrap_and_pack_uvs, AnatomyAttachment, AnatomyKind, AssemblyNode,
    BakeConfig, BakeTriMesh, BakedMeshMaps, CorrectiveShapeSpec, CreatureBaseMesh, CreatureBuilder,
    CreatureMaterialSpec, EdgeId, FaceId, HalfEdgeMesh, KitbashAssembly, KitbashPart, LayerSurface,
    LinearRgb, MaterialLayer, MaterialStack, Modifier, ModifierStack, SkeletonTemplate,
    SkinBindConfig, SmartMask, SymmetryAxis, UvUnwrapConfig,
};
use rndr_render::{encode_png, Exporter, GpuEffects, ParleyText, RgbaImage};

const VIEWPORT_ID: u64 = 1;
const BAKE_SIZE: u32 = 256;

struct CliOptions {
    out_dir: PathBuf,
    width: u32,
    height: u32,
}

fn parse_args() -> Result<CliOptions, Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut opts = CliOptions {
        out_dir: PathBuf::from("out/robot_showcase"),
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
                    "Usage: robot_showcase [--out <DIR>] [--width <W>] [--height <H>]\n\
                     Defaults: --out out/robot_showcase --width 1280 --height 720"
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
// Stage 1: Half-Edge + ModifierStack + CAD Form Kitbash Combat Mech
// =============================================================================

fn bevel_all_edges(mesh: &mut HalfEdgeMesh, width: f32) -> Result<(), String> {
    let all_edges: Vec<EdgeId> = (0..mesh.edge_count() as u32).map(EdgeId).collect();
    for &eid in &all_edges {
        mesh.set_bevel_weight(eid, 1.0)?;
    }
    mesh.bevel_edges(&all_edges, width)?;
    Ok(())
}

/// Bevels only convex interior edges whose dihedral angle exceeds `min_dihedral_deg`.
///
/// This chamfers outer armor silhouettes and recessed panel rims while keeping
/// concave inner recess pockets sharp for strong ambient occlusion and grime.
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
        if alignment > 0.92 && best.is_none_or(|(_, b)| alignment > b) {
            best = Some((fid, alignment));
        }
    }
    best.map(|(fid, _)| fid)
}

/// Adds a coplanar inset support loop onto every large planar armor face so its
/// interior vertices have neutral `0.5` curvature while the beveled chamfer strip
/// retains high convex curvature (`> 0.78`) for localized metallic edge wear.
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

fn make_recessed_beveled_box(
    half_extents: Vec3,
    recess_axes: &[Vec3],
    inset_amount: f32,
    inset_depth: f32,
    bevel_width: f32,
) -> Result<HalfEdgeMesh, String> {
    let mut mesh = HalfEdgeMesh::box_mesh(half_extents);
    for &axis in recess_axes {
        if let Some(fid) = find_face_aligned(&mesh, axis) {
            mesh.inset_faces(&[fid], inset_amount, inset_depth)?;
        }
    }
    bevel_convex_edges(&mut mesh, bevel_width, 35.0)?;
    add_flat_panel_support_loops(&mut mesh, bevel_width * 2.1, 0.14)?;
    mesh.validate()?;
    Ok(mesh)
}

fn make_beveled_box(half_extents: Vec3, bevel_width: f32) -> Result<HalfEdgeMesh, String> {
    let mut mesh = HalfEdgeMesh::box_mesh(half_extents);
    bevel_all_edges(&mut mesh, bevel_width)?;
    add_flat_panel_support_loops(&mut mesh, bevel_width * 2.1, 0.14)?;
    mesh.validate()?;
    Ok(mesh)
}

fn make_beveled_cylinder(
    radius: f32,
    height: f32,
    segments: u32,
    bevel_width: f32,
) -> Result<HalfEdgeMesh, String> {
    let mut mesh = HalfEdgeMesh::cylinder_mesh(radius, height, segments);
    bevel_convex_edges(&mut mesh, bevel_width, 55.0)?;
    mesh.validate()?;
    Ok(mesh)
}

fn make_hollow_muzzle_brake(
    radius: f32,
    height: f32,
    segments: u32,
    bevel_width: f32,
) -> Result<HalfEdgeMesh, String> {
    let mut mesh = HalfEdgeMesh::cylinder_mesh(radius, height, segments);
    if let Some(front_cap) = find_face_aligned(&mesh, Vec3::Y) {
        let bore_rim = mesh.inset_faces(&[front_cap], 0.34, 0.0)?;
        mesh.inset_faces(&bore_rim, 0.05, -0.095)?;
    }
    bevel_convex_edges(&mut mesh, bevel_width, 55.0)?;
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

fn build_vanguard_mech_assembly() -> Result<KitbashAssembly, String> {
    let mut assembly = KitbashAssembly::new();

    // 1. Armored torso chassis with inset cockpit bay (+Z), radiator vent (+Y), and dorsal recess (-Z).
    let torso_chassis = make_recessed_beveled_box(
        Vec3::new(0.42, 0.34, 0.30),
        &[Vec3::Z, Vec3::Y, Vec3::NEG_Z],
        0.28,
        -0.075,
        0.044,
    )?;
    assembly.add_part(KitbashPart {
        name: "torso_chassis".to_owned(),
        pivot: Vec3::ZERO,
        mesh: torso_chassis,
    });

    // 2. Non-destructive ModifierStack: beveled + linearly arrayed + mirrored dorsal cooling fins!
    let mut fin_base = HalfEdgeMesh::box_mesh(Vec3::new(0.055, 0.030, 0.135));
    for v in fin_base.vertices_mut() {
        v.position.x += 0.27;
    }
    let mut fin_stack = ModifierStack::new(fin_base);
    fin_stack.push(Modifier::Bevel {
        width: 0.010,
        only_weighted: false,
    });
    fin_stack.push(Modifier::LinearArray {
        count: 4,
        offset: Vec3::new(0.0, 0.088, -0.010),
    });
    fin_stack.push(Modifier::Mirror {
        axis: SymmetryAxis::X,
        weld_threshold: 0.0,
    });
    let cooling_fins = fin_stack.evaluate()?;
    assembly.add_part(KitbashPart {
        name: "cooling_fins".to_owned(),
        pivot: Vec3::ZERO,
        mesh: cooling_fins,
    });

    // 3. Parametric CAD solids via rndr_motion::Form -> KitbashAssembly::add_form_part:
    //    (a) Sloped armored shoulder turret housing (-X right heavy cannon breech)
    let shoulder_turret_form = make_cad_form(
        &[
            [-0.17, -0.15],
            [0.17, -0.15],
            [0.21, 0.02],
            [0.14, 0.17],
            [-0.14, 0.17],
            [-0.21, 0.02],
        ],
        0.46,
    )?;
    assembly.add_form_part("shoulder_turret_housing", Vec3::ZERO, &shoulder_turret_form)?;

    //    (b) Heavy octagonal pelvis hydraulic block
    let pelvis_form = make_cad_form(
        &[
            [-0.20, -0.14],
            [0.20, -0.14],
            [0.31, -0.02],
            [0.26, 0.13],
            [-0.26, 0.13],
            [-0.31, -0.02],
        ],
        0.34,
    )?;
    assembly.add_form_part("pelvis_block", Vec3::ZERO, &pelvis_form)?;

    //    (c) Sloped dorsal reactor pack
    let reactor_form = make_cad_form(
        &[
            [-0.24, -0.24],
            [0.24, -0.24],
            [0.29, 0.05],
            [0.20, 0.27],
            [-0.20, 0.27],
            [-0.29, 0.05],
        ],
        0.28,
    )?;
    assembly.add_form_part("dorsal_reactor", Vec3::ZERO, &reactor_form)?;

    // 4. Turret head with recessed front visor bay + side comms pod.
    let turret_head =
        make_recessed_beveled_box(Vec3::new(0.24, 0.15, 0.27), &[Vec3::Z], 0.24, -0.072, 0.032)?;
    assembly.add_part(KitbashPart {
        name: "turret_head".to_owned(),
        pivot: Vec3::ZERO,
        mesh: turret_head,
    });
    assembly.add_part(KitbashPart {
        name: "comms_pod".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_recessed_beveled_box(
            Vec3::new(0.065, 0.09, 0.11),
            &[Vec3::Z],
            0.30,
            -0.025,
            0.014,
        )?,
    });
    assembly.add_part(KitbashPart {
        name: "antenna_mast".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_cylinder(0.014, 0.34, 6, 0.004)?,
    });

    // 5. Heavy twin-barrel cannon parts.
    assembly.add_part(KitbashPart {
        name: "cannon_breech".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_recessed_beveled_box(
            Vec3::new(0.16, 0.15, 0.26),
            &[Vec3::NEG_X],
            0.28,
            -0.04,
            0.026,
        )?,
    });
    assembly.add_part(KitbashPart {
        name: "cannon_barrel".to_owned(),
        pivot: Vec3::ZERO,
        mesh: HalfEdgeMesh::cylinder_mesh(0.056, 0.94, 12),
    });
    assembly.add_part(KitbashPart {
        name: "muzzle_brake".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_hollow_muzzle_brake(0.078, 0.14, 8, 0.012)?,
    });
    assembly.add_part(KitbashPart {
        name: "ammo_drum".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_recessed_beveled_box(
            Vec3::new(0.13, 0.11, 0.19),
            &[Vec3::NEG_X],
            0.30,
            -0.032,
            0.020,
        )?,
    });

    // 6. Articulated left claw arm & shared mechanical joints.
    assembly.add_part(KitbashPart {
        name: "left_shoulder_block".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_recessed_beveled_box(
            Vec3::new(0.19, 0.19, 0.21),
            &[Vec3::X],
            0.28,
            -0.045,
            0.030,
        )?,
    });
    assembly.add_part(KitbashPart {
        name: "limb_strut".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_box(Vec3::new(0.10, 0.50, 0.11), 0.024)?,
    });
    assembly.add_part(KitbashPart {
        name: "forearm_housing".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_recessed_beveled_box(
            Vec3::new(0.125, 0.50, 0.135),
            &[Vec3::X],
            0.28,
            -0.032,
            0.026,
        )?,
    });
    assembly.add_part(KitbashPart {
        name: "wrist_block".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_box(Vec3::new(0.11, 0.10, 0.12), 0.022)?,
    });
    assembly.add_part(KitbashPart {
        name: "joint_drum".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_cylinder(0.105, 0.22, 10, 0.016)?,
    });
    assembly.add_part(KitbashPart {
        name: "waist_column".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_cylinder(0.16, 0.36, 10, 0.022)?,
    });

    // 7. Reverse-jointed digitigrade leg & heavy armored foot parts.
    assembly.add_part(KitbashPart {
        name: "thigh_armor".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_recessed_beveled_box(
            Vec3::new(0.14, 0.50, 0.16),
            &[Vec3::X, Vec3::NEG_X],
            0.28,
            -0.035,
            0.028,
        )?,
    });
    assembly.add_part(KitbashPart {
        name: "shin_armor".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_box(Vec3::new(0.115, 0.50, 0.125), 0.024)?,
    });
    assembly.add_part(KitbashPart {
        name: "foot_sole".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_box(Vec3::new(0.18, 0.065, 0.26), 0.022)?,
    });
    assembly.add_part(KitbashPart {
        name: "foot_toe".to_owned(),
        pivot: Vec3::ZERO,
        mesh: make_beveled_box(Vec3::new(0.075, 0.055, 0.14), 0.018)?,
    });

    // =========================================================================
    // Hierarchical Assembly aligned to SkeletonTemplate::asymmetric_mech(1.0)
    // =========================================================================
    let pelvis = assembly.add_node(AssemblyNode {
        name: "pelvis".to_owned(),
        part_name: "pelvis_block".to_owned(),
        parent: None,
        translation: Vec3::new(0.0, 1.35, 0.0),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;

    assembly.add_node(AssemblyNode {
        name: "waist_hydraulic".to_owned(),
        part_name: "waist_column".to_owned(),
        parent: Some(pelvis),
        translation: Vec3::new(0.0, 0.24, 0.02),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;

    let torso = assembly.add_node(AssemblyNode {
        name: "torso".to_owned(),
        part_name: "torso_chassis".to_owned(),
        parent: Some(pelvis),
        translation: Vec3::new(0.0, 0.50, 0.05),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;

    // Dorsal reactor pack + ModifierStack cooling fin banks behind Torso.
    let reactor = assembly.add_node(AssemblyNode {
        name: "dorsal_reactor_pack".to_owned(),
        part_name: "dorsal_reactor".to_owned(),
        parent: Some(torso),
        translation: Vec3::new(0.0, 0.04, -0.36),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "dorsal_cooling_fins".to_owned(),
        part_name: "cooling_fins".to_owned(),
        parent: Some(reactor),
        translation: Vec3::new(0.0, -0.14, -0.02),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;

    // Turret Head + asymmetric comms pod & antenna.
    let turret = assembly.add_node(AssemblyNode {
        name: "turret_head".to_owned(),
        part_name: "turret_head".to_owned(),
        parent: Some(torso),
        translation: Vec3::new(0.0, 0.50, 0.06),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "turret_comms_pod".to_owned(),
        part_name: "comms_pod".to_owned(),
        parent: Some(turret),
        translation: Vec3::new(0.28, 0.01, -0.02),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "turret_antenna".to_owned(),
        part_name: "antenna_mast".to_owned(),
        parent: Some(turret),
        translation: Vec3::new(0.26, 0.24, -0.10),
        rotation: Quat::from_rotation_x(-0.18),
        scale: Vec3::ONE,
    })?;

    // Heavy 2-Segment Right Twin-Barrel Cannon Arm (-X).
    let cannon_mount = assembly.add_node(AssemblyNode {
        name: "right_cannon_mount".to_owned(),
        part_name: "shoulder_turret_housing".to_owned(),
        parent: Some(torso),
        translation: Vec3::new(-0.58, 0.07, 0.02),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "right_cannon_breech".to_owned(),
        part_name: "cannon_breech".to_owned(),
        parent: Some(cannon_mount),
        translation: Vec3::new(-0.04, -0.03, 0.30),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;
    assembly.add_node(AssemblyNode {
        name: "right_cannon_ammo".to_owned(),
        part_name: "ammo_drum".to_owned(),
        parent: Some(cannon_mount),
        translation: Vec3::new(-0.04, -0.24, 0.14),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;
    for (label, y_off, z_off) in [
        ("upper", 0.055_f32, 0.80_f32),
        ("lower", -0.075_f32, 0.72_f32),
    ] {
        assembly.add_node(AssemblyNode {
            name: format!("right_cannon_barrel_{label}"),
            part_name: "cannon_barrel".to_owned(),
            parent: Some(cannon_mount),
            translation: Vec3::new(-0.05, y_off, z_off),
            rotation: Quat::from_rotation_x(FRAC_PI_2),
            scale: Vec3::ONE,
        })?;
        assembly.add_node(AssemblyNode {
            name: format!("right_cannon_muzzle_{label}"),
            part_name: "muzzle_brake".to_owned(),
            parent: Some(cannon_mount),
            translation: Vec3::new(-0.05, y_off, z_off + 0.44),
            rotation: Quat::from_rotation_x(FRAC_PI_2),
            scale: Vec3::ONE,
        })?;
    }

    // Articulated 4-Segment Left Claw Arm (+X).
    let l0 = Vec3::new(0.55, 1.90, 0.02);
    let l1 = Vec3::new(0.78, 1.55, 0.15);
    let l2 = Vec3::new(0.82, 1.20, 0.42);
    let l3 = Vec3::new(0.84, 1.05, 0.65);

    assembly.add_node(AssemblyNode {
        name: "left_shoulder".to_owned(),
        part_name: "left_shoulder_block".to_owned(),
        parent: None,
        translation: l0,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;
    let (mid_ua, rot_ua, len_ua) = orient_segment(l0, l1);
    assembly.add_node(AssemblyNode {
        name: "left_upper_arm".to_owned(),
        part_name: "limb_strut".to_owned(),
        parent: None,
        translation: mid_ua,
        rotation: rot_ua,
        scale: Vec3::new(1.05, len_ua * 1.04, 1.05),
    })?;
    assembly.add_node(AssemblyNode {
        name: "left_elbow_drum".to_owned(),
        part_name: "joint_drum".to_owned(),
        parent: None,
        translation: l1,
        rotation: Quat::from_rotation_z(FRAC_PI_2),
        scale: Vec3::splat(1.05),
    })?;
    let (mid_fa, rot_fa, len_fa) = orient_segment(l1, l2);
    assembly.add_node(AssemblyNode {
        name: "left_forearm".to_owned(),
        part_name: "forearm_housing".to_owned(),
        parent: None,
        translation: mid_fa,
        rotation: rot_fa,
        scale: Vec3::new(1.05, len_fa * 1.06, 1.05),
    })?;
    let (mid_wr, rot_wr, len_wr) = orient_segment(l2, l3);
    assembly.add_node(AssemblyNode {
        name: "left_wrist_gauntlet".to_owned(),
        part_name: "limb_strut".to_owned(),
        parent: None,
        translation: mid_wr,
        rotation: rot_wr,
        scale: Vec3::new(1.0, len_wr * 1.05, 1.0),
    })?;
    assembly.add_node(AssemblyNode {
        name: "left_wrist_knuckle".to_owned(),
        part_name: "wrist_block".to_owned(),
        parent: None,
        translation: l3,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    })?;

    // Reverse-Jointed Digitigrade Legs (Left = +X, Right = -X).
    for (prefix, side) in [("left", 1.0_f32), ("right", -1.0_f32)] {
        let hip = Vec3::new(0.36 * side, 1.28, 0.0);
        let thigh = Vec3::new(0.40 * side, 0.95, 0.25);
        let rknee = Vec3::new(0.42 * side, 0.52, -0.22);
        let ankle = Vec3::new(0.42 * side, 0.15, 0.15);

        assembly.add_node(AssemblyNode {
            name: format!("{prefix}_hip_drum"),
            part_name: "joint_drum".to_owned(),
            parent: None,
            translation: hip,
            rotation: Quat::from_rotation_z(FRAC_PI_2),
            scale: Vec3::new(1.15, 1.20, 1.15),
        })?;

        let (mid_th, rot_th, len_th) = orient_segment(hip, thigh);
        assembly.add_node(AssemblyNode {
            name: format!("{prefix}_thigh_block"),
            part_name: "thigh_armor".to_owned(),
            parent: None,
            translation: mid_th,
            rotation: rot_th,
            scale: Vec3::new(1.05, len_th * 1.06, 1.05),
        })?;

        assembly.add_node(AssemblyNode {
            name: format!("{prefix}_knee_drum"),
            part_name: "joint_drum".to_owned(),
            parent: None,
            translation: thigh,
            rotation: Quat::from_rotation_z(FRAC_PI_2),
            scale: Vec3::splat(1.12),
        })?;

        let (mid_us, rot_us, len_us) = orient_segment(thigh, rknee);
        assembly.add_node(AssemblyNode {
            name: format!("{prefix}_upper_shin"),
            part_name: "shin_armor".to_owned(),
            parent: None,
            translation: mid_us,
            rotation: rot_us,
            scale: Vec3::new(1.05, len_us * 1.04, 1.08),
        })?;

        assembly.add_node(AssemblyNode {
            name: format!("{prefix}_reverse_knee_drum"),
            part_name: "joint_drum".to_owned(),
            parent: None,
            translation: rknee,
            rotation: Quat::from_rotation_z(FRAC_PI_2),
            scale: Vec3::splat(1.05),
        })?;

        let (mid_ls, rot_ls, len_ls) = orient_segment(rknee, ankle);
        assembly.add_node(AssemblyNode {
            name: format!("{prefix}_lower_shin"),
            part_name: "shin_armor".to_owned(),
            parent: None,
            translation: mid_ls,
            rotation: rot_ls,
            scale: Vec3::new(0.95, len_ls * 1.04, 0.98),
        })?;

        assembly.add_node(AssemblyNode {
            name: format!("{prefix}_ankle_drum"),
            part_name: "joint_drum".to_owned(),
            parent: None,
            translation: ankle,
            rotation: Quat::from_rotation_z(FRAC_PI_2),
            scale: Vec3::splat(0.90),
        })?;

        // Heavy armored industrial mech foot resting cleanly at y = 0.0.
        assembly.add_node(AssemblyNode {
            name: format!("{prefix}_foot_sole"),
            part_name: "foot_sole".to_owned(),
            parent: None,
            translation: Vec3::new(0.42 * side, 0.065, 0.16),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        })?;
        for (toe_label, x_off) in [("inner", -0.095_f32), ("outer", 0.095_f32)] {
            assembly.add_node(AssemblyNode {
                name: format!("{prefix}_foot_toe_{toe_label}"),
                part_name: "foot_toe".to_owned(),
                parent: None,
                translation: Vec3::new(0.42 * side + x_off, 0.055, 0.42),
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            })?;
        }
    }

    Ok(assembly)
}

// =============================================================================
// Stage 4: Geometry-Aware PBR Material Stack & Texture PNG Encoding
// =============================================================================

fn build_mech_material_stack() -> MaterialStack {
    let mut stack = MaterialStack::worn_robot_armor(
        // Weathered military slate-olive armor paint (tuned for sRGB glTF upload).
        LinearRgb::new(0.32, 0.39, 0.29),
        // Bright bare brushed steel exposed along convex chamfer edges.
        LinearRgb::new(0.86, 0.89, 0.92),
        // Oxidized warm iron rust settling inside armor seams.
        LinearRgb::new(0.54, 0.22, 0.09),
        // Deep hydraulic oil & soot grime inside occluded recesses.
        LinearRgb::new(0.075, 0.07, 0.065),
        // High-visibility amber-yellow industrial hazard warning stripe.
        LinearRgb::new(0.96, 0.68, 0.09),
    );

    // Tighten chamfer wear thresholds so flat armor faces remain crisp matte olive
    // military paint while bare brushed steel & chipped flakes hug the 3D chamfers.
    for layer in &mut stack.layers {
        match &mut layer.mask {
            SmartMask::ChamferWear {
                curvature_threshold,
                sharpness,
                ..
            } => {
                *curvature_threshold = 0.68;
                *sharpness = 7.0;
            }
            SmartMask::ChippedPaint {
                curvature_threshold,
                sharpness,
                chip_threshold,
                ..
            } => {
                *curvature_threshold = 0.72;
                *sharpness = 7.5;
                *chip_threshold = 0.48;
            }
            _ => {}
        }
    }

    // Add subtle upward-facing hangar dust and a secondary diagonal hazard warning stripe.
    let wear_cutout = SmartMask::ChamferWear {
        curvature_threshold: 0.68,
        sharpness: 7.0,
        scratch_scale: 12.0,
        scratch_contrast: 0.55,
        seed: 401,
    }
    .max(SmartMask::RecessGrime {
        ao_weight: 0.70,
        curvature_weight: 0.30,
        contrast: 1.4,
        breakup_scale: 6.0,
        seed: 307,
    })
    .inverted();

    stack.push_layer(
        MaterialLayer::new(
            "Hangar Top Dust",
            LayerSurface::solid(LinearRgb::new(0.50, 0.52, 0.50), 0.86, 0.02).with_height(0.02),
            SmartMask::TopDust {
                normal_threshold: 0.68,
                sharpness: 4.0,
                breakup_scale: 8.5,
                seed: 709,
            },
        )
        .with_opacity(0.22),
    );

    stack.push_layer(
        MaterialLayer::new(
            "Hazard Warning Stripe",
            LayerSurface::solid(LinearRgb::new(0.96, 0.68, 0.08), 0.48, 0.05).with_height(0.03),
            SmartMask::Decal {
                center: [0.28, 0.72],
                size: [0.28, 0.08],
                rotation_rad: -0.35,
                edge_hardness: 0.94,
            }
            .multiply(wear_cutout),
        )
        .with_opacity(0.92),
    );

    stack
}

/// Blends high-to-low geometric tangent normals with Sobel micro-relief normals
/// derived from the painted material stack height field.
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

        // Whiteout tangent-space normal blend.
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

// =============================================================================
// Stage 5–6: 20-Bone Asymmetric Mech Rig, Modular ArmorPlates & SkinnedLodChain
// =============================================================================

fn build_rigged_mech_character(
    unwrapped_mesh: &BakeTriMesh,
    armor_maps: Maps,
) -> Result<Character, String> {
    let skeleton = SkeletonTemplate::asymmetric_mech(1.0);

    let base_mesh = CreatureBaseMesh {
        positions: unwrapped_mesh.positions.clone(),
        normals: unwrapped_mesh.normals.clone(),
        uvs: unwrapped_mesh
            .uvs
            .iter()
            .map(|&[u, v]| Vec2::new(u, v))
            .collect(),
        indices: unwrapped_mesh.indices.clone(),
        triangle_materials: vec![0; unwrapped_mesh.triangle_count()],
    };

    // Slot 0: UV-packed kitbash chassis with real embedded 256×256 baked PBR textures.
    // Color::WHITE & roughness/metallic = 1.0 preserve the exact baked glTF texture factors.
    let armor_mat = CreatureMaterialSpec::new("WornMechArmor", Color::WHITE, 1.0, 1.0)
        .with_stuff(Stuff::Plain)
        .with_maps(armor_maps);

    // Slot 1: Dark brushed gunmetal steel for modular beveled ArmorPlates & industrial Claws.
    let gunmetal_mat = CreatureMaterialSpec::new(
        "GunmetalSteel",
        Color::rgb(0.24, 0.27, 0.31), // design-lint: Showcase palette colour.
        0.26,
        0.88,
    )
    .with_stuff(Stuff::Plain);

    // Slot 2: Glowing tactical cyan sensor & core optics accent.
    let sensor_mat = CreatureMaterialSpec::new(
        "TacticalSensorGlow",
        Color::rgb(0.18, 0.88, 1.0), // design-lint: Showcase palette colour.
        0.14,
        0.18,
    )
    .with_stuff(Stuff::Plain);

    let builder = CreatureBuilder::new(skeleton)
        .with_base_mesh(base_mesh)
        .with_skin_bind(SkinBindConfig {
            max_influences: 2,
            falloff_power: 3.5,
        })
        .with_material(armor_mat)
        .with_material(gunmetal_mat)
        .with_material(sensor_mat)
        // Reactive chest armor plates framing the recessed cockpit cavity.
        .with_attachment(AnatomyAttachment {
            name: "reactive_chest_upper".to_owned(),
            attach_bone: "Torso".to_owned(),
            local_offset: Vec3::new(0.0, 0.16, 0.31),
            local_rotation: Quat::from_rotation_x(-0.22),
            material_slot: 1,
            kind: AnatomyKind::ArmorPlate {
                size: Vec3::new(0.62, 0.18, 0.065),
                bevel: 0.016,
            },
        })
        .with_attachment(AnatomyAttachment {
            name: "reactive_chest_lower".to_owned(),
            attach_bone: "Torso".to_owned(),
            local_offset: Vec3::new(0.0, -0.17, 0.31),
            local_rotation: Quat::from_rotation_x(0.18),
            material_slot: 1,
            kind: AnatomyKind::ArmorPlate {
                size: Vec3::new(0.56, 0.16, 0.06),
                bevel: 0.015,
            },
        })
        // Glowing tactical reactor core bar nestled inside the recessed chest bay.
        .with_attachment(AnatomyAttachment {
            name: "chest_core_optic".to_owned(),
            attach_bone: "Torso".to_owned(),
            local_offset: Vec3::new(0.0, 0.0, 0.255),
            local_rotation: Quat::IDENTITY,
            material_slot: 2,
            kind: AnatomyKind::ArmorPlate {
                size: Vec3::new(0.28, 0.065, 0.03),
                bevel: 0.008,
            },
        })
        // Turret head armored brow shield + glowing tactical visor bar.
        .with_attachment(AnatomyAttachment {
            name: "turret_brow_shield".to_owned(),
            attach_bone: "TurretHead".to_owned(),
            local_offset: Vec3::new(0.0, 0.125, 0.18),
            local_rotation: Quat::from_rotation_x(0.24),
            material_slot: 1,
            kind: AnatomyKind::ArmorPlate {
                size: Vec3::new(0.44, 0.09, 0.16),
                bevel: 0.016,
            },
        })
        .with_attachment(AnatomyAttachment {
            name: "turret_visor_optic".to_owned(),
            attach_bone: "TurretHead".to_owned(),
            local_offset: Vec3::new(0.0, 0.005, 0.225),
            local_rotation: Quat::IDENTITY,
            material_slot: 2,
            kind: AnatomyKind::ArmorPlate {
                size: Vec3::new(0.26, 0.055, 0.03),
                bevel: 0.006,
            },
        })
        // Right cannon heavy ballistic gun shield, targeting optic & twin-barrel heat shroud.
        .with_attachment(AnatomyAttachment {
            name: "cannon_gun_shield".to_owned(),
            attach_bone: "RightCannonArm0".to_owned(),
            local_offset: Vec3::new(-0.22, 0.02, 0.22),
            local_rotation: Quat::from_rotation_y(-0.25),
            material_slot: 1,
            kind: AnatomyKind::ArmorPlate {
                size: Vec3::new(0.075, 0.44, 0.42),
                bevel: 0.018,
            },
        })
        .with_attachment(AnatomyAttachment {
            name: "cannon_targeting_optic".to_owned(),
            attach_bone: "RightCannonArm0".to_owned(),
            local_offset: Vec3::new(-0.05, 0.165, 0.34),
            local_rotation: Quat::IDENTITY,
            material_slot: 2,
            kind: AnatomyKind::ArmorPlate {
                size: Vec3::new(0.09, 0.055, 0.06),
                bevel: 0.008,
            },
        })
        .with_attachment(AnatomyAttachment {
            name: "cannon_barrel_shroud".to_owned(),
            attach_bone: "RightCannonArm1".to_owned(),
            local_offset: Vec3::new(0.02, 0.125, -0.14),
            local_rotation: Quat::IDENTITY,
            material_slot: 1,
            kind: AnatomyKind::ArmorPlate {
                size: Vec3::new(0.20, 0.065, 0.56),
                bevel: 0.016,
            },
        })
        // Left articulated claw arm layered pauldron & heavy forearm guard.
        .with_attachment(AnatomyAttachment {
            name: "left_shoulder_pauldron".to_owned(),
            attach_bone: "LeftClawArm0".to_owned(),
            local_offset: Vec3::new(0.18, 0.11, 0.0),
            local_rotation: Quat::from_rotation_z(-0.42),
            material_slot: 1,
            kind: AnatomyKind::ArmorPlate {
                size: Vec3::new(0.32, 0.12, 0.36),
                bevel: 0.018,
            },
        })
        .with_attachment(AnatomyAttachment {
            name: "left_forearm_guard".to_owned(),
            attach_bone: "LeftClawArm2".to_owned(),
            local_offset: Vec3::new(0.13, 0.06, -0.02),
            local_rotation: Quat::from_rotation_x(0.42) * Quat::from_rotation_z(-0.18),
            material_slot: 1,
            kind: AnatomyKind::ArmorPlate {
                size: Vec3::new(0.075, 0.34, 0.24),
                bevel: 0.016,
            },
        })
        // Three opposing industrial hydraulic pincer claws on LeftClawFinger.
        .with_attachment(AnatomyAttachment {
            name: "claw_pincer_upper".to_owned(),
            attach_bone: "LeftClawFinger".to_owned(),
            local_offset: Vec3::new(-0.04, 0.10, -0.04),
            local_rotation: Quat::from_rotation_x(1.18),
            material_slot: 1,
            kind: AnatomyKind::Claw {
                length: 0.30,
                base_thickness: 0.042,
                hook_angle_rad: 0.85,
                segments: 6,
                sides: 6,
            },
        })
        .with_attachment(AnatomyAttachment {
            name: "claw_pincer_lower_inner".to_owned(),
            attach_bone: "LeftClawFinger".to_owned(),
            local_offset: Vec3::new(-0.10, -0.02, -0.04),
            local_rotation: Quat::from_rotation_x(1.72) * Quat::from_rotation_y(0.28),
            material_slot: 1,
            kind: AnatomyKind::Claw {
                length: 0.28,
                base_thickness: 0.038,
                hook_angle_rad: -0.78,
                segments: 6,
                sides: 6,
            },
        })
        .with_attachment(AnatomyAttachment {
            name: "claw_pincer_lower_outer".to_owned(),
            attach_bone: "LeftClawFinger".to_owned(),
            local_offset: Vec3::new(0.04, -0.02, -0.04),
            local_rotation: Quat::from_rotation_x(1.72) * Quat::from_rotation_y(-0.28),
            material_slot: 1,
            kind: AnatomyKind::Claw {
                length: 0.28,
                base_thickness: 0.038,
                hook_angle_rad: -0.78,
                segments: 6,
                sides: 6,
            },
        })
        // Angled beveled knee greaves on LeftThigh & RightThigh.
        .with_attachment(AnatomyAttachment {
            name: "left_knee_greave".to_owned(),
            attach_bone: "LeftThigh".to_owned(),
            local_offset: Vec3::new(0.02, 0.04, 0.16),
            local_rotation: Quat::from_rotation_x(-0.28),
            material_slot: 1,
            kind: AnatomyKind::ArmorPlate {
                size: Vec3::new(0.24, 0.30, 0.08),
                bevel: 0.018,
            },
        })
        .with_attachment(AnatomyAttachment {
            name: "right_knee_greave".to_owned(),
            attach_bone: "RightThigh".to_owned(),
            local_offset: Vec3::new(-0.02, 0.04, 0.16),
            local_rotation: Quat::from_rotation_x(-0.28),
            material_slot: 1,
            kind: AnatomyKind::ArmorPlate {
                size: Vec3::new(0.24, 0.30, 0.08),
                bevel: 0.018,
            },
        })
        // PSD hydraulic flex corrective morph on LeftClawArm1.
        .with_corrective_shape(CorrectiveShapeSpec {
            name: "claw_hydraulic_flex".to_owned(),
            driven_bone: "LeftClawArm1".to_owned(),
            trigger_axis: Vec3::X,
            trigger_angle_rad: 1.0,
            bulge_direction: Vec3::Z,
            bulge_amplitude: 0.025,
            influence_extent: 0.42,
        });

    let mut character = builder.build()?;
    // Enable real glTF emissive glow on the tactical sensor optic slot.
    if let Some(sensor) = character.materials.get_mut(2) {
        sensor.glow = Color::rgb(0.22, 0.90, 1.0); // design-lint: Showcase palette colour.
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
// Industrial Mech Bay / Hangar 3D Scene Setup
// =============================================================================

fn build_hangar_scene(model: Arc<Model>) -> Result<Scene3d, Box<dyn Error>> {
    let mut project = Project::default();
    project
        .add_model(model, "VanguardMech", Vec3::ZERO)
        .map_err(|e| format!("failed to add mech model to project: {e:?}"))?;

    let mut scene = project.document().scene(0.0, OrbitCamera::default());

    // Cool overcast industrial steel skylight (no stars).
    let mut sky = Sky::new(SkyKind::Day);
    sky.top = Color::rgb(0.14, 0.18, 0.24); // design-lint: Showcase palette colour.
    sky.horizon = Color::rgb(0.24, 0.29, 0.36); // design-lint: Showcase palette colour.
    sky.ground = Color::rgb(0.10, 0.11, 0.13); // design-lint: Showcase palette colour.
    sky.fog = 0.14;
    scene.sky = Some(sky);

    // Crisp cool overhead-front directional skylight.
    scene.light = Light {
        color: Color::rgb(0.88, 0.94, 1.0), // design-lint: Showcase palette colour.
        intensity: 1.05,
        ambient: 0.34,
        softness: 0.03,
        ..Light::default()
    }
    .at_angles([28.0, 54.0]);

    // 3-point studio hangar lighting: overhead key + warm sodium amber side bounce + bright cyan rim.
    scene.lights = vec![
        // Overhead bay floodlight key.
        LocalLight::spot(
            Vec3::new(1.0, 5.4, 3.2),
            Vec3::new(0.0, 1.45, 0.1) - Vec3::new(1.0, 5.4, 3.2),
            Color::rgb(0.94, 0.97, 1.0), // design-lint: Showcase palette colour.
            20.0,
            14.5,
            0.38,
            0.84,
        ),
        // Warm sodium amber side bounce on cannon side to ignite metallic chamfer highlights.
        LocalLight::point(
            Vec3::new(-3.1, 2.05, 1.7),
            Color::rgb(1.0, 0.62, 0.22), // design-lint: Showcase palette colour.
            16.5,
            10.5,
        ),
        // Crisp cyan gantry rim light from behind-left carving hard-surface silhouettes.
        LocalLight::spot(
            Vec3::new(2.8, 2.9, -2.5),
            Vec3::new(0.0, 1.50, 0.0) - Vec3::new(2.8, 2.9, -2.5),
            Color::rgb(0.20, 0.86, 1.0), // design-lint: Showcase palette colour.
            21.0,
            11.5,
            0.36,
            0.86,
        ),
        // Soft shadowless front fill so recessed cockpit & visor details stay legible.
        LocalLight::point(
            Vec3::new(0.3, 1.25, 3.4),
            Color::rgb(0.76, 0.84, 0.94), // design-lint: Showcase palette colour.
            5.5,
            9.0,
        )
        .without_shadows(),
    ];

    scene.floor = Floor::None;
    scene.ao_strength = 0.72;
    scene.ssr_strength = 0.30;
    scene.exposure = 0.10;
    scene.post = PostProcess::cinematic();

    // Dark concrete hangar deck floor slab (top flush at y = 0.0).
    let concrete_color = Color::rgb(0.14, 0.155, 0.175); // design-lint: Showcase palette colour.
    scene.cubes.push(Cube {
        shape: Shape::Cube,
        position: Vec3::new(0.0, -0.05, 0.0),
        scale: Vec3::new(24.0, 0.10, 24.0),
        color: concrete_color,
        look: Look {
            metallic: 0.10,
            roughness: Some(0.38),
            shine: 0.55,
            ..Look::default()
        },
        ..Cube::default()
    });

    // Subtle dark steel maintenance turntable ring under the mech (flush at y = 0.002).
    let pad_steel = Color::rgb(0.17, 0.19, 0.22); // design-lint: Showcase palette colour.
    scene.cubes.push(Cube {
        shape: Shape::Cylinder,
        position: Vec3::new(0.0, -0.004, 0.10),
        scale: Vec3::new(2.75, 0.012, 2.75),
        color: pad_steel,
        look: Look {
            metallic: 0.65,
            roughness: Some(0.34),
            shine: 0.72,
            ..Look::default()
        },
        ..Cube::default()
    });

    // Alternating industrial amber & charcoal hazard border stripes framing the mech bay.
    let hazard_amber = Color::rgb(0.92, 0.64, 0.08); // design-lint: Showcase palette colour.
    let hazard_dark = Color::rgb(0.07, 0.075, 0.085); // design-lint: Showcase palette colour.
    let stripe_look = Look {
        metallic: 0.12,
        roughness: Some(0.46),
        ..Look::default()
    };
    for z_edge in [-1.95_f32, 2.05_f32] {
        for idx in -4..=4 {
            let color = if idx % 2 == 0 {
                hazard_amber
            } else {
                hazard_dark
            };
            scene.cubes.push(Cube {
                shape: Shape::Cube,
                position: Vec3::new(idx as f32 * 0.44, 0.004, z_edge),
                scale: Vec3::new(0.42, 0.008, 0.16),
                color,
                look: stripe_look,
                ..Cube::default()
            });
        }
    }
    for x_edge in [-2.05_f32, 2.05_f32] {
        for idx in -4..=4 {
            let color = if idx % 2 == 0 {
                hazard_amber
            } else {
                hazard_dark
            };
            scene.cubes.push(Cube {
                shape: Shape::Cube,
                position: Vec3::new(x_edge, 0.004, idx as f32 * 0.44 + 0.05),
                scale: Vec3::new(0.16, 0.008, 0.42),
                color,
                look: stripe_look,
                ..Cube::default()
            });
        }
    }

    // Enclosed industrial hangar bay bulkheads, vertical steel I-beam ribs & gantry light strip.
    let steel_dark = Color::rgb(0.17, 0.195, 0.23); // design-lint: Showcase palette colour.
    let steel_mid = Color::rgb(0.24, 0.27, 0.31); // design-lint: Showcase palette colour.
    let steel_look = Look {
        metallic: 0.58,
        roughness: Some(0.42),
        shine: 0.58,
        ..Look::default()
    };
    // Wide rear bulkhead + left/right hangar side walls so no shot sees empty horizon edges.
    scene.cubes.push(Cube {
        shape: Shape::Cube,
        position: Vec3::new(0.0, 3.1, -4.6),
        scale: Vec3::new(24.0, 6.2, 0.35),
        color: steel_dark,
        look: steel_look,
        ..Cube::default()
    });
    for side_x in [-7.6_f32, 7.6_f32] {
        scene.cubes.push(Cube {
            shape: Shape::Cube,
            position: Vec3::new(side_x, 3.1, 0.5),
            scale: Vec3::new(0.35, 6.2, 16.0),
            color: steel_dark,
            look: steel_look,
            ..Cube::default()
        });
    }
    for x_col in [-6.4_f32, -4.0, -1.8, 1.8, 4.0, 6.4] {
        scene.cubes.push(Cube {
            shape: Shape::Cube,
            position: Vec3::new(x_col, 3.1, -4.25),
            scale: Vec3::new(0.42, 6.2, 0.48),
            color: steel_mid,
            look: steel_look,
            ..Cube::default()
        });
    }
    // Horizontal steel wall dado rail & overhead gantry cross-beam.
    scene.cubes.push(Cube {
        shape: Shape::Cube,
        position: Vec3::new(0.0, 1.35, -4.35),
        scale: Vec3::new(16.0, 0.14, 0.22),
        color: steel_mid,
        look: steel_look,
        ..Cube::default()
    });
    scene.cubes.push(Cube {
        shape: Shape::Cube,
        position: Vec3::new(0.0, 4.45, -3.95),
        scale: Vec3::new(15.0, 0.32, 0.42),
        color: steel_mid,
        look: steel_look,
        ..Cube::default()
    });
    let cyan_strip = Color::rgb(0.20, 0.88, 1.0); // design-lint: Showcase palette colour.
    scene.cubes.push(Cube {
        shape: Shape::Cube,
        position: Vec3::new(0.0, 4.24, -3.95),
        scale: Vec3::new(5.2, 0.06, 0.12),
        color: cyan_strip,
        look: Look {
            glow: 0.95,
            roughness: Some(0.18),
            ..Look::default()
        },
        ..Cube::default()
    });

    // Industrial ordnance crates & warm amber hangar work-lamp beacons flanking the rear bay.
    let crate_olive = Color::rgb(0.19, 0.22, 0.18); // design-lint: Showcase palette colour.
    let amber_beacon = Color::rgb(1.0, 0.60, 0.15); // design-lint: Showcase palette colour.
    for (cx, cz, sx, sy, sz) in [
        (-2.85_f32, -2.55_f32, 0.95_f32, 0.68_f32, 0.72_f32),
        (-2.70, -1.70, 0.62, 0.46, 0.56),
        (2.90, -2.65, 1.05, 0.76, 0.74),
    ] {
        scene.cubes.push(Cube {
            shape: Shape::Cube,
            position: Vec3::new(cx, sy * 0.5, cz),
            scale: Vec3::new(sx, sy, sz),
            color: crate_olive,
            look: Look {
                metallic: 0.32,
                roughness: Some(0.48),
                ..Look::default()
            },
            ..Cube::default()
        });
    }
    for (bx, bz) in [(-2.85_f32, -2.55_f32), (2.90_f32, -2.65_f32)] {
        scene.cubes.push(Cube {
            shape: Shape::Cylinder,
            position: Vec3::new(bx, 0.86, bz),
            scale: Vec3::new(0.18, 0.24, 0.18),
            color: amber_beacon,
            look: Look {
                glow: 0.95,
                roughness: Some(0.20),
                ..Look::default()
            },
            ..Cube::default()
        });
    }

    Ok(scene)
}

fn render_viewport_png(
    exporter: &mut Exporter,
    app: &mut App,
    width: u32,
    height: u32,
    out: &Path,
) -> Result<usize, Box<dyn Error>> {
    app.update();
    let painted = rndr_paint::frame(app);
    let image = exporter.render_frame(Some(app.world()), &painted, width, height, 1.0)?;
    let png = encode_png(&image)?;
    let len = png.len();
    std::fs::write(out, png)?;
    Ok(len)
}

// =============================================================================
// CPU-Composited 1024×560 Baked PBR Texture Contact Sheet
// =============================================================================

/// Minimal 5×7 uppercase bitmap font glyph rows (bit 4 = leftmost pixel).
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
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        _ => [0x00; 7],
    }
}

fn draw_text(canvas: &mut [u8], canvas_w: usize, x0: usize, y0: usize, text: &str, color: [u8; 4]) {
    let canvas_h = canvas.len() / (canvas_w * 4);
    let mut cx = x0;
    for ch in text.chars() {
        let rows = glyph_5x7(ch.to_ascii_uppercase());
        for (ry, &bits) in rows.iter().enumerate() {
            let py = y0 + ry;
            if py >= canvas_h {
                continue;
            }
            for rx in 0..5 {
                if (bits & (1 << (4 - rx))) != 0 {
                    let px = cx + rx;
                    if px < canvas_w {
                        let dst = (py * canvas_w + px) * 4;
                        canvas[dst..dst + 4].copy_from_slice(&color);
                    }
                }
            }
        }
        cx += 6;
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
    let border_color = [52_u8, 60, 72, 255];

    // Draw crisp 1px outer frame around the panel.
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

fn compose_baked_maps_sheet(
    baked: &BakedMeshMaps,
    pbr: &BakedPbrMaps,
    combined_normal_rgba8: &[u8],
) -> Result<Vec<u8>, Box<dyn Error>> {
    const SHEET_W: usize = 1024;
    const SHEET_H: usize = 560;
    const TILE: usize = 236;
    const GAP_X: usize = 16;

    let mut rgba = vec![0u8; SHEET_W * SHEET_H * 4];
    let (pixels, _) = rgba.as_chunks_mut::<4>();
    for px in pixels {
        *px = [18, 22, 28, 255];
    }

    let curv_rgba = BakedMeshMaps::grayscale_rgba8(&baked.curvature);
    let ao_rgba = BakedMeshMaps::grayscale_rgba8(&baked.ambient_occlusion);
    let metallic_rgba = extract_channel_grayscale(&pbr.metallic_roughness_rgba8, 2);
    let roughness_rgba = extract_channel_grayscale(&pbr.metallic_roughness_rgba8, 1);
    let thickness_rgba = BakedMeshMaps::grayscale_rgba8(&baked.thickness);

    let panels: [(&str, &[u8]); 8] = [
        ("ALBEDO + CHAMFER WEAR", &pbr.albedo_rgba8),
        ("BAKED CURVATURE", &curv_rgba),
        ("AMBIENT OCCLUSION", &ao_rgba),
        ("METALLIC / ROUGHNESS", &pbr.metallic_roughness_rgba8),
        ("TANGENT NORMAL MAP", combined_normal_rgba8),
        ("METALLIC CHANNEL (B)", &metallic_rgba),
        ("ROUGHNESS CHANNEL (G)", &roughness_rgba),
        ("LOCAL THICKNESS", &thickness_rgba),
    ];

    let label_color = [214_u8, 224, 236, 255];
    let accent_color = [242_u8, 174, 32, 255];

    // Row 0: y = 32..268 (label at y = 16), Row 1: y = 304..540 (label at y = 288).
    let row_y = [32_usize, 304_usize];
    for (idx, (label, data)) in panels.iter().enumerate() {
        let row = idx / 4;
        let col = idx % 4;
        let x = GAP_X + col * (TILE + GAP_X);
        let y = row_y[row];

        let color = if row == 0 { accent_color } else { label_color };
        draw_text(&mut rgba, SHEET_W, x, y - 14, label, color);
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

    println!("=== THE ROBOT (Vanguard Mk-IV) · End-to-End 3D Vulkan Pipeline Showcase ===");

    // Stage 1: Half-Edge + ModifierStack + Form CAD Kitbash Assembly.
    let assembly = build_vanguard_mech_assembly()?;
    let part_count = assembly.parts.len();
    let node_count = assembly.nodes.len();
    let flattened = assembly.flatten_to_mesh()?;
    let render_tris = flattened.to_render_triangles(35.0);
    let high_mesh = BakeTriMesh::from_render_tri_mesh(&render_tris);
    println!(
        "[Stage 1] Kitbash assembled: {part_count} parts, {node_count} nodes -> {} tris, {} verts",
        high_mesh.triangle_count(),
        high_mesh.vertex_count()
    );

    // Stage 2: Seam-Aware Hard-Surface UV Unwrap & Atlas Packing.
    let unwrapped = unwrap_and_pack_uvs(
        &high_mesh,
        &[],
        &UvUnwrapConfig {
            angle_threshold_deg: 45.0,
            gutter_px: 3,
            atlas_size: BAKE_SIZE,
            split_by_material: true,
        },
    )?;
    println!(
        "[Stage 2] Hard-surface UV pack: {} charts, {:.1}% packing efficiency ({}x{} atlas)",
        unwrapped.charts.len(),
        unwrapped.packing_efficiency * 100.0,
        BAKE_SIZE,
        BAKE_SIZE
    );

    // Stage 3: BVH-Accelerated High-to-Low Ray Bake (Curvature, AO, Normals, Thickness).
    let baked = bake_high_to_low(
        &high_mesh,
        &unwrapped.mesh,
        &BakeConfig {
            width: BAKE_SIZE,
            height: BAKE_SIZE,
            cage_offset: 0.04,
            max_ray_distance: 0.22,
            ao_samples: 12,
            ao_max_distance: 0.75,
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
        "[Stage 3] High-to-low ray bake ({BAKE_SIZE}x{BAKE_SIZE}): curvature [{curv_min:.2}, {curv_max:.2}], AO [{ao_min:.2}, {ao_max:.2}]"
    );

    // Stage 4: Geometry-Aware PBR Material Stack -> Embedded glTF PNG Textures.
    let material_stack = build_mech_material_stack();
    let geom_masks = baked.to_geometry_masks();
    let pbr = material_stack.bake(BAKE_SIZE, BAKE_SIZE, &geom_masks)?;
    let combined_normal_rgba8 = combine_tangent_normals(&baked, &pbr);
    let ao_rgba8 = BakedMeshMaps::grayscale_rgba8(&baked.ambient_occlusion);

    let armor_maps = Maps {
        color: Some(encode_picture(
            BAKE_SIZE,
            BAKE_SIZE,
            pbr.albedo_rgba8.clone(),
        )?),
        bumps: Some(encode_picture(
            BAKE_SIZE,
            BAKE_SIZE,
            combined_normal_rgba8.clone(),
        )?),
        surface: Some(encode_picture(
            BAKE_SIZE,
            BAKE_SIZE,
            pbr.metallic_roughness_rgba8.clone(),
        )?),
        shade: Some(encode_picture(BAKE_SIZE, BAKE_SIZE, ao_rgba8)?),
        glow: None,
    };
    println!(
        "[Stage 4] Smart MaterialStack baked ({} layers) -> 4 embedded 256x256 PNG PBR textures",
        material_stack.layers.len()
    );

    // Stage 5–6: 20-Bone Asymmetric Mech Rig + Attachments + PSD Corrective + SkinnedLodChain.
    let character = build_rigged_mech_character(&unwrapped.mesh, armor_maps)?;
    let bone_count = character.rig.bones().count();
    let morph_count = character.mesh.shapes.len();

    let skin_input = character_to_skinned_mesh_input(&character);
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

    let glb_bytes = character.to_glb()?;
    let glb_kb = glb_bytes.len() as f64 / 1024.0;
    let model = Arc::new(Model::read(glb_bytes).map_err(|e| format!("Model::read failed: {e}"))?);
    assert!(
        model.bone_names().len() >= 20,
        "expected >= 20 mech bones in parsed GLB, found {}",
        model.bone_names().len()
    );
    assert!(
        model.morph_names().contains(&"claw_hydraulic_flex"),
        "expected PSD morph `claw_hydraulic_flex` in parsed GLB"
    );
    println!(
        "[Stage 5-6] Rigged mech: {bone_count} bones, {morph_count} PSD morphs, LOD0/1/2 tris = {lod_tris:?}, GLB = {glb_kb:.1} KB"
    );

    // Stage 7: Headless Vulkan 3D Hangar Rendering (3 viewport PNGs + 1 baked-maps contact sheet).
    let built_scene = build_hangar_scene(model)?;
    let shared = SharedScene::default();
    *shared.lock().unwrap() = built_scene;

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
        let bg = Color::rgb(0.05, 0.06, 0.08); // design-lint: Showcase palette colour.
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

    // Shot 1: Hero 3/4 combat stance on hangar bay floor (~70% vertical frame fill).
    {
        let mut scene = shared.lock().unwrap();
        scene.view_mode = ViewMode::Lit;
        scene.post = PostProcess::cinematic();
        scene.camera_cut = true;
        scene.camera = OrbitCamera {
            target: Vec3::new(0.0, 1.32, 0.14),
            yaw: 0.54,
            pitch: 0.15,
            distance: 5.35,
            fov_y: 0.62,
            fit: 0.0,
            ortho_height: None,
        };
    }
    let shot1_path = opts.out_dir.join("01_robot_hero_3q.png");
    let shot1_bytes = render_viewport_png(
        &mut exporter,
        &mut app,
        opts.width,
        opts.height,
        &shot1_path,
    )?;

    // Shot 2: Tight close-up on beveled chest, turret visor & heavy shoulder cannon chamfer wear.
    {
        let mut scene = shared.lock().unwrap();
        scene.view_mode = ViewMode::Lit;
        scene.post = PostProcess::cinematic();
        scene.camera_cut = true;
        scene.camera = OrbitCamera {
            target: Vec3::new(-0.10, 1.94, 0.18),
            yaw: -0.48,
            pitch: 0.15,
            distance: 2.38,
            fov_y: 0.56,
            fit: 0.0,
            ortho_height: None,
        };
    }
    let shot2_path = opts.out_dir.join("02_robot_chamfer_wear_closeup.png");
    let shot2_bytes = render_viewport_png(
        &mut exporter,
        &mut app,
        opts.width,
        opts.height,
        &shot2_path,
    )?;

    // Shot 3: Asymmetric opposite 3/4 angle in ViewMode::Normals highlighting cannon vs claw & hard shading.
    {
        let mut scene = shared.lock().unwrap();
        scene.view_mode = ViewMode::Normals;
        scene.post = PostProcess::neutral();
        scene.camera_cut = true;
        scene.camera = OrbitCamera {
            target: Vec3::new(-0.02, 1.32, 0.14),
            yaw: -0.70,
            pitch: 0.17,
            distance: 4.95,
            fov_y: 0.62,
            fit: 0.0,
            ortho_height: None,
        };
    }
    let shot3_path = opts.out_dir.join("03_robot_diagnostics_material.png");
    let shot3_bytes = render_viewport_png(
        &mut exporter,
        &mut app,
        opts.width,
        opts.height,
        &shot3_path,
    )?;

    // Shot 4: Clean 1024×560 CPU-composited baked PBR maps contact sheet.
    let sheet_png = compose_baked_maps_sheet(&baked, &pbr, &combined_normal_rgba8)?;
    let shot4_path = opts.out_dir.join("04_robot_baked_maps_sheet.png");
    let shot4_bytes = sheet_png.len();
    std::fs::write(&shot4_path, sheet_png)?;

    println!(
        "[Stage 7] Rendered 4 showcase PNGs in {:.2}s:",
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
