//! "THE CREATURE" — End-to-End 3D Vulkan Production Pipeline Showcase.
//!
//! Executes the complete `rndr_pipeline` organic asset workflow for an iconic
//! horned, winged volcanic wyvern/dragon and renders 4 studio PNGs through the
//! headless Vulkan `Exporter` + `rndr_motion::Scene3d` + `Viewport` stack:
//!
//! 1. **Stage 1 — Organic SDF Sculpt**: Multi-part sculpted dragon anatomy
//!    (muscular chest/torso, hunched shoulder ridge, S-curved neck, brow-ridged
//!    roaring head & open jaw, 4 digitigrade legs & paws, sweeping tail, dorsal
//!    spine ridges, carved eye sockets & mouth cavity) extracted via sparse
//!    chunked voxel Surface Nets (`SparseSdfGrid`, `smooth_narrow_band`,
//!    `extract_surface_mesh`).
//! 2. **Stage 2 — Guided Auto-Retopo & Seam-Aware UV Pack**: `auto_retopologize`
//!    with head/snout & shoulder `DensityMask`s + contour `GuideCurve`s, followed
//!    by `unwrap_and_pack_uvs` into `[0, 1]^2`.
//! 3. **Stage 3 — BVH High-to-Low Ray Bake**: `bake_high_to_low` at `256x256`
//!    producing tangent normals, world normals/positions, curvature, Fibonacci
//!    hemisphere AO, inward thickness, and height.
//! 4. **Stage 4 — Geometry-Aware PBR Material Stack**: Evaluates
//!    `MaterialStack::organic_creature_hide` against `baked.to_geometry_masks()`,
//!    blends high-to-low geometric normals with procedural micro-pore normals,
//!    and embeds real PNG maps into `rndr_character::Maps` (`Stuff::Skin`).
//! 5. **Stage 5 & 6 — 38-Bone `winged_dragon` Rig, Modular Anatomy, PSD Morphs,
//!    Draped PBD Cloth Mantle & `SkinnedLodChain`**: Assembles crown horns,
//!    cheek horns, upper/lower jaw fangs, 12 paw talons, dorsal & tail spikes,
//!    articulated wing spars + scalloped `WingMembrane`s, wing-shoulder PSD
//!    corrective shapes, and a 45-frame PBD `ClothSimulator` royal battle mantle
//!    textured with `MaterialStack::tactical_woven_cloth` (`Stuff::Cloth`).
//! 6. **Headless Vulkan Studio Export**: Renders 4 PNGs into `--out <DIR>`.
//!
//! Usage:
//! `cargo run -p rndr_pipeline_ui --features export --example creature_showcase -- --out out/creature_showcase`

use std::collections::HashMap;
use std::error::Error;
use std::f32::consts::{FRAC_PI_2, PI};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Quat, Vec2, Vec3};
use rndr_character::{BoneId, Character, Corner, Maps, Material, Picture, PointId, Stuff, Weights};
use rndr_core::clock::ManualClock;
use rndr_core::{
    set_parent, Absolute, App, Color, EffectSlot, Input, Layout, Size, TextEngine,
    Viewport as WindowArea,
};
use rndr_motion::{
    BakedPbrMaps, Cube, Floor, GeometryMasks, Light, LocalLight, Look, Model, MorphTargetDelta,
    OrbitCamera, PostProcess, Project, Scene3d, Shape, SharedScene, SimplifyOptions, SkinInfluence,
    SkinnedLodChain, SkinnedMeshInput, SkinnedSimplifyOptions, Sky, SkyKind, ViewMode, Viewport,
};
use rndr_pipeline::{
    auto_retopologize, bake_high_to_low, extract_surface_mesh, unwrap_and_pack_uvs,
    AnatomyAttachment, AnatomyKind, BakeConfig, BakeTriMesh, BakedMeshMaps, ClothCollider,
    ClothSimConfig, ClothSimulator, CorrectiveShapeSpec, CreatureBaseMesh, CreatureBuilder,
    CreatureMaterialSpec, DensityMask, GuideCurve, LinearRgb, MaterialStack, RetopoConfig,
    SdfBoolOp, SdfField, SdfPrimitive, SkeletonTemplate, SkinBindConfig, SparseSdfGrid,
    UvUnwrapConfig,
};
use rndr_render::{encode_png, Exporter, GpuEffects, ParleyText, RgbaImage};

const VIEWPORT_SLOT: u64 = 1;
const BAKE_SIZE: u32 = 256;
const WING_TEX_SIZE: u32 = 128;
const PEDESTAL_TOP_Y: f32 = 0.28;

struct CliOptions {
    out_dir: PathBuf,
    width: u32,
    height: u32,
}

fn parse_args() -> Result<CliOptions, Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut opts = CliOptions {
        out_dir: PathBuf::from("out/creature_showcase"),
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
                let raw = args.get(i).ok_or("--width requires a pixel value")?;
                opts.width = raw.parse::<u32>()?;
            }
            "--height" => {
                i += 1;
                let raw = args.get(i).ok_or("--height requires a pixel value")?;
                opts.height = raw.parse::<u32>()?;
            }
            "--help" | "-h" => {
                println!(
                    "Usage: creature_showcase [--out <DIR>] [--width <W>] [--height <H>]\n  \
                     Default: --out out/creature_showcase --width 1280 --height 720"
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown option `{other}`").into()),
        }
        i += 1;
    }

    if opts.width == 0 || opts.height == 0 {
        return Err("width and height must be greater than zero".into());
    }
    Ok(opts)
}

// ---------------------------------------------------------------------------
// Stage 1: Organic SDF Wyvern / Dragon Body Sculpt
// ---------------------------------------------------------------------------

fn build_dragon_sdf() -> SdfField {
    let mut field = SdfField::new();

    // 1. Muscular chest / ribcage, tapered waist, and powerful haunches.
    field.push(
        SdfBoolOp::Union,
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.0, 1.06, 0.36),
            half_axes: Vec3::new(0.35, 0.30, 0.45),
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.14 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.0, 0.99, -0.14),
            half_axes: Vec3::new(0.25, 0.23, 0.40),
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.14 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.0, 0.95, -0.46),
            half_axes: Vec3::new(0.30, 0.26, 0.32),
        },
    );

    // Hunched muscular shoulder ridge, deltoid mounds, and breastplate sternum keel.
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.10 },
        SdfPrimitive::Capsule {
            start: Vec3::new(0.0, 1.15, 0.08),
            end: Vec3::new(0.0, 1.29, 0.56),
            thickness: 0.14,
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.08 },
        SdfPrimitive::Capsule {
            start: Vec3::new(0.0, 0.84, 0.58),
            end: Vec3::new(0.0, 0.86, 0.14),
            thickness: 0.11,
        },
    );
    for side in [1.0_f32, -1.0_f32] {
        // Deltoid / wing-shoulder muscle mounts blended smoothly into the upper back.
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.09 },
            SdfPrimitive::Ellipsoid {
                center: Vec3::new(0.27 * side, 1.14, 0.44),
                half_axes: Vec3::new(0.16, 0.15, 0.21),
            },
        );
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.07 },
            SdfPrimitive::TaperedLimb {
                start: Vec3::new(0.26 * side, 1.20, 0.42),
                end: Vec3::new(0.46 * side, 1.32, 0.36),
                start_thickness: 0.11,
                end_thickness: 0.075,
            },
        );
    }

    // 2. S-curved muscular neck + throat dewlap ridge.
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.11 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(0.0, 1.12, 0.56),
            end: Vec3::new(0.0, 1.28, 0.80),
            start_thickness: 0.185,
            end_thickness: 0.145,
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.10 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(0.0, 1.26, 0.78),
            end: Vec3::new(0.0, 1.40, 1.02),
            start_thickness: 0.155,
            end_thickness: 0.130,
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.08 },
        SdfPrimitive::Capsule {
            start: Vec3::new(0.0, 0.99, 0.68),
            end: Vec3::new(0.0, 1.25, 0.96),
            thickness: 0.085,
        },
    );

    // 3. Sculpted dragon skull, elongated snout, brow ridges, cheekbones, and roaring open jaw.
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.08 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.0, 1.43, 1.04),
            half_axes: Vec3::new(0.19, 0.17, 0.22),
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.06 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(0.0, 1.41, 1.12),
            end: Vec3::new(0.0, 1.37, 1.47),
            start_thickness: 0.148,
            end_thickness: 0.095,
        },
    );
    // Nasal bridge crest.
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.04 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(0.0, 1.51, 1.12),
            end: Vec3::new(0.0, 1.44, 1.45),
            start_thickness: 0.064,
            end_thickness: 0.045,
        },
    );
    // Heavy armored brow ridges + cheekbone flares.
    for side in [1.0_f32, -1.0_f32] {
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.04 },
            SdfPrimitive::Capsule {
                start: Vec3::new(0.09 * side, 1.53, 1.03),
                end: Vec3::new(0.145 * side, 1.50, 1.23),
                thickness: 0.056,
            },
        );
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.04 },
            SdfPrimitive::Capsule {
                start: Vec3::new(0.14 * side, 1.38, 1.00),
                end: Vec3::new(0.185 * side, 1.36, 1.17),
                thickness: 0.056,
            },
        );
    }
    // Muscular roaring lower jaw (robust thickness so voxel extraction & retopo stay smooth).
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.05 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(0.0, 1.29, 1.06),
            end: Vec3::new(0.0, 1.20, 1.41),
            start_thickness: 0.125,
            end_thickness: 0.082,
        },
    );

    // 4. Muscular forelegs, digitigrade hindlegs, and sculpted paws.
    for side in [1.0_f32, -1.0_f32] {
        // Foreleg (Shoulder -> Elbow -> Forearm -> Paw).
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.08 },
            SdfPrimitive::TaperedLimb {
                start: Vec3::new(0.28 * side, 0.98, 0.54),
                end: Vec3::new(0.30 * side, 0.62, 0.49),
                start_thickness: 0.135,
                end_thickness: 0.098,
            },
        );
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.06 },
            SdfPrimitive::TaperedLimb {
                start: Vec3::new(0.30 * side, 0.62, 0.49),
                end: Vec3::new(0.30 * side, 0.25, 0.56),
                start_thickness: 0.098,
                end_thickness: 0.072,
            },
        );
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.05 },
            SdfPrimitive::TaperedLimb {
                start: Vec3::new(0.30 * side, 0.25, 0.56),
                end: Vec3::new(0.30 * side, 0.08, 0.64),
                start_thickness: 0.072,
                end_thickness: 0.082,
            },
        );
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.04 },
            SdfPrimitive::Ellipsoid {
                center: Vec3::new(0.30 * side, 0.06, 0.67),
                half_axes: Vec3::new(0.11, 0.06, 0.13),
            },
        );

        // Digitigrade hindleg (Hip -> Thigh -> Hock -> Paw).
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.09 },
            SdfPrimitive::TaperedLimb {
                start: Vec3::new(0.26 * side, 0.92, -0.44),
                end: Vec3::new(0.28 * side, 0.58, -0.34),
                start_thickness: 0.158,
                end_thickness: 0.105,
            },
        );
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.06 },
            SdfPrimitive::TaperedLimb {
                start: Vec3::new(0.28 * side, 0.58, -0.34),
                end: Vec3::new(0.28 * side, 0.24, -0.55),
                start_thickness: 0.105,
                end_thickness: 0.072,
            },
        );
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.05 },
            SdfPrimitive::TaperedLimb {
                start: Vec3::new(0.28 * side, 0.24, -0.55),
                end: Vec3::new(0.28 * side, 0.08, -0.42),
                start_thickness: 0.072,
                end_thickness: 0.082,
            },
        );
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.04 },
            SdfPrimitive::Ellipsoid {
                center: Vec3::new(0.28 * side, 0.06, -0.39),
                half_axes: Vec3::new(0.11, 0.06, 0.13),
            },
        );
    }

    // 5. Sweeping S-curved tapered tail with spade tip.
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.10 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(0.0, 0.94, -0.48),
            end: Vec3::new(0.04, 0.87, -0.92),
            start_thickness: 0.165,
            end_thickness: 0.122,
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.08 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(0.04, 0.87, -0.92),
            end: Vec3::new(0.15, 0.81, -1.36),
            start_thickness: 0.122,
            end_thickness: 0.084,
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.06 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(0.15, 0.81, -1.36),
            end: Vec3::new(0.36, 0.85, -1.78),
            start_thickness: 0.084,
            end_thickness: 0.045,
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.04 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(0.36, 0.85, -1.78),
            end: Vec3::new(0.50, 0.96, -1.96),
            start_thickness: 0.052,
            end_thickness: 0.018,
        },
    );

    // 6. Sculpted dorsal vertebral ridge plates (creates crisp curvature ridges for high-to-low bake!).
    let dorsal_ridges: [(Vec3, Vec3, f32); 7] = [
        (
            Vec3::new(0.0, 1.44, 0.82),
            Vec3::new(0.0, 1.54, 0.72),
            0.036,
        ),
        (
            Vec3::new(0.0, 1.35, 0.62),
            Vec3::new(0.0, 1.48, 0.50),
            0.046,
        ),
        (
            Vec3::new(0.0, 1.28, 0.36),
            Vec3::new(0.0, 1.41, 0.24),
            0.048,
        ),
        (
            Vec3::new(0.0, 1.21, 0.06),
            Vec3::new(0.0, 1.33, -0.06),
            0.044,
        ),
        (
            Vec3::new(0.0, 1.15, -0.24),
            Vec3::new(0.0, 1.26, -0.36),
            0.040,
        ),
        (
            Vec3::new(0.01, 1.07, -0.58),
            Vec3::new(0.02, 1.17, -0.70),
            0.036,
        ),
        (
            Vec3::new(0.06, 0.96, -0.96),
            Vec3::new(0.08, 1.05, -1.08),
            0.030,
        ),
    ];
    for (base, tip, r) in dorsal_ridges {
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.03 },
            SdfPrimitive::TaperedLimb {
                start: base,
                end: tip,
                start_thickness: r,
                end_thickness: r * 0.35,
            },
        );
    }

    // 7. Carved negative CSG features: deep eye sockets, open mouth cavity, and nostril pits.
    for side in [1.0_f32, -1.0_f32] {
        field.push(
            SdfBoolOp::SmoothSubtract { blend: 0.025 },
            SdfPrimitive::Sphere {
                center: Vec3::new(0.140 * side, 1.44, 1.18),
                extent: 0.056,
            },
        );
        field.push(
            SdfBoolOp::SmoothSubtract { blend: 0.015 },
            SdfPrimitive::Sphere {
                center: Vec3::new(0.052 * side, 1.40, 1.46),
                extent: 0.024,
            },
        );
    }
    field.push(
        SdfBoolOp::SmoothSubtract { blend: 0.02 },
        SdfPrimitive::Capsule {
            start: Vec3::new(0.0, 1.30, 1.23),
            end: Vec3::new(0.0, 1.27, 1.45),
            thickness: 0.055,
        },
    );

    field
}

// ---------------------------------------------------------------------------
// Stage 4: Texture Packing & Tangent-Space Normal Blending Helpers
// ---------------------------------------------------------------------------

fn encode_rgba_png(width: u32, height: u32, rgba: Vec<u8>) -> Result<Picture, Box<dyn Error>> {
    let png = encode_png(&RgbaImage {
        width,
        height,
        rgba,
    })?;
    Ok(Picture::new(png)?)
}

/// Blends high-to-low geometric tangent normals with procedural material micro-normals
/// using Whiteout tangent-space normal blending.
fn blend_tangent_normals_rgba8(geo_normals: &[[f32; 3]], micro_rgba8: &[u8]) -> Vec<u8> {
    let count = geo_normals.len();
    let mut out = Vec::with_capacity(count * 4);
    for (idx, &gn) in geo_normals.iter().enumerate() {
        let g = Vec3::from(gn).normalize_or(Vec3::Z);
        let m = if idx * 4 + 3 < micro_rgba8.len() {
            let mx = micro_rgba8[idx * 4] as f32 / 127.5 - 1.0;
            let my = micro_rgba8[idx * 4 + 1] as f32 / 127.5 - 1.0;
            let mz = (micro_rgba8[idx * 4 + 2] as f32 / 127.5 - 1.0).max(0.01);
            Vec3::new(mx, my, mz).normalize_or(Vec3::Z)
        } else {
            Vec3::Z
        };
        // Whiteout blend preserves geometric slope while layering fine skin pores.
        let blended = Vec3::new(g.x + m.x * 0.75, g.y + m.y * 0.75, (g.z * m.z).max(0.05))
            .normalize_or(Vec3::Z);
        out.push(((blended.x * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8);
        out.push(((blended.y * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8);
        out.push(((blended.z * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8);
        out.push(255);
    }
    out
}

/// Builds a procedural geometry mask for the scalloped wing patagium membrane so the
/// translucent reddish-amber subsurface hide gets organic thinning and veining.
fn build_wing_membrane_masks(size: u32) -> GeometryMasks {
    let w = size as usize;
    let h = size as usize;
    let total = w * h;
    let mut curvature = Vec::with_capacity(total);
    let mut ambient_occlusion = Vec::with_capacity(total);
    let mut world_position = Vec::with_capacity(total);
    let mut world_normal = Vec::with_capacity(total);
    let mut thickness = Vec::with_capacity(total);

    for y in 0..h {
        let v = (y as f32 + 0.5) / h as f32;
        for x in 0..w {
            let u = (x as f32 + 0.5) / w as f32;
            // Raised wing finger ribs radiating from the wing wrist toward the scalloped trailing edge.
            let rib1 = (-((u - 0.25 * (1.0 - v * 0.35)) * 18.0).powi(2)).exp();
            let rib2 = (-((u - 0.55 - 0.12 * v) * 16.0).powi(2)).exp();
            let rib3 = (-((u - 0.82 - 0.08 * v) * 18.0).powi(2)).exp();
            let rib = rib1.max(rib2).max(rib3);
            let leading_edge = (1.0 - v * 3.0).clamp(0.0, 1.0);

            let curv = (0.46 + 0.26 * rib + 0.18 * leading_edge).clamp(0.0, 1.0);
            let ao = (0.85 - 0.35 * leading_edge + 0.15 * v - 0.12 * rib).clamp(0.25, 1.0);
            // Thin glowing patagium webbing between the thicker bone ribs & leading arm.
            let thick = (0.14 + 0.55 * leading_edge + 0.42 * rib).clamp(0.08, 1.0);

            curvature.push(curv);
            ambient_occlusion.push(ao);
            world_position.push([u * 2.0, 1.5, -v * 1.1]);
            world_normal.push([0.0, 1.0, 0.0]);
            thickness.push(thick);
        }
    }

    GeometryMasks {
        width: size,
        height: size,
        curvature,
        ambient_occlusion,
        world_position,
        world_normal,
        thickness,
        cavity: Vec::new(),
    }
}

/// Builds a `GeometryMasks` grid from the simulated PBD cloth mantle so
/// `MaterialStack::tactical_woven_cloth` drives real fold AO, crease curvature,
/// and lower-hem height mud/ash weathering.
fn build_cloth_geometry_masks(cloth: &ClothSimulator, size: u32) -> GeometryMasks {
    let (cols, rows) = cloth.dimensions();
    let cols_u = cols as usize;
    let rows_u = rows as usize;
    let pos = cloth.positions();
    let norms = cloth.compute_normals();

    // Estimate per-vertex fold curvature and cavity occlusion from neighboring cloth normals.
    let mut vert_curv = vec![0.5_f32; pos.len()];
    let mut vert_ao = vec![0.92_f32; pos.len()];
    for r in 0..rows_u {
        for c in 0..cols_u {
            let idx = r * cols_u + c;
            let p = pos[idx];
            let n = norms[idx];
            let mut avg_p = Vec3::ZERO;
            let mut count = 0.0_f32;
            for (dr, dc) in [(-1isize, 0isize), (1, 0), (0, -1), (0, 1)] {
                let nr = r as isize + dr;
                let nc = c as isize + dc;
                if nr >= 0 && nr < rows_u as isize && nc >= 0 && nc < cols_u as isize {
                    avg_p += pos[nr as usize * cols_u + nc as usize];
                    count += 1.0;
                }
            }
            if count > 0.0 {
                let lap = avg_p / count - p;
                let signed = -lap.dot(n) * 14.0;
                vert_curv[idx] = (0.5 + signed).clamp(0.1, 0.9);
                let fold_depth = (-signed).clamp(0.0, 1.0);
                vert_ao[idx] = (0.95 - 0.55 * fold_depth).clamp(0.25, 1.0);
            }
        }
    }

    let w = size as usize;
    let h = size as usize;
    let total = w * h;
    let mut curvature = Vec::with_capacity(total);
    let mut ambient_occlusion = Vec::with_capacity(total);
    let mut world_position = Vec::with_capacity(total);
    let mut world_normal = Vec::with_capacity(total);
    let mut thickness = Vec::with_capacity(total);

    for y in 0..h {
        let v = (y as f32 + 0.5) / h as f32;
        let fy = v * (rows_u - 1) as f32;
        let r0 = (fy.floor() as usize).min(rows_u - 1);
        let r1 = (r0 + 1).min(rows_u - 1);
        let ty = fy - r0 as f32;

        for x in 0..w {
            let u = (x as f32 + 0.5) / w as f32;
            let fx = u * (cols_u - 1) as f32;
            let c0 = (fx.floor() as usize).min(cols_u - 1);
            let c1 = (c0 + 1).min(cols_u - 1);
            let tx = fx - c0 as f32;

            let i00 = r0 * cols_u + c0;
            let i10 = r0 * cols_u + c1;
            let i01 = r1 * cols_u + c0;
            let i11 = r1 * cols_u + c1;
            let w00 = (1.0 - tx) * (1.0 - ty);
            let w10 = tx * (1.0 - ty);
            let w01 = (1.0 - tx) * ty;
            let w11 = tx * ty;

            let p = pos[i00] * w00 + pos[i10] * w10 + pos[i01] * w01 + pos[i11] * w11;
            let n = (norms[i00] * w00 + norms[i10] * w10 + norms[i01] * w01 + norms[i11] * w11)
                .normalize_or(Vec3::Y);
            let cv = vert_curv[i00] * w00
                + vert_curv[i10] * w10
                + vert_curv[i01] * w01
                + vert_curv[i11] * w11;
            let ao =
                vert_ao[i00] * w00 + vert_ao[i10] * w10 + vert_ao[i01] * w01 + vert_ao[i11] * w11;

            // Shift cloth hem into HeightBand range so bottom hem picks up ash/mud weathering.
            let remapped_y = (p.y - 0.55).max(0.0);
            curvature.push(cv);
            ambient_occlusion.push(ao);
            world_position.push([p.x, remapped_y, p.z]);
            world_normal.push(n.to_array());
            thickness.push(0.25);
        }
    }

    GeometryMasks {
        width: size,
        height: size,
        curvature,
        ambient_occlusion,
        world_position,
        world_normal,
        thickness,
        cavity: Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// Stage 5: PBD Cloth Mantle Simulation & Character Assembly
// ---------------------------------------------------------------------------

fn simulate_battle_mantle() -> ClothSimulator {
    // Grid extends from z = -0.60 (trailing edge behind back) to z = +0.52 (collar at shoulders).
    // Pinning row = rows - 1 along the shoulders drapes the battle mantle cleanly BACKWARD
    // across the dragon's hunched back and flanks over the torso/haunch colliders.
    let cols = 11_u32;
    let rows = 14_u32;
    let origin = Vec3::new(-0.34, 1.44, -0.60);
    let mut cloth = ClothSimulator::grid(cols, rows, [0.68, 1.12], origin, false);

    // Pin the shoulder-collar row (row = rows - 1) arched smoothly across Spine2.
    let collar_row = (rows - 1) as usize;
    for c in 0..cols as usize {
        let u = c as f32 / (cols - 1) as f32;
        let x = -0.34 + 0.68 * u;
        let arch = (1.0 - (2.0 * u - 1.0).powi(2)) * 0.10;
        let z_curve = 0.52 - (2.0 * u - 1.0).abs() * 0.10;
        cloth.pin_vertex(
            collar_row * cols as usize + c,
            Vec3::new(x, 1.32 + arch, z_curve),
        );
    }

    let colliders = vec![
        // Torso spine capsule keeping the draped banner cleanly above the dragon's back.
        ClothCollider::Capsule {
            start: Vec3::new(0.0, 0.98, -0.46),
            end: Vec3::new(0.0, 1.10, 0.44),
            thickness: 0.36,
        },
        // Shoulder bulge spheres.
        ClothCollider::Sphere {
            center: Vec3::new(0.28, 1.14, 0.42),
            extent: 0.24,
        },
        ClothCollider::Sphere {
            center: Vec3::new(-0.28, 1.14, 0.42),
            extent: 0.24,
        },
        // Haunches collider.
        ClothCollider::Sphere {
            center: Vec3::new(0.0, 0.96, -0.46),
            extent: 0.34,
        },
    ];

    let sim_cfg = ClothSimConfig {
        gravity: Vec3::new(0.0, -9.81, 0.0),
        wind: Vec3::new(-1.85, 0.40, -3.20),
        damping: 0.982,
        constraint_iterations: 8,
        bend_stiffness: 0.34,
        substeps: 3,
    };

    for _ in 0..45 {
        cloth.step(1.0 / 60.0, &sim_cfg, &colliders);
    }

    cloth
}

/// Appends the simulated PBD cloth mantle into the compiled dragon [`Character`] so it
/// shares exact world-space contact with the shoulders/torso and participates in `SkinnedLodChain`.
fn append_cloth_mantle_to_character(
    character: &mut Character,
    cloth: &ClothSimulator,
    cloth_material: Material,
) {
    let mat_slot = character.materials.len();
    character.materials.push(cloth_material);

    let spine2 = character
        .rig
        .find("Spine2")
        .or_else(|| character.rig.bones().next().map(|(id, _)| id))
        .expect("dragon rig has Spine2");
    let spine1 = character.rig.find("Spine1").unwrap_or(spine2);
    let spine0 = character.rig.find("Spine0").unwrap_or(spine1);

    let positions = cloth.positions();
    let uvs = cloth.uvs();
    let (_, rows) = cloth.dimensions();
    let (cols, _) = cloth.dimensions();

    let mut point_ids = Vec::with_capacity(positions.len());
    for (idx, &pos) in positions.iter().enumerate() {
        let row = idx / cols as usize;
        let t = row as f32 / (rows.saturating_sub(1).max(1)) as f32;
        let weights = if t < 0.35 {
            Weights::new([(spine2, 1.0 - t), (spine1, t)])
        } else if t < 0.70 {
            let s = (t - 0.35) / 0.35;
            Weights::new([(spine1, 1.0 - s), (spine0, s)])
        } else {
            Weights::of(spine0)
        };
        point_ids.push(character.mesh.add_point(pos, weights));
    }

    for &[i0, i1, i2] in cloth.indices().as_chunks::<3>().0 {
        let corners = [i0 as usize, i1 as usize, i2 as usize]
            .map(|vi| Corner::new(point_ids[vi], uvs[vi]))
            .into();
        character.mesh.add_face(corners, mat_slot);
    }
}

/// Converts a compiled [`Character`] into [`SkinnedMeshInput`] for [`SkinnedLodChain`].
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

fn assemble_dragon_character(
    low_poly: &BakeTriMesh,
    hide_maps: Maps,
    wing_maps: Maps,
    cloth: &ClothSimulator,
    cloth_maps: Maps,
) -> Result<Character, Box<dyn Error>> {
    let skeleton = SkeletonTemplate::winged_dragon(1.0);

    let base_mesh = CreatureBaseMesh {
        positions: low_poly.positions.clone(),
        normals: low_poly.normals.clone(),
        uvs: low_poly.uvs.iter().map(|&[u, v]| Vec2::new(u, v)).collect(),
        indices: low_poly.indices.clone(),
        triangle_materials: vec![0; low_poly.triangle_count()],
    };

    // Slot 0: Baked high-to-low + smart-material volcanic crimson-obsidian dragon hide (Stuff::Skin).
    // Base color/roughness/metallic are 1.0 so the embedded glTF PBR textures drive exact channels.
    let hide_mat = CreatureMaterialSpec::new("VolcanicDragonHide", Color::WHITE, 1.0, 1.0)
        .with_stuff(Stuff::Skin)
        .with_maps(hide_maps);

    // Slot 1: Pale weathered ivory-bone keratin for crown horns, fangs, claws, and dorsal spines.
    let horn_bone_color = Color::rgb(0.80, 0.72, 0.58); // design-lint: Showcase palette colour.
    let horn_mat = CreatureMaterialSpec::new("AncientIvoryBone", horn_bone_color, 0.34, 0.06)
        .with_stuff(Stuff::Plain);

    // Slot 2: Warm translucent reddish-amber subsurface wing membrane (Stuff::Skin).
    let wing_mat = CreatureMaterialSpec::new("WyvernWingMembrane", Color::WHITE, 1.0, 1.0)
        .with_stuff(Stuff::Skin)
        .with_maps(wing_maps);

    // Dramatic raised-unfurled wyvern wing posture: sweeping upward (+Y), outward (±X),
    // and pitched steeply downward toward the trailing edge so the broad scalloped wing
    // membranes and subsurface veins display heroically to the camera.
    let left_wing_rot =
        Quat::from_rotation_y(0.28) * Quat::from_rotation_x(-0.68) * Quat::from_rotation_z(0.56);
    let right_wing_rot = Quat::from_rotation_y(-0.28)
        * Quat::from_rotation_x(-0.68)
        * Quat::from_rotation_z(PI - 0.56);

    let mut builder = CreatureBuilder::new(skeleton)
        .with_base_mesh(base_mesh)
        .with_skin_bind(SkinBindConfig {
            falloff_power: 3.0,
            max_influences: 4,
        })
        .with_material(hide_mat)
        .with_material(horn_mat)
        .with_material(wing_mat)
        // Left & Right sweeping crown horns.
        .with_attachment(AnatomyAttachment {
            name: "LeftCrownHorn".into(),
            attach_bone: "LeftHornSocket".into(),
            local_offset: Vec3::new(-0.01, -0.02, -0.01),
            local_rotation: Quat::from_rotation_z(-0.36) * Quat::from_rotation_x(-0.34),
            material_slot: 1,
            kind: AnatomyKind::CurvedHorn {
                length: 0.66,
                base_thickness: 0.060,
                tip_thickness: 0.006,
                curl_angle_rad: -1.05,
                segments: 12,
                sides: 10,
            },
        })
        .with_attachment(AnatomyAttachment {
            name: "RightCrownHorn".into(),
            attach_bone: "RightHornSocket".into(),
            local_offset: Vec3::new(0.01, -0.02, -0.01),
            local_rotation: Quat::from_rotation_z(0.36) * Quat::from_rotation_x(-0.34),
            material_slot: 1,
            kind: AnatomyKind::CurvedHorn {
                length: 0.66,
                base_thickness: 0.060,
                tip_thickness: 0.006,
                curl_angle_rad: -1.05,
                segments: 12,
                sides: 10,
            },
        })
        // Secondary flared cheek / temporal horns.
        .with_attachment(AnatomyAttachment {
            name: "LeftCheekHorn".into(),
            attach_bone: "Head".into(),
            local_offset: Vec3::new(0.15, 0.00, -0.03),
            local_rotation: Quat::from_rotation_z(-0.98) * Quat::from_rotation_x(-0.48),
            material_slot: 1,
            kind: AnatomyKind::CurvedHorn {
                length: 0.34,
                base_thickness: 0.034,
                tip_thickness: 0.004,
                curl_angle_rad: -0.68,
                segments: 8,
                sides: 8,
            },
        })
        .with_attachment(AnatomyAttachment {
            name: "RightCheekHorn".into(),
            attach_bone: "Head".into(),
            local_offset: Vec3::new(-0.15, 0.00, -0.03),
            local_rotation: Quat::from_rotation_z(0.98) * Quat::from_rotation_x(-0.48),
            material_slot: 1,
            kind: AnatomyKind::CurvedHorn {
                length: 0.34,
                base_thickness: 0.034,
                tip_thickness: 0.004,
                curl_angle_rad: -0.68,
                segments: 8,
                sides: 8,
            },
        })
        // Scalloped bat-dragon wing membranes (Left & Right).
        .with_attachment(AnatomyAttachment {
            name: "LeftWingMembrane".into(),
            attach_bone: "LeftWingShoulder".into(),
            local_offset: Vec3::new(0.02, 0.02, 0.0),
            local_rotation: left_wing_rot,
            material_slot: 2,
            kind: AnatomyKind::WingMembrane {
                span: 2.02,
                chord: 1.24,
                subdivisions: 14,
            },
        })
        .with_attachment(AnatomyAttachment {
            name: "RightWingMembrane".into(),
            attach_bone: "RightWingShoulder".into(),
            local_offset: Vec3::new(-0.02, 0.02, 0.0),
            local_rotation: right_wing_rot,
            material_slot: 2,
            kind: AnatomyKind::WingMembrane {
                span: 2.02,
                chord: 1.24,
                subdivisions: 14,
            },
        })
        // Leading-edge wing arm bony spars anchoring the patagium membranes.
        .with_attachment(AnatomyAttachment {
            name: "LeftWingLeadingSpar".into(),
            attach_bone: "LeftWingShoulder".into(),
            local_offset: Vec3::new(0.02, 0.02, 0.0),
            local_rotation: left_wing_rot * Quat::from_rotation_z(-FRAC_PI_2),
            material_slot: 1,
            kind: AnatomyKind::CurvedHorn {
                length: 2.04,
                base_thickness: 0.048,
                tip_thickness: 0.011,
                curl_angle_rad: -0.10,
                segments: 12,
                sides: 8,
            },
        })
        .with_attachment(AnatomyAttachment {
            name: "RightWingLeadingSpar".into(),
            attach_bone: "RightWingShoulder".into(),
            local_offset: Vec3::new(-0.02, 0.02, 0.0),
            local_rotation: right_wing_rot * Quat::from_rotation_z(-FRAC_PI_2),
            material_slot: 1,
            kind: AnatomyKind::CurvedHorn {
                length: 2.04,
                base_thickness: 0.048,
                tip_thickness: 0.011,
                curl_angle_rad: -0.10,
                segments: 12,
                sides: 8,
            },
        })
        // Wing-wrist thumb spurs pointing cleanly upward & forward on both wings.
        .with_attachment(AnatomyAttachment {
            name: "LeftWingThumbClaw".into(),
            attach_bone: "LeftWingShoulder".into(),
            local_offset: left_wing_rot * Vec3::new(1.08, 0.02, 0.0),
            local_rotation: Quat::from_rotation_z(-0.35) * Quat::from_rotation_x(0.35),
            material_slot: 1,
            kind: AnatomyKind::Claw {
                length: 0.22,
                base_thickness: 0.028,
                hook_angle_rad: 0.85,
                segments: 6,
                sides: 8,
            },
        })
        .with_attachment(AnatomyAttachment {
            name: "RightWingThumbClaw".into(),
            attach_bone: "RightWingShoulder".into(),
            local_offset: right_wing_rot * Vec3::new(1.08, -0.02, 0.0),
            local_rotation: Quat::from_rotation_z(0.35) * Quat::from_rotation_x(0.35),
            material_slot: 1,
            kind: AnatomyKind::Claw {
                length: 0.22,
                base_thickness: 0.028,
                hook_angle_rad: 0.85,
                segments: 6,
                sides: 8,
            },
        })
        // Pose-Space Deformation (PSD) corrective morph targets on both wing shoulders.
        .with_corrective_shape(CorrectiveShapeSpec {
            name: "PSD_LeftWingShoulder_Lift".into(),
            driven_bone: "LeftWingShoulder".into(),
            trigger_axis: Vec3::Z,
            trigger_angle_rad: 0.85,
            bulge_direction: Vec3::new(0.25, 1.0, 0.15).normalize(),
            bulge_amplitude: 0.055,
            influence_extent: 0.60,
        })
        .with_corrective_shape(CorrectiveShapeSpec {
            name: "PSD_RightWingShoulder_Lift".into(),
            driven_bone: "RightWingShoulder".into(),
            trigger_axis: Vec3::Z,
            trigger_angle_rad: -0.85,
            bulge_direction: Vec3::new(-0.25, 1.0, 0.15).normalize(),
            bulge_amplitude: 0.055,
            influence_extent: 0.60,
        });

    // Upper & lower jaw fangs seated tightly along the sculpted maxilla & mandible rims.
    for (tag, side) in [("L", 1.0_f32), ("R", -1.0_f32)] {
        builder = builder.with_attachment(AnatomyAttachment {
            name: format!("UpperFangPrimary_{tag}"),
            attach_bone: "Head".into(),
            local_offset: Vec3::new(0.056 * side, -0.012, 0.32),
            local_rotation: Quat::from_rotation_z(PI),
            material_slot: 1,
            kind: AnatomyKind::FangTooth {
                length: 0.088,
                base_width: 0.026,
                curve: 0.22,
                sides: 6,
            },
        });
        builder = builder.with_attachment(AnatomyAttachment {
            name: format!("UpperFangMid_{tag}"),
            attach_bone: "Head".into(),
            local_offset: Vec3::new(0.068 * side, -0.010, 0.22),
            local_rotation: Quat::from_rotation_z(PI),
            material_slot: 1,
            kind: AnatomyKind::FangTooth {
                length: 0.068,
                base_width: 0.022,
                curve: 0.18,
                sides: 6,
            },
        });
        builder = builder.with_attachment(AnatomyAttachment {
            name: format!("LowerFang_{tag}"),
            attach_bone: "Jaw".into(),
            local_offset: Vec3::new(0.044 * side, -0.050, 0.21),
            local_rotation: Quat::from_rotation_x(0.15),
            material_slot: 1,
            kind: AnatomyKind::FangTooth {
                length: 0.068,
                base_width: 0.022,
                curve: 0.20,
                sides: 6,
            },
        });
    }

    // 3 splayed hooked talons on every paw (12 talons total).
    for paw_bone in ["FL_Paw", "FR_Paw", "RL_Paw", "RR_Paw"] {
        for (toe_idx, (splay_x, yaw)) in [(-0.058_f32, -0.26_f32), (0.0, 0.0), (0.058, 0.26)]
            .into_iter()
            .enumerate()
        {
            builder = builder.with_attachment(AnatomyAttachment {
                name: format!("{paw_bone}_Claw{toe_idx}"),
                attach_bone: paw_bone.into(),
                local_offset: Vec3::new(splay_x, 0.02, 0.085),
                local_rotation: Quat::from_rotation_y(yaw) * Quat::from_rotation_x(FRAC_PI_2),
                material_slot: 1,
                kind: AnatomyKind::Claw {
                    length: 0.165,
                    base_thickness: 0.025,
                    hook_angle_rad: 0.88,
                    segments: 6,
                    sides: 7,
                },
            });
        }
    }

    // Dorsal crest & sweeping tail spikes.
    let spine_spikes: [(&str, Vec3, f32, f32); 9] = [
        ("Neck", Vec3::new(0.0, 0.18, -0.04), 0.19, 0.068),
        ("Spine2", Vec3::new(0.0, 0.26, -0.05), 0.25, 0.082),
        ("Spine1", Vec3::new(0.0, 0.23, -0.04), 0.23, 0.076),
        ("Spine0", Vec3::new(0.0, 0.20, -0.04), 0.20, 0.068),
        ("Pelvis", Vec3::new(0.0, 0.20, -0.05), 0.18, 0.064),
        ("Tail0", Vec3::new(0.03, 0.15, -0.06), 0.17, 0.058),
        ("Tail1", Vec3::new(0.08, 0.12, -0.06), 0.16, 0.054),
        ("Tail2", Vec3::new(0.19, 0.09, -0.08), 0.15, 0.050),
        ("Tail3", Vec3::new(0.36, 0.10, -0.10), 0.22, 0.068),
    ];
    for (idx, (bone, offset, len, width)) in spine_spikes.into_iter().enumerate() {
        builder = builder.with_attachment(AnatomyAttachment {
            name: format!("DorsalSpike_{idx}"),
            attach_bone: bone.into(),
            local_offset: offset,
            local_rotation: Quat::from_rotation_x(-0.46),
            material_slot: 1,
            kind: AnatomyKind::TailSpike {
                length: len,
                base_width: width,
                sides: 5,
            },
        });
    }

    let mut character = builder.build()?;

    // Slot 3: Append the PBD simulated royal battle cloth mantle with tactical_woven_cloth PBR maps.
    let mut cloth_mat = Material::new("VolcanicBattleMantle", Color::WHITE);
    cloth_mat.roughness = 1.0;
    cloth_mat.metallic = 1.0;
    cloth_mat.two_sided = true;
    cloth_mat.stuff = Stuff::Cloth;
    cloth_mat.maps = cloth_maps;
    append_cloth_mantle_to_character(&mut character, cloth, cloth_mat);

    Ok(character)
}

// ---------------------------------------------------------------------------
// Headless Vulkan Obsidian Volcanic Pedestal Studio
// ---------------------------------------------------------------------------

fn build_studio_scene(dragon_model: Arc<Model>) -> Result<Scene3d, Box<dyn Error>> {
    let mut project = Project::default();
    project
        .add_model(
            dragon_model,
            "VolcanicWyvern",
            Vec3::new(0.0, PEDESTAL_TOP_Y, 0.0),
        )
        .map_err(|e| format!("failed to add dragon model to project: {e:?}"))?;

    let mut scene = project.document().scene(0.0, OrbitCamera::default());

    // Moody obsidian volcanic dusk sky + subtle horizon haze.
    let mut sky = Sky::new(SkyKind::Night);
    sky.top = Color::rgb(0.025, 0.032, 0.065); // design-lint: Showcase palette colour.
    sky.horizon = Color::rgb(0.18, 0.11, 0.13); // design-lint: Showcase palette colour.
    sky.ground = Color::rgb(0.035, 0.035, 0.050); // design-lint: Showcase palette colour.
    sky.fog = 0.16;
    scene.sky = Some(sky);

    // Warm golden-amber directional key light for strong volumetric sculpting & crisp shadows.
    scene.light = Light {
        toward: Vec3::new(0.62, 0.70, 0.58).normalize(),
        color: Color::rgb(1.0, 0.87, 0.74), // design-lint: Showcase palette colour.
        intensity: 1.38,
        ambient: 0.34,
        softness: 0.04,
    };

    // 3-point + volcanic ember under-fill local lighting rig.
    let key_spot = LocalLight::point(
        Vec3::new(2.9, 3.1, 3.0),
        Color::rgb(1.0, 0.80, 0.58), // design-lint: Showcase palette colour.
        14.5,
        15.0,
    );
    let rim_origin = Vec3::new(-3.2, 2.75, -2.5);
    let rim_target = Vec3::new(0.0, 1.40, 0.10);
    let cool_rim = LocalLight::spot(
        rim_origin,
        rim_target - rim_origin,
        Color::rgb(0.24, 0.72, 1.0), // design-lint: Showcase palette colour.
        24.0,
        15.0,
        0.44,
        0.90,
    );
    let ember_underfill = LocalLight::point(
        Vec3::new(0.75, 0.58, 1.75),
        Color::rgb(1.0, 0.34, 0.08), // design-lint: Showcase palette colour.
        5.5,
        8.0,
    )
    .without_shadows();
    let overhead_fill = LocalLight::area(
        Vec3::new(-0.4, 4.6, 0.9),
        Vec3::X,
        Vec3::Z,
        4.2,
        4.2,
        Color::rgb(0.78, 0.84, 0.98), // design-lint: Showcase palette colour.
        3.4,
        14.0,
    );
    scene.lights = vec![key_spot, cool_rim, ember_underfill, overhead_fill];

    scene.floor = Floor::None;
    scene.ao_strength = 0.65;
    scene.ssr_strength = 0.35;
    scene.exposure = 0.24;
    scene.post = PostProcess::cinematic();

    // Compact matte obsidian studio apron framing the volcanic pedestal cleanly
    // without flooding diagnostic normal views.
    scene.cubes.push(Cube {
        shape: Shape::Cylinder,
        position: Vec3::new(0.0, -0.02, 0.0),
        scale: Vec3::new(8.2, 0.04, 8.2),
        color: Color::rgb(0.042, 0.044, 0.056), // design-lint: Showcase palette colour.
        look: Look {
            metallic: 0.12,
            roughness: Some(0.42),
            shine: 0.48,
            ..Look::default()
        },
        ..Cube::default()
    });

    // Tiered dark volcanic basalt circular pedestal (strictly non-overlapping Y spans).
    // Base tier: y in [0.00, 0.12]
    scene.cubes.push(Cube {
        shape: Shape::Cylinder,
        position: Vec3::new(0.0, 0.06, 0.0),
        scale: Vec3::new(5.2, 0.12, 5.2),
        color: Color::rgb(0.072, 0.072, 0.086), // design-lint: Showcase palette colour.
        look: Look {
            metallic: 0.16,
            roughness: Some(0.56),
            shine: 0.44,
            ..Look::default()
        },
        ..Cube::default()
    });
    // Mid obsidian plinth: y in [0.12, 0.24]
    scene.cubes.push(Cube {
        shape: Shape::Cylinder,
        position: Vec3::new(0.0, 0.18, 0.0),
        scale: Vec3::new(3.55, 0.12, 3.55),
        color: Color::rgb(0.095, 0.094, 0.115), // design-lint: Showcase palette colour.
        look: Look {
            metallic: 0.28,
            roughness: Some(0.28),
            clearcoat: 0.35,
            shine: 0.70,
            ..Look::default()
        },
        ..Cube::default()
    });
    // Recessed glowing molten magma collar ring: y in [0.24, 0.264], strictly below basalt cap!
    scene.cubes.push(Cube {
        shape: Shape::Cylinder,
        position: Vec3::new(0.0, 0.252, 0.0),
        scale: Vec3::new(2.96, 0.024, 2.96),
        color: Color::rgb(1.0, 0.36, 0.08), // design-lint: Showcase palette colour.
        look: Look {
            glow: 0.90,
            roughness: Some(0.35),
            ..Look::default()
        },
        ..Cube::default()
    });
    // Upper matte basalt turntable surface: y in [0.264, 0.280] (PEDESTAL_TOP_Y = 0.28).
    scene.cubes.push(Cube {
        shape: Shape::Cylinder,
        position: Vec3::new(0.0, 0.272, 0.0),
        scale: Vec3::new(2.74, 0.016, 2.74),
        color: Color::rgb(0.10, 0.096, 0.112), // design-lint: Showcase palette colour.
        look: Look {
            metallic: 0.16,
            roughness: Some(0.44),
            shine: 0.54,
            ..Look::default()
        },
        ..Cube::default()
    });

    Ok(scene)
}

struct ShotConfig {
    camera: OrbitCamera,
    view_mode: ViewMode,
    post: PostProcess,
    exposure: f32,
    width: u32,
    height: u32,
}

fn render_scene_shot(
    exporter: &mut Exporter,
    app: &mut App,
    shared: &SharedScene,
    shot: &ShotConfig,
    out_path: &Path,
) -> Result<usize, Box<dyn Error>> {
    {
        let mut s = shared.lock().unwrap();
        s.camera = shot.camera;
        s.camera_cut = true;
        s.view_mode = shot.view_mode;
        s.post = shot.post;
        s.exposure = shot.exposure;
    }

    app.update();
    let painted = rndr_paint::frame(app);
    let image = exporter.render_frame(Some(app.world()), &painted, shot.width, shot.height, 1.0)?;
    let png = encode_png(&image)?;
    std::fs::write(out_path, &png)?;
    Ok(png.len())
}

// ---------------------------------------------------------------------------
// 04_creature_baked_maps_sheet.png: Crisp 1024x560 8-Map Contact Sheet
// ---------------------------------------------------------------------------

/// Compact 5x7 uppercase bitmap glyph rows for clean contact sheet labels.
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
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
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x0E, 0x10, 0x1E, 0x11, 0x11, 0x11, 0x0E],
        _ => [0x00; 7],
    }
}

struct SheetTile<'a> {
    label: &'a str,
    rgba: &'a [u8],
    src_w: u32,
    src_h: u32,
    accent: [u8; 3],
}

struct ContactSheetCanvas {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl ContactSheetCanvas {
    fn new(width: u32, height: u32, bg: [u8; 3]) -> Self {
        let mut rgba = vec![0u8; (width * height * 4) as usize];
        for px in rgba.as_chunks_mut::<4>().0 {
            *px = [bg[0], bg[1], bg[2], 255];
        }
        Self {
            width,
            height,
            rgba,
        }
    }

    fn draw_label(&mut self, x0: u32, y0: u32, text: &str, rgb: [u8; 3]) {
        for (ci, ch) in text.chars().enumerate() {
            let rows = glyph_5x7(ch);
            let gx = x0 + (ci as u32) * 7;
            for (ry, &bits) in rows.iter().enumerate() {
                let py = y0 + ry as u32;
                if py >= self.height {
                    continue;
                }
                for rx in 0..5u32 {
                    if (bits & (1 << (4 - rx))) != 0 {
                        let px = gx + rx;
                        if px < self.width {
                            let idx = ((py * self.width + px) * 4) as usize;
                            self.rgba[idx] = rgb[0];
                            self.rgba[idx + 1] = rgb[1];
                            self.rgba[idx + 2] = rgb[2];
                            self.rgba[idx + 3] = 255;
                        }
                    }
                }
            }
        }
    }

    fn blit_tile(
        &mut self,
        dst_x: u32,
        dst_y: u32,
        tile_size: u32,
        tile: &SheetTile<'_>,
        border_rgb: [u8; 3],
    ) {
        let bx0 = dst_x.saturating_sub(2);
        let by0 = dst_y.saturating_sub(2);
        let bx1 = dst_x + tile_size + 2;
        let by1 = dst_y + tile_size + 2;
        for y in by0..by1 {
            for x in bx0..bx1 {
                if x < dst_x || x >= dst_x + tile_size || y < dst_y || y >= dst_y + tile_size {
                    let idx = ((y * self.width + x) * 4) as usize;
                    self.rgba[idx] = border_rgb[0];
                    self.rgba[idx + 1] = border_rgb[1];
                    self.rgba[idx + 2] = border_rgb[2];
                    self.rgba[idx + 3] = 255;
                }
            }
        }

        for ty in 0..tile_size {
            let fy = ((ty as f32 + 0.5) / tile_size as f32) * tile.src_h as f32 - 0.5;
            let y0 = fy.floor().clamp(0.0, (tile.src_h - 1) as f32) as u32;
            let y1 = (y0 + 1).min(tile.src_h - 1);
            let wy = (fy - y0 as f32).clamp(0.0, 1.0);

            for tx in 0..tile_size {
                let fx = ((tx as f32 + 0.5) / tile_size as f32) * tile.src_w as f32 - 0.5;
                let x0 = fx.floor().clamp(0.0, (tile.src_w - 1) as f32) as u32;
                let x1 = (x0 + 1).min(tile.src_w - 1);
                let wx = (fx - x0 as f32).clamp(0.0, 1.0);

                let i00 = ((y0 * tile.src_w + x0) * 4) as usize;
                let i10 = ((y0 * tile.src_w + x1) * 4) as usize;
                let i01 = ((y1 * tile.src_w + x0) * 4) as usize;
                let i11 = ((y1 * tile.src_w + x1) * 4) as usize;

                let dst = (((dst_y + ty) * self.width + (dst_x + tx)) * 4) as usize;
                for c in 0..3 {
                    let v00 = tile.rgba[i00 + c] as f32;
                    let v10 = tile.rgba[i10 + c] as f32;
                    let v01 = tile.rgba[i01 + c] as f32;
                    let v11 = tile.rgba[i11 + c] as f32;
                    let top = v00 + (v10 - v00) * wx;
                    let bot = v01 + (v11 - v01) * wx;
                    self.rgba[dst + c] = (top + (bot - top) * wy).round().clamp(0.0, 255.0) as u8;
                }
                self.rgba[dst + 3] = 255;
            }
        }
    }
}

fn write_baked_maps_contact_sheet(
    baked: &BakedMeshMaps,
    hide_pbr: &BakedPbrMaps,
    combined_normals: &[u8],
    cloth_pbr: &BakedPbrMaps,
    out_path: &Path,
) -> Result<usize, Box<dyn Error>> {
    // 1024x560 studio contact sheet: 2 rows x 4 columns of 236x236 tiles with crisp borders & labels.
    let sheet_w = 1024_u32;
    let sheet_h = 560_u32;
    let tile_size = 236_u32;
    let margin_x = 16_u32;
    let gap_x = 16_u32;

    let mut sheet = ContactSheetCanvas::new(sheet_w, sheet_h, [17, 19, 24]);

    let curvature_rgba = BakedMeshMaps::grayscale_rgba8(&baked.curvature);
    let ao_rgba = BakedMeshMaps::grayscale_rgba8(&baked.ambient_occlusion);
    let thickness_rgba = BakedMeshMaps::grayscale_rgba8(&baked.thickness);
    let height_rgba = BakedMeshMaps::grayscale_rgba8(&baked.height_field);

    let tiles = [
        // Row 1: The 4 primary verification maps
        SheetTile {
            label: "ALBEDO (HIDE 256X256)",
            rgba: &hide_pbr.albedo_rgba8,
            src_w: hide_pbr.width,
            src_h: hide_pbr.height,
            accent: [225, 118, 86],
        },
        SheetTile {
            label: "CURVATURE (HIGH-TO-LOW)",
            rgba: &curvature_rgba,
            src_w: baked.width,
            src_h: baked.height,
            accent: [218, 198, 152],
        },
        SheetTile {
            label: "AMBIENT OCCLUSION",
            rgba: &ao_rgba,
            src_w: baked.width,
            src_h: baked.height,
            accent: [178, 196, 214],
        },
        SheetTile {
            label: "TANGENT NORMAL (BLENDED)",
            rgba: combined_normals,
            src_w: baked.width,
            src_h: baked.height,
            accent: [138, 156, 248],
        },
        // Row 2: Secondary PBR channels & cloth banner texture
        SheetTile {
            label: "METALLIC / ROUGHNESS",
            rgba: &hide_pbr.metallic_roughness_rgba8,
            src_w: hide_pbr.width,
            src_h: hide_pbr.height,
            accent: [122, 212, 168],
        },
        SheetTile {
            label: "THICKNESS (SUBSURFACE)",
            rgba: &thickness_rgba,
            src_w: baked.width,
            src_h: baked.height,
            accent: [236, 146, 94],
        },
        SheetTile {
            label: "HEIGHT DISPLACEMENT",
            rgba: &height_rgba,
            src_w: baked.width,
            src_h: baked.height,
            accent: [184, 186, 196],
        },
        SheetTile {
            label: "CLOTH BANNER (WEAVE PBR)",
            rgba: &cloth_pbr.albedo_rgba8,
            src_w: cloth_pbr.width,
            src_h: cloth_pbr.height,
            accent: [220, 164, 96],
        },
    ];

    let row_y = [32_u32, 304_u32];
    for (idx, tile) in tiles.iter().enumerate() {
        let col = (idx % 4) as u32;
        let row = idx / 4;
        let x = margin_x + col * (tile_size + gap_x);
        let y = row_y[row];

        sheet.draw_label(x, y - 14, tile.label, tile.accent);
        sheet.blit_tile(x, y, tile_size, tile, [52, 58, 70]);
    }

    let png = encode_png(&RgbaImage {
        width: sheet.width,
        height: sheet.height,
        rgba: sheet.rgba,
    })?;
    std::fs::write(out_path, &png)?;
    Ok(png.len())
}

// ---------------------------------------------------------------------------
// Main Pipeline Execution & Headless Vulkan Export
// ---------------------------------------------------------------------------

fn main() -> Result<(), Box<dyn Error>> {
    let opts = parse_args()?;
    std::fs::create_dir_all(&opts.out_dir)?;
    let t_total = Instant::now();

    println!("=== THE CREATURE: End-to-End 3D Vulkan Production Pipeline ===");

    // Stage 1: Organic SDF Sculpt -> Sparse Voxel Narrow Band -> Surface Nets Extraction.
    let t_stage = Instant::now();
    let sdf_field = build_dragon_sdf();
    let mut sdf_grid = SparseSdfGrid::sample_from_field(&sdf_field, 0.072, 2.5);
    sdf_grid.smooth_narrow_band(2, 0.5);
    let extracted = extract_surface_mesh(&sdf_grid, Some(&sdf_field));
    let high_poly = BakeTriMesh::from_extracted(&extracted);
    println!(
        "[Stage 1] SDF Sculpt: {} active chunks, {} high-poly verts, {} tris ({:.0}ms)",
        sdf_grid.active_chunk_count(),
        high_poly.vertex_count(),
        high_poly.triangle_count(),
        t_stage.elapsed().as_secs_f64() * 1000.0
    );

    // Stage 2: Guided Auto-Retopo (protecting head/snout & shoulders) + Seam-Aware UV Pack.
    let t_stage = Instant::now();
    let retopo = auto_retopologize(
        &high_poly,
        &RetopoConfig {
            target_triangle_count: 1500,
            guide_curves: vec![
                GuideCurve {
                    name: "snout_jaw_profile".into(),
                    points: vec![
                        Vec3::new(0.0, 1.48, 1.04),
                        Vec3::new(0.0, 1.42, 1.32),
                        Vec3::new(0.0, 1.37, 1.47),
                        Vec3::new(0.0, 1.20, 1.41),
                    ],
                    influence_extent: 0.24,
                    weight: 1.8,
                },
                GuideCurve {
                    name: "dorsal_spine_crest".into(),
                    points: vec![
                        Vec3::new(0.0, 1.46, 0.80),
                        Vec3::new(0.0, 1.32, 0.42),
                        Vec3::new(0.0, 1.20, -0.10),
                        Vec3::new(0.0, 1.05, -0.60),
                    ],
                    influence_extent: 0.18,
                    weight: 1.0,
                },
            ],
            density_masks: vec![
                DensityMask {
                    center: Vec3::new(0.0, 1.38, 1.18),
                    extent: 0.50,
                    density_multiplier: 3.2,
                },
                DensityMask {
                    center: Vec3::new(0.0, 1.10, 0.42),
                    extent: 0.44,
                    density_multiplier: 1.5,
                },
            ],
            relax_iterations: 2,
            preserve_material_boundaries: true,
        },
    )?;
    let unwrapped = unwrap_and_pack_uvs(
        &retopo.mesh,
        &[],
        &UvUnwrapConfig {
            angle_threshold_deg: 62.0,
            gutter_px: 3,
            atlas_size: BAKE_SIZE,
            split_by_material: true,
        },
    )?;
    println!(
        "[Stage 2] Retopo & UV: {} low-poly tris (mean dev {:.4}m, max {:.4}m), {} UV charts, {:.1}% pack efficiency ({:.0}ms)",
        unwrapped.mesh.triangle_count(),
        retopo.mean_surface_deviation,
        retopo.max_surface_deviation,
        unwrapped.charts.len(),
        unwrapped.packing_efficiency * 100.0,
        t_stage.elapsed().as_secs_f64() * 1000.0
    );

    // Stage 3: High-to-Low Ray Bake (256x256).
    let t_stage = Instant::now();
    let baked = bake_high_to_low(
        &high_poly,
        &unwrapped.mesh,
        &BakeConfig {
            width: BAKE_SIZE,
            height: BAKE_SIZE,
            cage_offset: 0.06,
            max_ray_distance: 0.30,
            ao_samples: 12,
            ao_max_distance: 1.15,
            thickness_samples: 6,
            thickness_max_distance: 0.36,
            dilation_px: 4,
        },
    )?;
    let covered = baked.coverage_mask.iter().filter(|&&c| c).count();
    let coverage_pct = (covered as f64 / (BAKE_SIZE * BAKE_SIZE) as f64) * 100.0;
    println!(
        "[Stage 3] High-to-Low Bake: {}x{} (AO 12spp, Thickness 6spp, dilation 4px), {:.1}% raw UV coverage ({:.0}ms)",
        baked.width,
        baked.height,
        coverage_pct,
        t_stage.elapsed().as_secs_f64() * 1000.0
    );

    // Stage 4: Geometry-Aware PBR Material Stacks -> Embedded glTF PNG Textures.
    let t_stage = Instant::now();
    let hide_stack = MaterialStack::organic_creature_hide(
        LinearRgb::new(0.24, 0.075, 0.075), // Deep crimson-obsidian volcanic hide
        LinearRgb::new(0.035, 0.030, 0.036), // Charred crevice grime in AO cavities
        LinearRgb::new(0.56, 0.14, 0.065),  // Subtle warm ember subsurface tint on thin ridges
        LinearRgb::new(0.74, 0.62, 0.48),   // Worn pale-bone ridge wear on high curvature
    );
    let hide_pbr = hide_stack.bake(BAKE_SIZE, BAKE_SIZE, &baked.to_geometry_masks())?;
    let hide_micro_normals = hide_pbr.bake_normal_map();
    let hide_combined_normals =
        blend_tangent_normals_rgba8(&baked.tangent_normal, &hide_micro_normals);
    let hide_ao_rgba = BakedMeshMaps::grayscale_rgba8(&baked.ambient_occlusion);

    let hide_maps = Maps {
        color: Some(encode_rgba_png(
            BAKE_SIZE,
            BAKE_SIZE,
            hide_pbr.albedo_rgba8.clone(),
        )?),
        bumps: Some(encode_rgba_png(
            BAKE_SIZE,
            BAKE_SIZE,
            hide_combined_normals.clone(),
        )?),
        surface: Some(encode_rgba_png(
            BAKE_SIZE,
            BAKE_SIZE,
            hide_pbr.metallic_roughness_rgba8.clone(),
        )?),
        shade: Some(encode_rgba_png(BAKE_SIZE, BAKE_SIZE, hide_ao_rgba)?),
        glow: None,
    };

    // Dedicated veined reddish-amber subsurface wing membrane material.
    let wing_masks = build_wing_membrane_masks(WING_TEX_SIZE);
    let wing_stack = MaterialStack::organic_creature_hide(
        LinearRgb::new(0.36, 0.09, 0.06),
        LinearRgb::new(0.08, 0.03, 0.03),
        LinearRgb::new(0.84, 0.28, 0.09),
        LinearRgb::new(0.56, 0.34, 0.22),
    );
    let wing_pbr = wing_stack.bake(WING_TEX_SIZE, WING_TEX_SIZE, &wing_masks)?;
    let wing_maps = Maps {
        color: Some(encode_rgba_png(
            WING_TEX_SIZE,
            WING_TEX_SIZE,
            wing_pbr.albedo_rgba8.clone(),
        )?),
        bumps: Some(encode_rgba_png(
            WING_TEX_SIZE,
            WING_TEX_SIZE,
            wing_pbr.bake_normal_map(),
        )?),
        surface: Some(encode_rgba_png(
            WING_TEX_SIZE,
            WING_TEX_SIZE,
            wing_pbr.metallic_roughness_rgba8.clone(),
        )?),
        shade: Some(encode_rgba_png(
            WING_TEX_SIZE,
            WING_TEX_SIZE,
            BakedMeshMaps::grayscale_rgba8(&wing_masks.ambient_occlusion),
        )?),
        glow: None,
    };

    // Stage 5a: Deterministic 45-frame PBD Cloth Battle Mantle simulation + tactical_woven_cloth PBR.
    let cloth = simulate_battle_mantle();
    let cloth_tex_size = WING_TEX_SIZE;
    let cloth_masks = build_cloth_geometry_masks(&cloth, cloth_tex_size);
    let cloth_stack = MaterialStack::tactical_woven_cloth(
        LinearRgb::new(0.42, 0.09, 0.10), // Imperial crimson battle banner weave
        LinearRgb::new(0.80, 0.62, 0.30), // Burnished gold warp/weft thread sheen
        LinearRgb::new(0.11, 0.08, 0.075), // Volcanic ash/soot weathering along lower hem
    );
    let cloth_pbr = cloth_stack.bake(cloth_tex_size, cloth_tex_size, &cloth_masks)?;
    let cloth_maps = Maps {
        color: Some(encode_rgba_png(
            cloth_tex_size,
            cloth_tex_size,
            cloth_pbr.albedo_rgba8.clone(),
        )?),
        bumps: Some(encode_rgba_png(
            cloth_tex_size,
            cloth_tex_size,
            cloth_pbr.bake_normal_map(),
        )?),
        surface: Some(encode_rgba_png(
            cloth_tex_size,
            cloth_tex_size,
            cloth_pbr.metallic_roughness_rgba8.clone(),
        )?),
        shade: Some(encode_rgba_png(
            cloth_tex_size,
            cloth_tex_size,
            BakedMeshMaps::grayscale_rgba8(&cloth_masks.ambient_occlusion),
        )?),
        glow: None,
    };
    println!(
        "[Stage 4] PBR Material Stacks: hide {}x{}, wing {}x{}, cloth {}x{} ({:.0}ms)",
        BAKE_SIZE,
        BAKE_SIZE,
        WING_TEX_SIZE,
        WING_TEX_SIZE,
        cloth_tex_size,
        cloth_tex_size,
        t_stage.elapsed().as_secs_f64() * 1000.0
    );

    // Stage 5b & 6: 38-Bone Winged Dragon Rig + Modular Anatomy + PSD + Draped Cloth + SkinnedLodChain.
    let t_stage = Instant::now();
    let character =
        assemble_dragon_character(&unwrapped.mesh, hide_maps, wing_maps, &cloth, cloth_maps)?;

    // Compute exact character bounding floor matching `Model::read`'s grounding transform
    // so camera targets align to millimeter precision in scene space.
    let mut min_p = Vec3::splat(f32::INFINITY);
    let mut max_p = Vec3::splat(f32::NEG_INFINITY);
    for (_, pt) in character.mesh.points() {
        min_p = min_p.min(pt.at);
        max_p = max_p.max(pt.at);
    }
    let model_floor = Vec3::new(
        (min_p.x + max_p.x) * 0.5,
        min_p.y,
        (min_p.z + max_p.z) * 0.5,
    );
    let to_scene = |char_pos: Vec3| char_pos - model_floor + Vec3::new(0.0, PEDESTAL_TOP_Y, 0.0);

    let skin_input = character_to_skinned_mesh_input(&character);
    let lod_chain = SkinnedLodChain::generate(
        &skin_input,
        &[1.0, 0.5, 0.25],
        &[8.0, 22.0, 50.0],
        &SkinnedSimplifyOptions {
            base: SimplifyOptions::default(),
            preserve_material_boundaries: true,
            preserve_uv_seams: true,
            ..SkinnedSimplifyOptions::default()
        },
    );

    let glb_bytes = character.to_glb()?;
    let glb_kb = glb_bytes.len() as f64 / 1024.0;
    let dragon_model = Arc::new(
        Model::read(glb_bytes).map_err(|e| format!("dragon .glb failed Model::read: {e}"))?,
    );

    let lod_tris: Vec<usize> = lod_chain
        .levels()
        .iter()
        .map(|lvl| lvl.mesh.triangle_count())
        .collect();
    println!(
        "[Stage 5-6] Rig & Package: {} bones, {} morphs ({:?}), cloth {} tris, LOD tris {:?}, GLB {:.1} KB ({:.0}ms)",
        dragon_model.bone_names().len(),
        dragon_model.morph_names().len(),
        dragon_model.morph_names(),
        cloth.indices().len() / 3,
        lod_tris,
        glb_kb,
        t_stage.elapsed().as_secs_f64() * 1000.0
    );

    // Stage 7: Headless Vulkan Studio Rendering (3 Vulkan shots + 1 baked maps contact sheet).
    let t_render = Instant::now();
    let built_scene = build_studio_scene(Arc::clone(&dragon_model))?;
    let shared = SharedScene::default();
    *shared.lock().unwrap() = built_scene;

    let mut app = App::new();
    let clock = Arc::new(ManualClock::new());
    app.set_clock(Arc::clone(&clock) as Arc<dyn rndr_core::clock::Clock>);
    {
        let world = app.world_mut();
        world.insert_resource::<Arc<dyn TextEngine>>(Arc::new(ParleyText::bundled()));
        world.insert_resource(WindowArea::new(opts.width as f32, opts.height as f32));
        let mut effects = GpuEffects::new();
        effects.insert(VIEWPORT_SLOT, Viewport::new(Arc::clone(&shared)));
        world.insert_resource(effects);

        let fill = || Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        };
        let bg = Color::rgb(0.03, 0.03, 0.05); // design-lint: Showcase palette colour.
        let root = world.spawn((fill(), bg));
        let view = world.spawn((
            fill(),
            Absolute::fill(0.0),
            EffectSlot::new(VIEWPORT_SLOT).animated(),
        ));
        set_parent(world, view, root);
    }

    clock.advance(Duration::from_millis(16));
    app.world_mut().insert_resource(Input::default());
    app.update();

    let mut exporter = Exporter::new()?;

    // Compute exact world-space hero & close-up aims using the verified grounding shift.
    let torso_target = to_scene(Vec3::new(0.0, 1.25, 0.08));
    let head_horn_target = to_scene(Vec3::new(0.06, 1.44, 0.94));

    // Shot 1: Hero 3/4 Beauty Shot (full raised-wing dragon + draped battle mantle on basalt pedestal).
    let mut cam_hero = OrbitCamera::looking(
        torso_target + Vec3::new(3.65, 1.12, 4.05),
        torso_target + Vec3::new(0.0, 0.14, 0.0),
    );
    cam_hero.fov_y = 0.62;
    let p1 = opts.out_dir.join("01_creature_hero_3q.png");
    let s1 = render_scene_shot(
        &mut exporter,
        &mut app,
        &shared,
        &ShotConfig {
            camera: cam_hero,
            view_mode: ViewMode::Lit,
            post: PostProcess::cinematic(),
            exposure: 0.30,
            width: opts.width,
            height: opts.height,
        },
        &p1,
    )?;

    // Shot 2: Tight Close-Up on Horned Head, Roaring Jaw Fangs & Left Wing Shoulder.
    let mut cam_closeup = OrbitCamera::looking(
        head_horn_target + Vec3::new(1.16, 0.32, 1.22),
        head_horn_target + Vec3::new(0.04, 0.04, 0.04),
    );
    cam_closeup.fov_y = 0.50;
    let p2 = opts.out_dir.join("02_creature_closeup_horns_wings.png");
    let s2 = render_scene_shot(
        &mut exporter,
        &mut app,
        &shared,
        &ShotConfig {
            camera: cam_closeup,
            view_mode: ViewMode::Lit,
            post: PostProcess::cinematic(),
            exposure: 0.34,
            width: opts.width,
            height: opts.height,
        },
        &p2,
    )?;

    // Shot 3: Opposite 3/4 Normals Diagnostics proving clean retopo & smooth baked normals.
    let mut cam_diag = OrbitCamera::looking(
        torso_target + Vec3::new(-3.75, 1.25, 3.45),
        torso_target + Vec3::new(0.0, 0.12, 0.0),
    );
    cam_diag.fov_y = 0.62;
    let p3 = opts.out_dir.join("03_creature_diagnostics_normals.png");
    let s3 = render_scene_shot(
        &mut exporter,
        &mut app,
        &shared,
        &ShotConfig {
            camera: cam_diag,
            view_mode: ViewMode::Normals,
            post: PostProcess::neutral(),
            exposure: 0.0,
            width: opts.width,
            height: opts.height,
        },
        &p3,
    )?;

    // Shot 4: Crisp 1024x560 Baked PBR & Geometry Masks Contact Sheet.
    let p4 = opts.out_dir.join("04_creature_baked_maps_sheet.png");
    let s4 =
        write_baked_maps_contact_sheet(&baked, &hide_pbr, &hide_combined_normals, &cloth_pbr, &p4)?;

    println!(
        "[Vulkan Render] Exported 4 PNGs to {} ({:.0}ms, total {:.2}s):",
        opts.out_dir.display(),
        t_render.elapsed().as_secs_f64() * 1000.0,
        t_total.elapsed().as_secs_f64()
    );
    println!("  1. {} ({:.1} KB)", p1.display(), s1 as f64 / 1024.0);
    println!("  2. {} ({:.1} KB)", p2.display(), s2 as f64 / 1024.0);
    println!("  3. {} ({:.1} KB)", p3.display(), s3 as f64 / 1024.0);
    println!("  4. {} ({:.1} KB)", p4.display(), s4 as f64 / 1024.0);

    Ok(())
}
