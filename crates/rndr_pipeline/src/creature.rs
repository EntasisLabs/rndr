//! Creature-specific anatomy, arbitrary skeleton templates, modular attachments,
//! pose-space corrective joint shapes (PSD), and deterministic PBD cloth simulation
//! compiling directly into [`rndr_character::Character`] (`.glb`) assets.
//!
//! Unlike fixed-topology humanoid generators, this module treats the skeleton,
//! surface attachments, corrective morphs, and cloth simulation as composable
//! data structures so arbitrary quadrupeds, winged dragons, serpentine creatures,
//! and asymmetric mechs export cleanly to `rndr_character::Character::to_glb()`
//! and parse through `rndr_motion::Model`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::f32::consts::{PI, TAU};

use glam::{Quat, Vec2, Vec3};
use rndr_character::{
    BoneId, Character, Corner, Material, Mesh, Motion, PointId, Rig, ShapeKey, Weights,
};
use rndr_core::Color;
use serde::{Deserialize, Serialize};

use crate::poly_edit::RenderTriMesh;
use crate::sdf_sculpt::ExtractedMesh;

// ---------------------------------------------------------------------------
// 1. Arbitrary Skeleton Templates & Asymmetric Limbs
// ---------------------------------------------------------------------------

/// Specification of a single joint in a [`SkeletonTemplate`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoneSpec {
    /// Unique name of this bone, used by parent references, attachments, and motions.
    pub name: String,
    /// Optional parent bone name. `None` indicates a root joint.
    pub parent: Option<String>,
    /// World-space bind-pose pivot position of this joint in metres (Y-up).
    pub world_position: Vec3,
}

impl BoneSpec {
    /// Creates a new bone specification.
    pub fn new(
        name: impl Into<String>,
        parent: Option<impl Into<String>>,
        world_position: Vec3,
    ) -> Self {
        Self {
            name: name.into(),
            parent: parent.map(Into::into),
            world_position,
        }
    }
}

/// Parametric specification for attaching an arbitrary multi-segment limb chain
/// (such as a 2-bone arm, 3-bone digitigrade leg, 5-segment wing finger, or tentacle)
/// onto any existing bone in a [`SkeletonTemplate`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LimbSpec {
    /// Prefix used to name generated joints (`"{name_prefix}_0"`, `"{name_prefix}_1"`, ...).
    pub name_prefix: String,
    /// Name of the existing bone in the skeleton to parent the first joint of this limb to.
    pub parent_bone: String,
    /// Sequential world-space offsets from each joint to the next, starting from `parent_bone`.
    pub joint_offsets: Vec<Vec3>,
}

/// Arbitrary creature or mechanical skeleton hierarchy template.
///
/// Templates support symmetric or completely asymmetric topologies and compile
/// directly into validated [`rndr_character::Rig`] instances via [`Self::to_rig`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkeletonTemplate {
    /// Human-readable template identifier.
    pub name: String,
    /// Ordered list of bone specifications forming a forest of joint trees.
    pub bones: Vec<BoneSpec>,
}

impl SkeletonTemplate {
    /// Builds a 28-bone quadruped skeleton (`Root`, `Pelvis`, `Spine0..2`, `Neck`,
    /// `Head`, `Jaw`, `Tail0..3`, and four 4-joint legs `FL`/`FR`/`RL`/`RR`).
    ///
    /// Positive `scale` uniformly scales joint coordinates in metres (defaults to `1.0`
    /// if non-positive or non-finite).
    pub fn quadruped(scale: f32) -> Self {
        let s = positive_or(scale, 1.0);
        let p = |x: f32, y: f32, z: f32| Vec3::new(x * s, y * s, z * s);

        let mut bones = vec![
            BoneSpec::new("Root", Option::<&str>::None, p(0.0, 0.0, 0.0)),
            BoneSpec::new("Pelvis", Some("Root"), p(0.0, 0.95, -0.45)),
            BoneSpec::new("Spine0", Some("Pelvis"), p(0.0, 1.00, -0.15)),
            BoneSpec::new("Spine1", Some("Spine0"), p(0.0, 1.05, 0.20)),
            BoneSpec::new("Spine2", Some("Spine1"), p(0.0, 1.08, 0.55)),
            BoneSpec::new("Neck", Some("Spine2"), p(0.0, 1.25, 0.80)),
            BoneSpec::new("Head", Some("Neck"), p(0.0, 1.38, 1.05)),
            BoneSpec::new("Jaw", Some("Head"), p(0.0, 1.28, 1.15)),
            BoneSpec::new("Tail0", Some("Pelvis"), p(0.0, 0.92, -0.75)),
            BoneSpec::new("Tail1", Some("Tail0"), p(0.0, 0.86, -1.08)),
            BoneSpec::new("Tail2", Some("Tail1"), p(0.0, 0.82, -1.40)),
            BoneSpec::new("Tail3", Some("Tail2"), p(0.0, 0.80, -1.72)),
        ];

        // Front left (+X) and front right (-X) legs hanging from Spine2.
        for (prefix, side) in [("FL", 1.0_f32), ("FR", -1.0_f32)] {
            let shoulder = format!("{prefix}_Shoulder");
            let upper = format!("{prefix}_Upper");
            let lower = format!("{prefix}_Lower");
            let paw = format!("{prefix}_Paw");
            bones.push(BoneSpec::new(
                shoulder.clone(),
                Some("Spine2"),
                p(0.28 * side, 0.96, 0.55),
            ));
            bones.push(BoneSpec::new(
                upper.clone(),
                Some(shoulder),
                p(0.30 * side, 0.62, 0.50),
            ));
            bones.push(BoneSpec::new(
                lower.clone(),
                Some(upper),
                p(0.30 * side, 0.26, 0.56),
            ));
            bones.push(BoneSpec::new(paw, Some(lower), p(0.30 * side, 0.04, 0.64)));
        }

        // Rear left (+X) and rear right (-X) legs hanging from Pelvis.
        for (prefix, side) in [("RL", 1.0_f32), ("RR", -1.0_f32)] {
            let hip = format!("{prefix}_Hip");
            let upper = format!("{prefix}_Upper");
            let lower = format!("{prefix}_Lower");
            let paw = format!("{prefix}_Paw");
            bones.push(BoneSpec::new(
                hip.clone(),
                Some("Pelvis"),
                p(0.26 * side, 0.92, -0.45),
            ));
            bones.push(BoneSpec::new(
                upper.clone(),
                Some(hip),
                p(0.28 * side, 0.58, -0.35),
            ));
            bones.push(BoneSpec::new(
                lower.clone(),
                Some(upper),
                p(0.28 * side, 0.24, -0.55),
            ));
            bones.push(BoneSpec::new(paw, Some(lower), p(0.28 * side, 0.04, -0.42)));
        }

        Self {
            name: "quadruped".to_owned(),
            bones,
        }
    }

    /// Builds a 38-bone winged dragon skeleton extending [`Self::quadruped`] with
    /// articulated left/right wing chains (`WingShoulder -> WingElbow -> WingWrist -> WingTip`)
    /// and two head horn anchor sockets (`LeftHornSocket`, `RightHornSocket`).
    pub fn winged_dragon(scale: f32) -> Self {
        let s = positive_or(scale, 1.0);
        let p = |x: f32, y: f32, z: f32| Vec3::new(x * s, y * s, z * s);

        let mut template = Self::quadruped(s);
        template.name = "winged_dragon".to_owned();

        for (prefix, side) in [("Left", 1.0_f32), ("Right", -1.0_f32)] {
            let shoulder = format!("{prefix}WingShoulder");
            let elbow = format!("{prefix}WingElbow");
            let wrist = format!("{prefix}WingWrist");
            let tip = format!("{prefix}WingTip");
            template.bones.push(BoneSpec::new(
                shoulder.clone(),
                Some("Spine2"),
                p(0.32 * side, 1.24, 0.42),
            ));
            template.bones.push(BoneSpec::new(
                elbow.clone(),
                Some(shoulder),
                p(0.95 * side, 1.62, 0.22),
            ));
            template.bones.push(BoneSpec::new(
                wrist.clone(),
                Some(elbow),
                p(1.65 * side, 1.88, 0.36),
            ));
            template
                .bones
                .push(BoneSpec::new(tip, Some(wrist), p(2.45 * side, 1.60, -0.10)));
        }

        template.bones.push(BoneSpec::new(
            "LeftHornSocket",
            Some("Head"),
            p(0.14, 1.50, 0.96),
        ));
        template.bones.push(BoneSpec::new(
            "RightHornSocket",
            Some("Head"),
            p(-0.14, 1.50, 0.96),
        ));

        template
    }

    /// Builds a serpentine skeleton with `Head`, `Jaw`, and an arbitrary `segments`-long
    /// spine chain (`Spine0..Spine{segments-1}`) spanning `length` metres along `-Z`.
    pub fn serpentine(segments: u32, length: f32) -> Self {
        let count = segments.max(1);
        let total_length = positive_or(length, 2.0);
        let step = total_length / count as f32;

        let mut bones = Vec::with_capacity(count as usize + 2);
        bones.push(BoneSpec::new(
            "Head",
            Option::<&str>::None,
            Vec3::new(0.0, 0.16, 0.0),
        ));
        bones.push(BoneSpec::new(
            "Jaw",
            Some("Head"),
            Vec3::new(0.0, 0.08, 0.14),
        ));

        let mut parent = "Head".to_owned();
        for idx in 0..count {
            let name = format!("Spine{idx}");
            let z = -(idx as f32 + 1.0) * step;
            bones.push(BoneSpec::new(
                name.clone(),
                Some(parent),
                Vec3::new(0.0, 0.12, z),
            ));
            parent = name;
        }

        Self {
            name: "serpentine".to_owned(),
            bones,
        }
    }

    /// Builds an asymmetric bipedal combat mech skeleton featuring `Pelvis`, `Torso`,
    /// `TurretHead`, a heavy 2-segment `RightCannonArm`, an articulated 4-segment
    /// `LeftClawArm` plus `LeftClawFinger`, and reverse-jointed digitigrade legs.
    pub fn asymmetric_mech(scale: f32) -> Self {
        let s = positive_or(scale, 1.0);
        let p = |x: f32, y: f32, z: f32| Vec3::new(x * s, y * s, z * s);

        let mut bones = vec![
            BoneSpec::new("Pelvis", Option::<&str>::None, p(0.0, 1.35, 0.0)),
            BoneSpec::new("Torso", Some("Pelvis"), p(0.0, 1.85, 0.05)),
            BoneSpec::new("TurretHead", Some("Torso"), p(0.0, 2.35, 0.10)),
            // Heavy 2-segment right cannon arm (-X).
            BoneSpec::new("RightCannonArm0", Some("Torso"), p(-0.58, 1.92, 0.05)),
            BoneSpec::new(
                "RightCannonArm1",
                Some("RightCannonArm0"),
                p(-0.65, 1.85, 0.85),
            ),
            // Articulated 4-segment left claw arm + finger (+X).
            BoneSpec::new("LeftClawArm0", Some("Torso"), p(0.55, 1.90, 0.02)),
            BoneSpec::new("LeftClawArm1", Some("LeftClawArm0"), p(0.78, 1.55, 0.15)),
            BoneSpec::new("LeftClawArm2", Some("LeftClawArm1"), p(0.82, 1.20, 0.42)),
            BoneSpec::new("LeftClawArm3", Some("LeftClawArm2"), p(0.84, 1.05, 0.65)),
            BoneSpec::new("LeftClawFinger", Some("LeftClawArm3"), p(0.92, 0.96, 0.82)),
        ];

        // Reverse-jointed digitigrade legs.
        for (prefix, side) in [("Left", 1.0_f32), ("Right", -1.0_f32)] {
            let hip = format!("{prefix}Hip");
            let thigh = format!("{prefix}Thigh");
            let knee = format!("{prefix}ReverseKnee");
            let ankle = format!("{prefix}Ankle");
            let foot = format!("{prefix}Foot");
            bones.push(BoneSpec::new(
                hip.clone(),
                Some("Pelvis"),
                p(0.36 * side, 1.28, 0.0),
            ));
            bones.push(BoneSpec::new(
                thigh.clone(),
                Some(hip),
                p(0.40 * side, 0.95, 0.25),
            ));
            bones.push(BoneSpec::new(
                knee.clone(),
                Some(thigh),
                p(0.42 * side, 0.52, -0.22),
            ));
            bones.push(BoneSpec::new(
                ankle.clone(),
                Some(knee),
                p(0.42 * side, 0.15, 0.15),
            ));
            bones.push(BoneSpec::new(foot, Some(ankle), p(0.42 * side, 0.0, 0.35)));
        }

        Self {
            name: "asymmetric_mech".to_owned(),
            bones,
        }
    }

    /// Looks up a bone specification by name.
    pub fn bone(&self, name: &str) -> Option<&BoneSpec> {
        self.bones.iter().find(|b| b.name == name)
    }

    /// Returns the index of a bone specification in [`Self::bones`], if present.
    pub fn bone_index(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|b| b.name == name)
    }

    /// Attaches an arbitrary asymmetric limb, wing finger, tail, or tentacle chain
    /// onto an existing bone in this template.
    ///
    /// Joint positions accumulate sequentially from `limb.parent_bone`'s world
    /// position using `limb.joint_offsets`. Fails atomically without mutating the
    /// template if `parent_bone` does not exist, offsets are empty or non-finite,
    /// or any generated bone name collides with an existing bone.
    pub fn add_limb(&mut self, limb: &LimbSpec) -> Result<(), String> {
        if limb.name_prefix.trim().is_empty() {
            return Err("limb name_prefix must not be empty".to_owned());
        }
        if limb.joint_offsets.is_empty() {
            return Err(format!(
                "limb '{}' must specify at least one joint offset",
                limb.name_prefix
            ));
        }
        let parent = self.bone(&limb.parent_bone).ok_or_else(|| {
            format!(
                "limb '{}' references missing parent bone '{}'",
                limb.name_prefix, limb.parent_bone
            )
        })?;
        let existing: HashSet<&str> = self.bones.iter().map(|b| b.name.as_str()).collect();
        let mut new_bones = Vec::with_capacity(limb.joint_offsets.len());
        let mut cursor = parent.world_position;
        let mut prev_name = limb.parent_bone.clone();

        for (idx, offset) in limb.joint_offsets.iter().enumerate() {
            if !offset.is_finite() {
                return Err(format!(
                    "limb '{}' offset {idx} is not finite",
                    limb.name_prefix
                ));
            }
            let bone_name = format!("{}_{idx}", limb.name_prefix);
            if existing.contains(bone_name.as_str()) {
                return Err(format!(
                    "limb '{}' bone name '{bone_name}' already exists in skeleton",
                    limb.name_prefix
                ));
            }
            cursor += *offset;
            new_bones.push(BoneSpec {
                name: bone_name.clone(),
                parent: Some(prev_name),
                world_position: cursor,
            });
            prev_name = bone_name;
        }

        self.bones.extend(new_bones);
        Ok(())
    }

    /// Validates the bone hierarchy (non-empty, unique names, finite positions, valid
    /// parent references, acyclic) and compiles it into a [`rndr_character::Rig`].
    ///
    /// Bones are emitted in topological parent-before-child order while preserving
    /// input order whenever already topologically sorted.
    pub fn to_rig(&self) -> Result<Rig, String> {
        let ordered = topological_bone_order(self)?;
        let mut rig = Rig::new();
        let mut name_to_id: HashMap<&str, BoneId> = HashMap::with_capacity(ordered.len());

        for spec in ordered {
            let parent_id = match &spec.parent {
                Some(parent_name) => {
                    Some(*name_to_id.get(parent_name.as_str()).ok_or_else(|| {
                        format!(
                            "internal error: parent '{}' missing during rig build",
                            parent_name
                        )
                    })?)
                }
                None => None,
            };
            let id = rig
                .add_bone(spec.name.clone(), parent_id, spec.world_position)
                .ok_or_else(|| format!("failed to add bone '{}' to rig", spec.name))?;
            name_to_id.insert(spec.name.as_str(), id);
        }

        Ok(rig)
    }
}

/// Validates and orders skeleton bones so every parent appears before its children.
fn topological_bone_order(template: &SkeletonTemplate) -> Result<Vec<&BoneSpec>, String> {
    if template.bones.is_empty() {
        return Err("skeleton template must contain at least one bone".to_owned());
    }

    let mut by_name: HashMap<&str, usize> = HashMap::with_capacity(template.bones.len());
    for (idx, bone) in template.bones.iter().enumerate() {
        if bone.name.trim().is_empty() {
            return Err(format!("bone at index {idx} has an empty name"));
        }
        if !bone.world_position.is_finite() {
            return Err(format!("bone '{}' has a non-finite position", bone.name));
        }
        if by_name.insert(bone.name.as_str(), idx).is_some() {
            return Err(format!("duplicate bone name '{}'", bone.name));
        }
    }

    for bone in &template.bones {
        if let Some(parent) = &bone.parent {
            if !by_name.contains_key(parent.as_str()) {
                return Err(format!(
                    "bone '{}' references missing parent '{}'",
                    bone.name, parent
                ));
            }
            if parent == &bone.name {
                return Err(format!("bone '{}' cannot be its own parent", bone.name));
            }
        }
    }

    // Kahn's topological sort preserving original declaration order when ready.
    let mut visited = vec![false; template.bones.len()];
    let mut ordered = Vec::with_capacity(template.bones.len());

    while ordered.len() < template.bones.len() {
        let mut progressed = false;
        for (idx, bone) in template.bones.iter().enumerate() {
            if visited[idx] {
                continue;
            }
            let parent_ready = match &bone.parent {
                None => true,
                Some(parent_name) => visited[by_name[parent_name.as_str()]],
            };
            if parent_ready {
                visited[idx] = true;
                ordered.push(bone);
                progressed = true;
            }
        }
        if !progressed {
            return Err("skeleton template contains a parent-child cycle".to_owned());
        }
    }

    Ok(ordered)
}

// ---------------------------------------------------------------------------
// 2. Modular Creature & Mech Attachments
// ---------------------------------------------------------------------------

/// Procedural anatomy or armor attachment geometry generator specification.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AnatomyKind {
    /// Tapered circular-arc horn extending along local `+Y` and curling in the `Y/Z` plane.
    CurvedHorn {
        /// Total arc length of the horn in metres.
        length: f32,
        /// Cross-sectional half-width at the base.
        base_thickness: f32,
        /// Cross-sectional half-width at the tip (`0.0` produces a sharp point).
        tip_thickness: f32,
        /// Total bend angle in radians along the horn arc (positive curls toward `+Z`, negative toward `-Z`).
        curl_angle_rad: f32,
        /// Number of longitudinal segments along the curve (clamped to `>= 2`).
        segments: u32,
        /// Radial cross-section polygon count (clamped to `>= 3`).
        sides: u32,
    },
    /// Tapered curved fang or tooth extending along local `+Y`.
    FangTooth {
        /// Total length of the tooth in metres.
        length: f32,
        /// Base diameter/width of the tooth.
        base_width: f32,
        /// Backward curvature factor relative to `length`.
        curve: f32,
        /// Radial cross-section polygon count (clamped to `>= 3`).
        sides: u32,
    },
    /// Hooked raptor/dragon talon or claw extending along local `+Y`.
    Claw {
        /// Total arc length of the claw in metres.
        length: f32,
        /// Base cross-sectional half-width.
        base_thickness: f32,
        /// Total hook curvature angle in radians.
        hook_angle_rad: f32,
        /// Longitudinal subdivision segments (clamped to `>= 2`).
        segments: u32,
        /// Radial cross-section polygon count (clamped to `>= 3`).
        sides: u32,
    },
    /// Faceted conical tail or dorsal spike extending along local `+Y`.
    TailSpike {
        /// Height of the spike in metres.
        length: f32,
        /// Base width across the spike footprint.
        base_width: f32,
        /// Number of radial facets around the spike (clamped to `>= 3`).
        sides: u32,
    },
    /// Hard-surface beveled mechanical armor plate centered at local origin.
    ArmorPlate {
        /// Outer `(width, height, depth)` dimensions of the plate.
        size: Vec3,
        /// Corner and edge chamfer width (clamped to `< 0.45 * min_half_extent`).
        bevel: f32,
    },
    /// Scalloped, cambered patagium wing membrane extending along `+X` (`span`) and `-Z` (`chord`).
    WingMembrane {
        /// Spanwise extent along local `+X`.
        span: f32,
        /// Chordwise depth along local `-Z`.
        chord: f32,
        /// Grid subdivisions per axis (clamped to `2..=64`).
        subdivisions: u32,
    },
}

/// Placement and material binding for a modular creature or mech attachment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnatomyAttachment {
    /// Human-readable attachment name.
    pub name: String,
    /// Name of the skeleton bone to attach this geometry to.
    pub attach_bone: String,
    /// Offset from the attached bone's bind position in bone-local coordinates.
    pub local_offset: Vec3,
    /// Orientation of the attachment relative to the bone.
    pub local_rotation: Quat,
    /// Index into the creature's material list.
    pub material_slot: usize,
    /// Procedural geometry kind and parameters.
    pub kind: AnatomyKind,
}

/// Generated outward-wound indexed triangle mesh for an [`AnatomyKind`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnatomyMesh {
    /// Local-space vertex positions.
    pub positions: Vec<Vec3>,
    /// Outward-facing unit vertex normals.
    pub normals: Vec<Vec3>,
    /// Normalized texture coordinates.
    pub uvs: Vec<Vec2>,
    /// Flattened counter-clockwise triangle indices (`indices.len() % 3 == 0`).
    pub indices: Vec<u32>,
    /// Whether this attachment prefers hard per-face shading normals (e.g. `ArmorPlate`).
    pub hard_normals: bool,
}

/// Procedurally generates an outward-wound, UV-mapped [`AnatomyMesh`] in local attachment space.
pub fn generate_anatomy_mesh(kind: &AnatomyKind) -> AnatomyMesh {
    match kind {
        AnatomyKind::CurvedHorn {
            length,
            base_thickness,
            tip_thickness,
            curl_angle_rad,
            segments,
            sides,
        } => {
            let len = positive_or(*length, 0.35);
            let base_t = positive_or(*base_thickness, 0.05);
            let tip_t = if tip_thickness.is_finite() {
                tip_thickness.max(0.0)
            } else {
                0.0
            };
            let curl = if curl_angle_rad.is_finite() {
                *curl_angle_rad
            } else {
                0.0
            };
            let segs = (*segments).max(2) as usize;
            let ring_sides = (*sides).max(3) as usize;
            let spine = sample_arc_spine(len, curl, segs);
            let rx: Vec<f32> = (0..=segs)
                .map(|i| {
                    let t = i as f32 / segs as f32;
                    base_t + (tip_t - base_t) * t
                })
                .collect();
            build_swept_tube(&spine, &rx, &rx, ring_sides, true)
        }
        AnatomyKind::FangTooth {
            length,
            base_width,
            curve,
            sides,
        } => {
            let len = positive_or(*length, 0.08);
            let half_w = positive_or(*base_width, 0.03) * 0.5;
            let c = if curve.is_finite() { *curve } else { 0.0 };
            let segs = 6_usize;
            let ring_sides = (*sides).max(3) as usize;
            let p0 = Vec3::ZERO;
            let p1 = Vec3::new(0.0, 0.55 * len, -0.35 * c * len);
            let p2 = Vec3::new(0.0, len, -c * len);
            let spine: Vec<Vec3> = (0..=segs)
                .map(|i| {
                    let t = i as f32 / segs as f32;
                    let omt = 1.0 - t;
                    p0 * (omt * omt) + p1 * (2.0 * omt * t) + p2 * (t * t)
                })
                .collect();
            let rx: Vec<f32> = (0..=segs)
                .map(|i| {
                    let t = i as f32 / segs as f32;
                    half_w * 0.85 * (1.0 - t).powf(0.85)
                })
                .collect();
            let rz: Vec<f32> = (0..=segs)
                .map(|i| {
                    let t = i as f32 / segs as f32;
                    half_w * (1.0 - t).powf(0.85)
                })
                .collect();
            build_swept_tube(&spine, &rx, &rz, ring_sides, true)
        }
        AnatomyKind::Claw {
            length,
            base_thickness,
            hook_angle_rad,
            segments,
            sides,
        } => {
            let len = positive_or(*length, 0.14);
            let base_t = positive_or(*base_thickness, 0.025);
            let hook = if hook_angle_rad.is_finite() {
                *hook_angle_rad
            } else {
                0.7
            };
            let segs = (*segments).max(2) as usize;
            let ring_sides = (*sides).max(3) as usize;
            let spine = sample_arc_spine(len, hook, segs);
            let rx: Vec<f32> = (0..=segs)
                .map(|i| {
                    let t = i as f32 / segs as f32;
                    base_t * 0.72 * (1.0 - t).powf(0.8)
                })
                .collect();
            let rz: Vec<f32> = (0..=segs)
                .map(|i| {
                    let t = i as f32 / segs as f32;
                    base_t * (1.0 - t).powf(0.8)
                })
                .collect();
            build_swept_tube(&spine, &rx, &rz, ring_sides, true)
        }
        AnatomyKind::TailSpike {
            length,
            base_width,
            sides,
        } => {
            let len = positive_or(*length, 0.18);
            let half_w = positive_or(*base_width, 0.08) * 0.5;
            let ring_sides = (*sides).max(3) as usize;
            let spine = vec![
                Vec3::ZERO,
                Vec3::new(0.0, len * 0.5, 0.0),
                Vec3::new(0.0, len, 0.0),
            ];
            let widths = vec![half_w, half_w * 0.5, 0.0];
            build_swept_tube(&spine, &widths, &widths, ring_sides, true)
        }
        AnatomyKind::ArmorPlate { size, bevel } => generate_armor_plate(*size, *bevel),
        AnatomyKind::WingMembrane {
            span,
            chord,
            subdivisions,
        } => generate_wing_membrane(*span, *chord, *subdivisions),
    }
}

/// Samples a circular arc of total arc length `length` and bend angle `angle_rad`
/// starting at the origin with initial tangent `+Y`.
fn sample_arc_spine(length: f32, angle_rad: f32, segments: usize) -> Vec<Vec3> {
    if angle_rad.abs() < 1e-4 {
        return (0..=segments)
            .map(|i| Vec3::new(0.0, length * (i as f32 / segments as f32), 0.0))
            .collect();
    }
    let sign = angle_rad.signum();
    let abs_angle = angle_rad.abs();
    let arc_extent = length / abs_angle;
    (0..=segments)
        .map(|i| {
            let t = i as f32 / segments as f32;
            let phi = t * abs_angle;
            let y = arc_extent * phi.sin();
            let z = sign * arc_extent * (1.0 - phi.cos());
            Vec3::new(0.0, y, z)
        })
        .collect()
}

/// Sweeps an elliptical cross-section along `spine` using parallel-transport Bishop frames,
/// closing the base and either capping or converging the tip to an apex.
fn build_swept_tube(
    spine: &[Vec3],
    half_x: &[f32],
    half_z: &[f32],
    sides: usize,
    cap_base: bool,
) -> AnatomyMesh {
    let segs = spine.len().saturating_sub(1);
    debug_assert!(segs >= 1 && sides >= 3);

    // Compute unit tangents along the spine.
    let mut tangents = Vec::with_capacity(spine.len());
    for i in 0..spine.len() {
        let dir = if i == 0 {
            spine[1] - spine[0]
        } else if i == segs {
            spine[segs] - spine[segs - 1]
        } else {
            spine[i + 1] - spine[i - 1]
        };
        tangents.push(dir.normalize_or(Vec3::Y));
    }

    // Parallel-transport (Bishop) frames: N x B = T (right-handed).
    let mut frame_n = Vec::with_capacity(spine.len());
    let mut frame_b = Vec::with_capacity(spine.len());
    let ref_axis = if tangents[0].x.abs() < 0.9 {
        Vec3::X
    } else {
        Vec3::Z
    };
    let n0 = (ref_axis - tangents[0] * ref_axis.dot(tangents[0])).normalize_or(Vec3::X);
    let b0 = tangents[0].cross(n0).normalize_or(Vec3::Z);
    frame_n.push(n0);
    frame_b.push(b0);

    for i in 1..spine.len() {
        let rot = Quat::from_rotation_arc(tangents[i - 1], tangents[i]);
        let projected = rot * frame_n[i - 1];
        let ni =
            (projected - tangents[i] * projected.dot(tangents[i])).normalize_or(frame_n[i - 1]);
        let bi = tangents[i].cross(ni).normalize_or(frame_b[i - 1]);
        frame_n.push(ni);
        frame_b.push(bi);
    }

    let tip_is_apex = half_x[segs].max(half_z[segs]) <= 1e-4;
    let ring_count = if tip_is_apex { segs } else { segs + 1 };

    let mut positions = Vec::with_capacity(ring_count * sides + 2);
    let mut uvs = Vec::with_capacity(ring_count * sides + 2);
    let mut indices = Vec::new();

    for i in 0..ring_count {
        let v = i as f32 / segs as f32;
        let rx = half_x[i].max(1e-5);
        let rz = half_z[i].max(1e-5);
        for s in 0..sides {
            let theta = TAU * (s as f32 / sides as f32);
            let radial = frame_n[i] * (rx * theta.cos()) + frame_b[i] * (rz * theta.sin());
            positions.push(spine[i] + radial);
            uvs.push(Vec2::new(s as f32 / sides as f32, v));
        }
    }

    // Connect consecutive rings with outward CCW quads.
    for i in 0..ring_count.saturating_sub(1) {
        let r0 = (i * sides) as u32;
        let r1 = ((i + 1) * sides) as u32;
        for s in 0..sides {
            let next_s = (s + 1) % sides;
            let a = r0 + s as u32;
            let b = r0 + next_s as u32;
            let c = r1 + next_s as u32;
            let d = r1 + s as u32;
            indices.extend_from_slice(&[a, b, c, a, c, d]);
        }
    }

    // Close base cap (outward normal = -tangents[0]).
    if cap_base {
        let base_center = positions.len() as u32;
        positions.push(spine[0]);
        uvs.push(Vec2::new(0.5, 0.0));
        for s in 0..sides {
            let next_s = (s + 1) % sides;
            indices.extend_from_slice(&[base_center, next_s as u32, s as u32]);
        }
    }

    // Close tip (apex or flat tip cap, outward normal = +tangents[segs]).
    let tip_center = positions.len() as u32;
    positions.push(spine[segs]);
    uvs.push(Vec2::new(0.5, 1.0));
    let last_ring = ((ring_count - 1) * sides) as u32;
    for s in 0..sides {
        let next_s = (s + 1) % sides;
        indices.extend_from_slice(&[last_ring + s as u32, last_ring + next_s as u32, tip_center]);
    }

    let normals = compute_smooth_normals(&positions, &indices);
    AnatomyMesh {
        positions,
        normals,
        uvs,
        indices,
        hard_normals: false,
    }
}

/// Generates a closed, outward-wound beveled mechanical armor plate centered at the origin.
fn generate_armor_plate(size: Vec3, bevel: f32) -> AnatomyMesh {
    let hx = (if size.x.is_finite() {
        size.x.abs()
    } else {
        0.3
    } * 0.5)
        .max(1e-3);
    let hy = (if size.y.is_finite() {
        size.y.abs()
    } else {
        0.3
    } * 0.5)
        .max(1e-3);
    let hz = (if size.z.is_finite() {
        size.z.abs()
    } else {
        0.08
    } * 0.5)
        .max(1e-3);
    let min_half = hx.min(hy).min(hz);
    let b = if bevel.is_finite() {
        bevel.clamp(0.0, min_half * 0.45)
    } else {
        0.0
    };

    let mut positions = Vec::new();
    let mut indices = Vec::new();

    if b <= 1e-5 {
        // Plain 8-vertex cuboid.
        for sx in [-1.0_f32, 1.0] {
            for sy in [-1.0_f32, 1.0] {
                for sz in [-1.0_f32, 1.0] {
                    positions.push(Vec3::new(sx * hx, sy * hy, sz * hz));
                }
            }
        }
        let idx = |ix: usize, iy: usize, iz: usize| (ix * 4 + iy * 2 + iz) as u32;
        // ±X faces
        for ix in [0_usize, 1] {
            push_outward_quad(
                &positions,
                &mut indices,
                [idx(ix, 0, 0), idx(ix, 1, 0), idx(ix, 1, 1), idx(ix, 0, 1)],
            );
        }
        // ±Y faces
        for iy in [0_usize, 1] {
            push_outward_quad(
                &positions,
                &mut indices,
                [idx(0, iy, 0), idx(1, iy, 0), idx(1, iy, 1), idx(0, iy, 1)],
            );
        }
        // ±Z faces
        for iz in [0_usize, 1] {
            push_outward_quad(
                &positions,
                &mut indices,
                [idx(0, 0, iz), idx(1, 0, iz), idx(1, 1, iz), idx(0, 1, iz)],
            );
        }
    } else {
        // Watertight 24-vertex beveled cuboid (6 main faces + 12 edge chamfers + 8 corner bevels).
        for ix in 0..2 {
            let sx = if ix == 0 { -1.0 } else { 1.0 };
            for iy in 0..2 {
                let sy = if iy == 0 { -1.0 } else { 1.0 };
                for iz in 0..2 {
                    let sz = if iz == 0 { -1.0 } else { 1.0 };
                    positions.push(Vec3::new(sx * hx, sy * (hy - b), sz * (hz - b))); // axis 0 (±X)
                    positions.push(Vec3::new(sx * (hx - b), sy * hy, sz * (hz - b))); // axis 1 (±Y)
                    positions.push(Vec3::new(sx * (hx - b), sy * (hy - b), sz * hz));
                    // axis 2 (±Z)
                }
            }
        }
        let v = |ix: usize, iy: usize, iz: usize, axis: usize| {
            ((ix * 4 + iy * 2 + iz) * 3 + axis) as u32
        };

        // 6 main flat faces.
        for ix in [0_usize, 1] {
            push_outward_quad(
                &positions,
                &mut indices,
                [
                    v(ix, 0, 0, 0),
                    v(ix, 1, 0, 0),
                    v(ix, 1, 1, 0),
                    v(ix, 0, 1, 0),
                ],
            );
        }
        for iy in [0_usize, 1] {
            push_outward_quad(
                &positions,
                &mut indices,
                [
                    v(0, iy, 0, 1),
                    v(1, iy, 0, 1),
                    v(1, iy, 1, 1),
                    v(0, iy, 1, 1),
                ],
            );
        }
        for iz in [0_usize, 1] {
            push_outward_quad(
                &positions,
                &mut indices,
                [
                    v(0, 0, iz, 2),
                    v(1, 0, iz, 2),
                    v(1, 1, iz, 2),
                    v(0, 1, iz, 2),
                ],
            );
        }

        // 12 chamfered edge strips.
        for iy in [0_usize, 1] {
            for iz in [0_usize, 1] {
                push_outward_quad(
                    &positions,
                    &mut indices,
                    [
                        v(0, iy, iz, 1),
                        v(1, iy, iz, 1),
                        v(1, iy, iz, 2),
                        v(0, iy, iz, 2),
                    ],
                );
            }
        }
        for ix in [0_usize, 1] {
            for iz in [0_usize, 1] {
                push_outward_quad(
                    &positions,
                    &mut indices,
                    [
                        v(ix, 0, iz, 0),
                        v(ix, 1, iz, 0),
                        v(ix, 1, iz, 2),
                        v(ix, 0, iz, 2),
                    ],
                );
            }
        }
        for ix in [0_usize, 1] {
            for iy in [0_usize, 1] {
                push_outward_quad(
                    &positions,
                    &mut indices,
                    [
                        v(ix, iy, 0, 0),
                        v(ix, iy, 1, 0),
                        v(ix, iy, 1, 1),
                        v(ix, iy, 0, 1),
                    ],
                );
            }
        }

        // 8 corner bevel triangles.
        for ix in 0..2 {
            for iy in 0..2 {
                for iz in 0..2 {
                    push_outward_tri(
                        &positions,
                        &mut indices,
                        v(ix, iy, iz, 0),
                        v(ix, iy, iz, 1),
                        v(ix, iy, iz, 2),
                    );
                }
            }
        }
    }

    let inv_size = Vec3::new(0.5 / hx, 0.5 / hy, 0.5 / hz);
    let uvs: Vec<Vec2> = positions
        .iter()
        .map(|p| {
            let n = (*p * inv_size).abs();
            if n.x >= n.y && n.x >= n.z {
                Vec2::new(p.z * inv_size.z * 0.5 + 0.5, p.y * inv_size.y * 0.5 + 0.5)
            } else if n.y >= n.z {
                Vec2::new(p.x * inv_size.x * 0.5 + 0.5, p.z * inv_size.z * 0.5 + 0.5)
            } else {
                Vec2::new(p.x * inv_size.x * 0.5 + 0.5, p.y * inv_size.y * 0.5 + 0.5)
            }
        })
        .collect();

    let normals = compute_smooth_normals(&positions, &indices);
    AnatomyMesh {
        positions,
        normals,
        uvs,
        indices,
        hard_normals: true,
    }
}

/// Generates a scalloped, cambered patagium wing membrane extending along `+X` (`span`)
/// and `-Z` (`chord`) with outward `+Y` normals.
fn generate_wing_membrane(span: f32, chord: f32, subdivisions: u32) -> AnatomyMesh {
    let s = positive_or(span, 1.8);
    let c = positive_or(chord, 0.85);
    let sub = subdivisions.clamp(2, 64) as usize;
    let stride = sub + 1;

    let mut positions = Vec::with_capacity(stride * stride);
    let mut uvs = Vec::with_capacity(stride * stride);

    for iz in 0..=sub {
        let v = iz as f32 / sub as f32;
        for ix in 0..=sub {
            let u = ix as f32 / sub as f32;
            let scallop = 1.0 - 0.14 * (3.0 * PI * u).sin().powi(2);
            let taper = 1.0 - 0.35 * u * u;
            let local_chord = c * taper * (1.0 - v + v * scallop);
            let camber = 0.06 * c * (PI * v).sin() * (1.0 - 0.4 * u);
            positions.push(Vec3::new(u * s, camber, -v * local_chord));
            uvs.push(Vec2::new(u, v));
        }
    }

    let mut indices = Vec::with_capacity(sub * sub * 6);
    for iz in 0..sub {
        for ix in 0..sub {
            let i00 = (iz * stride + ix) as u32;
            let i10 = i00 + 1;
            let i01 = ((iz + 1) * stride + ix) as u32;
            let i11 = i01 + 1;
            // (+X) x (-Z) = +Y outward winding.
            indices.extend_from_slice(&[i00, i10, i11, i00, i11, i01]);
        }
    }

    let normals = compute_smooth_normals(&positions, &indices);
    AnatomyMesh {
        positions,
        normals,
        uvs,
        indices,
        hard_normals: false,
    }
}

/// Pushes a single triangle oriented outward relative to the origin (for convex solids centered at origin).
fn push_outward_tri(positions: &[Vec3], indices: &mut Vec<u32>, a: u32, b: u32, c: u32) {
    let pa = positions[a as usize];
    let pb = positions[b as usize];
    let pc = positions[c as usize];
    let normal = (pb - pa).cross(pc - pa);
    let centroid = pa + pb + pc;
    if normal.dot(centroid) >= 0.0 {
        indices.extend_from_slice(&[a, b, c]);
    } else {
        indices.extend_from_slice(&[a, c, b]);
    }
}

/// Pushes a convex quad split into two outward-wound triangles.
fn push_outward_quad(positions: &[Vec3], indices: &mut Vec<u32>, q: [u32; 4]) {
    push_outward_tri(positions, indices, q[0], q[1], q[2]);
    push_outward_tri(positions, indices, q[0], q[2], q[3]);
}

// ---------------------------------------------------------------------------
// 3. Automatic Bone Weight Binding & Pose-Space Corrective Joint Shapes (PSD)
// ---------------------------------------------------------------------------

/// Configuration for automatic distance-based skeletal skin weight binding.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkinBindConfig {
    /// Inverse-distance falloff exponent. Higher values produce stiffer, more
    /// localized binding (ideal for armor/mechs); lower values yield softer organic blends.
    pub falloff_power: f32,
    /// Maximum bone influences per vertex (clamped to `1..=4`).
    pub max_influences: usize,
}

impl Default for SkinBindConfig {
    fn default() -> Self {
        Self {
            falloff_power: 3.0,
            max_influences: 4,
        }
    }
}

/// Computes automatic normalized [`rndr_character::Weights`] for every vertex position
/// against all bone segments in `template`.
///
/// Each bone with children contributes a capsule segment `(bone -> child)` for each
/// child; leaf or root-only bones contribute their joint pivot point. For every vertex,
/// the closest `config.max_influences` (clamped `1..=4`) bones receive inverse-distance
/// weights raised to `config.falloff_power`, normalized to sum to `1.0`.
///
/// The returned `BoneId`s match the exact `BoneId`s produced by [`SkeletonTemplate::to_rig`].
pub fn compute_auto_weights(
    positions: &[Vec3],
    template: &SkeletonTemplate,
    config: &SkinBindConfig,
) -> Vec<Weights> {
    let Ok(rig) = template.to_rig() else {
        return vec![Weights::default(); positions.len()];
    };
    let all_bones: Vec<BoneId> = rig.bones().map(|(id, _)| id).collect();
    compute_weights_for_bones(positions, &rig, &all_bones, config)
}

/// Internal weight binding restricted to a chosen subset of bones in `rig`.
fn compute_weights_for_bones(
    positions: &[Vec3],
    rig: &Rig,
    allowed_bones: &[BoneId],
    config: &SkinBindConfig,
) -> Vec<Weights> {
    if allowed_bones.is_empty() {
        return vec![Weights::default(); positions.len()];
    }

    let power = if config.falloff_power.is_finite() && config.falloff_power > 0.0 {
        config.falloff_power
    } else {
        3.0
    };
    let max_inf = config.max_influences.clamp(1, 4);
    let allowed_set: HashSet<BoneId> = allowed_bones.iter().copied().collect();

    // Build bone segments: (bone_id, start, end).
    let mut bone_segments: Vec<(BoneId, Vec<(Vec3, Vec3)>)> =
        Vec::with_capacity(allowed_bones.len());
    for &id in allowed_bones {
        let Some(bone) = rig.bone(id) else {
            continue;
        };
        let mut segs: Vec<(Vec3, Vec3)> = rig
            .children(id)
            .filter(|child| allowed_set.contains(child))
            .filter_map(|child| Some((bone.at, rig.bone(child)?.at)))
            .collect();
        if segs.is_empty() {
            segs.push((bone.at, bone.at));
        }
        bone_segments.push((id, segs));
    }

    if bone_segments.is_empty() {
        return vec![Weights::default(); positions.len()];
    }

    let mut distances = Vec::with_capacity(bone_segments.len());
    positions
        .iter()
        .map(|&pos| {
            distances.clear();
            let mut min_dist = f32::INFINITY;
            for (bone_id, segs) in &bone_segments {
                let mut best = f32::INFINITY;
                for &(a, b) in segs {
                    let closest = closest_point_on_segment(pos, a, b);
                    best = best.min(pos.distance(closest));
                }
                let clamped = best.max(1e-4);
                min_dist = min_dist.min(clamped);
                distances.push((*bone_id, clamped));
            }
            // Sort by distance ascending (deterministic tie-break by BoneId).
            distances.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
            distances.truncate(max_inf);

            let shares = distances
                .iter()
                .map(|&(bone_id, dist)| (bone_id, (min_dist / dist).powf(power)));
            Weights::new(shares)
        })
        .collect()
}

/// Specification of a pose-space corrective joint morph target (PSD) that preserves
/// muscle volume or prevents mesh collapse when a joint bends.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CorrectiveShapeSpec {
    /// Morph target name (for example `"Corrective_LeftElbow_Bend"`).
    pub name: String,
    /// Name of the driving joint bone in the skeleton.
    pub driven_bone: String,
    /// Local hinge bend axis around which the corrective angle is measured.
    pub trigger_axis: Vec3,
    /// Signed rotation angle (in radians) around `trigger_axis` where weight reaches `1.0`.
    pub trigger_angle_rad: f32,
    /// Unit direction in character space for corrective bulge / volume preservation.
    pub bulge_direction: Vec3,
    /// Maximum vertex displacement magnitude (in metres) at weight `1.0`.
    pub bulge_amplitude: f32,
    /// Spatial falloff extent (in metres) around the driven bone's pivot.
    pub influence_extent: f32,
}

/// Evaluates the smooth Hermite pose-space weight in `0.0..=1.0` for `spec`
/// given the driven joint's current local rotation quaternion.
///
/// Extracts the signed twist/hinge angle around `spec.trigger_axis` using
/// swing-twist projection, clamps the progress ratio to `0.0..=1.0`, and applies
/// a cubic Hermite ramp (`3t^2 - 2t^3`).
pub fn evaluate_corrective_weight(spec: &CorrectiveShapeSpec, current_joint_rotation: Quat) -> f32 {
    let axis = spec.trigger_axis.normalize_or_zero();
    if axis == Vec3::ZERO
        || !spec.trigger_angle_rad.is_finite()
        || spec.trigger_angle_rad.abs() < 1e-6
    {
        return 0.0;
    }
    if !current_joint_rotation.is_finite() || current_joint_rotation.length_squared() < 1e-12 {
        return 0.0;
    }

    let mut q = current_joint_rotation.normalize();
    if q.w < 0.0 {
        q = -q;
    }
    let imag = Vec3::new(q.x, q.y, q.z);
    let proj = imag.dot(axis);
    let hinge_angle = 2.0 * proj.atan2(q.w);

    let t = (hinge_angle / spec.trigger_angle_rad).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Generates a localized [`rndr_character::ShapeKey`] corrective morph target around
/// `spec.driven_bone` over `positions`.
///
/// Returns `None` if `driven_bone` is missing from `template`, `influence_extent` or
/// `bulge_direction` is degenerate, or no vertex falls within `influence_extent`.
pub fn build_corrective_shape_key(
    spec: &CorrectiveShapeSpec,
    positions: &[Vec3],
    template: &SkeletonTemplate,
) -> Option<ShapeKey> {
    let bone = template.bone(&spec.driven_bone)?;
    if !spec.influence_extent.is_finite()
        || spec.influence_extent <= 0.0
        || !spec.bulge_amplitude.is_finite()
        || spec.bulge_amplitude.abs() <= 1e-9
    {
        return None;
    }
    let bulge_dir = spec.bulge_direction.normalize_or_zero();
    if bulge_dir == Vec3::ZERO {
        return None;
    }

    let center = bone.world_position;
    let mut id_mesh = Mesh::new();
    let mut moves = BTreeMap::new();

    for &pos in positions {
        let point_id = id_mesh.add_point(pos, Weights::default());
        let dist = pos.distance(center);
        if dist < spec.influence_extent {
            let t = (1.0 - dist / spec.influence_extent).clamp(0.0, 1.0);
            let falloff = t * t * (3.0 - 2.0 * t);
            let delta = bulge_dir * (spec.bulge_amplitude * falloff);
            if delta.length_squared() > 1e-12 {
                moves.insert(point_id, delta);
            }
        }
    }

    if moves.is_empty() {
        return None;
    }

    Some(ShapeKey {
        name: spec.name.clone(),
        moves,
    })
}

/// Builds a corrective [`ShapeKey`] using already-allocated [`PointId`] handles from a target [`Mesh`].
fn build_corrective_shape_key_with_ids(
    spec: &CorrectiveShapeSpec,
    positions: &[Vec3],
    point_ids: &[PointId],
    template: &SkeletonTemplate,
) -> Option<ShapeKey> {
    let bone = template.bone(&spec.driven_bone)?;
    if !spec.influence_extent.is_finite()
        || spec.influence_extent <= 0.0
        || !spec.bulge_amplitude.is_finite()
        || spec.bulge_amplitude.abs() <= 1e-9
    {
        return None;
    }
    let bulge_dir = spec.bulge_direction.normalize_or_zero();
    if bulge_dir == Vec3::ZERO {
        return None;
    }

    let center = bone.world_position;
    let mut moves = BTreeMap::new();
    for (&pos, &point_id) in positions.iter().zip(point_ids.iter()) {
        let dist = pos.distance(center);
        if dist < spec.influence_extent {
            let t = (1.0 - dist / spec.influence_extent).clamp(0.0, 1.0);
            let falloff = t * t * (3.0 - 2.0 * t);
            let delta = bulge_dir * (spec.bulge_amplitude * falloff);
            if delta.length_squared() > 1e-12 {
                moves.insert(point_id, delta);
            }
        }
    }

    if moves.is_empty() {
        return None;
    }
    Some(ShapeKey {
        name: spec.name.clone(),
        moves,
    })
}

// ---------------------------------------------------------------------------
// 4. Deterministic PBD / Verlet Cloth & Soft-Tissue Simulation
// ---------------------------------------------------------------------------

/// Analytic collision volume used to keep simulated cloth particles outside creature bodies.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum ClothCollider {
    /// Spherical collision volume centered at `center` with half-diameter `extent`.
    Sphere {
        /// World-space sphere center.
        center: Vec3,
        /// Distance from `center` to the outer collision surface.
        extent: f32,
    },
    /// Capsule collision volume swept between `start` and `end` with cross-sectional `thickness`.
    Capsule {
        /// First spine endpoint of the capsule.
        start: Vec3,
        /// Second spine endpoint of the capsule.
        end: Vec3,
        /// Outer collision distance around the spine segment.
        thickness: f32,
    },
}

/// Simulation parameters for [`ClothSimulator`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClothSimConfig {
    /// Constant gravitational acceleration in `m/s^2` (defaults to `[0.0, -9.81, 0.0]`).
    pub gravity: Vec3,
    /// Uniform external wind acceleration vector in `m/s^2`.
    pub wind: Vec3,
    /// Per-substep Verlet velocity retention factor in `0.0..=1.0` (defaults to `0.985`).
    pub damping: f32,
    /// Number of PBD distance-constraint relaxation passes per substep (defaults to `6`).
    pub constraint_iterations: u32,
    /// Stiffness of 2-hop bending constraints in `0.0..=1.0` (defaults to `0.25`).
    pub bend_stiffness: f32,
    /// Number of integration substeps per [`ClothSimulator::step`] call (defaults to `2`).
    pub substeps: u32,
}

impl Default for ClothSimConfig {
    fn default() -> Self {
        Self {
            gravity: Vec3::new(0.0, -9.81, 0.0),
            wind: Vec3::ZERO,
            damping: 0.985,
            constraint_iterations: 6,
            bend_stiffness: 0.25,
            substeps: 2,
        }
    }
}

/// Declarative specification of a rectangular cloth mesh sheet.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClothGrid {
    /// Number of grid columns along `+X` (clamped to `>= 2`).
    pub cols: u32,
    /// Number of grid rows along `+Z` (clamped to `>= 2`).
    pub rows: u32,
    /// Physical `[width, depth]` dimensions in metres.
    pub size: [f32; 2],
    /// World-space corner origin of vertex `(col = 0, row = 0)`.
    pub origin: Vec3,
    /// When `true`, pins every vertex along row `0` (`0..cols`).
    pub pin_top_row: bool,
}

/// Internal PBD distance constraint linking two cloth particles.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ClothConstraint {
    a: usize,
    b: usize,
    rest_length: f32,
    stiffness: f32,
    is_bend: bool,
}

/// Deterministic Position-Based Dynamics (PBD) / Verlet cloth and soft-tissue simulator.
///
/// Supports structural, shear, and bending distance constraints, bone-driven pinned
/// attachment vertices, wind/gravity forces, and sphere/capsule collision projection.
#[derive(Clone, Debug, PartialEq)]
pub struct ClothSimulator {
    cols: u32,
    rows: u32,
    positions: Vec<Vec3>,
    prev_positions: Vec<Vec3>,
    inv_mass: Vec<f32>,
    uvs: Vec<Vec2>,
    indices: Vec<u32>,
    constraints: Vec<ClothConstraint>,
}

impl ClothSimulator {
    /// Constructs a rectangular cloth grid spanning `size[0]` along `+X` and `size[1]`
    /// along `+Z` starting from `origin`.
    ///
    /// Starting in the horizontal XZ plane lets gravity drape unpinned rows smoothly
    /// downward (`-Y`) from a pinned top edge (`row == 0`) or drape freely over colliders
    /// beneath the cloth.
    pub fn grid(cols: u32, rows: u32, size: [f32; 2], origin: Vec3, pin_top_row: bool) -> Self {
        let c = cols.max(2) as usize;
        let r = rows.max(2) as usize;
        let width = positive_or(size[0], 1.0);
        let depth = positive_or(size[1], 1.0);
        let start = if origin.is_finite() {
            origin
        } else {
            Vec3::ZERO
        };

        let count = c * r;
        let mut positions = Vec::with_capacity(count);
        let mut uvs = Vec::with_capacity(count);
        let mut inv_mass = Vec::with_capacity(count);

        for row in 0..r {
            let v = row as f32 / (r - 1) as f32;
            for col in 0..c {
                let u = col as f32 / (c - 1) as f32;
                positions.push(start + Vec3::new(u * width, 0.0, v * depth));
                uvs.push(Vec2::new(u, v));
                let pinned = pin_top_row && row == 0;
                inv_mass.push(if pinned { 0.0 } else { 1.0 });
            }
        }

        let prev_positions = positions.clone();

        // Outward +Y counter-clockwise triangles.
        let mut indices = Vec::with_capacity((c - 1) * (r - 1) * 6);
        for row in 0..(r - 1) {
            for col in 0..(c - 1) {
                let i00 = (row * c + col) as u32;
                let i10 = i00 + 1;
                let i01 = ((row + 1) * c + col) as u32;
                let i11 = i01 + 1;
                indices.extend_from_slice(&[i00, i01, i11, i00, i11, i10]);
            }
        }

        let mut constraints = Vec::new();
        let mut add_constraint = |a: usize, b: usize, stiffness: f32, is_bend: bool| {
            let rest_length = positions[a].distance(positions[b]);
            if rest_length > 1e-6 {
                constraints.push(ClothConstraint {
                    a,
                    b,
                    rest_length,
                    stiffness,
                    is_bend,
                });
            }
        };

        for row in 0..r {
            for col in 0..c {
                let idx = row * c + col;
                // Structural constraints.
                if col + 1 < c {
                    add_constraint(idx, idx + 1, 1.0, false);
                }
                if row + 1 < r {
                    add_constraint(idx, idx + c, 1.0, false);
                }
                // Shear constraints.
                if col + 1 < c && row + 1 < r {
                    add_constraint(idx, idx + c + 1, 0.85, false);
                    add_constraint(idx + 1, idx + c, 0.85, false);
                }
                // 2-hop bend constraints.
                if col + 2 < c {
                    add_constraint(idx, idx + 2, 1.0, true);
                }
                if row + 2 < r {
                    add_constraint(idx, idx + 2 * c, 1.0, true);
                }
            }
        }

        Self {
            cols: c as u32,
            rows: r as u32,
            positions,
            prev_positions,
            inv_mass,
            uvs,
            indices,
            constraints,
        }
    }

    /// Constructs a [`ClothSimulator`] from a declarative [`ClothGrid`] descriptor.
    pub fn from_grid(spec: &ClothGrid) -> Self {
        Self::grid(
            spec.cols,
            spec.rows,
            spec.size,
            spec.origin,
            spec.pin_top_row,
        )
    }

    /// Returns the grid dimensions `(cols, rows)`.
    pub fn dimensions(&self) -> (u32, u32) {
        (self.cols, self.rows)
    }

    /// Pins vertex `index` to `world_pos` with infinite mass (`inv_mass = 0.0`).
    pub fn pin_vertex(&mut self, index: usize, world_pos: Vec3) {
        if index < self.positions.len() && world_pos.is_finite() {
            self.inv_mass[index] = 0.0;
            self.positions[index] = world_pos;
            self.prev_positions[index] = world_pos;
        }
    }

    /// Moves a pinned collar, cape, or banner attachment vertex cleanly to a new
    /// bone-driven `world_pos` without introducing spurious Verlet velocity spikes.
    pub fn set_pinned_position(&mut self, index: usize, world_pos: Vec3) {
        if index < self.positions.len() && world_pos.is_finite() {
            self.inv_mass[index] = 0.0;
            self.positions[index] = world_pos;
            self.prev_positions[index] = world_pos;
        }
    }

    /// Releases a previously pinned vertex back to free dynamic simulation.
    pub fn unpin_vertex(&mut self, index: usize) {
        if index < self.inv_mass.len() {
            self.inv_mass[index] = 1.0;
        }
    }

    /// Returns whether vertex `index` is currently pinned.
    pub fn is_pinned(&self, index: usize) -> bool {
        self.inv_mass.get(index).is_some_and(|&w| w == 0.0)
    }

    /// Advances the simulation deterministically by `dt` seconds under `config`
    /// and projects free particles outside all `colliders`.
    pub fn step(&mut self, dt: f32, config: &ClothSimConfig, colliders: &[ClothCollider]) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let substeps = config.substeps.max(1);
        let sub_dt = dt / substeps as f32;
        let dt2 = sub_dt * sub_dt;
        let damping = if config.damping.is_finite() {
            config.damping.clamp(0.0, 1.0)
        } else {
            0.985
        };
        let bend_stiffness = if config.bend_stiffness.is_finite() {
            config.bend_stiffness.clamp(0.0, 1.0)
        } else {
            0.25
        };
        let iterations = config.constraint_iterations.max(1);
        let accel = (if config.gravity.is_finite() {
            config.gravity
        } else {
            Vec3::ZERO
        }) + (if config.wind.is_finite() {
            config.wind
        } else {
            Vec3::ZERO
        });

        for _ in 0..substeps {
            // 1. Verlet integration for free particles.
            for i in 0..self.positions.len() {
                if self.inv_mass[i] <= 0.0 {
                    continue;
                }
                let current = self.positions[i];
                let velocity = (current - self.prev_positions[i]) * damping;
                self.prev_positions[i] = current;
                self.positions[i] = current + velocity + accel * dt2;
            }

            // 2. PBD structural, shear, and bend distance constraint projection.
            for _ in 0..iterations {
                for c in &self.constraints {
                    let wa = self.inv_mass[c.a];
                    let wb = self.inv_mass[c.b];
                    let w_sum = wa + wb;
                    if w_sum <= 0.0 {
                        continue;
                    }
                    let delta = self.positions[c.b] - self.positions[c.a];
                    let dist = delta.length();
                    if dist < 1e-7 {
                        continue;
                    }
                    let stiffness = if c.is_bend {
                        bend_stiffness
                    } else {
                        c.stiffness
                    };
                    let correction = delta * ((dist - c.rest_length) / dist) * stiffness;
                    self.positions[c.a] += correction * (wa / w_sum);
                    self.positions[c.b] -= correction * (wb / w_sum);
                }
                self.project_colliders(colliders);
            }

            // 3. Final collision projection ensures particles rest cleanly outside every collider.
            self.project_colliders(colliders);
        }
    }

    fn project_colliders(&mut self, colliders: &[ClothCollider]) {
        if colliders.is_empty() {
            return;
        }
        for i in 0..self.positions.len() {
            if self.inv_mass[i] <= 0.0 {
                continue;
            }
            let mut pos = self.positions[i];
            for collider in colliders {
                pos = resolve_cloth_collider(pos, *collider);
            }
            self.positions[i] = pos;
        }
    }

    /// Current world-space particle positions.
    pub fn positions(&self) -> &[Vec3] {
        &self.positions
    }

    /// Flattened counter-clockwise triangle index buffer.
    pub fn indices(&self) -> &[u32] {
        &self.indices
    }

    /// Normalized grid UVs for every particle.
    pub fn uvs(&self) -> &[Vec2] {
        &self.uvs
    }

    /// Computes area-weighted unit vertex normals for the current simulated cloth pose.
    pub fn compute_normals(&self) -> Vec<Vec3> {
        compute_smooth_normals(&self.positions, &self.indices)
    }
}

/// Projects a cloth particle position strictly onto or outside a single [`ClothCollider`].
fn resolve_cloth_collider(pos: Vec3, collider: ClothCollider) -> Vec3 {
    match collider {
        ClothCollider::Sphere { center, extent } => {
            if !center.is_finite() || !extent.is_finite() || extent <= 0.0 {
                return pos;
            }
            let offset = pos - center;
            let dist = offset.length();
            if dist < extent {
                let dir = if dist > 1e-6 { offset / dist } else { Vec3::Y };
                center + dir * extent
            } else {
                pos
            }
        }
        ClothCollider::Capsule {
            start,
            end,
            thickness,
        } => {
            if !start.is_finite() || !end.is_finite() || !thickness.is_finite() || thickness <= 0.0
            {
                return pos;
            }
            let closest = closest_point_on_segment(pos, start, end);
            let offset = pos - closest;
            let dist = offset.length();
            if dist < thickness {
                let dir = if dist > 1e-6 { offset / dist } else { Vec3::Y };
                closest + dir * thickness
            } else {
                pos
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 5. Complete CreatureBuilder -> Valid rndr_character::Character (.glb Ready)
// ---------------------------------------------------------------------------

/// Material definition for a creature or mech surface slot.
#[derive(Clone, Debug, PartialEq)]
pub struct CreatureMaterialSpec {
    /// Material name exported into glTF.
    pub name: String,
    /// Base albedo color.
    pub color: Color,
    /// Surface roughness in `0.0..=1.0`.
    pub roughness: f32,
    /// Metallic factor in `0.0..=1.0`.
    pub metallic: f32,
    /// Physical subsurface / surface shading category (`Plain`, `Skin`, `Cloth`, etc.).
    pub stuff: rndr_character::Stuff,
    /// Optional baked PBR texture maps embedded directly into the exported `.glb`.
    pub maps: rndr_character::Maps,
    /// Optional advanced glTF 2.0 PBR extensions (clearcoat, cloth sheen, anisotropy, subsurface).
    pub extensions: rndr_character::PbrExtensions,
}

impl CreatureMaterialSpec {
    /// Creates a new creature material specification.
    pub fn new(name: impl Into<String>, color: Color, roughness: f32, metallic: f32) -> Self {
        Self {
            name: name.into(),
            color,
            roughness,
            metallic,
            stuff: rndr_character::Stuff::Plain,
            maps: rndr_character::Maps::default(),
            extensions: rndr_character::PbrExtensions::default(),
        }
    }

    /// Sets the physical shading category (e.g. [`rndr_character::Stuff::Skin`] or
    /// [`rndr_character::Stuff::Cloth`]).
    #[must_use]
    pub fn with_stuff(mut self, stuff: rndr_character::Stuff) -> Self {
        self.stuff = stuff;
        self
    }

    /// Attaches baked PBR texture maps (`color`, `bumps`, `surface`, `shade`, `glow`)
    /// to be embedded directly in the exported `.glb`.
    #[must_use]
    pub fn with_maps(mut self, maps: rndr_character::Maps) -> Self {
        self.maps = maps;
        self
    }

    /// Attaches advanced glTF 2.0 PBR extensions (clearcoat, sheen, anisotropy, subsurface).
    #[must_use]
    pub fn with_extensions(mut self, extensions: rndr_character::PbrExtensions) -> Self {
        self.extensions = extensions;
        self
    }

    /// Converts this specification into a [`rndr_character::Material`].
    pub fn to_material(&self) -> Material {
        let mut mat = Material::new(self.name.clone(), self.color);
        mat.roughness = if self.roughness.is_finite() {
            self.roughness.clamp(0.0, 1.0)
        } else {
            0.8
        };
        mat.metallic = if self.metallic.is_finite() {
            self.metallic.clamp(0.0, 1.0)
        } else {
            0.0
        };
        mat.stuff = self.stuff;
        mat.maps = self.maps.clone();
        mat.extensions = self.extensions;
        mat
    }
}

/// Optional base body triangle mesh supplied to [`CreatureBuilder`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CreatureBaseMesh {
    /// World-space vertex positions in character bind pose.
    pub positions: Vec<Vec3>,
    /// Optional per-vertex normals (may be empty to let `rndr_character` compute smooth normals).
    pub normals: Vec<Vec3>,
    /// Optional per-vertex texture coordinates (defaults to `[0.0, 0.0]` when omitted).
    pub uvs: Vec<Vec2>,
    /// Flattened counter-clockwise triangle index buffer (`indices.len() % 3 == 0`).
    pub indices: Vec<u32>,
    /// Material slot per triangle (defaults to slot `0` when shorter than triangle count).
    pub triangle_materials: Vec<usize>,
}

impl CreatureBaseMesh {
    /// Wraps an SDF [`ExtractedMesh`] with automatic spherical UVs and a single material slot.
    pub fn from_extracted(mesh: &ExtractedMesh, material_slot: usize) -> Self {
        let center = mesh
            .bounds()
            .map(|[min_p, max_p]| (min_p + max_p) * 0.5)
            .unwrap_or(Vec3::ZERO);
        let uvs = mesh
            .positions
            .iter()
            .map(|&p| {
                let d = (p - center).normalize_or(Vec3::Y);
                let u = d.z.atan2(d.x) / TAU + 0.5;
                let v = d.y.clamp(-1.0, 1.0).acos() / PI;
                Vec2::new(u, v)
            })
            .collect();
        let tri_count = mesh.indices.len() / 3;
        Self {
            positions: mesh.positions.clone(),
            normals: mesh.normals.clone(),
            uvs,
            indices: mesh.indices.clone(),
            triangle_materials: vec![material_slot; tri_count],
        }
    }

    /// Converts a hard-surface [`RenderTriMesh`] from `poly_edit` into a [`CreatureBaseMesh`].
    pub fn from_render_tri_mesh(mesh: &RenderTriMesh) -> Self {
        Self {
            positions: mesh.positions.clone(),
            normals: mesh.normals.clone(),
            uvs: mesh.uvs.iter().map(|&[u, v]| Vec2::new(u, v)).collect(),
            indices: mesh.indices.clone(),
            triangle_materials: mesh
                .triangle_materials
                .iter()
                .map(|&m| m as usize)
                .collect(),
        }
    }
}

/// High-level assembler that compiles a [`SkeletonTemplate`], optional base mesh,
/// modular [`AnatomyAttachment`]s, pose-space [`CorrectiveShapeSpec`] morph targets,
/// materials, and animation clips into a valid [`rndr_character::Character`] ready
/// for `.glb` export and `rndr_motion::Model` playback.
#[derive(Clone, Debug)]
pub struct CreatureBuilder {
    /// Target creature or mech skeleton hierarchy.
    pub skeleton: SkeletonTemplate,
    /// Optional base body surface mesh bound via [`Self::skin_bind`].
    pub base_mesh: Option<CreatureBaseMesh>,
    /// Automatic skeletal weight binding configuration.
    pub skin_bind: SkinBindConfig,
    /// Procedural horns, teeth, claws, spikes, armor plates, and wing membranes.
    pub attachments: Vec<AnatomyAttachment>,
    /// Pose-space corrective joint morph targets.
    pub corrective_shapes: Vec<CorrectiveShapeSpec>,
    /// Material palette indexed by triangle and attachment material slots.
    pub materials: Vec<CreatureMaterialSpec>,
    /// Optional animation clips attached to the compiled character.
    pub motions: Vec<Motion>,
}

impl CreatureBuilder {
    /// Creates a new [`CreatureBuilder`] around `skeleton`.
    pub fn new(skeleton: SkeletonTemplate) -> Self {
        Self {
            skeleton,
            base_mesh: None,
            skin_bind: SkinBindConfig::default(),
            attachments: Vec::new(),
            corrective_shapes: Vec::new(),
            materials: Vec::new(),
            motions: Vec::new(),
        }
    }

    /// Sets the optional base body mesh.
    pub fn with_base_mesh(mut self, base_mesh: CreatureBaseMesh) -> Self {
        self.base_mesh = Some(base_mesh);
        self
    }

    /// Sets the base body mesh directly from an SDF [`ExtractedMesh`].
    pub fn with_extracted_mesh(mut self, mesh: &ExtractedMesh, material_slot: usize) -> Self {
        self.base_mesh = Some(CreatureBaseMesh::from_extracted(mesh, material_slot));
        self
    }

    /// Sets the base body mesh directly from a `poly_edit` [`RenderTriMesh`].
    pub fn with_render_tri_mesh(mut self, mesh: &RenderTriMesh) -> Self {
        self.base_mesh = Some(CreatureBaseMesh::from_render_tri_mesh(mesh));
        self
    }

    /// Configures automatic skin weight binding.
    pub fn with_skin_bind(mut self, skin_bind: SkinBindConfig) -> Self {
        self.skin_bind = skin_bind;
        self
    }

    /// Appends a modular anatomy or armor attachment.
    pub fn with_attachment(mut self, attachment: AnatomyAttachment) -> Self {
        self.attachments.push(attachment);
        self
    }

    /// Appends a pose-space corrective joint shape target.
    pub fn with_corrective_shape(mut self, spec: CorrectiveShapeSpec) -> Self {
        self.corrective_shapes.push(spec);
        self
    }

    /// Appends a material specification.
    pub fn with_material(mut self, material: CreatureMaterialSpec) -> Self {
        self.materials.push(material);
        self
    }

    /// Appends an animation clip.
    pub fn with_motion(mut self, motion: Motion) -> Self {
        self.motions.push(motion);
        self
    }

    /// Compiles the creature into a validated [`rndr_character::Character`].
    ///
    /// The returned `Character` has a complete [`Rig`], skinned [`Mesh`] containing
    /// the base mesh and all procedural attachments, corrective [`ShapeKey`] morphs,
    /// materials, and animations, and passes both `character.to_glb()` and
    /// `character.model()`.
    pub fn build(&self) -> Result<Character, String> {
        let rig = self.skeleton.to_rig()?;

        let mut materials: Vec<Material> = if self.materials.is_empty() {
            vec![Material::new("Default", Color::WHITE)]
        } else {
            self.materials
                .iter()
                .map(CreatureMaterialSpec::to_material)
                .collect()
        };

        let mut mesh = Mesh::new();
        let mut all_positions: Vec<Vec3> = Vec::new();
        let mut all_point_ids: Vec<PointId> = Vec::new();

        // 1. Add optional base mesh with automatic distance skinning.
        if let Some(base) = &self.base_mesh {
            if !base.indices.len().is_multiple_of(3) {
                return Err("base_mesh indices length must be a multiple of 3".to_owned());
            }
            let weights = compute_auto_weights(&base.positions, &self.skeleton, &self.skin_bind);
            let mut base_ids = Vec::with_capacity(base.positions.len());
            for (&pos, &w) in base.positions.iter().zip(weights.iter()) {
                if !pos.is_finite() {
                    return Err("base_mesh contains a non-finite vertex position".to_owned());
                }
                let id = mesh.add_point(pos, w);
                base_ids.push(id);
                all_positions.push(pos);
                all_point_ids.push(id);
            }

            let tri_count = base.indices.len() / 3;
            for tri_idx in 0..tri_count {
                let i0 = base.indices[tri_idx * 3] as usize;
                let i1 = base.indices[tri_idx * 3 + 1] as usize;
                let i2 = base.indices[tri_idx * 3 + 2] as usize;
                if i0 >= base_ids.len() || i1 >= base_ids.len() || i2 >= base_ids.len() {
                    return Err(format!(
                        "base_mesh triangle {tri_idx} references out-of-bounds vertex index"
                    ));
                }
                if i0 == i1 || i1 == i2 || i2 == i0 {
                    continue;
                }
                let mat_slot = base.triangle_materials.get(tri_idx).copied().unwrap_or(0);
                if mat_slot >= materials.len() {
                    return Err(format!(
                        "base_mesh triangle {tri_idx} references material slot {mat_slot}, but only {} materials exist",
                        materials.len()
                    ));
                }
                let corners = [i0, i1, i2]
                    .map(|idx| {
                        let uv = base.uvs.get(idx).copied().unwrap_or(Vec2::ZERO);
                        Corner::new(base_ids[idx], uv)
                    })
                    .into();
                mesh.add_face(corners, mat_slot);
            }
        }

        // 2. Generate, transform, skin, and append every modular attachment.
        for att in &self.attachments {
            let bone_id = rig.find(&att.attach_bone).ok_or_else(|| {
                format!(
                    "attachment '{}' references missing bone '{}'",
                    att.name, att.attach_bone
                )
            })?;
            if att.material_slot >= materials.len() {
                return Err(format!(
                    "attachment '{}' references material slot {}, but only {} materials exist",
                    att.name,
                    att.material_slot,
                    materials.len()
                ));
            }
            if !att.local_offset.is_finite() {
                return Err(format!(
                    "attachment '{}' has a non-finite local_offset",
                    att.name
                ));
            }
            let bone = rig
                .bone(bone_id)
                .ok_or_else(|| format!("missing bone '{}'", att.attach_bone))?;
            let local_rot =
                if att.local_rotation.is_finite() && att.local_rotation.length_squared() > 1e-12 {
                    att.local_rotation.normalize()
                } else {
                    Quat::IDENTITY
                };

            let local_mesh = generate_anatomy_mesh(&att.kind);
            if matches!(att.kind, AnatomyKind::WingMembrane { .. }) {
                materials[att.material_slot].two_sided = true;
            }

            let world_positions: Vec<Vec3> = local_mesh
                .positions
                .iter()
                .map(|&p| bone.at + bone.turn * (att.local_offset + local_rot * p))
                .collect();

            // Wing membranes blend smoothly along the attached wing bone subtree;
            // rigid horns, teeth, claws, spikes, and armor plates bind solidly to attach_bone.
            let att_weights = if matches!(att.kind, AnatomyKind::WingMembrane { .. }) {
                let subtree = collect_bone_subtree(&rig, bone_id);
                if subtree.len() >= 2 {
                    compute_weights_for_bones(&world_positions, &rig, &subtree, &self.skin_bind)
                } else {
                    vec![Weights::of(bone_id); world_positions.len()]
                }
            } else {
                vec![Weights::of(bone_id); world_positions.len()]
            };

            let mut att_ids = Vec::with_capacity(world_positions.len());
            for (&pos, &w) in world_positions.iter().zip(att_weights.iter()) {
                let id = mesh.add_point(pos, w);
                att_ids.push(id);
                all_positions.push(pos);
                all_point_ids.push(id);
            }

            for &[i0, i1, i2] in local_mesh.indices.as_chunks::<3>().0 {
                let (i0, i1, i2) = (i0 as usize, i1 as usize, i2 as usize);
                if i0 == i1 || i1 == i2 || i2 == i0 {
                    continue;
                }
                let face_normal = if local_mesh.hard_normals {
                    let p0 = world_positions[i0];
                    let p1 = world_positions[i1];
                    let p2 = world_positions[i2];
                    Some((p1 - p0).cross(p2 - p0).normalize_or(Vec3::Y))
                } else {
                    None
                };
                let corners = [i0, i1, i2]
                    .map(|idx| Corner {
                        point: att_ids[idx],
                        uv: local_mesh.uvs[idx],
                        normal: face_normal,
                    })
                    .into();
                mesh.add_face(corners, att.material_slot);
            }
        }

        if mesh.faces().next().is_none() {
            return Err("creature has no faces (provide a base_mesh or attachments)".to_owned());
        }

        // 3. Build corrective pose-space shape keys.
        for spec in &self.corrective_shapes {
            if let Some(shape_key) = build_corrective_shape_key_with_ids(
                spec,
                &all_positions,
                &all_point_ids,
                &self.skeleton,
            ) {
                mesh.shapes.push(shape_key);
            }
        }

        let mut character = Character::default();
        character.mesh = mesh;
        character.rig = rig;
        character.materials = materials;
        character.motions = self.motions.clone();

        Ok(character)
    }
}

/// Collects `root` and all of its descendant bones in `rig` in breadth-first order.
fn collect_bone_subtree(rig: &Rig, root: BoneId) -> Vec<BoneId> {
    let mut result = vec![root];
    let mut cursor = 0;
    while cursor < result.len() {
        let current = result[cursor];
        cursor += 1;
        for child in rig.children(current) {
            result.push(child);
        }
    }
    result
}

// ---------------------------------------------------------------------------
// Geometry Math Helpers
// ---------------------------------------------------------------------------

/// Returns `value` if finite and strictly positive, otherwise `fallback`.
fn positive_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        fallback
    }
}

/// Closest point on the closed line segment `[a, b]` to `p`.
fn closest_point_on_segment(p: Vec3, a: Vec3, b: Vec3) -> Vec3 {
    let ab = b - a;
    let len_sq = ab.length_squared();
    if len_sq <= 1e-12 {
        return a;
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    a + ab * t
}

/// Computes area-weighted unit vertex normals for an indexed triangle mesh.
fn compute_smooth_normals(positions: &[Vec3], indices: &[u32]) -> Vec<Vec3> {
    let mut normals = vec![Vec3::ZERO; positions.len()];
    for &[i0, i1, i2] in indices.as_chunks::<3>().0 {
        let (i0, i1, i2) = (i0 as usize, i1 as usize, i2 as usize);
        if i0 >= positions.len() || i1 >= positions.len() || i2 >= positions.len() {
            continue;
        }
        let n = (positions[i1] - positions[i0]).cross(positions[i2] - positions[i0]);
        normals[i0] += n;
        normals[i1] += n;
        normals[i2] += n;
    }
    for n in &mut normals {
        *n = n.normalize_or(Vec3::Y);
    }
    normals
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use rndr_character::BoneTrack;
    use std::f32::consts::FRAC_PI_2;

    /// Builds a simple UV-mapped ellipsoid mesh around `center` with semi-axes `extents`.
    fn make_ellipsoid_mesh(
        center: Vec3,
        extents: Vec3,
        rings: usize,
        sectors: usize,
        material_slot: usize,
    ) -> CreatureBaseMesh {
        let mut positions = Vec::new();
        let mut uvs = Vec::new();
        let mut indices = Vec::new();

        for r in 0..=rings {
            let v = r as f32 / rings as f32;
            let phi = v * PI;
            let sin_p = phi.sin();
            let cos_p = phi.cos();
            for s in 0..=sectors {
                let u = s as f32 / sectors as f32;
                let theta = u * TAU;
                let dir = Vec3::new(sin_p * theta.cos(), cos_p, sin_p * theta.sin());
                positions.push(center + dir * extents);
                uvs.push(Vec2::new(u, v));
            }
        }

        let stride = sectors + 1;
        for r in 0..rings {
            for s in 0..sectors {
                let a = (r * stride + s) as u32;
                let b = a + 1;
                let c = ((r + 1) * stride + s) as u32;
                let d = c + 1;
                if r > 0 {
                    indices.extend_from_slice(&[a, c, b]);
                }
                if r + 1 < rings {
                    indices.extend_from_slice(&[b, c, d]);
                }
            }
        }

        let normals = compute_smooth_normals(&positions, &indices);
        let tri_count = indices.len() / 3;
        CreatureBaseMesh {
            positions,
            normals,
            uvs,
            indices,
            triangle_materials: vec![material_slot; tri_count],
        }
    }

    #[test]
    fn all_skeleton_templates_and_custom_limb_build_valid_rigs() {
        // 1. Quadruped
        let quad = SkeletonTemplate::quadruped(1.2);
        let quad_rig = quad.to_rig().expect("quadruped rig must build");
        assert_eq!(quad_rig.bones().count(), 28);
        assert!(quad_rig.find("Pelvis").is_some());
        assert!(quad_rig.find("Jaw").is_some());
        assert!(quad_rig.find("Tail3").is_some());
        assert!(quad_rig.find("FL_Paw").is_some());
        assert!(quad_rig.find("RR_Paw").is_some());

        // 2. Winged dragon
        let mut dragon = SkeletonTemplate::winged_dragon(1.0);
        let dragon_rig = dragon.to_rig().expect("dragon rig must build");
        assert_eq!(dragon_rig.bones().count(), 38);
        assert!(dragon_rig.find("LeftWingTip").is_some());
        assert!(dragon_rig.find("RightWingTip").is_some());
        assert!(dragon_rig.find("LeftHornSocket").is_some());
        assert!(dragon_rig.find("RightHornSocket").is_some());
        let left_horn = dragon_rig.find("LeftHornSocket").unwrap();
        let head = dragon_rig.find("Head").unwrap();
        assert_eq!(dragon_rig.bone(left_horn).unwrap().parent(), Some(head));

        // 3. Custom asymmetric 5-segment wing finger / tentacle via add_limb
        let tentacle = LimbSpec {
            name_prefix: "LeftWingFinger".to_owned(),
            parent_bone: "LeftWingWrist".to_owned(),
            joint_offsets: vec![
                Vec3::new(0.25, -0.05, -0.18),
                Vec3::new(0.25, -0.08, -0.20),
                Vec3::new(0.22, -0.10, -0.22),
                Vec3::new(0.20, -0.12, -0.22),
                Vec3::new(0.18, -0.12, -0.20),
            ],
        };
        dragon.add_limb(&tentacle).expect("add_limb must succeed");
        let augmented_rig = dragon.to_rig().expect("augmented dragon rig must build");
        assert_eq!(augmented_rig.bones().count(), 43);
        let f0 = augmented_rig.find("LeftWingFinger_0").unwrap();
        let f4 = augmented_rig.find("LeftWingFinger_4").unwrap();
        let wrist = augmented_rig.find("LeftWingWrist").unwrap();
        assert_eq!(augmented_rig.bone(f0).unwrap().parent(), Some(wrist));
        assert!(augmented_rig.up(f4).any(|id| id == wrist));

        // Duplicate limb name rejected atomically
        assert!(dragon.add_limb(&tentacle).is_err());

        // 4. Serpentine
        let snake = SkeletonTemplate::serpentine(12, 3.6);
        let snake_rig = snake.to_rig().expect("serpentine rig must build");
        assert_eq!(snake_rig.bones().count(), 14);
        assert!(snake_rig.find("Head").is_some());
        assert!(snake_rig.find("Jaw").is_some());
        assert!(snake_rig.find("Spine11").is_some());

        // 5. Asymmetric mech
        let mech = SkeletonTemplate::asymmetric_mech(1.5);
        let mech_rig = mech.to_rig().expect("asymmetric mech rig must build");
        assert_eq!(mech_rig.bones().count(), 20);
        // Verify genuine asymmetry: 2-segment right cannon vs 4-segment left claw + finger
        assert!(mech_rig.find("RightCannonArm1").is_some());
        assert!(mech_rig.find("RightCannonArm2").is_none());
        assert!(mech_rig.find("LeftClawArm3").is_some());
        assert!(mech_rig.find("LeftClawFinger").is_some());
        assert!(mech_rig.find("LeftReverseKnee").is_some());
        assert!(mech_rig.find("RightReverseKnee").is_some());
    }

    #[test]
    fn winged_horned_dragon_compiles_to_glb_and_parses_as_model() {
        let skeleton = SkeletonTemplate::winged_dragon(1.0);
        let body = make_ellipsoid_mesh(
            Vec3::new(0.0, 1.05, 0.10),
            Vec3::new(0.45, 0.40, 0.95),
            10,
            16,
            0,
        );

        let character = CreatureBuilder::new(skeleton)
            .with_base_mesh(body)
            .with_skin_bind(SkinBindConfig {
                falloff_power: 3.0,
                max_influences: 4,
            })
            .with_material(CreatureMaterialSpec::new(
                "DragonScales",
                Color::rgb(0.48, 0.12, 0.10),
                0.55,
                0.08,
            ))
            .with_material(CreatureMaterialSpec::new(
                "HornKeratin",
                Color::rgb(0.22, 0.19, 0.16),
                0.38,
                0.05,
            ))
            .with_material(CreatureMaterialSpec::new(
                "WingPatagium",
                Color::rgb(0.32, 0.08, 0.08),
                0.72,
                0.0,
            ))
            .with_attachment(AnatomyAttachment {
                name: "LeftHorn".to_owned(),
                attach_bone: "LeftHornSocket".to_owned(),
                local_offset: Vec3::ZERO,
                local_rotation: Quat::from_rotation_z(-0.25),
                material_slot: 1,
                kind: AnatomyKind::CurvedHorn {
                    length: 0.45,
                    base_thickness: 0.055,
                    tip_thickness: 0.004,
                    curl_angle_rad: -0.95,
                    segments: 10,
                    sides: 10,
                },
            })
            .with_attachment(AnatomyAttachment {
                name: "RightHorn".to_owned(),
                attach_bone: "RightHornSocket".to_owned(),
                local_offset: Vec3::ZERO,
                local_rotation: Quat::from_rotation_z(0.25),
                material_slot: 1,
                kind: AnatomyKind::CurvedHorn {
                    length: 0.45,
                    base_thickness: 0.055,
                    tip_thickness: 0.004,
                    curl_angle_rad: -0.95,
                    segments: 10,
                    sides: 10,
                },
            })
            .with_attachment(AnatomyAttachment {
                name: "FrontLeftClaw".to_owned(),
                attach_bone: "FL_Paw".to_owned(),
                local_offset: Vec3::new(0.0, 0.0, 0.06),
                local_rotation: Quat::from_rotation_x(FRAC_PI_2),
                material_slot: 1,
                kind: AnatomyKind::Claw {
                    length: 0.14,
                    base_thickness: 0.025,
                    hook_angle_rad: 0.85,
                    segments: 6,
                    sides: 8,
                },
            })
            .with_attachment(AnatomyAttachment {
                name: "FrontRightClaw".to_owned(),
                attach_bone: "FR_Paw".to_owned(),
                local_offset: Vec3::new(0.0, 0.0, 0.06),
                local_rotation: Quat::from_rotation_x(FRAC_PI_2),
                material_slot: 1,
                kind: AnatomyKind::Claw {
                    length: 0.14,
                    base_thickness: 0.025,
                    hook_angle_rad: 0.85,
                    segments: 6,
                    sides: 8,
                },
            })
            .with_attachment(AnatomyAttachment {
                name: "LeftWingMembrane".to_owned(),
                attach_bone: "LeftWingShoulder".to_owned(),
                local_offset: Vec3::ZERO,
                local_rotation: Quat::IDENTITY,
                material_slot: 2,
                kind: AnatomyKind::WingMembrane {
                    span: 2.1,
                    chord: 0.95,
                    subdivisions: 8,
                },
            })
            .with_attachment(AnatomyAttachment {
                name: "RightWingMembrane".to_owned(),
                attach_bone: "RightWingShoulder".to_owned(),
                local_offset: Vec3::ZERO,
                local_rotation: Quat::from_rotation_y(PI),
                material_slot: 2,
                kind: AnatomyKind::WingMembrane {
                    span: 2.1,
                    chord: 0.95,
                    subdivisions: 8,
                },
            })
            .with_corrective_shape(CorrectiveShapeSpec {
                name: "Corrective_LeftWingElbow_Fold".to_owned(),
                driven_bone: "LeftWingElbow".to_owned(),
                trigger_axis: Vec3::Z,
                trigger_angle_rad: 1.2,
                bulge_direction: Vec3::Y,
                bulge_amplitude: 0.06,
                influence_extent: 0.9,
            })
            .with_corrective_shape(CorrectiveShapeSpec {
                name: "Corrective_Spine2_Arch".to_owned(),
                driven_bone: "Spine2".to_owned(),
                trigger_axis: Vec3::X,
                trigger_angle_rad: 0.8,
                bulge_direction: Vec3::Y,
                bulge_amplitude: 0.05,
                influence_extent: 0.75,
            })
            .build()
            .expect("winged dragon Character must build");

        assert_eq!(character.rig.bones().count(), 38);
        assert_eq!(character.materials.len(), 3);
        assert!(character.mesh.faces().count() > 200);
        assert_eq!(character.mesh.shapes.len(), 2);

        let glb = character.to_glb().expect("dragon to_glb() must succeed");
        assert!(
            glb.starts_with(b"glTF"),
            "must emit valid binary glTF header"
        );
        assert!(glb.len() > 1024);

        let model = character
            .model()
            .expect("dragon Character::model() must parse");
        assert_eq!(model.bone_names().len(), 38);
        assert!(model.bone_names().contains(&"LeftWingElbow"));
        assert!(model.bone_names().contains(&"RightHornSocket"));
        assert_eq!(model.morph_names().len(), 2);
        assert!(model
            .morph_names()
            .contains(&"Corrective_LeftWingElbow_Fold"));
        assert!(model.morph_names().contains(&"Corrective_Spine2_Arch"));
        assert!(model.size().length() > 0.5);
    }

    #[test]
    fn asymmetric_mech_with_armor_plates_compiles_to_character_and_model() {
        let skeleton = SkeletonTemplate::asymmetric_mech(1.0);
        let rig_preview = skeleton.to_rig().expect("mech rig");
        let turret_bone = rig_preview.find("TurretHead").unwrap();

        let idle_motion = Motion {
            name: "TurretScan".to_owned(),
            bones: vec![BoneTrack {
                bone: turret_bone,
                turns: vec![
                    (0.0, Quat::IDENTITY),
                    (0.5, Quat::from_rotation_y(0.4)),
                    (1.0, Quat::IDENTITY),
                ],
                shifts: Vec::new(),
            }],
            shapes: Vec::new(),
        };

        let character = CreatureBuilder::new(skeleton)
            .with_skin_bind(SkinBindConfig {
                falloff_power: 6.0,
                max_influences: 2,
            })
            .with_material(CreatureMaterialSpec::new(
                "GunmetalArmor",
                Color::rgb(0.28, 0.31, 0.35),
                0.32,
                0.88,
            ))
            .with_material(CreatureMaterialSpec::new(
                "HazardTrim",
                Color::rgb(0.85, 0.62, 0.12),
                0.40,
                0.25,
            ))
            .with_attachment(AnatomyAttachment {
                name: "TorsoChassis".to_owned(),
                attach_bone: "Torso".to_owned(),
                local_offset: Vec3::ZERO,
                local_rotation: Quat::IDENTITY,
                material_slot: 0,
                kind: AnatomyKind::ArmorPlate {
                    size: Vec3::new(0.82, 0.68, 0.58),
                    bevel: 0.06,
                },
            })
            .with_attachment(AnatomyAttachment {
                name: "TurretShell".to_owned(),
                attach_bone: "TurretHead".to_owned(),
                local_offset: Vec3::ZERO,
                local_rotation: Quat::IDENTITY,
                material_slot: 1,
                kind: AnatomyKind::ArmorPlate {
                    size: Vec3::new(0.44, 0.30, 0.48),
                    bevel: 0.04,
                },
            })
            .with_attachment(AnatomyAttachment {
                name: "RightCannonBarrel".to_owned(),
                attach_bone: "RightCannonArm1".to_owned(),
                local_offset: Vec3::new(0.0, 0.0, 0.20),
                local_rotation: Quat::IDENTITY,
                material_slot: 0,
                kind: AnatomyKind::ArmorPlate {
                    size: Vec3::new(0.24, 0.24, 0.92),
                    bevel: 0.03,
                },
            })
            .with_attachment(AnatomyAttachment {
                name: "LeftClawForearm".to_owned(),
                attach_bone: "LeftClawArm2".to_owned(),
                local_offset: Vec3::ZERO,
                local_rotation: Quat::IDENTITY,
                material_slot: 1,
                kind: AnatomyKind::ArmorPlate {
                    size: Vec3::new(0.20, 0.34, 0.22),
                    bevel: 0.025,
                },
            })
            .with_attachment(AnatomyAttachment {
                name: "LeftClawTalon".to_owned(),
                attach_bone: "LeftClawFinger".to_owned(),
                local_offset: Vec3::ZERO,
                local_rotation: Quat::from_rotation_x(FRAC_PI_2),
                material_slot: 0,
                kind: AnatomyKind::Claw {
                    length: 0.22,
                    base_thickness: 0.03,
                    hook_angle_rad: 0.65,
                    segments: 5,
                    sides: 6,
                },
            })
            .with_motion(idle_motion)
            .build()
            .expect("asymmetric mech Character must build");

        assert_eq!(character.rig.bones().count(), 20);
        assert_eq!(character.materials.len(), 2);
        assert_eq!(character.motions.len(), 1);

        let glb = character.to_glb().expect("mech to_glb() must succeed");
        assert!(glb.starts_with(b"glTF"));

        let model = character
            .model()
            .expect("mech Character::model() must parse");
        assert_eq!(model.bone_names().len(), 20);
        assert!(model.bone_names().contains(&"RightCannonArm1"));
        assert!(model.bone_names().contains(&"LeftClawFinger"));
        assert_eq!(model.clips().len(), 1);
    }

    #[test]
    fn corrective_weight_ramps_smoothly_from_rest_to_trigger_angle() {
        let spec = CorrectiveShapeSpec {
            name: "Corrective_LeftElbow_Bend".to_owned(),
            driven_bone: "LeftClawArm1".to_owned(),
            trigger_axis: Vec3::X,
            trigger_angle_rad: FRAC_PI_2,
            bulge_direction: Vec3::Y,
            bulge_amplitude: 0.04,
            influence_extent: 0.3,
        };

        // Rest pose -> 0.0
        let w_rest = evaluate_corrective_weight(&spec, Quat::IDENTITY);
        assert!(w_rest.abs() < 1e-6, "expected 0.0 at rest, got {w_rest}");

        // Negative bend (opposite direction) -> clamped 0.0
        let w_neg = evaluate_corrective_weight(&spec, Quat::from_axis_angle(Vec3::X, -0.5));
        assert!(
            w_neg.abs() < 1e-6,
            "expected 0.0 on opposite bend, got {w_neg}"
        );

        // Quarter, half, three-quarter progress -> strictly monotonic Hermite curve
        let w_q1 =
            evaluate_corrective_weight(&spec, Quat::from_axis_angle(Vec3::X, FRAC_PI_2 * 0.25));
        let w_half =
            evaluate_corrective_weight(&spec, Quat::from_axis_angle(Vec3::X, FRAC_PI_2 * 0.5));
        let w_q3 =
            evaluate_corrective_weight(&spec, Quat::from_axis_angle(Vec3::X, FRAC_PI_2 * 0.75));
        assert!(
            (w_half - 0.5).abs() < 1e-4,
            "expected 0.5 at midpoint, got {w_half}"
        );
        assert!(w_q1 > 0.0 && w_q1 < w_half);
        assert!(w_q3 > w_half && w_q3 < 1.0);

        // Full trigger angle -> 1.0
        let w_full = evaluate_corrective_weight(&spec, Quat::from_axis_angle(Vec3::X, FRAC_PI_2));
        assert!(
            (w_full - 1.0).abs() < 1e-5,
            "expected 1.0 at trigger angle, got {w_full}"
        );

        // Beyond trigger angle -> clamped 1.0
        let w_over =
            evaluate_corrective_weight(&spec, Quat::from_axis_angle(Vec3::X, FRAC_PI_2 * 1.4));
        assert!(
            (w_over - 1.0).abs() < 1e-5,
            "expected clamped 1.0 beyond trigger, got {w_over}"
        );

        // Standalone build_corrective_shape_key builds localized moves around driven_bone
        let template = SkeletonTemplate::asymmetric_mech(1.0);
        let bone_pos = template.bone("LeftClawArm1").unwrap().world_position;
        let positions = vec![
            bone_pos + Vec3::new(0.05, 0.0, 0.0),
            bone_pos + Vec3::new(5.0, 0.0, 0.0),
        ];
        let shape = build_corrective_shape_key(&spec, &positions, &template)
            .expect("shape key must be generated");
        assert_eq!(shape.name, spec.name);
        assert_eq!(
            shape.moves.len(),
            1,
            "only vertex within influence_extent should move"
        );
    }

    #[test]
    fn cloth_simulator_drapes_deterministically_respects_pins_and_colliders() {
        let grid_spec = ClothGrid {
            cols: 9,
            rows: 9,
            size: [1.2, 1.2],
            origin: Vec3::new(-0.6, 1.6, -0.6),
            pin_top_row: true,
        };
        let mut sim_a = ClothSimulator::from_grid(&grid_spec);
        let mut sim_b = ClothSimulator::from_grid(&grid_spec);

        let initial_top_row: Vec<Vec3> = sim_a.positions()[..9].to_vec();
        let initial_bottom_y = sim_a.positions()[sim_a.positions().len() - 1].y;

        let sphere = ClothCollider::Sphere {
            center: Vec3::new(0.0, 1.15, 0.05),
            extent: 0.32,
        };
        let capsule = ClothCollider::Capsule {
            start: Vec3::new(-0.45, 0.75, 0.25),
            end: Vec3::new(0.45, 0.75, 0.25),
            thickness: 0.16,
        };
        let colliders = [sphere, capsule];
        let config = ClothSimConfig {
            gravity: Vec3::new(0.0, -9.81, 0.0),
            wind: Vec3::new(0.0, 0.0, 2.2),
            ..ClothSimConfig::default()
        };

        for _ in 0..90 {
            sim_a.step(1.0 / 60.0, &config, &colliders);
            sim_b.step(1.0 / 60.0, &config, &colliders);
        }

        // Exact determinism across identical runs.
        assert_eq!(sim_a.positions(), sim_b.positions());

        // Pinned top row stayed strictly fixed.
        for (idx, expected) in initial_top_row.iter().enumerate() {
            assert!(sim_a.is_pinned(idx));
            assert_eq!(sim_a.positions()[idx], *expected);
        }

        // Bottom edge draped noticeably downward under gravity.
        let final_bottom_y = sim_a.positions()[sim_a.positions().len() - 1].y;
        assert!(
            final_bottom_y < initial_bottom_y - 0.35,
            "cloth should drape downward: initial={initial_bottom_y}, final={final_bottom_y}"
        );

        // All unpinned particles remain outside both Sphere and Capsule colliders.
        for (idx, &pos) in sim_a.positions().iter().enumerate() {
            if sim_a.is_pinned(idx) {
                continue;
            }
            if let ClothCollider::Sphere { center, extent } = sphere {
                let dist = pos.distance(center);
                assert!(
                    dist >= extent - 1e-4,
                    "particle {idx} penetrated sphere collider: dist={dist} < extent={extent}"
                );
            }
            if let ClothCollider::Capsule {
                start,
                end,
                thickness,
            } = capsule
            {
                let dist = pos.distance(closest_point_on_segment(pos, start, end));
                assert!(
                    dist >= thickness - 1e-4,
                    "particle {idx} penetrated capsule collider: dist={dist} < thickness={thickness}"
                );
            }
        }

        // Moving a pinned collar vertex updates cleanly and stays pinned.
        let moved = Vec3::new(-0.6, 1.85, -0.5);
        sim_a.set_pinned_position(0, moved);
        sim_a.step(1.0 / 60.0, &config, &colliders);
        assert_eq!(sim_a.positions()[0], moved);

        // Normals are finite unit vectors.
        let normals = sim_a.compute_normals();
        assert_eq!(normals.len(), sim_a.positions().len());
        assert!(normals
            .iter()
            .all(|n| n.is_finite() && (n.length() - 1.0).abs() < 1e-3));
    }

    #[test]
    fn all_anatomy_kinds_generate_valid_outward_indexed_meshes() {
        let kinds = [
            AnatomyKind::CurvedHorn {
                length: 0.4,
                base_thickness: 0.06,
                tip_thickness: 0.005,
                curl_angle_rad: 1.1,
                segments: 8,
                sides: 8,
            },
            AnatomyKind::FangTooth {
                length: 0.09,
                base_width: 0.03,
                curve: 0.25,
                sides: 8,
            },
            AnatomyKind::Claw {
                length: 0.16,
                base_thickness: 0.025,
                hook_angle_rad: 0.9,
                segments: 6,
                sides: 8,
            },
            AnatomyKind::TailSpike {
                length: 0.22,
                base_width: 0.09,
                sides: 6,
            },
            AnatomyKind::ArmorPlate {
                size: Vec3::new(0.5, 0.35, 0.12),
                bevel: 0.02,
            },
            AnatomyKind::WingMembrane {
                span: 1.6,
                chord: 0.75,
                subdivisions: 6,
            },
        ];

        for kind in &kinds {
            let mesh = generate_anatomy_mesh(kind);
            assert!(!mesh.positions.is_empty());
            assert_eq!(mesh.positions.len(), mesh.normals.len());
            assert_eq!(mesh.positions.len(), mesh.uvs.len());
            assert!(!mesh.indices.is_empty() && mesh.indices.len().is_multiple_of(3));
            for &tri in mesh.indices.as_chunks::<3>().0 {
                assert_ne!(tri[0], tri[1]);
                assert_ne!(tri[1], tri[2]);
                assert_ne!(tri[2], tri[0]);
                for idx in tri {
                    assert!((idx as usize) < mesh.positions.len());
                }
            }
            assert!(mesh.positions.iter().all(|p| p.is_finite()));
            assert!(mesh
                .normals
                .iter()
                .all(|n| n.is_finite() && n.length() > 0.5));
        }
    }

    #[test]
    fn auto_weights_normalize_and_favor_nearest_bone_segments() {
        let template = SkeletonTemplate::serpentine(4, 2.0);
        let rig = template.to_rig().unwrap();
        let spine0_id = rig.find("Spine0").unwrap();
        let spine2_id = rig.find("Spine2").unwrap();
        let spine3_id = rig.find("Spine3").unwrap();
        let spine0_pos = template.bone("Spine0").unwrap().world_position;
        let spine1_pos = template.bone("Spine1").unwrap().world_position;
        let tail_pos = template.bone("Spine3").unwrap().world_position;

        let mid_spine0 = spine0_pos.lerp(spine1_pos, 0.5) + Vec3::new(0.02, 0.0, 0.0);
        let positions = [mid_spine0, tail_pos];
        let weights = compute_auto_weights(
            &positions,
            &template,
            &SkinBindConfig {
                falloff_power: 4.0,
                max_influences: 2,
            },
        );
        assert_eq!(weights.len(), 2);
        for w in &weights {
            let shares = w.shares();
            assert!(!shares.is_empty() && shares.len() <= 2);
            let sum: f32 = shares.iter().map(|(_, s)| *s).sum();
            assert!(
                (sum - 1.0).abs() < 1e-5,
                "weights must sum to 1.0, got {sum}"
            );
        }
        // Midpoint along Spine0->Spine1 segment is dominated by Spine0.
        assert!(weights[0].share(spine0_id) > 0.9);
        // Right at the Spine2->Spine3 joint seam, both adjacent bones share influence evenly.
        assert!(weights[1].share(spine2_id) >= 0.45);
        assert!(weights[1].share(spine3_id) >= 0.45);
    }

    #[test]
    fn skeleton_validation_rejects_cycles_duplicates_and_missing_parents() {
        let cyclic = SkeletonTemplate {
            name: "cyclic".to_owned(),
            bones: vec![
                BoneSpec::new("A", Some("B"), Vec3::ZERO),
                BoneSpec::new("B", Some("A"), Vec3::Y),
            ],
        };
        assert!(cyclic.to_rig().is_err());

        let dup = SkeletonTemplate {
            name: "dup".to_owned(),
            bones: vec![
                BoneSpec::new("Root", Option::<&str>::None, Vec3::ZERO),
                BoneSpec::new("Root", Option::<&str>::None, Vec3::Y),
            ],
        };
        assert!(dup.to_rig().is_err());

        let missing = SkeletonTemplate {
            name: "missing".to_owned(),
            bones: vec![BoneSpec::new("Child", Some("Ghost"), Vec3::Y)],
        };
        assert!(missing.to_rig().is_err());

        // Out-of-order parent/child declaration still builds cleanly via topological sort.
        let unordered = SkeletonTemplate {
            name: "unordered".to_owned(),
            bones: vec![
                BoneSpec::new("Tip", Some("Mid"), Vec3::new(0.0, 2.0, 0.0)),
                BoneSpec::new("Mid", Some("Base"), Vec3::new(0.0, 1.0, 0.0)),
                BoneSpec::new("Base", Option::<&str>::None, Vec3::ZERO),
            ],
        };
        let rig = unordered
            .to_rig()
            .expect("topological sort should handle out-of-order bones");
        assert_eq!(rig.bones().count(), 3);
        let tip = rig.find("Tip").unwrap();
        let mid = rig.find("Mid").unwrap();
        assert_eq!(rig.bone(tip).unwrap().parent(), Some(mid));
    }

    #[test]
    fn extracted_and_render_tri_mesh_adapters_build_valid_characters() {
        let skeleton = SkeletonTemplate::serpentine(3, 1.5);

        // Adapter from sdf_sculpt::ExtractedMesh
        let extracted = ExtractedMesh {
            positions: vec![
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(0.4, 0.0, 0.0),
                Vec3::new(0.2, 0.4, 0.0),
                Vec3::new(0.2, 0.2, 0.4),
            ],
            normals: vec![Vec3::Y; 4],
            indices: vec![0, 1, 2, 0, 1, 3, 1, 2, 3, 2, 0, 3],
        };
        let from_sdf = CreatureBuilder::new(skeleton.clone())
            .with_extracted_mesh(&extracted, 0)
            .build()
            .expect("ExtractedMesh should build into Character");
        assert!(from_sdf.model().is_ok());

        // Adapter from poly_edit::RenderTriMesh
        let render = RenderTriMesh {
            positions: extracted.positions,
            normals: extracted.normals,
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.5, 1.0], [0.5, 0.5]],
            indices: extracted.indices,
            triangle_materials: vec![0, 0, 0, 0],
        };
        let from_poly = CreatureBuilder::new(skeleton)
            .with_render_tri_mesh(&render)
            .build()
            .expect("RenderTriMesh should build into Character");
        assert!(from_poly.model().is_ok());
    }

    #[test]
    fn creature_specs_round_trip_through_serde_json() {
        let template = SkeletonTemplate::winged_dragon(1.0);
        let json = serde_json::to_string(&template).expect("serialize template");
        let parsed: SkeletonTemplate = serde_json::from_str(&json).expect("deserialize template");
        assert_eq!(template, parsed);

        let attachment = AnatomyAttachment {
            name: "Spike".to_owned(),
            attach_bone: "Tail3".to_owned(),
            local_offset: Vec3::new(0.0, 0.05, 0.0),
            local_rotation: Quat::IDENTITY,
            material_slot: 0,
            kind: AnatomyKind::TailSpike {
                length: 0.2,
                base_width: 0.07,
                sides: 6,
            },
        };
        let att_json = serde_json::to_string(&attachment).expect("serialize attachment");
        let att_parsed: AnatomyAttachment =
            serde_json::from_str(&att_json).expect("deserialize attachment");
        assert_eq!(attachment, att_parsed);
    }
}
