//! "THE OSSIFIED BRUTE" — High-Density Sculpt, Asymmetric Rig & Cloth Boss Showcase.
//!
//! Executes the complete `rndr_pipeline` dark-fantasy character production workflow
//! for a towering asymmetric ossified boss brute and renders 4 studio PNGs through
//! the headless Vulkan `Exporter` + `rndr_motion::Scene3d` + `Viewport` stack:
//!
//! 1. **Stage 1 — High-Density Asymmetric SDF Sculpt + Multires Muscle/Rib/Scar Detail**:
//!    Builds a ~2.4m brooding asymmetric biped via `SdfField` (hyper-muscular pale-flesh
//!    left torso/deltoid/bicep/forearm/clenched fist, recessed charred right shoulder
//!    socket, exposed sternum & curved ribcage channels, gaunt horned skull-like head with
//!    carved eye sockets, muscular legs & 5 sculpted toes per foot), extracts via sparse
//!    Surface Nets (`voxel_size: 0.040`), and applies a procedural multires displacement
//!    pass carving muscle striations, deep battle scars, and necrotic blistering.
//! 2. **Stage 2–3 — Guided Auto-Retopo, UV Pack & `512x512` High-to-Low Ray Bake**:
//!    `auto_retopologize` (`target_triangle_count: 2400`, protecting head/face `3.5x` and
//!    exposed ribcage `2.2x` plus sternum/jaw/deltoid `GuideCurve`s), `unwrap_and_pack_uvs`
//!    (`atlas_size: 512`, `gutter_px: 4`), and `bake_high_to_low` (`512x512`, `ao_samples: 14`,
//!    `thickness_samples: 6`, `dilation_px: 4`).
//! 3. **Stage 4 — Geometry-Aware PBR Material Stack + Asymmetric Charred-Shoulder Mask**:
//!    Evaluates `MaterialStack::ossified_brute_flesh` against `baked.to_geometry_masks()`
//!    with a world-position-driven `CustomMaskBitmap` charred obsidian corruption layer on
//!    the right shoulder (`x < -0.18 && y > 1.35`), plus `256x256` `tactical_woven_cloth`
//!    maps for the layered crimson and charcoal tattered loincloth.
//! 4. **Stage 5–6 — Custom Asymmetric Boss Rig, Modular Anatomy, Skull Belt, Chains,
//!    Warhammer & PBD Cloth**:
//!    Custom `SkeletonTemplate` with 3-bone muscular `LeftArm` and `add_limb` elongated
//!    5-segment `RightSkeletalArm` + 4 multi-joint `SkeletalClaw` fingers; towering curved
//!    right shoulder horn, twin curved brow horns, glowing crimson right eye, exposed 3D
//!    sternum & ribcage bone arches, elongated skeletal bone arm (humerus + twin radius/ulna
//!    struts + hooked skeletal claws), SDF-sculpted hollow-eyed skull belt buckle, wrapped
//!    iron forearm & belt chains, massive diagonal skull-encrusted warhammer, two-panel
//!    50-frame PBD `ClothSimulator` loincloth, PSD morph targets, `SkinnedLodChain`, and
//!    `.glb` verification.
//! 5. **Headless Vulkan Dark-Charcoal Gallery Studio**:
//!    Renders 4 verified PNGs into `--out <DIR>`.
//!
//! Usage:
//! `cargo run --release -p rndr_pipeline_ui --features export --example ossified_brute_showcase -- --out out/ossified_brute_showcase`

use std::collections::HashMap;
use std::error::Error;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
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
    AnatomyAttachment, AnatomyKind, BakeConfig, BakeTriMesh, BakedMeshMaps, BoneSpec,
    ClothCollider, ClothSimConfig, ClothSimulator, CorrectiveShapeSpec, CreatureBaseMesh,
    CreatureBuilder, CreatureMaterialSpec, CustomMaskBitmap, DensityMask, GuideCurve, LayerSurface,
    LimbSpec, LinearRgb, MaterialLayer, MaterialStack, RetopoConfig, SdfBoolOp, SdfField,
    SdfPrimitive, SkeletonTemplate, SkinBindConfig, SmartMask, SparseSdfGrid, StackBlendMode,
    UvUnwrapConfig,
};
use rndr_render::{encode_png, Exporter, GpuEffects, ParleyText, RgbaImage};

const VIEWPORT_SLOT: u64 = 1;
const BAKE_SIZE: u32 = 512;
const CLOTH_TEX_SIZE: u32 = 256;
const FLOOR_TOP_Y: f32 = 0.0;

struct CliOptions {
    out_dir: PathBuf,
    width: u32,
    height: u32,
}

fn parse_args() -> Result<CliOptions, Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut opts = CliOptions {
        out_dir: PathBuf::from("out/ossified_brute_showcase"),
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
                    "Usage: ossified_brute_showcase [--out <DIR>] [--width <W>] [--height <H>]\n  \
                     Default: --out out/ossified_brute_showcase --width 1280 --height 720"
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
// Stage 1: High-Density Asymmetric Ossified Brute SDF Sculpt
// ---------------------------------------------------------------------------

/// Builds the ~2.4m towering asymmetric Ossified Brute body SDF.
///
/// Coordinate convention (brute facing `+Z`, `+Y` up):
/// - `+X` (viewer's right): hyper-muscular pale ash-grey deltoid, bicep, giant forearm & clenched fist.
/// - `-X` (viewer's left): recessed charred necrotic right shoulder socket (where the elongated
///   skeletal bone arm and towering curved shoulder horn attach).
fn build_brute_sdf() -> SdfField {
    let mut field = SdfField::new();

    // 1. Pelvis & powerful V-tapered muscular waist/core.
    field.push(
        SdfBoolOp::Union,
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.0, 1.05, 0.0),
            half_axes: Vec3::new(0.32, 0.20, 0.24),
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.10 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.01, 1.28, 0.04),
            half_axes: Vec3::new(0.29, 0.24, 0.22),
        },
    );
    // Tapered muscular obliques giving an intimidating V-tapered boss torso silhouette.
    for side in [1.0_f32, -1.0_f32] {
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.07 },
            SdfPrimitive::Ellipsoid {
                center: Vec3::new(0.24 * side, 1.32, 0.02),
                half_axes: Vec3::new(0.12, 0.19, 0.17),
            },
        );
    }

    // 2. Massive asymmetric hunched upper torso & ribcage barrel.
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.12 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.06, 1.68, 0.04),
            half_axes: Vec3::new(0.46, 0.34, 0.31),
        },
    );
    // Hypertrophied left pectoral slab (+X, viewer's right) with distinct under-pec overhang.
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.07 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.28, 1.74, 0.23),
            half_axes: Vec3::new(0.27, 0.185, 0.175),
        },
    );
    // Upper left clavicular chest ridge sweeping into the towering deltoid.
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.06 },
        SdfPrimitive::Capsule {
            start: Vec3::new(0.04, 1.91, 0.18),
            end: Vec3::new(0.54, 1.90, 0.12),
            thickness: 0.112,
        },
    );
    // Recessed necrotic right chest (-X, viewer's left) so exposed 3D ribs stand out dramatically.
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.08 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(-0.21, 1.68, 0.12),
            half_axes: Vec3::new(0.22, 0.24, 0.20),
        },
    );
    // Deep pectoral & sternum midline separation groove.
    field.push(
        SdfBoolOp::SmoothSubtract { blend: 0.03 },
        SdfPrimitive::Capsule {
            start: Vec3::new(0.10, 1.56, 0.33),
            end: Vec3::new(0.42, 1.59, 0.28),
            thickness: 0.034,
        },
    );

    // Gigantic hunched trapezius & upper back hump rising dramatically behind the gaunt head!
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.09 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.24, 2.00, -0.05),
            half_axes: Vec3::new(0.36, 0.21, 0.27),
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.09 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.0, 1.98, -0.15),
            half_axes: Vec3::new(0.31, 0.22, 0.24),
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.08 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(-0.27, 1.90, -0.05),
            half_axes: Vec3::new(0.23, 0.19, 0.22),
        },
    );

    // Sculpted abdominal muscle blocks beneath the ribcage.
    for row in 0..3 {
        let y = 1.43 - row as f32 * 0.105;
        for side in [1.0_f32, -1.0_f32] {
            field.push(
                SdfBoolOp::SmoothUnion { blend: 0.028 },
                SdfPrimitive::Ellipsoid {
                    center: Vec3::new(0.085 * side, y, 0.225),
                    half_axes: Vec3::new(0.078, 0.052, 0.062),
                },
            );
        }
    }

    // 3. Charred blackened necrotic right shoulder stump (-X, viewer's left).
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.07 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(-0.44, 1.78, -0.02),
            half_axes: Vec3::new(0.18, 0.21, 0.19),
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.045 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(-0.45, 1.74, -0.01),
            end: Vec3::new(-0.55, 1.50, 0.02),
            start_thickness: 0.148,
            end_thickness: 0.086,
        },
    );

    // 4. Hyper-muscular pale-flesh Left Arm (+X, viewer's right): colossal deltoid, bicep, giant forearm, fist.
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.07 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.58, 1.86, 0.04),
            half_axes: Vec3::new(0.24, 0.24, 0.23),
        },
    );
    // Deltoid-to-bicep anatomical separation notch so the shoulder cap reads sharply!
    field.push(
        SdfBoolOp::SmoothSubtract { blend: 0.025 },
        SdfPrimitive::Torus {
            center: Vec3::new(0.65, 1.68, 0.06),
            axis: Vec3::new(-0.35, 0.92, -0.10),
            major_extent: 0.19,
            minor_thickness: 0.026,
        },
    );
    // Massive upper arm core (shoulder -> elbow).
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.06 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(0.58, 1.80, 0.04),
            end: Vec3::new(0.74, 1.38, 0.08),
            start_thickness: 0.172,
            end_thickness: 0.148,
        },
    );
    // Bulging striated bicep peak & horseshoe tricep rear mass.
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.045 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.65, 1.56, 0.17),
            half_axes: Vec3::new(0.135, 0.185, 0.140),
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.045 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.73, 1.57, -0.05),
            half_axes: Vec3::new(0.14, 0.185, 0.135),
        },
    );
    // Oversized muscular left forearm (wrapped tightly in heavy dark iron chains!).
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.05 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(0.74, 1.38, 0.08),
            end: Vec3::new(0.77, 0.96, 0.24),
            start_thickness: 0.176,
            end_thickness: 0.128,
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.045 },
        SdfPrimitive::Capsule {
            start: Vec3::new(0.79, 1.38, 0.12),
            end: Vec3::new(0.83, 1.07, 0.24),
            thickness: 0.090,
        },
    );
    // Huge clenched left fist gripping the diagonal warhammer shaft at (0.76, 0.87, 0.30).
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.035 },
        SdfPrimitive::RoundedBox {
            center: Vec3::new(0.76, 0.87, 0.30),
            half_extents: Vec3::new(0.112, 0.112, 0.112),
            rounding: 0.042,
        },
    );
    for fi in 0..4 {
        let offset = (fi as f32 - 1.5) * 0.050;
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.015 },
            SdfPrimitive::Capsule {
                start: Vec3::new(0.74 + offset * 0.4, 0.84 + offset * 0.7, 0.38),
                end: Vec3::new(0.67 + offset * 0.4, 0.80 + offset * 0.7, 0.33),
                thickness: 0.030,
            },
        );
    }
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.018 },
        SdfPrimitive::Capsule {
            start: Vec3::new(0.67, 0.94, 0.31),
            end: Vec3::new(0.74, 0.90, 0.41),
            thickness: 0.036,
        },
    );

    // 5. Sculpted recessed ribcage grooves & sternum keel directly in the chest SDF
    //    (paired with protruding bleached-bone rib arches in Stage 5 for dramatic real shadows!).
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.020 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(-0.04, 1.91, 0.30),
            end: Vec3::new(-0.02, 1.46, 0.31),
            start_thickness: 0.040,
            end_thickness: 0.030,
        },
    );
    let rib_levels: [(f32, f32, f32, f32); 5] = [
        (1.83, 0.32, 0.29, 0.026),
        (1.74, 0.34, 0.33, 0.028),
        (1.65, 0.35, 0.34, 0.028),
        (1.56, 0.34, 0.32, 0.026),
        (1.47, 0.31, 0.27, 0.023),
    ];
    for &(ry, rz, span, thick) in &rib_levels {
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.015 },
            SdfPrimitive::CurvedHorn {
                base: Vec3::new(-0.04, ry, rz),
                mid: Vec3::new(-span * 0.62, ry - 0.04, rz + 0.02),
                tip: Vec3::new(-span * 1.04, ry + 0.03, rz - 0.16),
                base_thickness: thick,
                tip_thickness: thick * 0.65,
            },
        );
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.015 },
            SdfPrimitive::CurvedHorn {
                base: Vec3::new(-0.02, ry - 0.01, rz),
                mid: Vec3::new(span * 0.54, ry - 0.06, rz + 0.03),
                tip: Vec3::new(span * 0.94, ry - 0.01, rz - 0.10),
                base_thickness: thick * 0.92,
                tip_thickness: thick * 0.58,
            },
        );
    }
    for &(ry, rz) in &[
        (1.785, 0.305),
        (1.695, 0.315),
        (1.605, 0.315),
        (1.515, 0.295),
    ] {
        field.push(
            SdfBoolOp::SmoothSubtract { blend: 0.016 },
            SdfPrimitive::Capsule {
                start: Vec3::new(-0.08, ry, rz),
                end: Vec3::new(-0.28, ry - 0.02, rz - 0.05),
                thickness: 0.024,
            },
        );
    }

    // 6. Fierce hunched humanoid skull-like head (compact cranium, furrowed V-brow, broad cheekbones,
    //    clenched shorter grimacing jaw, and deeply carved dark orbital sockets!).
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.07 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(0.0, 1.90, 0.07),
            end: Vec3::new(0.0, 2.09, 0.21),
            start_thickness: 0.16,
            end_thickness: 0.112,
        },
    );
    // Broad dome cranium.
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.045 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.0, 2.24, 0.23),
            half_axes: Vec3::new(0.142, 0.148, 0.152),
        },
    );
    // Furrowed angry V-shaped brow ridges sloping down toward the nose bridge!
    for side in [1.0_f32, -1.0_f32] {
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.022 },
            SdfPrimitive::Capsule {
                start: Vec3::new(0.0, 2.225, 0.355),
                end: Vec3::new(0.112 * side, 2.265, 0.320),
                thickness: 0.036,
            },
        );
        // Sharp flared cheekbones.
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.022 },
            SdfPrimitive::Ellipsoid {
                center: Vec3::new(0.098 * side, 2.155, 0.315),
                half_axes: Vec3::new(0.052, 0.042, 0.054),
            },
        );
    }
    // Compact grimacing skull jaw & chin (humanoid proportions, not elongated!).
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.026 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.0, 2.085, 0.305),
            half_axes: Vec3::new(0.088, 0.072, 0.090),
        },
    );
    // Negative CSG: deep carved eye sockets, hollow skull cheeks & nasal pit.
    for side in [1.0_f32, -1.0_f32] {
        field.push(
            SdfBoolOp::SmoothSubtract { blend: 0.012 },
            SdfPrimitive::Sphere {
                center: Vec3::new(0.056 * side, 2.205, 0.362),
                extent: 0.042,
            },
        );
        field.push(
            SdfBoolOp::SmoothSubtract { blend: 0.015 },
            SdfPrimitive::Sphere {
                center: Vec3::new(0.094 * side, 2.10, 0.340),
                extent: 0.034,
            },
        );
    }
    field.push(
        SdfBoolOp::SmoothSubtract { blend: 0.010 },
        SdfPrimitive::Sphere {
            center: Vec3::new(0.0, 2.155, 0.372),
            extent: 0.024,
        },
    );

    // 7. Heavy muscular bare legs & sculpted 5-toe feet planted wide on the studio floor.
    // Left leg (+X, viewer's right, slightly forward).
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.08 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(0.24, 1.02, 0.02),
            end: Vec3::new(0.34, 0.56, 0.08),
            start_thickness: 0.20,
            end_thickness: 0.142,
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.06 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.36, 0.78, 0.09),
            half_axes: Vec3::new(0.142, 0.225, 0.152),
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.045 },
        SdfPrimitive::Sphere {
            center: Vec3::new(0.34, 0.54, 0.14),
            extent: 0.108,
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.055 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(0.34, 0.55, 0.07),
            end: Vec3::new(0.34, 0.12, 0.04),
            start_thickness: 0.142,
            end_thickness: 0.102,
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.055 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.37, 0.37, -0.02),
            half_axes: Vec3::new(0.118, 0.168, 0.128),
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.035 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.35, 0.065, 0.13),
            half_axes: Vec3::new(0.145, 0.068, 0.21),
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.028 },
        SdfPrimitive::Sphere {
            center: Vec3::new(0.34, 0.072, -0.02),
            extent: 0.078,
        },
    );
    let left_toes: [(f32, f32, f32); 5] = [
        (0.245, 0.34, 0.036),
        (0.305, 0.35, 0.028),
        (0.355, 0.34, 0.026),
        (0.402, 0.32, 0.025),
        (0.445, 0.29, 0.023),
    ];
    for &(tx, tz, tr) in &left_toes {
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.010 },
            SdfPrimitive::Capsule {
                start: Vec3::new(tx, 0.042, tz - 0.09),
                end: Vec3::new(tx, 0.035, tz),
                thickness: tr,
            },
        );
    }

    // Right leg (-X, viewer's left, planted wider & braced back).
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.08 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(-0.24, 1.02, -0.02),
            end: Vec3::new(-0.37, 0.56, -0.04),
            start_thickness: 0.195,
            end_thickness: 0.138,
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.06 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(-0.38, 0.78, -0.02),
            half_axes: Vec3::new(0.138, 0.225, 0.148),
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.045 },
        SdfPrimitive::Sphere {
            center: Vec3::new(-0.38, 0.54, 0.02),
            extent: 0.105,
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.055 },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(-0.37, 0.55, -0.04),
            end: Vec3::new(-0.42, 0.12, -0.05),
            start_thickness: 0.140,
            end_thickness: 0.100,
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.055 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(-0.44, 0.37, -0.10),
            half_axes: Vec3::new(0.115, 0.165, 0.125),
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.035 },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(-0.47, 0.065, 0.04),
            half_axes: Vec3::new(0.155, 0.068, 0.195),
        },
    );
    field.push(
        SdfBoolOp::SmoothUnion { blend: 0.028 },
        SdfPrimitive::Sphere {
            center: Vec3::new(-0.41, 0.072, -0.08),
            extent: 0.076,
        },
    );
    let right_toes: [(f32, f32, f32); 5] = [
        (-0.375, 0.23, 0.035),
        (-0.435, 0.23, 0.027),
        (-0.488, 0.21, 0.025),
        (-0.535, 0.18, 0.024),
        (-0.578, 0.14, 0.022),
    ];
    for &(tx, tz, tr) in &right_toes {
        field.push(
            SdfBoolOp::SmoothUnion { blend: 0.010 },
            SdfPrimitive::Capsule {
                start: Vec3::new(tx + 0.04, 0.042, tz - 0.08),
                end: Vec3::new(tx, 0.035, tz),
                thickness: tr,
            },
        );
    }

    field
}

// ---------------------------------------------------------------------------
// Stage 1b: Procedural Multires Muscle Striation, Scar & Necrosis Detail Pass
// ---------------------------------------------------------------------------

#[inline]
fn hash3(p: Vec3) -> f32 {
    let h = (p.x * 127.1 + p.y * 311.7 + p.z * 74.7).sin() * 43_758.547;
    h.fract().abs()
}

fn value_noise_3d(p: Vec3) -> f32 {
    let i = p.floor();
    let f = p - i;
    let u = f * f * (Vec3::splat(3.0) - f * 2.0);

    let c000 = hash3(i + Vec3::new(0.0, 0.0, 0.0));
    let c100 = hash3(i + Vec3::new(1.0, 0.0, 0.0));
    let c010 = hash3(i + Vec3::new(0.0, 1.0, 0.0));
    let c110 = hash3(i + Vec3::new(1.0, 1.0, 0.0));
    let c001 = hash3(i + Vec3::new(0.0, 0.0, 1.0));
    let c101 = hash3(i + Vec3::new(1.0, 0.0, 1.0));
    let c011 = hash3(i + Vec3::new(0.0, 1.0, 1.0));
    let c111 = hash3(i + Vec3::new(1.0, 1.0, 1.0));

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

fn dist_to_segment(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_squared().max(1e-8);
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    (p - (a + ab * t)).length()
}

/// Evaluates the world-space charred necrotic corruption weight on the right shoulder
/// (`x < -0.18 && y > 1.35`) with organic creeping tendrils so both geometric displacement
/// and PBR material shading align seamlessly.
fn charred_shoulder_factor(p: Vec3) -> f32 {
    let tendril = fbm_3d(p * 6.8 + Vec3::new(3.1, -1.7, 2.4), 3) * 0.14;
    let x_mask = ((-p.x - 0.15 + tendril) / 0.22).clamp(0.0, 1.0);
    let y_mask = ((p.y - 1.34 + tendril * 0.7) / 0.24).clamp(0.0, 1.0);
    let sx = x_mask * x_mask * (3.0 - 2.0 * x_mask);
    let sy = y_mask * y_mask * (3.0 - 2.0 * y_mask);
    (sx * sy).clamp(0.0, 1.0)
}

/// High-Density Multires Detail Pass: displaces high-poly vertices along smooth normals to
/// carve directional muscle fiber striations, deep battle scar gashes, necrotic shoulder
/// blistering, and bony ridge crests before ray baking onto the 2.4k-tri game mesh.
fn apply_multires_muscle_scar_detail(high_poly: &mut BakeTriMesh) {
    high_poly.recompute_smooth_normals();

    let scars: [(Vec3, Vec3, f32, f32); 5] = [
        (
            Vec3::new(0.08, 1.84, 0.34),
            Vec3::new(0.40, 1.66, 0.35),
            0.028,
            0.012,
        ),
        (
            Vec3::new(0.46, 1.96, 0.20),
            Vec3::new(0.70, 1.76, 0.22),
            0.026,
            0.011,
        ),
        (
            Vec3::new(0.14, 1.48, 0.31),
            Vec3::new(0.32, 1.32, 0.29),
            0.024,
            0.010,
        ),
        (
            Vec3::new(-0.07, 2.30, 0.34),
            Vec3::new(0.05, 2.18, 0.37),
            0.018,
            0.007,
        ),
        (
            Vec3::new(0.28, 0.44, 0.16),
            Vec3::new(0.43, 0.28, 0.15),
            0.026,
            0.010,
        ),
    ];

    for (pos, norm) in high_poly.positions.iter_mut().zip(high_poly.normals.iter()) {
        let p = *pos;
        let n = norm.normalize_or(Vec3::Y);
        let mut disp = 0.0_f32;

        // 1. Pectoral & upper-torso fan muscle fiber striations.
        if p.y > 1.44 && p.y < 2.08 && p.x > -0.05 {
            let pec_phase = (p.y * 62.0 + p.x * 18.0 + fbm_3d(p * 10.0, 2) * 2.0).sin();
            let pec_mask = ((p.z + 0.10) / 0.35).clamp(0.0, 1.0);
            disp += pec_phase * 0.0046 * pec_mask;
        }

        // 2. Massive left arm & leg longitudinal taut muscle fiber bundles + veins.
        if (p.x > 0.44 && p.y > 0.90 && p.y < 1.95) || p.y < 1.04 {
            let fiber = (p.x * 52.0 + p.z * 46.0 + p.y * 10.0 + fbm_3d(p * 12.0, 2) * 1.6).sin();
            let ridge = (1.0 - fiber.abs()).powf(1.9) - 0.38;
            disp += ridge * 0.0052;
        }

        // 3. Hunched trapezius sweeping sinew bands.
        if p.y > 1.82 && p.y < 2.22 && p.z < 0.14 {
            let trap = ((p.x * 38.0 - p.y * 30.0) + fbm_3d(p * 9.0, 2) * 1.4).sin();
            disp += trap * 0.0048;
        }

        // 4. Charred blackened right shoulder gnarled necrotic blistering & cracks.
        let char_w = charred_shoulder_factor(p);
        if char_w > 0.01 {
            let crack = (1.0 - fbm_3d(p * 20.0, 3).abs()).powf(2.4);
            let blister = fbm_3d(p * 28.0 + Vec3::splat(7.3), 2);
            disp += char_w * (crack * 0.011 + blister * 0.0055 - 0.0045);
        }

        // 5. Coarse organic skin roughness & leathery pore breakup.
        let pores = fbm_3d(p * 24.0, 3);
        disp += pores * 0.0032;

        // 6. Deep sculpted battle scar gashes with raised keloid edges.
        for &(a, b, width, depth) in &scars {
            let d = dist_to_segment(p, a, b);
            if d < width * 2.2 {
                let u = d / width;
                let groove = (-u * u * 3.5).exp();
                let lip = (-((u - 1.15) * 2.6).powi(2)).exp();
                disp += -depth * groove + depth * 0.34 * lip;
            }
        }

        let foot_damp = if p.y < 0.09 { 0.25 } else { 1.0 };
        let face_damp = if p.y > 2.02 && p.z > 0.27 { 0.35 } else { 1.0 };
        *pos = p + n * (disp * foot_damp * face_damp).clamp(-0.014, 0.014);
    }

    high_poly.recompute_smooth_normals();
}

// ---------------------------------------------------------------------------
// Stage 4: PBR Material Stacking, Charred Shoulder Mask & Cloth Masks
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
        let blended = Vec3::new(g.x + m.x * 0.85, g.y + m.y * 0.85, (g.z * m.z).max(0.05))
            .normalize_or(Vec3::Z);
        out.push(((blended.x * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8);
        out.push(((blended.y * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8);
        out.push(((blended.z * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8);
        out.push(255);
    }
    out
}

/// Builds a world-position-driven `CustomMaskBitmap` isolating the brute's charred blackened
/// right shoulder (`x < -0.18 && y > 1.35`) with organic creeping necrosis tendrils.
fn build_charred_shoulder_bitmap(baked: &BakedMeshMaps) -> Result<CustomMaskBitmap, String> {
    let values: Vec<f32> = baked
        .world_position
        .iter()
        .map(|&wp| charred_shoulder_factor(Vec3::from(wp)))
        .collect();
    CustomMaskBitmap::new(baked.width, baked.height, values)
}

/// Builds a `CustomMaskBitmap` highlighting the exposed sternum & ribcage raw blood crevices
/// so deep dark crimson sinew peeks between the bleached bony rib arches.
fn build_ribcage_gore_bitmap(baked: &BakedMeshMaps) -> Result<CustomMaskBitmap, String> {
    let values: Vec<f32> = baked
        .world_position
        .iter()
        .zip(baked.ambient_occlusion.iter())
        .zip(baked.curvature.iter())
        .map(|((&wp, &ao), &curv)| {
            let p = Vec3::from(wp);
            let dx = (p.x + 0.04) / 0.34;
            let dy = (p.y - 1.64) / 0.25;
            let dz = ((p.z - 0.16) / 0.18).clamp(0.0, 1.0);
            let chest_zone = (1.0 - (dx * dx + dy * dy)).clamp(0.0, 1.0) * dz;
            let cavity = ((1.0 - ao) * 1.45 + (0.52 - curv).max(0.0) * 2.2).clamp(0.0, 1.0);
            (chest_zone * cavity * 1.15).clamp(0.0, 1.0)
        })
        .collect();
    CustomMaskBitmap::new(baked.width, baked.height, values)
}

/// Builds `GeometryMasks` directly from a simulated PBD `ClothSimulator` panel so
/// `MaterialStack::tactical_woven_cloth` drives real fold AO, crease curvature, and hem grime.
fn build_cloth_geometry_masks(cloth: &ClothSimulator, size: u32) -> GeometryMasks {
    let (cols, rows) = cloth.dimensions();
    let cols_u = cols as usize;
    let rows_u = rows as usize;
    let pos = cloth.positions();
    let norms = cloth.compute_normals();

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
                let signed = -lap.dot(n) * 16.0;
                vert_curv[idx] = (0.5 + signed).clamp(0.1, 0.9);
                let fold_depth = (-signed).clamp(0.0, 1.0);
                vert_ao[idx] = (0.94 - 0.56 * fold_depth).clamp(0.24, 1.0);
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
                .normalize_or(Vec3::Z);
            let cv = vert_curv[i00] * w00
                + vert_curv[i10] * w10
                + vert_curv[i01] * w01
                + vert_curv[i11] * w11;
            let ao =
                vert_ao[i00] * w00 + vert_ao[i10] * w10 + vert_ao[i01] * w01 + vert_ao[i11] * w11;

            // Keep lower 25% of hem weathered while preserving vivid crimson weave above.
            let remapped_y = (p.y - 0.14).max(0.0);
            curvature.push(cv);
            ambient_occlusion.push(ao);
            world_position.push([p.x, remapped_y, p.z]);
            world_normal.push(n.to_array());
            thickness.push(0.22);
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
// Stage 5: Custom Asymmetric Boss Skeleton, Procedural Props & PBD Loincloth
// ---------------------------------------------------------------------------

/// Builds the custom asymmetric Ossified Brute skeleton:
/// - Core spine/neck/head/legs
/// - Muscular 3-bone `LeftArm` (`+X`, viewer's right)
/// - Elongated 5-segment `RightSkeletalArm` (`-X`, viewer's left) via `add_limb`
/// - 4 long multi-joint `SkeletalClaw` fingers via `add_limb`
fn build_brute_skeleton() -> Result<SkeletonTemplate, String> {
    let bones = vec![
        BoneSpec::new("Root", Option::<&str>::None, Vec3::new(0.0, 0.0, 0.0)),
        BoneSpec::new("Pelvis", Some("Root"), Vec3::new(0.0, 1.05, 0.0)),
        BoneSpec::new("Spine0", Some("Pelvis"), Vec3::new(0.0, 1.32, 0.03)),
        BoneSpec::new("Spine1", Some("Spine0"), Vec3::new(0.02, 1.62, 0.04)),
        BoneSpec::new("Spine2", Some("Spine1"), Vec3::new(0.02, 1.88, 0.04)),
        BoneSpec::new("Neck", Some("Spine2"), Vec3::new(0.0, 2.02, 0.16)),
        BoneSpec::new("Head", Some("Neck"), Vec3::new(0.0, 2.20, 0.24)),
        // Hyper-muscular 3-bone LeftArm (+X, viewer's right) holding the warhammer.
        BoneSpec::new("LeftShoulder", Some("Spine2"), Vec3::new(0.56, 1.86, 0.04)),
        BoneSpec::new(
            "LeftElbow",
            Some("LeftShoulder"),
            Vec3::new(0.74, 1.38, 0.08),
        ),
        BoneSpec::new("LeftWrist", Some("LeftElbow"), Vec3::new(0.77, 0.96, 0.24)),
        BoneSpec::new("LeftHand", Some("LeftWrist"), Vec3::new(0.76, 0.87, 0.30)),
        // Charred RightShoulder anchor (-X, viewer's left).
        BoneSpec::new(
            "RightShoulder",
            Some("Spine2"),
            Vec3::new(-0.45, 1.78, -0.02),
        ),
        // Muscular Left Leg (+X).
        BoneSpec::new("LeftHip", Some("Pelvis"), Vec3::new(0.24, 1.02, 0.02)),
        BoneSpec::new("LeftKnee", Some("LeftHip"), Vec3::new(0.34, 0.56, 0.08)),
        BoneSpec::new("LeftAnkle", Some("LeftKnee"), Vec3::new(0.34, 0.12, 0.04)),
        BoneSpec::new("LeftFoot", Some("LeftAnkle"), Vec3::new(0.35, 0.04, 0.20)),
        // Muscular Right Leg (-X).
        BoneSpec::new("RightHip", Some("Pelvis"), Vec3::new(-0.24, 1.02, -0.02)),
        BoneSpec::new("RightKnee", Some("RightHip"), Vec3::new(-0.37, 0.56, -0.04)),
        BoneSpec::new(
            "RightAnkle",
            Some("RightKnee"),
            Vec3::new(-0.42, 0.12, -0.05),
        ),
        BoneSpec::new(
            "RightFoot",
            Some("RightAnkle"),
            Vec3::new(-0.47, 0.04, 0.10),
        ),
    ];

    let mut template = SkeletonTemplate {
        name: "ossified_brute_boss".to_owned(),
        bones,
    };

    // Elongated 5-segment skeletal bone right arm hanging low beside the right knee.
    template.add_limb(&LimbSpec {
        name_prefix: "RightSkeletalArm".to_owned(),
        parent_bone: "RightShoulder".to_owned(),
        joint_offsets: vec![
            Vec3::new(-0.10, -0.24, 0.04), // _0: exposed humerus mid (-0.55, 1.54, 0.02)
            Vec3::new(-0.13, -0.32, 0.04), // _1: skeletal elbow (-0.68, 1.22, 0.06)
            Vec3::new(-0.11, -0.23, 0.07), // _2: twin radius/ulna mid (-0.79, 0.99, 0.13)
            Vec3::new(-0.08, -0.17, 0.06), // _3: bony wrist (-0.87, 0.82, 0.19)
            Vec3::new(-0.03, -0.08, 0.03), // _4: metacarpal palm hub (-0.90, 0.74, 0.22)
        ],
    })?;

    // 4 long multi-joint articulated skeletal finger claws hanging down beside the knee!
    let claw_chains: [(&str, [Vec3; 3]); 4] = [
        (
            "SkeletalClaw0",
            [
                Vec3::new(-0.07, -0.12, -0.03),
                Vec3::new(-0.03, -0.15, 0.02),
                Vec3::new(0.04, -0.13, 0.05),
            ],
        ),
        (
            "SkeletalClaw1",
            [
                Vec3::new(-0.03, -0.13, 0.02),
                Vec3::new(-0.01, -0.17, 0.04),
                Vec3::new(0.05, -0.14, 0.05),
            ],
        ),
        (
            "SkeletalClaw2",
            [
                Vec3::new(0.02, -0.12, 0.05),
                Vec3::new(0.02, -0.16, 0.05),
                Vec3::new(0.06, -0.13, 0.04),
            ],
        ),
        (
            "SkeletalClaw3",
            [
                Vec3::new(0.06, -0.10, 0.08),
                Vec3::new(0.05, -0.13, 0.06),
                Vec3::new(0.06, -0.10, 0.03),
            ],
        ),
    ];
    for (prefix, offsets) in claw_chains {
        template.add_limb(&LimbSpec {
            name_prefix: prefix.to_owned(),
            parent_bone: "RightSkeletalArm_4".to_owned(),
            joint_offsets: offsets.to_vec(),
        })?;
    }

    Ok(template)
}

// ---------------------------------------------------------------------------
// Procedural Geometry Builders (Bones, Ribs, Skull Buckle, Chains, Warhammer)
// ---------------------------------------------------------------------------

struct RawTriMesh {
    positions: Vec<Vec3>,
    uvs: Vec<Vec2>,
    indices: Vec<u32>,
}

impl RawTriMesh {
    fn new() -> Self {
        Self {
            positions: Vec::new(),
            uvs: Vec::new(),
            indices: Vec::new(),
        }
    }

    /// Appends an outward-wound (CCW) ellipsoid centered at `center`.
    fn append_sphere(&mut self, center: Vec3, rx: f32, ry: f32, rz: f32, stacks: u32, slices: u32) {
        let base = self.positions.len() as u32;
        for st in 0..=stacks {
            let v = st as f32 / stacks as f32;
            let phi = v * PI;
            let sp = phi.sin();
            let cp = phi.cos();
            for sl in 0..=slices {
                let u = sl as f32 / slices as f32;
                let theta = u * TAU;
                // Outward right-handed spherical coordinates: (-sin(theta) -> CCW outward).
                let dir = Vec3::new(sp * theta.cos(), cp, -sp * theta.sin());
                self.positions
                    .push(center + Vec3::new(dir.x * rx, dir.y * ry, dir.z * rz));
                self.uvs.push(Vec2::new(u, v));
            }
        }
        let ring = slices + 1;
        for st in 0..stacks {
            for sl in 0..slices {
                let a = base + st * ring + sl;
                let b = a + 1;
                let c = base + (st + 1) * ring + sl;
                let d = c + 1;
                self.indices.extend_from_slice(&[a, c, b, b, c, d]);
            }
        }
    }

    /// Appends a closed oriented cylinder/frustum between `start` and `end` with optional bone flare.
    fn append_tapered_rod(
        &mut self,
        start: Vec3,
        end: Vec3,
        r_start: f32,
        r_end: f32,
        sides: u32,
        bone_flare: f32,
    ) {
        let axis = end - start;
        let len = axis.length();
        if len < 1e-5 {
            return;
        }
        let t_dir = axis / len;
        let ref_v = if t_dir.y.abs() < 0.9 {
            Vec3::Y
        } else {
            Vec3::X
        };
        let u_dir = t_dir.cross(ref_v).normalize_or(Vec3::X);
        let v_dir = t_dir.cross(u_dir).normalize_or(Vec3::Z);

        let rings: u32 = if bone_flare > 0.0 { 6 } else { 2 };
        let base = self.positions.len() as u32;
        for ri in 0..=rings {
            let f = ri as f32 / rings as f32;
            let p = start.lerp(end, f);
            let mut r = r_start + (r_end - r_start) * f;
            if bone_flare > 0.0 {
                let end_bulge = ((f - 0.5).abs() * 2.0).powf(2.2);
                r *= 1.0 - bone_flare * 0.30 + bone_flare * 0.55 * end_bulge;
            }
            for s in 0..=sides {
                let u = s as f32 / sides as f32;
                let ang = u * TAU;
                let radial = u_dir * (r * ang.cos()) + v_dir * (r * ang.sin());
                self.positions.push(p + radial);
                self.uvs.push(Vec2::new(u, f));
            }
        }
        let stride = sides + 1;
        for ri in 0..rings {
            for s in 0..sides {
                let a = base + ri * stride + s;
                let b = a + 1;
                let c = base + (ri + 1) * stride + s;
                let d = c + 1;
                self.indices.extend_from_slice(&[a, b, d, a, d, c]);
            }
        }

        let c0 = self.positions.len() as u32;
        self.positions.push(start);
        self.uvs.push(Vec2::new(0.5, 0.0));
        for s in 0..sides {
            self.indices
                .extend_from_slice(&[c0, base + s + 1, base + s]);
        }
        let c1 = self.positions.len() as u32;
        self.positions.push(end);
        self.uvs.push(Vec2::new(0.5, 1.0));
        let top_ring = base + rings * stride;
        for s in 0..sides {
            self.indices
                .extend_from_slice(&[c1, top_ring + s, top_ring + s + 1]);
        }
    }

    /// Appends a smooth swept curved bone tube along a quadratic Bezier spine (used for exposed ribs!).
    fn append_curved_bone_arch(
        &mut self,
        spine: [Vec3; 3],
        thickness_ends: [f32; 2],
        segments: u32,
        sides: u32,
    ) {
        let [p0, p1, p2] = spine;
        let [r0, r1] = thickness_ends;
        let mut pts = Vec::with_capacity(segments as usize + 1);
        for i in 0..=segments {
            let t = i as f32 / segments as f32;
            let omt = 1.0 - t;
            pts.push(p0 * (omt * omt) + p1 * (2.0 * omt * t) + p2 * (t * t));
        }

        let base = self.positions.len() as u32;
        for i in 0..=segments as usize {
            let t = i as f32 / segments as f32;
            let tang = if i == 0 {
                pts[1] - pts[0]
            } else if i == segments as usize {
                pts[i] - pts[i - 1]
            } else {
                pts[i + 1] - pts[i - 1]
            }
            .normalize_or(Vec3::X);
            let ref_v = if tang.y.abs() < 0.9 { Vec3::Y } else { Vec3::Z };
            let u_dir = tang.cross(ref_v).normalize_or(Vec3::Z);
            let v_dir = tang.cross(u_dir).normalize_or(Vec3::Y);
            let r = r0 + (r1 - r0) * t;
            for s in 0..=sides {
                let u = s as f32 / sides as f32;
                let ang = u * TAU;
                // Slightly flattened oval rib cross-section!
                let radial = u_dir * (r * 0.78 * ang.cos()) + v_dir * (r * 1.15 * ang.sin());
                self.positions.push(pts[i] + radial);
                self.uvs.push(Vec2::new(u, t));
            }
        }
        let stride = sides + 1;
        for ri in 0..segments {
            for s in 0..sides {
                let a = base + ri * stride + s;
                let b = a + 1;
                let c = base + (ri + 1) * stride + s;
                let d = c + 1;
                self.indices.extend_from_slice(&[a, b, d, a, d, c]);
            }
        }
    }

    /// Appends an oriented torus (or elongated chain link) centered at `center` with ring normal `axis`.
    fn append_chain_link(
        &mut self,
        center: Vec3,
        axis: Vec3,
        major_axes: [f32; 2],
        tube_r: f32,
        segs: [u32; 2],
    ) {
        let [major_a, major_b] = major_axes;
        let [major_segs, minor_segs] = segs;
        let n = axis.normalize_or(Vec3::Y);
        let ref_v = if n.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
        let u_dir = n.cross(ref_v).normalize_or(Vec3::X);
        let v_dir = n.cross(u_dir).normalize_or(Vec3::Z);

        let base = self.positions.len() as u32;
        for i in 0..=major_segs {
            let u = i as f32 / major_segs as f32;
            let theta = u * TAU;
            let ct = theta.cos();
            let st = theta.sin();
            let ring_pt = center + u_dir * (major_a * ct) + v_dir * (major_b * st);
            let radial = (u_dir * (ct / major_a.max(1e-4)) + v_dir * (st / major_b.max(1e-4)))
                .normalize_or(u_dir);
            for j in 0..=minor_segs {
                let v = j as f32 / minor_segs as f32;
                let phi = v * TAU;
                let offset = radial * (tube_r * phi.cos()) + n * (tube_r * phi.sin());
                self.positions.push(ring_pt + offset);
                self.uvs.push(Vec2::new(u, v));
            }
        }
        let stride = minor_segs + 1;
        for i in 0..major_segs {
            for j in 0..minor_segs {
                let a = base + i * stride + j;
                let b = a + 1;
                let c = base + (i + 1) * stride + j;
                let d = c + 1;
                self.indices.extend_from_slice(&[a, c, d, a, d, b]);
            }
        }
    }

    fn append_extracted(
        &mut self,
        extracted: &rndr_pipeline::ExtractedMesh,
        offset: Vec3,
        rot: Quat,
    ) {
        let base = self.positions.len() as u32;
        for &p in &extracted.positions {
            let wp = offset + rot * p;
            self.positions.push(wp);
            self.uvs.push(Vec2::new(p.x * 2.0 + 0.5, p.y * 2.0 + 0.5));
        }
        for &idx in &extracted.indices {
            self.indices.push(base + idx);
        }
    }
}

fn append_raw_mesh_to_character(
    character: &mut Character,
    mesh: &RawTriMesh,
    mat_slot: usize,
    bone_names: &[&str],
) {
    let fallback = character
        .rig
        .bones()
        .next()
        .map(|(id, _)| id)
        .expect("character rig has bones");

    let bone_entries: Vec<(BoneId, Vec3)> = bone_names
        .iter()
        .filter_map(|name| {
            let id = character.rig.find(name)?;
            let pos = character.rig.bones().find(|(bid, _)| *bid == id)?.1.at;
            Some((id, pos))
        })
        .collect();

    let mut point_ids = Vec::with_capacity(mesh.positions.len());
    for &pos in &mesh.positions {
        let weights = if bone_entries.len() <= 1 {
            Weights::of(bone_entries.first().map_or(fallback, |b| b.0))
        } else {
            let mut scored: Vec<(BoneId, f32)> = bone_entries
                .iter()
                .map(|&(id, bpos)| {
                    let d = (pos - bpos).length().max(0.02);
                    (id, 1.0 / (d * d * d))
                })
                .collect();
            scored.sort_by(|a, b| b.1.total_cmp(&a.1));
            scored.truncate(2);
            let sum: f32 = scored.iter().map(|s| s.1).sum::<f32>().max(1e-6);
            Weights::new(scored.into_iter().map(|(id, w)| (id, w / sum)))
        };
        point_ids.push(character.mesh.add_point(pos, weights));
    }

    for &[i0, i1, i2] in mesh.indices.as_chunks::<3>().0 {
        let corners = [i0 as usize, i1 as usize, i2 as usize]
            .map(|vi| Corner::new(point_ids[vi], mesh.uvs[vi]))
            .into();
        character.mesh.add_face(corners, mat_slot);
    }
}

/// Builds crisp 3D exposed bleached-bone sternum & curved ribcage arches protruding directly
/// from the brute's scarred chest cavity so they cast sharp real shadows onto the ribs below!
fn build_exposed_ribcage_mesh() -> RawTriMesh {
    let mut mesh = RawTriMesh::new();

    // Central segmented ossified sternum spine running down the chest center.
    mesh.append_tapered_rod(
        Vec3::new(-0.04, 1.91, 0.31),
        Vec3::new(-0.03, 1.72, 0.345),
        0.028,
        0.026,
        10,
        0.45,
    );
    mesh.append_tapered_rod(
        Vec3::new(-0.03, 1.72, 0.345),
        Vec3::new(-0.02, 1.48, 0.335),
        0.026,
        0.018,
        10,
        0.45,
    );
    // Segmented bony sternum nodules.
    for &(sy, sz, sr) in &[
        (1.85, 0.33, 0.026),
        (1.74, 0.35, 0.028),
        (1.62, 0.35, 0.026),
    ] {
        mesh.append_sphere(
            Vec3::new(-0.03, sy, sz),
            sr * 1.15,
            sr * 0.9,
            sr * 0.85,
            7,
            10,
        );
    }

    // 5 prominent protruding curved bony ribcage arches sweeping out from the sternum!
    let rib_arches: [(f32, f32, f32, f32); 5] = [
        (1.83, 0.34, 0.28, 0.018),
        (1.74, 0.36, 0.33, 0.020),
        (1.65, 0.37, 0.35, 0.021),
        (1.56, 0.36, 0.33, 0.019),
        (1.48, 0.33, 0.28, 0.017),
    ];
    for &(ry, rz, span, thick) in &rib_arches {
        // Viewer's left (charred right chest side) protruding ossified ribs.
        mesh.append_curved_bone_arch(
            [
                Vec3::new(-0.03, ry, rz),
                Vec3::new(-span * 0.58, ry - 0.035, rz + 0.025),
                Vec3::new(-span * 0.96, ry + 0.03, rz - 0.14),
            ],
            [thick, thick * 0.55],
            10,
            8,
        );
        // Viewer's right (under giant pale pectoral / lower ribline) sweeping bony arches!
        mesh.append_curved_bone_arch(
            [
                Vec3::new(-0.02, ry - 0.01, rz),
                Vec3::new(span * 0.54, ry - 0.065, rz + 0.035),
                Vec3::new(span * 0.92, ry - 0.015, rz - 0.09),
            ],
            [thick * 0.92, thick * 0.48],
            10,
            8,
        );
    }

    mesh
}

/// Builds a crisp anatomical human skull via `SdfField` (classic dome cranium, sharp brow &
/// zygomatic arches, deep carved orbital sockets & nasal cavity, sculpted upper teeth) plus a
/// companion dark recessed socket-backing mesh so the hollow eye & nasal cavities read with
/// instant dark-fantasy contrast!
fn build_sdf_skull_with_sockets(
    scale: f32,
    voxel_size: f32,
) -> (rndr_pipeline::ExtractedMesh, RawTriMesh) {
    let mut sdf = SdfField::new();
    let s = scale;

    // Classic dome cranium.
    sdf.push(
        SdfBoolOp::Union,
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.0, 0.052 * s, -0.008 * s),
            half_axes: Vec3::new(0.118 * s, 0.122 * s, 0.130 * s),
        },
    );
    // Crisp supraorbital brow arch.
    for side in [1.0_f32, -1.0_f32] {
        sdf.push(
            SdfBoolOp::SmoothUnion { blend: 0.014 * s },
            SdfPrimitive::Capsule {
                start: Vec3::new(0.0, 0.042 * s, 0.108 * s),
                end: Vec3::new(0.088 * s * side, 0.056 * s, 0.088 * s),
                thickness: 0.024 * s,
            },
        );
        // Defined zygomatic cheekbone rim framing lower outer eye socket.
        sdf.push(
            SdfBoolOp::SmoothUnion { blend: 0.012 * s },
            SdfPrimitive::Ellipsoid {
                center: Vec3::new(0.088 * s * side, -0.020 * s, 0.072 * s),
                half_axes: Vec3::new(0.038 * s, 0.030 * s, 0.048 * s),
            },
        );
    }
    // Upper jaw / maxilla arch.
    sdf.push(
        SdfBoolOp::SmoothUnion { blend: 0.014 * s },
        SdfPrimitive::Ellipsoid {
            center: Vec3::new(0.0, -0.068 * s, 0.076 * s),
            half_axes: Vec3::new(0.062 * s, 0.042 * s, 0.058 * s),
        },
    );
    // Sculpted upper teeth row along the maxilla rim.
    for ti in -2_i32..=2 {
        let tx = ti as f32 * 0.022 * s;
        let tz = (0.116 - (ti.abs() as f32) * 0.008) * s;
        let tooth_len = if ti.abs() == 2 { 0.036 * s } else { 0.026 * s };
        sdf.push(
            SdfBoolOp::SmoothUnion { blend: 0.004 * s },
            SdfPrimitive::TaperedLimb {
                start: Vec3::new(tx, -0.092 * s, tz),
                end: Vec3::new(tx, -0.092 * s - tooth_len, tz),
                start_thickness: 0.010 * s,
                end_thickness: 0.004 * s,
            },
        );
    }
    // Deep carved hollow orbital eye sockets & temporal hollows.
    for side in [1.0_f32, -1.0_f32] {
        sdf.push(
            SdfBoolOp::SmoothSubtract { blend: 0.006 * s },
            SdfPrimitive::Sphere {
                center: Vec3::new(0.048 * s * side, 0.010 * s, 0.116 * s),
                extent: 0.040 * s,
            },
        );
        sdf.push(
            SdfBoolOp::SmoothSubtract { blend: 0.008 * s },
            SdfPrimitive::Sphere {
                center: Vec3::new(0.112 * s * side, -0.060 * s, 0.030 * s),
                extent: 0.038 * s,
            },
        );
    }
    // Inverted-heart nasal cavity.
    sdf.push(
        SdfBoolOp::SmoothSubtract { blend: 0.005 * s },
        SdfPrimitive::TaperedLimb {
            start: Vec3::new(0.0, -0.044 * s, 0.128 * s),
            end: Vec3::new(0.0, -0.002 * s, 0.120 * s),
            start_thickness: 0.019 * s,
            end_thickness: 0.008 * s,
        },
    );

    let mut grid = SparseSdfGrid::sample_from_field(&sdf, voxel_size, 2.2);
    grid.smooth_narrow_band(1, 0.30);
    let skull_mesh = extract_surface_mesh(&grid, Some(&sdf));

    // Recessed pitch-black shadow cavities tucked inside the carved orbitals & nasal cavity!
    let mut sockets = RawTriMesh::new();
    for side in [1.0_f32, -1.0_f32] {
        sockets.append_sphere(
            Vec3::new(0.046 * s * side, 0.010 * s, 0.092 * s),
            0.031 * s,
            0.028 * s,
            0.022 * s,
            8,
            10,
        );
    }
    sockets.append_sphere(
        Vec3::new(0.0, -0.032 * s, 0.104 * s),
        0.015 * s,
        0.022 * s,
        0.016 * s,
        7,
        9,
    );

    (skull_mesh, sockets)
}

/// Builds the elongated skeletal bone right arm (`-X`, viewer's left):
/// - Exposed flared humerus seated solidly inside the charred right shoulder socket
/// - Double-condyle bony elbow knuckle cluster
/// - Twin separated parallel Radius & Ulna forearm bone struts (real air gap between bones!)
/// - Solid bony carpal wrist bridge + metacarpal palm hub + 4 articulated skeletal finger bones!
fn build_skeletal_right_arm_mesh(skeleton: &SkeletonTemplate) -> RawTriMesh {
    let mut mesh = RawTriMesh::new();
    let bpos = |name: &str| skeleton.bone(name).map_or(Vec3::ZERO, |b| b.world_position);

    let shoulder = bpos("RightShoulder");
    let elbow = bpos("RightSkeletalArm_1");
    let forearm_mid = bpos("RightSkeletalArm_2");
    let wrist = bpos("RightSkeletalArm_3");
    let palm = bpos("RightSkeletalArm_4");

    // 1. Exposed upper humerus bone shaft emerging cleanly from inside the charred rotator cuff!
    mesh.append_tapered_rod(
        shoulder + Vec3::new(-0.04, -0.10, 0.01),
        elbow,
        0.054,
        0.044,
        12,
        0.92,
    );
    // Double-lobed elbow condyle knuckles.
    mesh.append_sphere(
        elbow + Vec3::new(-0.034, 0.01, 0.0),
        0.048,
        0.044,
        0.046,
        9,
        12,
    );
    mesh.append_sphere(
        elbow + Vec3::new(0.034, -0.01, -0.015),
        0.044,
        0.042,
        0.044,
        9,
        12,
    );

    // 2. Twin separated parallel Radius & Ulna bone struts (iconic open gap between bones!).
    let ulna_off = Vec3::new(-0.042, 0.0, -0.022);
    let radius_off = Vec3::new(0.040, 0.0, 0.032);
    mesh.append_tapered_rod(
        elbow + ulna_off,
        wrist + ulna_off * 0.65,
        0.030,
        0.024,
        10,
        0.82,
    );
    mesh.append_tapered_rod(
        elbow + radius_off,
        wrist + radius_off * 0.65,
        0.026,
        0.022,
        10,
        0.82,
    );
    // Fine ossified interosseous sinew strut.
    mesh.append_tapered_rod(
        forearm_mid + ulna_off * 0.82,
        forearm_mid + radius_off * 0.82 + Vec3::new(0.0, 0.045, 0.0),
        0.011,
        0.009,
        8,
        0.0,
    );

    // 3. Solid bony carpal wrist cluster bridging cleanly into the metacarpal palm hub!
    mesh.append_sphere(wrist, 0.056, 0.044, 0.050, 9, 12);
    mesh.append_tapered_rod(wrist, palm, 0.048, 0.052, 10, 0.35);
    mesh.append_sphere(palm, 0.054, 0.042, 0.052, 9, 12);

    // 4. Articulated skeletal finger bones leading into hooked claw tips.
    for ci in 0..4 {
        let j0 = bpos(&format!("SkeletalClaw{ci}_0"));
        let j1 = bpos(&format!("SkeletalClaw{ci}_1"));
        let j2 = bpos(&format!("SkeletalClaw{ci}_2"));

        mesh.append_tapered_rod(palm, j0, 0.023, 0.018, 9, 0.72);
        mesh.append_sphere(j0, 0.025, 0.023, 0.025, 8, 10);
        mesh.append_tapered_rod(j0, j1, 0.018, 0.014, 8, 0.68);
        mesh.append_sphere(j1, 0.021, 0.020, 0.021, 8, 10);
        mesh.append_tapered_rod(j1, j2, 0.014, 0.009, 8, 0.42);
        mesh.append_sphere(j2, 0.015, 0.015, 0.015, 7, 9);
    }

    mesh
}

/// Builds the wrapped heavy forged iron chains tightly hugging the muscular left forearm (`+X`)
/// AND the dangling iron belt chains + iron waist rings around the skull belt buckle.
fn build_iron_chains_mesh() -> (RawTriMesh, RawTriMesh) {
    let mut forearm_chains = RawTriMesh::new();
    let elbow = Vec3::new(0.74, 1.38, 0.08);
    let wrist = Vec3::new(0.77, 0.96, 0.24);
    let arm_axis = (wrist - elbow).normalize();
    let arm_u = arm_axis.cross(Vec3::Z).normalize_or(Vec3::X);
    let arm_v = arm_axis.cross(arm_u).normalize_or(Vec3::Z);

    // 4 tight diagonal forged iron chain coils hugging the oversized forearm contour!
    for coil in 0..4 {
        let t_base = 0.24 + coil as f32 * 0.185;
        let ring_r = (0.175 - t_base * 0.045) + 0.004;
        let links = 16_u32;
        for li in 0..links {
            let f = li as f32 / links as f32;
            let ang = f * TAU + coil as f32 * 0.38;
            let t = t_base + (ang.sin() * 0.026);
            let center_axis = elbow.lerp(wrist, t);
            let radial = arm_u * ang.cos() + arm_v * ang.sin();
            let tangent = (-arm_u * ang.sin() + arm_v * ang.cos()).normalize();
            let link_pos = center_axis + radial * ring_r;
            let link_normal = if li % 2 == 0 {
                radial
            } else {
                radial.cross(tangent).normalize_or(arm_axis)
            };
            forearm_chains.append_chain_link(
                link_pos,
                link_normal,
                [0.034, 0.022],
                0.0095,
                [12, 7],
            );
        }
    }

    let mut belt_chains = RawTriMesh::new();
    // Vertical hanging iron chain descending down the front of the crimson loincloth.
    let chain_top = Vec3::new(-0.04, 0.93, 0.34);
    for li in 0..10 {
        let pos = chain_top + Vec3::new((li as f32 * 0.3).sin() * 0.012, -li as f32 * 0.050, 0.015);
        let normal = if li % 2 == 0 { Vec3::Z } else { Vec3::X };
        belt_chains.append_chain_link(pos, normal, [0.032, 0.022], 0.009, [12, 7]);
    }
    // Secondary shorter chain + heavy iron belt ring dangling beside the skull buckle.
    let ring_top = Vec3::new(0.11, 0.98, 0.31);
    for li in 0..4 {
        let pos = ring_top + Vec3::new(0.01, -li as f32 * 0.040, 0.015);
        let normal = if li % 2 == 0 { Vec3::Z } else { Vec3::X };
        belt_chains.append_chain_link(pos, normal, [0.025, 0.017], 0.0075, [10, 6]);
    }
    belt_chains.append_chain_link(
        Vec3::new(0.12, 0.78, 0.33),
        Vec3::new(0.15, 0.05, 0.98).normalize(),
        [0.056, 0.056],
        0.012,
        [16, 8],
    );
    // Waist belt chain links circling the hips beside the skull buckle.
    let belt_links = 22_u32;
    for bi in 0..belt_links {
        let ang = (bi as f32 / belt_links as f32) * TAU;
        let bx = ang.sin() * 0.34;
        let bz = ang.cos() * 0.26;
        if bz > 0.20 && bx > -0.22 && bx < 0.08 {
            continue;
        }
        let pos = Vec3::new(bx, 1.03, bz);
        let normal = Vec3::new(bx, 0.0, bz).normalize_or(Vec3::Z);
        belt_chains.append_chain_link(pos, normal, [0.042, 0.026], 0.011, [10, 6]);
    }

    (forearm_chains, belt_chains)
}

/// Builds the colossal diagonal skull-encrusted warhammer held by the clenched left hand:
/// - Long forged dark-iron haft passing cleanly through the left fist `(0.76, 0.87, 0.30)`
/// - Heavy iron pommel + dangling 4-link pommel chain at upper-right
/// - Massive cylindrical stone/iron hammerhead resting cleanly on the studio floor (`y >= 0.01`)
/// - 5 miniature SDF-sculpted skulls with dark recessed eye cavities embossed across the hammerhead!
fn build_skull_warhammer_meshes() -> (RawTriMesh, RawTriMesh, RawTriMesh) {
    let mut iron_mesh = RawTriMesh::new();
    let mut skull_emboss_mesh = RawTriMesh::new();
    let mut skull_socket_mesh = RawTriMesh::new();

    let pommel = Vec3::new(1.06, 1.10, 0.38);
    let grip = Vec3::new(0.76, 0.87, 0.30);
    let head_center = Vec3::new(-0.18, 0.27, 0.38);

    iron_mesh.append_tapered_rod(pommel, grip, 0.036, 0.042, 14, 0.0);
    iron_mesh.append_tapered_rod(grip, head_center, 0.042, 0.048, 14, 0.0);

    let shaft_dir = (head_center - pommel).normalize();
    for &(frac, r_band, len_band) in &[
        (0.02, 0.060, 0.075),
        (0.14, 0.050, 0.040),
        (0.46, 0.056, 0.065),
        (0.76, 0.064, 0.070),
    ] {
        let p0 = pommel.lerp(head_center, frac) - shaft_dir * (len_band * 0.5);
        let p1 = p0 + shaft_dir * len_band;
        iron_mesh.append_tapered_rod(p0, p1, r_band, r_band * 1.04, 14, 0.0);
    }

    for li in 0..4 {
        let pos = pommel + Vec3::new(0.05, -0.05 - li as f32 * 0.046, 0.0);
        let normal = if li % 2 == 0 { Vec3::Z } else { Vec3::X };
        iron_mesh.append_chain_link(pos, normal, [0.025, 0.017], 0.008, [10, 6]);
    }

    let head_axis = Vec3::new(-0.62, 0.76, -0.18).normalize();
    let half_len = 0.24_f32;
    let face_a = head_center + head_axis * half_len;
    let face_b = head_center - head_axis * half_len;

    iron_mesh.append_tapered_rod(
        head_center + head_axis * 0.13,
        head_center - head_axis * 0.13,
        0.180,
        0.180,
        18,
        0.0,
    );
    iron_mesh.append_tapered_rod(
        head_center + head_axis * 0.12,
        head_center + head_axis * 0.20,
        0.202,
        0.192,
        18,
        0.0,
    );
    iron_mesh.append_tapered_rod(
        head_center + head_axis * 0.19,
        face_a,
        0.185,
        0.162,
        18,
        0.0,
    );
    iron_mesh.append_tapered_rod(
        head_center - head_axis * 0.12,
        head_center - head_axis * 0.20,
        0.202,
        0.192,
        18,
        0.0,
    );
    iron_mesh.append_tapered_rod(
        head_center - head_axis * 0.19,
        face_b,
        0.185,
        0.162,
        18,
        0.0,
    );

    let (mini_skull, mini_sockets) = build_sdf_skull_with_sockets(0.58, 0.016);
    let head_u = head_axis.cross(Vec3::Z).normalize_or(Vec3::X);
    let head_front = head_u.cross(head_axis).normalize_or(Vec3::Z);
    let front_dir = if head_front.z >= 0.0 {
        head_front
    } else {
        -head_front
    };

    let skull_placements: [(f32, f32, f32); 5] = [
        (0.00, 0.00, 0.0),
        (0.065, 0.72, 0.35),
        (-0.065, -0.72, -0.35),
        (0.055, -0.68, -0.25),
        (-0.055, 0.68, 0.25),
    ];
    for &(axial, azimuth, roll) in &skull_placements {
        let out_dir = (front_dir * azimuth.cos() + head_u * azimuth.sin()).normalize();
        let pos = head_center + head_axis * axial + out_dir * 0.162;
        let rot = Quat::from_rotation_arc(Vec3::Z, out_dir) * Quat::from_rotation_z(roll);
        skull_emboss_mesh.append_extracted(&mini_skull, pos, rot);
        let base = skull_socket_mesh.positions.len() as u32;
        for (&sp, &uv) in mini_sockets.positions.iter().zip(mini_sockets.uvs.iter()) {
            skull_socket_mesh.positions.push(pos + rot * sp);
            skull_socket_mesh.uvs.push(uv);
        }
        for &idx in &mini_sockets.indices {
            skull_socket_mesh.indices.push(base + idx);
        }
    }

    (iron_mesh, skull_emboss_mesh, skull_socket_mesh)
}

/// Simulates the two-layer tattered dark-fantasy loincloth (50 frames PBD over pelvis & thigh
/// capsule colliders).
fn simulate_brute_loincloths() -> (ClothSimulator, ClothSimulator) {
    let colliders = vec![
        ClothCollider::Sphere {
            center: Vec3::new(0.0, 1.02, 0.02),
            extent: 0.30,
        },
        ClothCollider::Capsule {
            start: Vec3::new(0.24, 1.00, 0.03),
            end: Vec3::new(0.34, 0.48, 0.09),
            thickness: 0.20,
        },
        ClothCollider::Capsule {
            start: Vec3::new(-0.24, 1.00, -0.02),
            end: Vec3::new(-0.37, 0.48, -0.04),
            thickness: 0.19,
        },
    ];

    let sim_cfg = ClothSimConfig {
        gravity: Vec3::new(0.0, -9.81, 0.0),
        wind: Vec3::new(-0.45, -0.25, 0.55),
        damping: 0.978,
        constraint_iterations: 8,
        bend_stiffness: 0.30,
        substeps: 3,
    };

    // Panel 1: Tattered Blood-Crimson Center-Front Drape hanging beneath the skull belt buckle.
    let c_cols = 10_u32;
    let c_rows = 14_u32;
    let mut crimson = ClothSimulator::grid(
        c_cols,
        c_rows,
        [0.44, 0.64],
        Vec3::new(-0.27, 0.97, 0.28),
        false,
    );
    for c in 0..c_cols as usize {
        let u = c as f32 / (c_cols - 1) as f32;
        let x = -0.26 + 0.42 * u;
        let z = 0.295 + (1.0 - (2.0 * u - 1.0).powi(2)) * 0.038;
        crimson.pin_vertex(c, Vec3::new(x, 0.97, z));
    }
    for _ in 0..50 {
        crimson.step(1.0 / 60.0, &sim_cfg, &colliders);
    }

    // Panel 2: Charcoal-Black Ragged Flank & Skirt Panel wrapping around the waist & left thigh.
    let k_cols = 14_u32;
    let k_rows = 14_u32;
    let mut charcoal = ClothSimulator::grid(
        k_cols,
        k_rows,
        [0.86, 0.66],
        Vec3::new(-0.14, 1.00, 0.24),
        false,
    );
    for c in 0..k_cols as usize {
        let u = c as f32 / (k_cols - 1) as f32;
        let ang = -0.22 + u * 2.08;
        let x = ang.sin() * 0.40;
        let z = ang.cos() * 0.30;
        charcoal.pin_vertex(c, Vec3::new(x, 1.00, z));
    }
    let sim_cfg_skirt = ClothSimConfig {
        wind: Vec3::new(0.40, -0.30, 0.45),
        ..sim_cfg
    };
    for _ in 0..50 {
        charcoal.step(1.0 / 60.0, &sim_cfg_skirt, &colliders);
    }

    (crimson, charcoal)
}

fn append_tattered_cloth_to_character(
    character: &mut Character,
    cloth: &ClothSimulator,
    cloth_material: Material,
    tatter_seed: f32,
) {
    let mat_slot = character.materials.len();
    character.materials.push(cloth_material);

    let pelvis = character
        .rig
        .find("Pelvis")
        .or_else(|| character.rig.bones().next().map(|(id, _)| id))
        .expect("brute rig has Pelvis");
    let left_hip = character.rig.find("LeftHip").unwrap_or(pelvis);
    let right_hip = character.rig.find("RightHip").unwrap_or(pelvis);

    let positions = cloth.positions();
    let uvs = cloth.uvs();
    let (cols, rows) = cloth.dimensions();

    let mut point_ids = Vec::with_capacity(positions.len());
    for (idx, &raw_pos) in positions.iter().enumerate() {
        let row = idx / cols as usize;
        let col = idx % cols as usize;
        let v_frac = row as f32 / (rows.saturating_sub(1).max(1)) as f32;
        let u_frac = col as f32 / (cols.saturating_sub(1).max(1)) as f32;

        let mut pos = raw_pos;
        if v_frac > 0.65 {
            let tatter_w = ((v_frac - 0.65) / 0.35).powi(2);
            let jagged = ((u_frac * 19.0 + tatter_seed).sin() * 0.55
                + (u_frac * 37.0 + tatter_seed * 2.1).cos() * 0.45)
                * 0.085;
            pos.y += jagged * tatter_w;
        }

        let weights = if pos.x > 0.14 && v_frac > 0.30 {
            Weights::new([(pelvis, 0.55), (left_hip, 0.45)])
        } else if pos.x < -0.14 && v_frac > 0.30 {
            Weights::new([(pelvis, 0.55), (right_hip, 0.45)])
        } else {
            Weights::of(pelvis)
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

fn assemble_brute_character(
    low_poly: &BakeTriMesh,
    flesh_maps: Maps,
    crimson_cloth: &ClothSimulator,
    crimson_maps: Maps,
    charcoal_cloth: &ClothSimulator,
    charcoal_maps: Maps,
) -> Result<Character, Box<dyn Error>> {
    let skeleton = build_brute_skeleton()?;

    let base_mesh = CreatureBaseMesh {
        positions: low_poly.positions.clone(),
        normals: low_poly.normals.clone(),
        uvs: low_poly.uvs.iter().map(|&[u, v]| Vec2::new(u, v)).collect(),
        indices: low_poly.indices.clone(),
        triangle_materials: vec![0; low_poly.triangle_count()],
    };

    // Slot 0: Baked 512x512 Ossified Brute Flesh + Charred Right Shoulder Necrosis (Stuff::Skin).
    let flesh_mat = CreatureMaterialSpec::new("OssifiedBruteFlesh", Color::WHITE, 1.0, 1.0)
        .with_stuff(Stuff::Skin)
        .with_maps(flesh_maps);

    // Slot 1: Weathered dark bone for towering shoulder horn, brow horns & shoulder spurs.
    let dark_horn_color = Color::rgb(0.45, 0.41, 0.35); // design-lint: Showcase palette colour.
    let dark_horn_mat = CreatureMaterialSpec::new("WeatheredHornBone", dark_horn_color, 0.50, 0.04)
        .with_stuff(Stuff::Plain);

    // Slot 2: Bleached aged ivory bone for exposed ribs, skeletal arm, claws & skull belt buckle.
    let bleached_bone_color = Color::rgb(0.68, 0.64, 0.55); // design-lint: Showcase palette colour.
    let bleached_bone_mat =
        CreatureMaterialSpec::new("BleachedOssuaryBone", bleached_bone_color, 0.48, 0.03)
            .with_stuff(Stuff::Plain);

    // Slot 3: Weathered forged dark gunmetal iron for forearm chains, hanging chain & warhammer.
    let dark_iron_color = Color::rgb(0.24, 0.235, 0.235); // design-lint: Showcase palette colour.
    let dark_iron_mat = CreatureMaterialSpec::new("ForgedDarkIron", dark_iron_color, 0.44, 0.72)
        .with_stuff(Stuff::Plain);

    // Slot 4: Weathered carved stone-bone for the warhammer's embossed miniature skulls.
    let hammer_skull_color = Color::rgb(0.46, 0.42, 0.37); // design-lint: Showcase palette colour.
    let hammer_skull_mat =
        CreatureMaterialSpec::new("CarvedWarhammerSkulls", hammer_skull_color, 0.54, 0.14)
            .with_stuff(Stuff::Plain);

    // Slot 5: Deep matte abyssal black for recessed skull orbital sockets, nasal cavities & dark hair.
    let socket_void_color = Color::rgb(0.025, 0.024, 0.028); // design-lint: Showcase palette colour.
    let socket_void_mat =
        CreatureMaterialSpec::new("SkullSocketShadow", socket_void_color, 0.94, 0.0)
            .with_stuff(Stuff::Plain);

    let mut builder = CreatureBuilder::new(skeleton.clone())
        .with_base_mesh(base_mesh)
        .with_skin_bind(SkinBindConfig {
            falloff_power: 3.0,
            max_influences: 4,
        })
        .with_material(flesh_mat)
        .with_material(dark_horn_mat)
        .with_material(bleached_bone_mat)
        .with_material(dark_iron_mat)
        .with_material(hammer_skull_mat)
        .with_material(socket_void_mat)
        // Towering Sweeping Right Shoulder Horn (viewer's left, curving outward-left & high up!).
        .with_attachment(AnatomyAttachment {
            name: "ToweringRightShoulderHorn".into(),
            attach_bone: "RightShoulder".into(),
            local_offset: Vec3::new(-0.10, 0.12, -0.02),
            local_rotation: Quat::from_rotation_y(-FRAC_PI_2)
                * Quat::from_rotation_x(0.82)
                * Quat::from_rotation_z(-0.12),
            material_slot: 1,
            kind: AnatomyKind::CurvedHorn {
                length: 0.90,
                base_thickness: 0.088,
                tip_thickness: 0.010,
                curl_angle_rad: -1.48,
                segments: 16,
                sides: 12,
            },
        })
        // Jagged smaller bone spurs jutting from the charred necrotic shoulder & upper back.
        .with_attachment(AnatomyAttachment {
            name: "CharredShoulderSpurA".into(),
            attach_bone: "RightShoulder".into(),
            local_offset: Vec3::new(0.08, 0.20, -0.06),
            local_rotation: Quat::from_rotation_z(0.55) * Quat::from_rotation_x(-0.28),
            material_slot: 1,
            kind: AnatomyKind::TailSpike {
                length: 0.20,
                base_width: 0.056,
                sides: 6,
            },
        })
        .with_attachment(AnatomyAttachment {
            name: "CharredShoulderSpurB".into(),
            attach_bone: "RightShoulder".into(),
            local_offset: Vec3::new(-0.14, -0.02, 0.02),
            local_rotation: Quat::from_rotation_z(1.22) * Quat::from_rotation_x(0.15),
            material_slot: 1,
            kind: AnatomyKind::TailSpike {
                length: 0.16,
                base_width: 0.044,
                sides: 6,
            },
        })
        // Twin curved brow horns sweeping outward & sharply upward from the gaunt skull!
        .with_attachment(AnatomyAttachment {
            name: "RightBrowHorn".into(),
            attach_bone: "Head".into(),
            local_offset: Vec3::new(-0.088, 0.095, 0.048),
            local_rotation: Quat::from_rotation_y(-FRAC_PI_2) * Quat::from_rotation_x(1.06),
            material_slot: 1,
            kind: AnatomyKind::CurvedHorn {
                length: 0.28,
                base_thickness: 0.028,
                tip_thickness: 0.004,
                curl_angle_rad: -1.16,
                segments: 10,
                sides: 9,
            },
        })
        .with_attachment(AnatomyAttachment {
            name: "LeftBrowHorn".into(),
            attach_bone: "Head".into(),
            local_offset: Vec3::new(0.088, 0.095, 0.048),
            local_rotation: Quat::from_rotation_y(FRAC_PI_2) * Quat::from_rotation_x(1.06),
            material_slot: 1,
            kind: AnatomyKind::CurvedHorn {
                length: 0.28,
                base_thickness: 0.028,
                tip_thickness: 0.004,
                curl_angle_rad: -1.16,
                segments: 10,
                sides: 9,
            },
        })
        // Pose-Space Deformation (PSD) corrective morph targets.
        .with_corrective_shape(CorrectiveShapeSpec {
            name: "PSD_LeftBicep_Flex".into(),
            driven_bone: "LeftElbow".into(),
            trigger_axis: Vec3::X,
            trigger_angle_rad: -1.25,
            bulge_direction: Vec3::new(-0.25, 0.35, 0.90).normalize(),
            bulge_amplitude: 0.058,
            influence_extent: 0.42,
        })
        .with_corrective_shape(CorrectiveShapeSpec {
            name: "PSD_RightShoulder_Raise".into(),
            driven_bone: "RightShoulder".into(),
            trigger_axis: Vec3::Z,
            trigger_angle_rad: -0.95,
            bulge_direction: Vec3::new(-0.35, 0.90, 0.25).normalize(),
            bulge_amplitude: 0.048,
            influence_extent: 0.44,
        });

    // 4 wicked hooked skeletal finger claws attached to the tips of SkeletalClaw0..3!
    let claw_specs: [(&str, f32, f32, Quat); 4] = [
        (
            "SkeletalClaw0_2",
            0.21,
            0.017,
            Quat::from_rotation_z(PI + 0.22) * Quat::from_rotation_y(0.35),
        ),
        (
            "SkeletalClaw1_2",
            0.24,
            0.018,
            Quat::from_rotation_z(PI + 0.14) * Quat::from_rotation_y(0.22),
        ),
        (
            "SkeletalClaw2_2",
            0.22,
            0.017,
            Quat::from_rotation_z(PI + 0.08) * Quat::from_rotation_y(0.10),
        ),
        (
            "SkeletalClaw3_2",
            0.18,
            0.016,
            Quat::from_rotation_z(PI - 0.12) * Quat::from_rotation_y(-0.20),
        ),
    ];
    for (idx, (bone, length, thick, rot)) in claw_specs.into_iter().enumerate() {
        builder = builder.with_attachment(AnatomyAttachment {
            name: format!("SkeletalFingerClawTip_{idx}"),
            attach_bone: bone.into(),
            local_offset: Vec3::ZERO,
            local_rotation: rot,
            material_slot: 2,
            kind: AnatomyKind::Claw {
                length,
                base_thickness: thick,
                hook_angle_rad: 0.92,
                segments: 7,
                sides: 8,
            },
        });
    }

    let mut character = builder.build()?;

    // 1. Append protruding 3D Exposed Bleached-Bone Sternum & Ribcage Arches across the chest!
    let ribcage_mesh = build_exposed_ribcage_mesh();
    append_raw_mesh_to_character(&mut character, &ribcage_mesh, 2, &["Spine1", "Spine2"]);

    // 2. Append the elongated skeletal bone right arm (humerus + twin radius/ulna + phalanges).
    let skeletal_arm = build_skeletal_right_arm_mesh(&skeleton);
    append_raw_mesh_to_character(
        &mut character,
        &skeletal_arm,
        2, // BleachedOssuaryBone
        &[
            "RightShoulder",
            "RightSkeletalArm_0",
            "RightSkeletalArm_1",
            "RightSkeletalArm_2",
            "RightSkeletalArm_3",
            "RightSkeletalArm_4",
            "SkeletalClaw0_0",
            "SkeletalClaw0_1",
            "SkeletalClaw1_0",
            "SkeletalClaw1_1",
            "SkeletalClaw2_0",
            "SkeletalClaw2_1",
            "SkeletalClaw3_0",
            "SkeletalClaw3_1",
        ],
    );

    // 3. Append the Oversized Sculpted Hollow-Eyed Skull Belt Buckle at waist front-right!
    let (belt_skull_extracted, belt_skull_sockets_local) =
        build_sdf_skull_with_sockets(1.48, 0.014);
    let buckle_pos = Vec3::new(-0.08, 1.05, 0.29);
    let buckle_rot = Quat::from_rotation_y(-0.14) * Quat::from_rotation_x(0.08);
    let mut belt_skull_mesh = RawTriMesh::new();
    belt_skull_mesh.append_extracted(&belt_skull_extracted, buckle_pos, buckle_rot);
    append_raw_mesh_to_character(&mut character, &belt_skull_mesh, 2, &["Pelvis"]);

    let mut belt_sockets_world = RawTriMesh::new();
    for (&sp, &uv) in belt_skull_sockets_local
        .positions
        .iter()
        .zip(belt_skull_sockets_local.uvs.iter())
    {
        belt_sockets_world
            .positions
            .push(buckle_pos + buckle_rot * sp);
        belt_sockets_world.uvs.push(uv);
    }
    belt_sockets_world.indices = belt_skull_sockets_local.indices;
    append_raw_mesh_to_character(&mut character, &belt_sockets_world, 5, &["Pelvis"]);

    // 4. Append Forearm Wrapped Forged Iron Chains + Hanging Belt Chains & Iron Rings.
    let (forearm_chains, belt_chains) = build_iron_chains_mesh();
    append_raw_mesh_to_character(
        &mut character,
        &forearm_chains,
        3, // ForgedDarkIron
        &["LeftElbow", "LeftWrist"],
    );
    append_raw_mesh_to_character(&mut character, &belt_chains, 3, &["Pelvis"]);

    // 5. Append the Massive Diagonal Skull-Encrusted Warhammer held by LeftHand!
    let (hammer_iron, hammer_skulls, hammer_sockets) = build_skull_warhammer_meshes();
    append_raw_mesh_to_character(&mut character, &hammer_iron, 3, &["LeftHand"]);
    append_raw_mesh_to_character(&mut character, &hammer_skulls, 4, &["LeftHand"]);
    append_raw_mesh_to_character(&mut character, &hammer_sockets, 5, &["LeftHand"]);

    // 6. Append dark recessed eye-socket shadows + Glowing Crimson Right Eye!
    let mut face_sockets = RawTriMesh::new();
    // Recessed pitch-black shadow cavities tucked deeply inside the carved skull orbitals.
    face_sockets.append_sphere(Vec3::new(-0.056, 2.205, 0.324), 0.024, 0.020, 0.018, 8, 10);
    face_sockets.append_sphere(Vec3::new(0.056, 2.205, 0.324), 0.024, 0.020, 0.018, 8, 10);
    face_sockets.append_sphere(Vec3::new(0.0, 2.155, 0.346), 0.012, 0.015, 0.010, 7, 9);
    // Ragged dark necrotic sinew/hair locks framing the sides of the gaunt neck!
    for side in [1.0_f32, -1.0_f32] {
        face_sockets.append_curved_bone_arch(
            [
                Vec3::new(0.115 * side, 2.22, 0.19),
                Vec3::new(0.165 * side, 2.08, 0.16),
                Vec3::new(0.22 * side, 1.94, 0.19),
            ],
            [0.026, 0.008],
            8,
            7,
        );
        face_sockets.append_curved_bone_arch(
            [
                Vec3::new(0.105 * side, 2.18, 0.14),
                Vec3::new(0.175 * side, 2.04, 0.11),
                Vec3::new(0.26 * side, 1.92, 0.12),
            ],
            [0.024, 0.007],
            8,
            7,
        );
    }
    append_raw_mesh_to_character(&mut character, &face_sockets, 5, &["Head", "Neck"]);

    let eye_mat_slot = character.materials.len();
    let mut crimson_eye_mat = Material::new(
        "GlowingCrimsonEye",
        Color::rgb(1.0, 0.12, 0.06), // design-lint: Showcase palette colour.
    );
    crimson_eye_mat.roughness = 0.06;
    crimson_eye_mat.metallic = 0.0;
    crimson_eye_mat.glow = Color::rgb(5.2, 0.24, 0.10); // design-lint: Showcase palette colour.
    crimson_eye_mat.stuff = Stuff::Eye;
    character.materials.push(crimson_eye_mat);

    let mut eye_mesh = RawTriMesh::new();
    eye_mesh.append_sphere(Vec3::new(-0.056, 2.205, 0.352), 0.013, 0.013, 0.013, 10, 14);
    append_raw_mesh_to_character(&mut character, &eye_mesh, eye_mat_slot, &["Head"]);

    // 7. Append layered tattered Blood-Crimson & Charcoal PBD Loincloth panels (Stuff::Cloth).
    let mut crimson_mat = Material::new("TatteredCrimsonLoincloth", Color::WHITE);
    crimson_mat.roughness = 1.0;
    crimson_mat.metallic = 1.0;
    crimson_mat.two_sided = true;
    crimson_mat.stuff = Stuff::Cloth;
    crimson_mat.maps = crimson_maps;
    append_tattered_cloth_to_character(&mut character, crimson_cloth, crimson_mat, 1.3);

    let mut charcoal_mat = Material::new("TatteredCharcoalSkirt", Color::WHITE);
    charcoal_mat.roughness = 1.0;
    charcoal_mat.metallic = 1.0;
    charcoal_mat.two_sided = true;
    charcoal_mat.stuff = Stuff::Cloth;
    charcoal_mat.maps = charcoal_maps;
    append_tattered_cloth_to_character(&mut character, charcoal_cloth, charcoal_mat, 4.7);

    Ok(character)
}

// ---------------------------------------------------------------------------
// Headless Vulkan Moody Dark-Charcoal Gallery Studio (matching photo-1.png)
// ---------------------------------------------------------------------------

fn build_studio_scene(brute_model: Arc<Model>) -> Result<Scene3d, Box<dyn Error>> {
    let mut project = Project::default();
    project
        .add_model(
            brute_model,
            "OssifiedBruteBoss",
            Vec3::new(0.0, FLOOR_TOP_Y, 0.0),
        )
        .map_err(|e| format!("failed to add brute model to project: {e:?}"))?;

    let mut scene = project.document().scene(0.0, OrbitCamera::default());

    // Star-free, cloud-free moody dark-charcoal studio gallery sweep matching photo-1.png!
    let mut sky = Sky::new(SkyKind::Sunset);
    sky.top = Color::rgb(0.092, 0.096, 0.100); // design-lint: Showcase palette colour.
    sky.horizon = Color::rgb(0.185, 0.190, 0.194); // design-lint: Showcase palette colour.
    sky.ground = Color::rgb(0.075, 0.078, 0.082); // design-lint: Showcase palette colour.
    sky.fog = 0.24;
    scene.sky = Some(sky);

    // Soft overhead-left studio directional key light sculpting every muscle ridge & rib arch.
    scene.light = Light {
        toward: Vec3::new(-0.46, 0.78, 0.44).normalize(),
        color: Color::rgb(0.96, 0.94, 0.90), // design-lint: Showcase palette colour.
        intensity: 1.34,
        ambient: 0.25,
        softness: 0.055,
    };

    // Overhead-left studio softbox + cool rim lights carving silhouette + gentle front bounce.
    let key_softbox = LocalLight::area(
        Vec3::new(-2.1, 3.8, 2.4),
        Vec3::new(0.75, 0.0, 0.65).normalize(),
        Vec3::new(-0.35, 0.85, 0.38).normalize(),
        2.8,
        2.4,
        Color::rgb(0.98, 0.95, 0.90), // design-lint: Showcase palette colour.
        9.4,
        14.0,
    );
    let right_rim_origin = Vec3::new(2.9, 2.55, -2.1);
    let right_rim = LocalLight::spot(
        right_rim_origin,
        Vec3::new(0.25, 1.45, 0.10) - right_rim_origin,
        Color::rgb(0.62, 0.76, 0.92), // design-lint: Showcase palette colour.
        18.0,
        14.0,
        0.42,
        0.88,
    );
    let left_horn_rim_origin = Vec3::new(-2.9, 2.65, -2.0);
    let left_horn_rim = LocalLight::spot(
        left_horn_rim_origin,
        Vec3::new(-0.35, 1.65, 0.05) - left_horn_rim_origin,
        Color::rgb(0.64, 0.76, 0.90), // design-lint: Showcase palette colour.
        15.0,
        14.0,
        0.44,
        0.92,
    );
    let subtle_under_bounce = LocalLight::point(
        Vec3::new(0.25, 0.58, 2.15),
        Color::rgb(0.86, 0.78, 0.70), // design-lint: Showcase palette colour.
        3.6,
        9.0,
    )
    .without_shadows();

    scene.lights = vec![key_softbox, right_rim, left_horn_rim, subtle_under_bounce];

    scene.floor = Floor::None;
    scene.ao_strength = 0.85;
    scene.ssr_strength = 0.14;
    scene.exposure = 0.16;
    scene.post = PostProcess::cinematic();

    // Seamless matte dark-charcoal studio gallery floor disc catching grounded contact shadows.
    scene.cubes.push(Cube {
        shape: Shape::Cylinder,
        position: Vec3::new(0.0, FLOOR_TOP_Y - 0.02, 0.0),
        scale: Vec3::new(14.0, 0.04, 14.0),
        color: Color::rgb(0.095, 0.098, 0.102), // design-lint: Showcase palette colour.
        look: Look {
            metallic: 0.04,
            roughness: Some(0.78),
            shine: 0.18,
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
// 04_brute_512_maps_sheet.png: Crisp 1024x560 8-Map Contact Sheet
// ---------------------------------------------------------------------------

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
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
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
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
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
    flesh_pbr: &BakedPbrMaps,
    combined_normals: &[u8],
    cloth_pbr: &BakedPbrMaps,
    out_path: &Path,
) -> Result<usize, Box<dyn Error>> {
    let sheet_w = 1024_u32;
    let sheet_h = 560_u32;
    let tile_size = 236_u32;
    let margin_x = 16_u32;
    let spacing_x = 16_u32;

    let mut sheet = ContactSheetCanvas::new(sheet_w, sheet_h, [18, 19, 22]);

    let curvature_rgba = BakedMeshMaps::grayscale_rgba8(&baked.curvature);
    let ao_rgba = BakedMeshMaps::grayscale_rgba8(&baked.ambient_occlusion);
    let thickness_rgba = BakedMeshMaps::grayscale_rgba8(&baked.thickness);
    let height_rgba = BakedMeshMaps::grayscale_rgba8(&baked.height_field);

    let tiles = [
        SheetTile {
            label: "ALBEDO + CHARRED ROT 512",
            rgba: &flesh_pbr.albedo_rgba8,
            src_w: flesh_pbr.width,
            src_h: flesh_pbr.height,
            accent: [218, 212, 200],
        },
        SheetTile {
            label: "CURVATURE (HIGH-TO-LOW)",
            rgba: &curvature_rgba,
            src_w: baked.width,
            src_h: baked.height,
            accent: [210, 194, 162],
        },
        SheetTile {
            label: "AMBIENT OCCLUSION",
            rgba: &ao_rgba,
            src_w: baked.width,
            src_h: baked.height,
            accent: [182, 196, 210],
        },
        SheetTile {
            label: "TANGENT NORMAL (BLENDED)",
            rgba: combined_normals,
            src_w: baked.width,
            src_h: baked.height,
            accent: [142, 158, 246],
        },
        SheetTile {
            label: "THICKNESS (SUBSURFACE)",
            rgba: &thickness_rgba,
            src_w: baked.width,
            src_h: baked.height,
            accent: [224, 142, 118],
        },
        SheetTile {
            label: "ROUGHNESS / METALLIC",
            rgba: &flesh_pbr.metallic_roughness_rgba8,
            src_w: flesh_pbr.width,
            src_h: flesh_pbr.height,
            accent: [128, 206, 174],
        },
        SheetTile {
            label: "HEIGHT RELIEF",
            rgba: &height_rgba,
            src_w: baked.width,
            src_h: baked.height,
            accent: [186, 188, 196],
        },
        SheetTile {
            label: "LOINCLOTH WEAVE (256)",
            rgba: &cloth_pbr.albedo_rgba8,
            src_w: cloth_pbr.width,
            src_h: cloth_pbr.height,
            accent: [216, 108, 102],
        },
    ];

    let row_y = [32_u32, 304_u32];
    for (idx, tile) in tiles.iter().enumerate() {
        let col = (idx % 4) as u32;
        let row = idx / 4;
        let x = margin_x + col * (tile_size + spacing_x);
        let y = row_y[row];

        sheet.draw_label(x, y - 14, tile.label, tile.accent);
        sheet.blit_tile(x, y, tile_size, tile, [54, 58, 66]);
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
// Main Pipeline Execution & Headless Vulkan Boss Studio Export
// ---------------------------------------------------------------------------

fn main() -> Result<(), Box<dyn Error>> {
    let opts = parse_args()?;
    std::fs::create_dir_all(&opts.out_dir)?;
    let t_total = Instant::now();

    println!("=== THE OSSIFIED BRUTE: High-Density Sculpt, Asymmetric Rig & Cloth Showcase ===");

    // Stage 1: High-Density Asymmetric SDF Sculpt (voxel_size 0.040) + Multires Muscle/Rib/Scar Detail.
    let t_stage = Instant::now();
    let sdf_field = build_brute_sdf();
    let mut sdf_grid = SparseSdfGrid::sample_from_field(&sdf_field, 0.040, 2.5);
    sdf_grid.smooth_narrow_band(1, 0.35);
    let extracted = extract_surface_mesh(&sdf_grid, Some(&sdf_field));
    let mut high_poly = BakeTriMesh::from_extracted(&extracted);
    apply_multires_muscle_scar_detail(&mut high_poly);
    println!(
        "[Stage 1] High-Density SDF + Multires Sculpt: {} active chunks, {} verts, {} tris ({:.0}ms)",
        sdf_grid.active_chunk_count(),
        high_poly.vertex_count(),
        high_poly.triangle_count(),
        t_stage.elapsed().as_secs_f64() * 1000.0
    );

    // Stage 2: Guided Auto-Retopo (2400 tris, head 3.5x, ribcage 2.2x) + 512x512 UV Pack.
    let t_stage = Instant::now();
    let retopo = auto_retopologize(
        &high_poly,
        &RetopoConfig {
            target_triangle_count: 2400,
            guide_curves: vec![
                GuideCurve {
                    name: "sternum_rib_spine".into(),
                    points: vec![
                        Vec3::new(0.0, 2.25, 0.34),
                        Vec3::new(0.0, 2.08, 0.33),
                        Vec3::new(-0.04, 1.88, 0.33),
                        Vec3::new(-0.03, 1.65, 0.35),
                        Vec3::new(-0.02, 1.46, 0.33),
                    ],
                    influence_extent: 0.22,
                    weight: 2.0,
                },
                GuideCurve {
                    name: "jaw_brow_profile".into(),
                    points: vec![
                        Vec3::new(-0.10, 2.26, 0.33),
                        Vec3::new(0.0, 2.23, 0.36),
                        Vec3::new(0.10, 2.26, 0.33),
                        Vec3::new(0.09, 2.14, 0.32),
                        Vec3::new(0.0, 2.04, 0.33),
                        Vec3::new(-0.09, 2.14, 0.32),
                    ],
                    influence_extent: 0.14,
                    weight: 2.2,
                },
                GuideCurve {
                    name: "left_deltoid_collar".into(),
                    points: vec![
                        Vec3::new(0.08, 1.94, 0.20),
                        Vec3::new(0.42, 1.94, 0.14),
                        Vec3::new(0.66, 1.84, 0.08),
                    ],
                    influence_extent: 0.20,
                    weight: 1.4,
                },
            ],
            density_masks: vec![
                DensityMask {
                    center: Vec3::new(0.0, 2.18, 0.26),
                    extent: 0.34,
                    density_multiplier: 3.5,
                },
                DensityMask {
                    center: Vec3::new(0.0, 1.66, 0.26),
                    extent: 0.48,
                    density_multiplier: 2.2,
                },
                DensityMask {
                    center: Vec3::new(0.75, 0.96, 0.26),
                    extent: 0.28,
                    density_multiplier: 1.6,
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
            angle_threshold_deg: 70.0,
            gutter_px: 4,
            atlas_size: BAKE_SIZE,
            split_by_material: true,
        },
    )?;
    println!(
        "[Stage 2] Guided Retopo & UV: {} low-poly tris (mean dev {:.4}m, max {:.4}m), {} UV charts, {:.1}% pack efficiency ({:.0}ms)",
        unwrapped.mesh.triangle_count(),
        retopo.mean_surface_deviation,
        retopo.max_surface_deviation,
        unwrapped.charts.len(),
        unwrapped.packing_efficiency * 100.0,
        t_stage.elapsed().as_secs_f64() * 1000.0
    );

    // Stage 3: High-to-Low Ray Bake at 512x512 (AO 14spp, Thickness 6spp, Dilation 4px).
    let t_stage = Instant::now();
    let baked = bake_high_to_low(
        &high_poly,
        &unwrapped.mesh,
        &BakeConfig {
            width: BAKE_SIZE,
            height: BAKE_SIZE,
            cage_offset: 0.055,
            max_ray_distance: 0.28,
            ao_samples: 14,
            ao_max_distance: 1.05,
            thickness_samples: 6,
            thickness_max_distance: 0.36,
            dilation_px: 4,
        },
    )?;
    let covered = baked.coverage_mask.iter().filter(|&&c| c).count();
    let coverage_pct = (covered as f64 / (BAKE_SIZE * BAKE_SIZE) as f64) * 100.0;
    println!(
        "[Stage 3] High-to-Low Ray Bake: {}x{} (AO 14spp, Thickness 6spp, dilation 4px), {:.1}% raw UV coverage ({:.0}ms)",
        baked.width,
        baked.height,
        coverage_pct,
        t_stage.elapsed().as_secs_f64() * 1000.0
    );

    // Stage 4: Geometry-Aware PBR Material Stack + World-Position Charred Shoulder Corruption.
    let t_stage = Instant::now();
    let charred_shoulder_bitmap = build_charred_shoulder_bitmap(&baked)?;
    let ribcage_gore_bitmap = build_ribcage_gore_bitmap(&baked)?;

    let flesh_stack = MaterialStack::ossified_brute_flesh(
        LinearRgb::new(0.55, 0.53, 0.49),    // Pale ash-grey fibrous flesh
        LinearRgb::new(0.055, 0.044, 0.042), // Deep necrotic crevice darkening
        LinearRgb::new(0.84, 0.80, 0.72),    // Bleached bony rib & scar ridge highlights
        LinearRgb::new(0.24, 0.058, 0.050),  // Subtle venous blood undertone
    )
    .with_layer(
        MaterialLayer::new(
            "Ribcage Raw Sinew Gore",
            LayerSurface::solid(LinearRgb::new(0.24, 0.045, 0.038), 0.48, 0.0)
                .with_height(-0.14)
                .with_variation(0.14, 18.0, 953),
            SmartMask::Full,
        )
        .with_opacity(0.82)
        .with_blend_mode(StackBlendMode::Multiply)
        .with_custom_mask(ribcage_gore_bitmap),
    )
    .with_layer(
        MaterialLayer::new(
            "Charred Obsidian Right Shoulder",
            LayerSurface::solid(LinearRgb::new(0.044, 0.046, 0.054), 0.78, 0.05)
                .with_height(-0.22)
                .with_variation(0.18, 16.0, 967),
            SmartMask::Full,
        )
        .with_opacity(0.96)
        .with_custom_mask(charred_shoulder_bitmap),
    );

    let flesh_pbr = flesh_stack.bake(BAKE_SIZE, BAKE_SIZE, &baked.to_geometry_masks())?;
    let flesh_micro_normals = flesh_pbr.bake_normal_map();
    let flesh_combined_normals =
        blend_tangent_normals_rgba8(&baked.tangent_normal, &flesh_micro_normals);
    let flesh_ao_rgba = BakedMeshMaps::grayscale_rgba8(&baked.ambient_occlusion);

    let flesh_maps = Maps {
        color: Some(encode_rgba_png(
            BAKE_SIZE,
            BAKE_SIZE,
            flesh_pbr.albedo_rgba8.clone(),
        )?),
        bumps: Some(encode_rgba_png(
            BAKE_SIZE,
            BAKE_SIZE,
            flesh_combined_normals.clone(),
        )?),
        surface: Some(encode_rgba_png(
            BAKE_SIZE,
            BAKE_SIZE,
            flesh_pbr.metallic_roughness_rgba8.clone(),
        )?),
        shade: Some(encode_rgba_png(BAKE_SIZE, BAKE_SIZE, flesh_ao_rgba)?),
        glow: None,
    };

    // Stage 5a: 50-frame PBD Cloth Loincloth simulation + 256x256 tactical_woven_cloth PBR.
    let (crimson_cloth, charcoal_cloth) = simulate_brute_loincloths();

    let crimson_masks = build_cloth_geometry_masks(&crimson_cloth, CLOTH_TEX_SIZE);
    let crimson_stack = MaterialStack::tactical_woven_cloth(
        LinearRgb::new(0.44, 0.088, 0.078), // Rich weathered blood-crimson tattered weave
        LinearRgb::new(0.24, 0.095, 0.085), // Warm tattered warp/weft thread grain
        LinearRgb::new(0.065, 0.042, 0.042), // Ash/blood lower hem grime
    );
    let crimson_pbr = crimson_stack.bake(CLOTH_TEX_SIZE, CLOTH_TEX_SIZE, &crimson_masks)?;
    let crimson_maps = Maps {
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
        shade: Some(encode_rgba_png(
            CLOTH_TEX_SIZE,
            CLOTH_TEX_SIZE,
            BakedMeshMaps::grayscale_rgba8(&crimson_masks.ambient_occlusion),
        )?),
        glow: None,
    };

    let charcoal_masks = build_cloth_geometry_masks(&charcoal_cloth, CLOTH_TEX_SIZE);
    let charcoal_stack = MaterialStack::tactical_woven_cloth(
        LinearRgb::new(0.095, 0.098, 0.110), // Charcoal-slate ragged flank cloth
        LinearRgb::new(0.19, 0.175, 0.165),  // Frayed dusty weave threads
        LinearRgb::new(0.045, 0.042, 0.044), // Sooted lower hem grime
    );
    let charcoal_pbr = charcoal_stack.bake(CLOTH_TEX_SIZE, CLOTH_TEX_SIZE, &charcoal_masks)?;
    let charcoal_maps = Maps {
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
        shade: Some(encode_rgba_png(
            CLOTH_TEX_SIZE,
            CLOTH_TEX_SIZE,
            BakedMeshMaps::grayscale_rgba8(&charcoal_masks.ambient_occlusion),
        )?),
        glow: None,
    };

    println!(
        "[Stage 4] PBR Material Stacks: flesh+charred {}x{}, crimson & charcoal cloth {}x{} ({:.0}ms)",
        BAKE_SIZE,
        BAKE_SIZE,
        CLOTH_TEX_SIZE,
        CLOTH_TEX_SIZE,
        t_stage.elapsed().as_secs_f64() * 1000.0
    );

    // Stage 5b & 6: Asymmetric Rig, Modular Anatomy, Ribs, Skull Belt, Chains, Warhammer, Cloth & LODs.
    let t_stage = Instant::now();
    let character = assemble_brute_character(
        &unwrapped.mesh,
        flesh_maps,
        &crimson_cloth,
        crimson_maps,
        &charcoal_cloth,
        charcoal_maps,
    )?;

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
    let to_scene = |char_pos: Vec3| char_pos - model_floor + Vec3::new(0.0, FLOOR_TOP_Y, 0.0);

    let skin_input = character_to_skinned_mesh_input(&character);
    let lod_chain = SkinnedLodChain::generate(
        &skin_input,
        &[1.0, 0.55, 0.30],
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
    let brute_model = Arc::new(
        Model::read(glb_bytes)
            .map_err(|e| format!("ossified brute .glb failed Model::read: {e}"))?,
    );

    let lod_tris: Vec<usize> = lod_chain
        .levels()
        .iter()
        .map(|lvl| lvl.mesh.triangle_count())
        .collect();
    let cloth_tris = (crimson_cloth.indices().len() + charcoal_cloth.indices().len()) / 3;
    println!(
        "[Stage 5-6] Asymmetric Rig & Package: {} bones, {} morphs ({:?}), cloth {} tris, LOD tris {:?}, GLB {:.1} KB ({:.0}ms)",
        brute_model.bone_names().len(),
        brute_model.morph_names().len(),
        brute_model.morph_names(),
        cloth_tris,
        lod_tris,
        glb_kb,
        t_stage.elapsed().as_secs_f64() * 1000.0
    );

    // Stage 7: Headless Vulkan Dark-Charcoal Gallery Studio Rendering (4 PNGs).
    let t_render = Instant::now();
    let built_scene = build_studio_scene(Arc::clone(&brute_model))?;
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
        let bg = Color::rgb(0.08, 0.084, 0.09); // design-lint: Showcase palette colour.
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

    let full_target = to_scene(Vec3::new(0.02, 1.34, 0.08));
    let torso_target = to_scene(Vec3::new(-0.02, 1.60, 0.22));
    let skel_target = to_scene(Vec3::new(-0.18, 1.34, 0.08));

    // Shot 1: Hero Full-Body Front 3/4 Stance with balanced gallery headroom & grounded feet/hammer.
    let mut cam_hero = OrbitCamera::looking(
        full_target + Vec3::new(-0.58, 0.10, 5.45),
        full_target + Vec3::new(0.02, 0.02, 0.0),
    );
    cam_hero.fov_y = 0.56;
    let p1 = opts.out_dir.join("01_brute_hero_front_3q.png");
    let s1 = render_scene_shot(
        &mut exporter,
        &mut app,
        &shared,
        &ShotConfig {
            camera: cam_hero,
            view_mode: ViewMode::Lit,
            post: PostProcess::cinematic(),
            exposure: 0.16,
            width: opts.width,
            height: opts.height,
        },
        &p1,
    )?;

    // Shot 2: Tight Dramatic Close-Up framing Horned Head + Glowing Eye, Exposed 3D Ribs,
    // Charred Shoulder Horn & Complete Oversized Hollow-Eyed Skull Belt Buckle.
    let mut cam_closeup = OrbitCamera::looking(
        torso_target + Vec3::new(-0.48, 0.16, 3.18),
        torso_target + Vec3::new(0.0, 0.06, 0.02),
    );
    cam_closeup.fov_y = 0.56;
    let p2 = opts.out_dir.join("02_brute_closeup_torso_ribs_skull.png");
    let s2 = render_scene_shot(
        &mut exporter,
        &mut app,
        &shared,
        &ShotConfig {
            camera: cam_closeup,
            view_mode: ViewMode::Lit,
            post: PostProcess::cinematic(),
            exposure: 0.18,
            width: opts.width,
            height: opts.height,
        },
        &p2,
    )?;

    // Shot 3: Alternate 3/4 Normals Diagnostics framing entire Towering Horn, Elongated Skeletal
    // Bone Right Arm & Claws + Baked Muscle/Rib Normals across the 2.4k-tri game mesh.
    let mut cam_normals = OrbitCamera::looking(
        skel_target + Vec3::new(-2.85, 0.36, 4.45),
        skel_target + Vec3::new(0.04, 0.04, 0.02),
    );
    cam_normals.fov_y = 0.56;
    let p3 = opts.out_dir.join("03_brute_skeletal_arm_normals.png");
    let s3 = render_scene_shot(
        &mut exporter,
        &mut app,
        &shared,
        &ShotConfig {
            camera: cam_normals,
            view_mode: ViewMode::Normals,
            post: PostProcess::neutral(),
            exposure: 0.0,
            width: opts.width,
            height: opts.height,
        },
        &p3,
    )?;

    // Shot 4: Crisp 1024x560 8-Panel Baked 512x512 Textures Contact Sheet.
    let p4 = opts.out_dir.join("04_brute_512_maps_sheet.png");
    let s4 = write_baked_maps_contact_sheet(
        &baked,
        &flesh_pbr,
        &flesh_combined_normals,
        &crimson_pbr,
        &p4,
    )?;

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
