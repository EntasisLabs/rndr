//! Articulated active/powered ragdolls and impact-threshold destructible props
//! built on top of [`crate::physics::PhysicsEngine`].

use std::collections::{HashMap, HashSet};

use rndr_motion::glam::{Quat, Vec3};

use crate::physics::{
    BodyDesc, BodyId, BodyKind, CollisionGroup, JointId, JointKind, PhysicsEngine,
};

/// Default surface friction applied to ragdoll limb capsules.
const RAGDOLL_FRICTION: f32 = 0.6;
/// Default restitution applied to ragdoll limb capsules.
const RAGDOLL_RESTITUTION: f32 = 0.05;
/// Mild linear damping keeping dynamic ragdoll limbs numerically calm.
const RAGDOLL_LINEAR_DAMPING: f32 = 0.15;
/// Mild angular damping curbing unrealistic high-frequency limb spin.
const RAGDOLL_ANGULAR_DAMPING: f32 = 0.45;
/// Fallback timestep used when a caller passes a non-positive or non-finite `dt`.
const FALLBACK_DT: f32 = 1.0 / 60.0;
/// Maximum linear acceleration (`m/s²`) permitted from the active-ragdoll PD controller.
const MAX_PD_LINEAR_ACCEL: f32 = 250.0;
/// Maximum angular acceleration (`rad/s²`) permitted from the active-ragdoll PD controller.
const MAX_PD_ANGULAR_ACCEL: f32 = 250.0;
/// Minimum positive half-extent used when sanitizing destructible prop geometry.
const MIN_PROP_EXTENT: f32 = 0.02;
/// Minimum positive mass (`kg`) assigned to scaled ragdoll limbs or debris shards.
const MIN_BODY_MASS: f32 = 0.05;
/// Default outward scatter speed (`m/s`) for fractured crate debris.
const DEFAULT_CRATE_SCATTER_SPEED: f32 = 3.0;
/// Default outward scatter speed (`m/s`) for fractured stone pillar chunks.
const DEFAULT_PILLAR_SCATTER_SPEED: f32 = 2.2;

/// Rotational constraint applied between a child ragdoll limb and its parent limb.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RagdollJointLimit {
    /// Ball-and-socket joint with a symmetric angular swing limit in radians.
    Spherical {
        /// Maximum symmetric swing angle in radians around each rotation axis.
        swing_limit: f32,
    },
    /// Single-axis hinge joint constrained between `min_angle` and `max_angle` radians.
    Hinge {
        /// Hinge axis expressed in local limb coordinates.
        axis: Vec3,
        /// Lower angular limit in radians.
        min_angle: f32,
        /// Upper angular limit in radians.
        max_angle: f32,
    },
    /// Rigidly locked connection allowing no relative translation or rotation.
    Fixed,
}

/// Specification of a single articulated capsule limb in a [`RagdollBlueprint`].
#[derive(Clone, Debug, PartialEq)]
pub struct RagdollLimbSpec {
    /// Unique name identifying this bone within its ragdoll blueprint.
    pub bone_name: String,
    /// Name of the parent bone, or `None` for the root limb of the ragdoll.
    pub parent_bone: Option<String>,
    /// Center position of this limb in ragdoll-local rest space.
    pub rest_position: Vec3,
    /// Orientation of this limb in ragdoll-local rest space.
    pub rest_rotation: Quat,
    /// Half-height of the limb's vertical capsule cylinder segment.
    pub capsule_half_height: f32,
    /// Radial thickness of the limb's capsule collider.
    pub capsule_extent: f32,
    /// Mass of this limb in kilograms when dynamically simulated.
    pub mass: f32,
    /// Joint anchor point expressed in this limb's local space where it attaches to its parent.
    pub joint_pivot_local: Vec3,
    /// Constraint type and angular limits connecting this limb to its parent.
    pub joint_limit: RagdollJointLimit,
}

/// Reusable articulated skeleton template used to spawn [`RagdollInstance`] bodies and joints.
#[derive(Clone, Debug, PartialEq)]
pub struct RagdollBlueprint {
    /// Human-readable template identifier.
    pub name: String,
    /// Ordered limb specifications defining the articulated tree.
    pub limbs: Vec<RagdollLimbSpec>,
}

impl RagdollBlueprint {
    /// Builds an 11-limb articulated humanoid blueprint scaled uniformly by `scale`.
    ///
    /// Includes `Pelvis`, `Torso`, `Head`, `UpperArmL`/`UpperArmR`, `ForearmL`/`ForearmR`,
    /// `ThighL`/`ThighR`, and `ShinL`/`ShinR` with spherical hips, shoulders, waist, and neck
    /// and revolute hinge elbows and knees.
    pub fn humanoid(scale: f32) -> Self {
        let s = sanitize_scale(scale);
        let mass_scale = s * s * s;
        let limb = |bone_name: &str,
                    parent_bone: Option<&str>,
                    rest_position: Vec3,
                    capsule_half_height: f32,
                    capsule_extent: f32,
                    mass: f32,
                    joint_pivot_local: Vec3,
                    joint_limit: RagdollJointLimit| RagdollLimbSpec {
            bone_name: bone_name.to_string(),
            parent_bone: parent_bone.map(str::to_string),
            rest_position: rest_position * s,
            rest_rotation: Quat::IDENTITY,
            capsule_half_height: capsule_half_height * s,
            capsule_extent: capsule_extent * s,
            mass: (mass * mass_scale).max(MIN_BODY_MASS),
            joint_pivot_local: joint_pivot_local * s,
            joint_limit,
        };

        Self {
            name: "Humanoid".to_string(),
            limbs: vec![
                limb(
                    "Pelvis",
                    None,
                    Vec3::new(0.0, 0.94, 0.0),
                    0.05,
                    0.12,
                    12.0,
                    Vec3::ZERO,
                    RagdollJointLimit::Fixed,
                ),
                limb(
                    "Torso",
                    Some("Pelvis"),
                    Vec3::new(0.0, 1.28, 0.0),
                    0.16,
                    0.14,
                    24.0,
                    Vec3::new(0.0, -0.22, 0.0),
                    RagdollJointLimit::Spherical { swing_limit: 0.55 },
                ),
                limb(
                    "Head",
                    Some("Torso"),
                    Vec3::new(0.0, 1.69, 0.0),
                    0.04,
                    0.11,
                    5.0,
                    Vec3::new(0.0, -0.13, 0.0),
                    RagdollJointLimit::Spherical { swing_limit: 0.65 },
                ),
                limb(
                    "UpperArmL",
                    Some("Torso"),
                    Vec3::new(-0.22, 1.30, 0.0),
                    0.11,
                    0.055,
                    3.0,
                    Vec3::new(0.0, 0.16, 0.0),
                    RagdollJointLimit::Spherical { swing_limit: 1.45 },
                ),
                limb(
                    "UpperArmR",
                    Some("Torso"),
                    Vec3::new(0.22, 1.30, 0.0),
                    0.11,
                    0.055,
                    3.0,
                    Vec3::new(0.0, 0.16, 0.0),
                    RagdollJointLimit::Spherical { swing_limit: 1.45 },
                ),
                limb(
                    "ForearmL",
                    Some("UpperArmL"),
                    Vec3::new(-0.22, 0.98, 0.0),
                    0.11,
                    0.045,
                    2.0,
                    Vec3::new(0.0, 0.16, 0.0),
                    RagdollJointLimit::Hinge {
                        axis: Vec3::X,
                        min_angle: -2.35,
                        max_angle: 0.05,
                    },
                ),
                limb(
                    "ForearmR",
                    Some("UpperArmR"),
                    Vec3::new(0.22, 0.98, 0.0),
                    0.11,
                    0.045,
                    2.0,
                    Vec3::new(0.0, 0.16, 0.0),
                    RagdollJointLimit::Hinge {
                        axis: Vec3::X,
                        min_angle: -2.35,
                        max_angle: 0.05,
                    },
                ),
                limb(
                    "ThighL",
                    Some("Pelvis"),
                    Vec3::new(-0.11, 0.67, 0.0),
                    0.15,
                    0.075,
                    7.5,
                    Vec3::new(0.0, 0.21, 0.0),
                    RagdollJointLimit::Spherical { swing_limit: 1.15 },
                ),
                limb(
                    "ThighR",
                    Some("Pelvis"),
                    Vec3::new(0.11, 0.67, 0.0),
                    0.15,
                    0.075,
                    7.5,
                    Vec3::new(0.0, 0.21, 0.0),
                    RagdollJointLimit::Spherical { swing_limit: 1.15 },
                ),
                limb(
                    "ShinL",
                    Some("ThighL"),
                    Vec3::new(-0.11, 0.24, 0.0),
                    0.16,
                    0.06,
                    4.5,
                    Vec3::new(0.0, 0.22, 0.0),
                    RagdollJointLimit::Hinge {
                        axis: Vec3::X,
                        min_angle: -0.05,
                        max_angle: 2.35,
                    },
                ),
                limb(
                    "ShinR",
                    Some("ThighR"),
                    Vec3::new(0.11, 0.24, 0.0),
                    0.16,
                    0.06,
                    4.5,
                    Vec3::new(0.0, 0.22, 0.0),
                    RagdollJointLimit::Hinge {
                        axis: Vec3::X,
                        min_angle: -0.05,
                        max_angle: 2.35,
                    },
                ),
            ],
        }
    }

    /// Builds a 12-limb asymmetric boss brute blueprint inspired by the Ossified Brute.
    ///
    /// Pairs a heavy two-segment muscular left arm (`MuscularUpperArmL`, `MuscularForearmL`)
    /// with an elongated three-segment skeletal right arm (`SkeletalUpperArmR`,
    /// `SkeletalForearmR`, `SkeletalClawR`) alongside a massive torso, pelvis, head, and legs.
    pub fn asymmetric_brute(scale: f32) -> Self {
        let s = sanitize_scale(scale);
        let mass_scale = s * s * s;
        let limb = |bone_name: &str,
                    parent_bone: Option<&str>,
                    rest_position: Vec3,
                    capsule_half_height: f32,
                    capsule_extent: f32,
                    mass: f32,
                    joint_pivot_local: Vec3,
                    joint_limit: RagdollJointLimit| RagdollLimbSpec {
            bone_name: bone_name.to_string(),
            parent_bone: parent_bone.map(str::to_string),
            rest_position: rest_position * s,
            rest_rotation: Quat::IDENTITY,
            capsule_half_height: capsule_half_height * s,
            capsule_extent: capsule_extent * s,
            mass: (mass * mass_scale).max(MIN_BODY_MASS),
            joint_pivot_local: joint_pivot_local * s,
            joint_limit,
        };

        Self {
            name: "AsymmetricBrute".to_string(),
            limbs: vec![
                limb(
                    "Pelvis",
                    None,
                    Vec3::new(0.0, 1.24, 0.0),
                    0.09,
                    0.21,
                    36.0,
                    Vec3::ZERO,
                    RagdollJointLimit::Fixed,
                ),
                limb(
                    "Torso",
                    Some("Pelvis"),
                    Vec3::new(0.0, 1.72, 0.0),
                    0.26,
                    0.26,
                    76.0,
                    Vec3::new(0.0, -0.34, 0.0),
                    RagdollJointLimit::Spherical { swing_limit: 0.45 },
                ),
                limb(
                    "Head",
                    Some("Torso"),
                    Vec3::new(0.0, 2.28, 0.04),
                    0.05,
                    0.15,
                    12.0,
                    Vec3::new(0.0, -0.18, 0.0),
                    RagdollJointLimit::Spherical { swing_limit: 0.55 },
                ),
                limb(
                    "MuscularUpperArmL",
                    Some("Torso"),
                    Vec3::new(-0.42, 1.72, 0.0),
                    0.18,
                    0.13,
                    18.0,
                    Vec3::new(0.0, 0.26, 0.0),
                    RagdollJointLimit::Spherical { swing_limit: 1.35 },
                ),
                limb(
                    "MuscularForearmL",
                    Some("MuscularUpperArmL"),
                    Vec3::new(-0.42, 1.14, 0.0),
                    0.20,
                    0.14,
                    22.0,
                    Vec3::new(0.0, 0.30, 0.0),
                    RagdollJointLimit::Hinge {
                        axis: Vec3::X,
                        min_angle: -2.10,
                        max_angle: 0.05,
                    },
                ),
                limb(
                    "SkeletalUpperArmR",
                    Some("Torso"),
                    Vec3::new(0.40, 1.66, 0.0),
                    0.24,
                    0.055,
                    6.0,
                    Vec3::new(0.0, 0.32, 0.0),
                    RagdollJointLimit::Spherical { swing_limit: 1.55 },
                ),
                limb(
                    "SkeletalForearmR",
                    Some("SkeletalUpperArmR"),
                    Vec3::new(0.40, 0.98, 0.0),
                    0.28,
                    0.045,
                    5.0,
                    Vec3::new(0.0, 0.36, 0.0),
                    RagdollJointLimit::Hinge {
                        axis: Vec3::X,
                        min_angle: -2.40,
                        max_angle: 0.05,
                    },
                ),
                limb(
                    "SkeletalClawR",
                    Some("SkeletalForearmR"),
                    Vec3::new(0.40, 0.34, 0.0),
                    0.22,
                    0.04,
                    4.0,
                    Vec3::new(0.0, 0.28, 0.0),
                    RagdollJointLimit::Hinge {
                        axis: Vec3::X,
                        min_angle: -1.60,
                        max_angle: 0.40,
                    },
                ),
                limb(
                    "ThighL",
                    Some("Pelvis"),
                    Vec3::new(-0.19, 0.87, 0.0),
                    0.19,
                    0.12,
                    18.0,
                    Vec3::new(0.0, 0.27, 0.0),
                    RagdollJointLimit::Spherical { swing_limit: 1.00 },
                ),
                limb(
                    "ThighR",
                    Some("Pelvis"),
                    Vec3::new(0.19, 0.87, 0.0),
                    0.19,
                    0.12,
                    18.0,
                    Vec3::new(0.0, 0.27, 0.0),
                    RagdollJointLimit::Spherical { swing_limit: 1.00 },
                ),
                limb(
                    "ShinL",
                    Some("ThighL"),
                    Vec3::new(-0.19, 0.31, 0.0),
                    0.19,
                    0.10,
                    12.5,
                    Vec3::new(0.0, 0.28, 0.0),
                    RagdollJointLimit::Hinge {
                        axis: Vec3::X,
                        min_angle: -0.05,
                        max_angle: 2.20,
                    },
                ),
                limb(
                    "ShinR",
                    Some("ThighR"),
                    Vec3::new(0.19, 0.31, 0.0),
                    0.19,
                    0.10,
                    12.5,
                    Vec3::new(0.0, 0.28, 0.0),
                    RagdollJointLimit::Hinge {
                        axis: Vec3::X,
                        min_angle: -0.05,
                        max_angle: 2.20,
                    },
                ),
            ],
        }
    }

    /// Validates that the blueprint describes a well-formed, acyclic, single-root limb tree
    /// with finite, physically valid dimensions, masses, and joint limits.
    pub fn validate(&self) -> Result<(), String> {
        if self.limbs.is_empty() {
            return Err("ragdoll blueprint must contain at least one limb".to_string());
        }

        let mut index_by_name: HashMap<&str, usize> = HashMap::with_capacity(self.limbs.len());
        let mut root_count = 0usize;

        for (idx, limb) in self.limbs.iter().enumerate() {
            if limb.bone_name.trim().is_empty() {
                return Err(format!("limb at index {idx} has an empty bone_name"));
            }
            if index_by_name.insert(limb.bone_name.as_str(), idx).is_some() {
                return Err(format!("duplicate bone_name '{}'", limb.bone_name));
            }
            if limb.parent_bone.is_none() {
                root_count += 1;
            }
            if !limb.rest_position.is_finite() {
                return Err(format!(
                    "limb '{}' has non-finite rest_position",
                    limb.bone_name
                ));
            }
            if !limb.rest_rotation.is_finite() || limb.rest_rotation.length_squared() <= 1e-8 {
                return Err(format!(
                    "limb '{}' has invalid rest_rotation",
                    limb.bone_name
                ));
            }
            if !limb.joint_pivot_local.is_finite() {
                return Err(format!(
                    "limb '{}' has non-finite joint_pivot_local",
                    limb.bone_name
                ));
            }
            if !limb.capsule_half_height.is_finite() || limb.capsule_half_height < 0.0 {
                return Err(format!(
                    "limb '{}' has invalid capsule_half_height",
                    limb.bone_name
                ));
            }
            if !limb.capsule_extent.is_finite() || limb.capsule_extent <= 0.0 {
                return Err(format!(
                    "limb '{}' has invalid capsule_extent",
                    limb.bone_name
                ));
            }
            if !limb.mass.is_finite() || limb.mass <= 0.0 {
                return Err(format!("limb '{}' has invalid mass", limb.bone_name));
            }
            match limb.joint_limit {
                RagdollJointLimit::Spherical { swing_limit } => {
                    if !swing_limit.is_finite() || swing_limit < 0.0 {
                        return Err(format!(
                            "limb '{}' has invalid spherical swing_limit",
                            limb.bone_name
                        ));
                    }
                }
                RagdollJointLimit::Hinge {
                    axis,
                    min_angle,
                    max_angle,
                } => {
                    if !axis.is_finite() || axis.length_squared() <= 1e-8 {
                        return Err(format!("limb '{}' has invalid hinge axis", limb.bone_name));
                    }
                    if !min_angle.is_finite() || !max_angle.is_finite() || min_angle > max_angle {
                        return Err(format!(
                            "limb '{}' has invalid hinge angle limits",
                            limb.bone_name
                        ));
                    }
                }
                RagdollJointLimit::Fixed => {}
            }
        }

        if root_count != 1 {
            return Err(format!(
                "ragdoll blueprint must have exactly one root limb (found {root_count})"
            ));
        }

        for limb in &self.limbs {
            if let Some(parent_name) = &limb.parent_bone {
                if parent_name == &limb.bone_name {
                    return Err(format!(
                        "limb '{}' cannot be its own parent",
                        limb.bone_name
                    ));
                }
                if !index_by_name.contains_key(parent_name.as_str()) {
                    return Err(format!(
                        "limb '{}' references missing parent '{}'",
                        limb.bone_name, parent_name
                    ));
                }
            }
        }

        // Verify every limb reaches the root without cycles.
        let max_hops = self.limbs.len();
        for start in 0..self.limbs.len() {
            let mut cursor = start;
            let mut reached_root = false;
            for _ in 0..=max_hops {
                match &self.limbs[cursor].parent_bone {
                    None => {
                        reached_root = true;
                        break;
                    }
                    Some(parent_name) => {
                        cursor = index_by_name[parent_name.as_str()];
                    }
                }
            }
            if !reached_root {
                return Err(format!(
                    "ragdoll blueprint contains a parent cycle involving '{}'",
                    self.limbs[start].bone_name
                ));
            }
        }

        Ok(())
    }
}

/// Control mode governing how a [`RagdollInstance`] is simulated in [`PhysicsEngine`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RagdollMode {
    /// Limbs are kinematic bodies placed directly onto target animation poses.
    KinematicFollow,
    /// Limbs are dynamic bodies driven toward target animation poses via PD springs and torques.
    ActivePowered {
        /// Mass-normalized linear proportional spring stiffness (`1/s²`).
        position_stiffness: f32,
        /// Inertia-normalized angular proportional spring stiffness (`1/s²`).
        rotation_stiffness: f32,
        /// Velocity damping factor (`1/s`) stabilizing linear and angular spring tracking.
        damping: f32,
    },
    /// Limbs are passive dynamic bodies driven solely by gravity, joints, and world contacts.
    FullRagdoll,
}

/// World-space position and orientation of a single ragdoll bone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RagdollBonePose {
    /// World-space center position of the bone's rigid body.
    pub position: Vec3,
    /// World-space unit orientation quaternion of the bone's rigid body.
    pub rotation: Quat,
}

/// Map of bone names to world-space [`RagdollBonePose`] transforms.
pub type RagdollPose = HashMap<String, RagdollBonePose>;

#[derive(Clone, Debug)]
struct RagdollLimbEntry {
    bone_name: String,
    body_id: BodyId,
    mass: f32,
    inertia_xz: f32,
    inertia_y: f32,
}

/// Live articulated ragdoll spawned inside a [`PhysicsEngine`].
///
/// Supports seamless transitions between [`RagdollMode::KinematicFollow`],
/// [`RagdollMode::ActivePowered`], and [`RagdollMode::FullRagdoll`] as well as
/// impact-triggered collapse.
#[derive(Clone, Debug)]
pub struct RagdollInstance {
    mode: RagdollMode,
    root_body: Option<BodyId>,
    limbs: Vec<RagdollLimbEntry>,
    bone_to_index: HashMap<String, usize>,
    body_set: HashSet<BodyId>,
    joints: Vec<JointId>,
}

impl RagdollInstance {
    /// Spawns all limbs and inter-limb joints from `blueprint` into `physics`.
    ///
    /// Limb colliders are placed on
    /// `CollisionGroup::new(CollisionGroup::LAYER_RAGDOLL, !CollisionGroup::LAYER_RAGDOLL)`
    /// so they collide with terrain, floors, vehicles, and props without self-colliding.
    pub fn spawn(
        physics: &mut PhysicsEngine,
        blueprint: &RagdollBlueprint,
        root_position: Vec3,
        root_rotation: Quat,
        initial_mode: RagdollMode,
    ) -> Result<Self, String> {
        blueprint.validate()?;
        if !root_position.is_finite() {
            return Err("root_position must be finite".to_string());
        }
        let root_rot = if root_rotation.is_finite() && root_rotation.length_squared() > 1e-8 {
            root_rotation.normalize()
        } else {
            Quat::IDENTITY
        };

        let ragdoll_group = CollisionGroup::new(
            CollisionGroup::LAYER_RAGDOLL,
            !CollisionGroup::LAYER_RAGDOLL,
        );
        let initial_kind = body_kind_for_mode(initial_mode);

        let mut limbs = Vec::with_capacity(blueprint.limbs.len());
        let mut bone_to_index = HashMap::with_capacity(blueprint.limbs.len());
        let mut body_set = HashSet::with_capacity(blueprint.limbs.len());
        let mut root_body = None;

        for (idx, spec) in blueprint.limbs.iter().enumerate() {
            let rest_rot = spec.rest_rotation.normalize();
            let world_pos = root_position + root_rot * spec.rest_position;
            let world_rot = (root_rot * rest_rot).normalize();

            // Preserve `spec.mass` on the collider even when starting kinematic so switching
            // to `BodyKind::Dynamic` later restores the exact intended mass properties.
            let mut desc = BodyDesc::dynamic_capsule(
                world_pos,
                spec.capsule_half_height,
                spec.capsule_extent,
                spec.mass,
            )
            .with_rotation(world_rot)
            .with_collision_group(ragdoll_group)
            .with_friction(RAGDOLL_FRICTION)
            .with_restitution(RAGDOLL_RESTITUTION)
            .with_damping(RAGDOLL_LINEAR_DAMPING, RAGDOLL_ANGULAR_DAMPING);
            desc.kind = initial_kind;

            let body_id = physics.add_body(desc);
            if spec.parent_bone.is_none() {
                root_body = Some(body_id);
            }

            let (inertia_xz, inertia_y) = capsule_principal_inertias(
                spec.mass,
                spec.capsule_half_height,
                spec.capsule_extent,
            );

            limbs.push(RagdollLimbEntry {
                bone_name: spec.bone_name.clone(),
                body_id,
                mass: spec.mass,
                inertia_xz,
                inertia_y,
            });
            bone_to_index.insert(spec.bone_name.clone(), idx);
            body_set.insert(body_id);
        }

        let mut joints = Vec::with_capacity(blueprint.limbs.len().saturating_sub(1));
        for (child_idx, spec) in blueprint.limbs.iter().enumerate() {
            let Some(parent_name) = &spec.parent_bone else {
                continue;
            };
            let parent_idx = bone_to_index[parent_name.as_str()];
            let parent_spec = &blueprint.limbs[parent_idx];
            let parent_body = limbs[parent_idx].body_id;
            let child_body = limbs[child_idx].body_id;

            let parent_rot = parent_spec.rest_rotation.normalize();
            let child_rot = spec.rest_rotation.normalize();
            let pivot_in_rig = spec.rest_position + child_rot * spec.joint_pivot_local;
            let anchor_a = parent_rot.conjugate() * (pivot_in_rig - parent_spec.rest_position);
            let anchor_b = spec.joint_pivot_local;

            let joint_kind = match spec.joint_limit {
                RagdollJointLimit::Spherical { swing_limit } => JointKind::Spherical {
                    anchor_a,
                    anchor_b,
                    swing_limit: Some(swing_limit),
                },
                RagdollJointLimit::Hinge {
                    axis,
                    min_angle,
                    max_angle,
                } => JointKind::Revolute {
                    anchor_a,
                    anchor_b,
                    axis: axis.normalize_or_zero(),
                    limits: Some([min_angle, max_angle]),
                    motor: None,
                },
                RagdollJointLimit::Fixed => JointKind::Fixed {
                    anchor_a,
                    frame_a: (parent_rot.conjugate() * child_rot).normalize(),
                    anchor_b,
                    frame_b: Quat::IDENTITY,
                },
            };

            if let Some(joint_id) = physics.add_joint(parent_body, child_body, joint_kind) {
                joints.push(joint_id);
            }
        }

        Ok(Self {
            mode: initial_mode,
            root_body,
            limbs,
            bone_to_index,
            body_set,
            joints,
        })
    }

    /// Returns the current simulation [`RagdollMode`].
    pub fn mode(&self) -> RagdollMode {
        self.mode
    }

    /// Switches the ragdoll to `mode`, transitioning all limb bodies cleanly between
    /// [`BodyKind::Kinematic`] and [`BodyKind::Dynamic`].
    pub fn set_mode(&mut self, physics: &mut PhysicsEngine, mode: RagdollMode) {
        let target_kind = body_kind_for_mode(mode);
        for limb in &self.limbs {
            physics.set_body_kind(limb.body_id, target_kind);
            if target_kind == BodyKind::Kinematic {
                physics.set_linear_velocity(limb.body_id, Vec3::ZERO);
                physics.set_angular_velocity(limb.body_id, Vec3::ZERO);
            }
        }
        self.mode = mode;
    }

    /// Returns the [`BodyId`] associated with `bone_name`, or `None` if unknown or despawned.
    pub fn bone_body(&self, bone_name: &str) -> Option<BodyId> {
        self.bone_to_index
            .get(bone_name)
            .and_then(|&idx| self.limbs.get(idx))
            .map(|entry| entry.body_id)
    }

    /// Returns the number of live limb bodies currently owned by this ragdoll.
    pub fn body_count(&self) -> usize {
        self.limbs.len()
    }

    /// Returns the number of active joints currently owned by this ragdoll.
    pub fn joint_count(&self) -> usize {
        self.joints.len()
    }

    /// Returns the root limb's [`BodyId`], or `None` after [`Self::despawn`].
    pub fn root_body(&self) -> Option<BodyId> {
        self.root_body
    }

    /// Drives the ragdoll toward `target_world_poses` according to the active [`RagdollMode`].
    ///
    /// - [`RagdollMode::KinematicFollow`] — teleports each matched limb directly via
    ///   [`PhysicsEngine::set_body_pose`].
    /// - [`RagdollMode::ActivePowered`] — applies stability-clamped linear PD spring-damper
    ///   impulses (`F * dt`) and shortest-arc quaternion PD torque impulses (`tau * dt`) so limbs
    ///   hold their animated stance while yielding physically to external forces and impacts
    ///   without leaving persistent residual forces upon collapse.
    /// - [`RagdollMode::FullRagdoll`] — no-op.
    pub fn drive_towards_pose(
        &self,
        physics: &mut PhysicsEngine,
        target_world_poses: &RagdollPose,
        dt: f32,
    ) {
        match self.mode {
            RagdollMode::FullRagdoll => {}
            RagdollMode::KinematicFollow => {
                for limb in &self.limbs {
                    if let Some(target) = target_world_poses.get(&limb.bone_name) {
                        if target.position.is_finite()
                            && target.rotation.is_finite()
                            && target.rotation.length_squared() > 1e-8
                        {
                            physics.set_body_pose(
                                limb.body_id,
                                target.position,
                                target.rotation.normalize(),
                            );
                        }
                    }
                }
            }
            RagdollMode::ActivePowered {
                position_stiffness,
                rotation_stiffness,
                damping,
            } => {
                let dt_eff = if dt.is_finite() && dt > 1e-4 {
                    dt
                } else {
                    FALLBACK_DT
                };
                let gravity = physics.gravity();

                let kp_pos = sanitize_non_neg(position_stiffness).min(0.6 / (dt_eff * dt_eff));
                let kp_rot = sanitize_non_neg(rotation_stiffness).min(0.5 / (dt_eff * dt_eff));
                let kd_lin = sanitize_non_neg(damping).min(0.8 / dt_eff);
                let kd_ang = sanitize_non_neg(damping).min(0.75 / dt_eff);

                // Smoothly scale gravity compensation from 0 at zero stiffness up toward 1 at
                // full stiffness so powered stances hold height without sag while zero stiffness
                // stays limp.
                let gravity_assist = if kp_pos > 0.0 {
                    kp_pos / (kp_pos + 25.0)
                } else {
                    0.0
                };

                for limb in &self.limbs {
                    let Some(target) = target_world_poses.get(&limb.bone_name) else {
                        continue;
                    };
                    if !target.position.is_finite()
                        || !target.rotation.is_finite()
                        || target.rotation.length_squared() <= 1e-8
                    {
                        continue;
                    }
                    let Some(state) = physics.body(limb.body_id) else {
                        continue;
                    };

                    // Linear PD spring-damper integrated as a per-step impulse (`F * dt`).
                    let pos_err = target.position - state.position;
                    let lin_accel = (pos_err * kp_pos
                        - state.linear_velocity * kd_lin
                        - gravity * gravity_assist)
                        .clamp_length_max(MAX_PD_LINEAR_ACCEL);
                    let linear_impulse = lin_accel * limb.mass * dt_eff;
                    physics.apply_impulse(limb.body_id, linear_impulse);

                    // Shortest-arc quaternion PD torque impulse (`tau * dt`) scaled by the
                    // capsule's principal inertias so thin limbs remain stable around both
                    // bending and axial twist axes.
                    let current_rot = state.rotation.normalize();
                    let target_rot = target.rotation.normalize();
                    let mut q_err = target_rot * current_rot.conjugate();
                    if q_err.w < 0.0 {
                        q_err = -q_err;
                    }
                    let (axis, angle) = q_err.to_axis_angle();
                    let rot_err = if angle.is_finite() && angle > 1e-5 {
                        axis * angle
                    } else {
                        Vec3::ZERO
                    };

                    let ang_accel = (rot_err * kp_rot - state.angular_velocity * kd_ang)
                        .clamp_length_max(MAX_PD_ANGULAR_ACCEL);
                    let local_alpha = current_rot.conjugate() * ang_accel;
                    let local_torque = Vec3::new(
                        local_alpha.x * limb.inertia_xz,
                        local_alpha.y * limb.inertia_y,
                        local_alpha.z * limb.inertia_xz,
                    );
                    let world_torque_impulse = (current_rot * local_torque) * dt_eff;
                    physics.apply_torque_impulse(limb.body_id, world_torque_impulse);
                }
            }
        }
    }

    /// Applies an instantaneous `impulse` (`N·s`) to `bone_name` and automatically collapses the
    /// ragdoll into [`RagdollMode::FullRagdoll`] when `impulse.length() >= collapse_threshold`.
    ///
    /// Returns `true` when this impact triggered a transition into [`RagdollMode::FullRagdoll`],
    /// and `false` if the impulse was below threshold, the bone was not found, or the ragdoll
    /// was already in [`RagdollMode::FullRagdoll`].
    pub fn apply_impact_and_check_collapse(
        &mut self,
        physics: &mut PhysicsEngine,
        bone_name: &str,
        impulse: Vec3,
        collapse_threshold: f32,
    ) -> bool {
        let Some(body_id) = self.bone_body(bone_name) else {
            return false;
        };
        if !impulse.is_finite() {
            return false;
        }
        let threshold = if collapse_threshold.is_finite() {
            collapse_threshold.max(0.0)
        } else {
            f32::INFINITY
        };
        let collapsed =
            !matches!(self.mode, RagdollMode::FullRagdoll) && impulse.length() >= threshold;
        if collapsed {
            self.set_mode(physics, RagdollMode::FullRagdoll);
        }
        physics.apply_impulse(body_id, impulse);
        collapsed
    }

    /// Scans [`PhysicsEngine::contact_events`] for any impact on this ragdoll's bodies with
    /// normal impulse `>= impulse_threshold`, collapsing into [`RagdollMode::FullRagdoll`].
    ///
    /// Returns `true` if a contact triggered a transition into [`RagdollMode::FullRagdoll`].
    pub fn check_contact_collapse(
        &mut self,
        physics: &mut PhysicsEngine,
        impulse_threshold: f32,
    ) -> bool {
        if matches!(self.mode, RagdollMode::FullRagdoll) || !impulse_threshold.is_finite() {
            return false;
        }
        let threshold = impulse_threshold.max(0.0);
        let hit_exceeded = physics.contact_events().iter().any(|event| {
            event.impulse >= threshold
                && (self.body_set.contains(&event.body_a)
                    || event.body_b.is_some_and(|b| self.body_set.contains(&b)))
        });
        if hit_exceeded {
            self.set_mode(physics, RagdollMode::FullRagdoll);
            return true;
        }
        false
    }

    /// Reads the current world-space [`RagdollBonePose`] of every live limb body from `physics`.
    pub fn read_bone_poses(&self, physics: &PhysicsEngine) -> RagdollPose {
        let mut poses = HashMap::with_capacity(self.limbs.len());
        for limb in &self.limbs {
            if let Some(state) = physics.body(limb.body_id) {
                poses.insert(
                    limb.bone_name.clone(),
                    RagdollBonePose {
                        position: state.position,
                        rotation: state.rotation,
                    },
                );
            }
        }
        poses
    }

    /// Removes all joints and limb bodies belonging to this ragdoll from `physics`.
    ///
    /// Safe to call multiple times; subsequent calls are no-ops.
    pub fn despawn(&mut self, physics: &mut PhysicsEngine) {
        for joint_id in self.joints.drain(..) {
            physics.remove_joint(joint_id);
        }
        for limb in self.limbs.drain(..) {
            physics.remove_body(limb.body_id);
        }
        self.bone_to_index.clear();
        self.body_set.clear();
        self.root_body = None;
    }
}

/// Specification of a single dynamic debris fragment spawned when a [`DestructibleProp`] breaks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DebrisPieceSpec {
    /// Center offset of this fragment in the intact prop's local space.
    pub local_offset: Vec3,
    /// Box collider half-extents `(hx, hy, hz)` of this fragment.
    pub half_extents: Vec3,
    /// Mass of this fragment in kilograms.
    pub mass: f32,
    /// Linear RGB tint `[r, g, b]` in `0.0..=1.0` for rendering the debris shard.
    pub color_rgb: [f32; 3],
}

/// Blueprint describing an intact destructible rigid body and its pre-fractured debris layout.
#[derive(Clone, Debug, PartialEq)]
pub struct DestructibleSpec {
    /// Rigid-body descriptor spawned while the prop is intact.
    pub intact_desc: BodyDesc,
    /// Minimum contact normal impulse (`N·s`) required to fracture the prop.
    pub break_impulse_threshold: f32,
    /// Outward radial scatter speed (`m/s`) added to debris shards upon fracture.
    pub scatter_speed: f32,
    /// Pre-fractured local-space debris pieces spawned when the prop breaks.
    pub debris: Vec<DebrisPieceSpec>,
}

impl DestructibleSpec {
    /// Creates a dynamic wooden crate destructible prop pre-subdivided into 8 octant shards.
    pub fn crate_box(position: Vec3, half_extents: Vec3, break_impulse_threshold: f32) -> Self {
        let h = sanitize_half_extents(half_extents);
        let volume = 8.0 * h.x * h.y * h.z;
        let total_mass = (volume * 20.0).clamp(4.0, 200.0);
        let shard_mass = (total_mass / 8.0).max(MIN_BODY_MASS);
        let shard_half = (h * 0.48).max(Vec3::splat(MIN_PROP_EXTENT));

        let mut debris = Vec::with_capacity(8);
        let signs = [-1.0_f32, 1.0_f32];
        let mut idx = 0usize;
        for &sx in &signs {
            for &sy in &signs {
                for &sz in &signs {
                    let shade = 0.92 + (idx % 4) as f32 * 0.04;
                    debris.push(DebrisPieceSpec {
                        local_offset: Vec3::new(sx * h.x * 0.5, sy * h.y * 0.5, sz * h.z * 0.5),
                        half_extents: shard_half,
                        mass: shard_mass,
                        color_rgb: [
                            (0.56 * shade).min(1.0),
                            (0.37 * shade).min(1.0),
                            (0.20 * shade).min(1.0),
                        ],
                    });
                    idx += 1;
                }
            }
        }

        let intact_desc = BodyDesc::dynamic_box(position, h, total_mass)
            .with_friction(0.6)
            .with_restitution(0.1);

        Self {
            intact_desc,
            break_impulse_threshold: sanitize_non_neg(break_impulse_threshold),
            scatter_speed: DEFAULT_CRATE_SCATTER_SPEED,
            debris,
        }
    }

    /// Creates a static stone pillar destructible prop pre-subdivided into vertical stacked
    /// stone fracture chunks.
    pub fn pillar(position: Vec3, half_extents: Vec3, break_impulse_threshold: f32) -> Self {
        let h = sanitize_half_extents(half_extents);
        let volume = 8.0 * h.x * h.y * h.z;
        let total_mass = (volume * 80.0).clamp(24.0, 1200.0);

        // Divide vertically into 4 tiers: solid base, two split mid-shaft tiers, and solid cap.
        let tier_half_y = (h.y * 0.24).max(MIN_PROP_EXTENT);
        let full_xz =
            Vec3::new(h.x * 0.96, tier_half_y, h.z * 0.96).max(Vec3::splat(MIN_PROP_EXTENT));
        let split_x =
            Vec3::new(h.x * 0.47, tier_half_y, h.z * 0.96).max(Vec3::splat(MIN_PROP_EXTENT));
        let split_z =
            Vec3::new(h.x * 0.96, tier_half_y, h.z * 0.47).max(Vec3::splat(MIN_PROP_EXTENT));

        let tier_mass = (total_mass * 0.25).max(MIN_BODY_MASS);
        let half_tier_mass = (tier_mass * 0.5).max(MIN_BODY_MASS);

        let debris = vec![
            DebrisPieceSpec {
                local_offset: Vec3::new(0.0, -0.75 * h.y, 0.0),
                half_extents: full_xz,
                mass: tier_mass,
                color_rgb: [0.54, 0.53, 0.50],
            },
            DebrisPieceSpec {
                local_offset: Vec3::new(-0.5 * h.x, -0.25 * h.y, 0.0),
                half_extents: split_x,
                mass: half_tier_mass,
                color_rgb: [0.59, 0.58, 0.55],
            },
            DebrisPieceSpec {
                local_offset: Vec3::new(0.5 * h.x, -0.25 * h.y, 0.0),
                half_extents: split_x,
                mass: half_tier_mass,
                color_rgb: [0.56, 0.55, 0.52],
            },
            DebrisPieceSpec {
                local_offset: Vec3::new(0.0, 0.25 * h.y, -0.5 * h.z),
                half_extents: split_z,
                mass: half_tier_mass,
                color_rgb: [0.61, 0.60, 0.57],
            },
            DebrisPieceSpec {
                local_offset: Vec3::new(0.0, 0.25 * h.y, 0.5 * h.z),
                half_extents: split_z,
                mass: half_tier_mass,
                color_rgb: [0.57, 0.56, 0.53],
            },
            DebrisPieceSpec {
                local_offset: Vec3::new(0.0, 0.75 * h.y, 0.0),
                half_extents: full_xz,
                mass: tier_mass,
                color_rgb: [0.63, 0.62, 0.59],
            },
        ];

        let intact_desc = BodyDesc::static_box(position, h)
            .with_friction(0.75)
            .with_restitution(0.05);

        Self {
            intact_desc,
            break_impulse_threshold: sanitize_non_neg(break_impulse_threshold),
            scatter_speed: DEFAULT_PILLAR_SCATTER_SPEED,
            debris,
        }
    }
}

/// Summary returned when a [`DestructibleProp`] fractures into dynamic debris bodies.
#[derive(Clone, Debug, PartialEq)]
pub struct FractureResult {
    /// World-space impact location that triggered the fracture.
    pub impact_point: Vec3,
    /// Impulse magnitude (`N·s`) that triggered the fracture.
    pub impact_impulse: f32,
    /// Dynamic debris body handles newly spawned in [`PhysicsEngine`].
    pub debris_bodies: Vec<BodyId>,
}

/// Physics-driven prop that remains intact until a contact impulse exceeds its break threshold,
/// then swaps into dynamic scattering debris fragments.
#[derive(Clone, Debug)]
pub struct DestructibleProp {
    spec: DestructibleSpec,
    intact_body: Option<BodyId>,
    debris_bodies: Vec<BodyId>,
}

impl DestructibleProp {
    /// Spawns the intact prop body described by `spec` into `physics`.
    pub fn spawn(physics: &mut PhysicsEngine, spec: DestructibleSpec) -> Self {
        let intact_id = physics.add_body(spec.intact_desc.clone());
        Self {
            spec,
            intact_body: Some(intact_id),
            debris_bodies: Vec::new(),
        }
    }

    /// Returns `true` while the prop has not yet fractured or been despawned.
    pub fn is_intact(&self) -> bool {
        self.intact_body.is_some()
    }

    /// Returns the intact rigid body's [`BodyId`], or `None` once fractured or despawned.
    pub fn intact_body(&self) -> Option<BodyId> {
        self.intact_body
    }

    /// Returns the slice of spawned dynamic debris [`BodyId`] handles (empty while intact).
    pub fn debris_bodies(&self) -> &[BodyId] {
        &self.debris_bodies
    }

    /// Inspects [`PhysicsEngine::contact_events`] for any impact on the intact body whose normal
    /// impulse meets or exceeds [`DestructibleSpec::break_impulse_threshold`].
    ///
    /// When triggered, removes the intact body and spawns all dynamic debris pieces on
    /// `CollisionGroup::new(CollisionGroup::LAYER_DEBRIS, u32::MAX)` with inherited velocity
    /// plus outward radial scatter.
    pub fn check_fracture(&mut self, physics: &mut PhysicsEngine) -> Option<FractureResult> {
        let intact_id = self.intact_body?;
        let threshold = sanitize_non_neg(self.spec.break_impulse_threshold);

        let mut strongest: Option<(Vec3, f32)> = None;
        for event in physics.contact_events() {
            let involves_intact = event.body_a == intact_id || event.body_b == Some(intact_id);
            if involves_intact && event.impulse >= threshold {
                let replace = strongest.is_none_or(|(_, best)| event.impulse > best);
                if replace {
                    strongest = Some((event.point, event.impulse));
                }
            }
        }

        let (impact_point, impact_impulse) = strongest?;
        self.force_fracture(physics, impact_point, impact_impulse)
    }

    /// Immediately fractures an intact prop at `impact_point` with `impulse_magnitude`,
    /// removing the intact body and spawning its dynamic debris fragments.
    ///
    /// Returns `None` if the prop is already fractured or despawned.
    pub fn force_fracture(
        &mut self,
        physics: &mut PhysicsEngine,
        impact_point: Vec3,
        impulse_magnitude: f32,
    ) -> Option<FractureResult> {
        let intact_id = self.intact_body.take()?;

        let (base_pos, base_rot, base_linvel, base_angvel) =
            if let Some(state) = physics.body(intact_id) {
                (
                    state.position,
                    state.rotation.normalize(),
                    state.linear_velocity,
                    state.angular_velocity,
                )
            } else {
                let rot = if self.spec.intact_desc.rotation.is_finite()
                    && self.spec.intact_desc.rotation.length_squared() > 1e-8
                {
                    self.spec.intact_desc.rotation.normalize()
                } else {
                    Quat::IDENTITY
                };
                (
                    self.spec.intact_desc.position,
                    rot,
                    self.spec.intact_desc.linear_velocity,
                    self.spec.intact_desc.angular_velocity,
                )
            };

        physics.remove_body(intact_id);

        let impact_pt = if impact_point.is_finite() {
            impact_point
        } else {
            base_pos
        };
        let scatter_speed = sanitize_non_neg(self.spec.scatter_speed);
        let debris_group = CollisionGroup::new(CollisionGroup::LAYER_DEBRIS, u32::MAX);

        let mut spawned = Vec::with_capacity(self.spec.debris.len());
        for piece in &self.spec.debris {
            let local_offset = if piece.local_offset.is_finite() {
                piece.local_offset
            } else {
                Vec3::ZERO
            };
            let shard_pos = base_pos + base_rot * local_offset;
            let rel_center = shard_pos - base_pos;
            let rotational_vel = base_angvel.cross(rel_center);

            let outward_center = rel_center.normalize_or_zero();
            let away_impact = (shard_pos - impact_pt).normalize_or_zero();
            let mut scatter_dir = away_impact + outward_center * 0.5 + Vec3::Y * 0.25;
            if scatter_dir.length_squared() <= 1e-6 {
                scatter_dir = Vec3::Y;
            } else {
                scatter_dir = scatter_dir.normalize();
            }

            let shard_linvel = base_linvel + rotational_vel + scatter_dir * scatter_speed;
            let spin_axis = outward_center.cross(scatter_dir);
            let shard_angvel = base_angvel + spin_axis * (scatter_speed * 0.75);
            let shard_half = sanitize_half_extents(piece.half_extents);
            let shard_mass = if piece.mass.is_finite() && piece.mass > 0.0 {
                piece.mass
            } else {
                MIN_BODY_MASS
            };

            let desc = BodyDesc::dynamic_box(shard_pos, shard_half, shard_mass)
                .with_rotation(base_rot)
                .with_linear_velocity(shard_linvel)
                .with_angular_velocity(shard_angvel)
                .with_friction(self.spec.intact_desc.friction)
                .with_restitution(self.spec.intact_desc.restitution)
                .with_collision_group(debris_group);

            spawned.push(physics.add_body(desc));
        }

        self.debris_bodies = spawned.clone();

        Some(FractureResult {
            impact_point: impact_pt,
            impact_impulse: sanitize_non_neg(impulse_magnitude),
            debris_bodies: spawned,
        })
    }

    /// Removes either the intact body or all spawned debris bodies from `physics`.
    ///
    /// Safe to call multiple times; subsequent calls are no-ops.
    pub fn despawn(&mut self, physics: &mut PhysicsEngine) {
        if let Some(intact_id) = self.intact_body.take() {
            physics.remove_body(intact_id);
        }
        for debris_id in self.debris_bodies.drain(..) {
            physics.remove_body(debris_id);
        }
    }
}

fn body_kind_for_mode(mode: RagdollMode) -> BodyKind {
    match mode {
        RagdollMode::KinematicFollow => BodyKind::Kinematic,
        RagdollMode::ActivePowered { .. } | RagdollMode::FullRagdoll => BodyKind::Dynamic,
    }
}

fn sanitize_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

fn sanitize_non_neg(value: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

fn sanitize_half_extents(half_extents: Vec3) -> Vec3 {
    let clean = if half_extents.is_finite() {
        half_extents.abs()
    } else {
        Vec3::splat(0.5)
    };
    clean.max(Vec3::splat(MIN_PROP_EXTENT))
}

fn capsule_principal_inertias(mass: f32, half_height: f32, extent: f32) -> (f32, f32) {
    let r2 = extent * extent;
    let half_len = half_height + extent;
    let inertia_xz = (mass * (0.25 * r2 + (half_len * half_len) / 3.0)).max(0.01 * mass);
    let inertia_y = (0.4 * mass * r2).max(0.002 * mass);
    (inertia_xz, inertia_y)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    #[test]
    fn humanoid_and_brute_blueprints_spawn_connected_ragdolls_and_despawn_cleanly() {
        let humanoid = RagdollBlueprint::humanoid(1.0);
        let brute = RagdollBlueprint::asymmetric_brute(1.0);

        assert!(humanoid.validate().is_ok());
        assert!(brute.validate().is_ok());
        assert_eq!(humanoid.limbs.len(), 11);
        assert_eq!(brute.limbs.len(), 12);

        let mut physics = PhysicsEngine::new();
        let mut h_ragdoll = RagdollInstance::spawn(
            &mut physics,
            &humanoid,
            Vec3::new(-2.0, 0.0, 0.0),
            Quat::IDENTITY,
            RagdollMode::KinematicFollow,
        )
        .expect("humanoid spawn should succeed");

        assert_eq!(h_ragdoll.body_count(), 11);
        assert_eq!(h_ragdoll.joint_count(), 10);
        assert_eq!(h_ragdoll.root_body(), h_ragdoll.bone_body("Pelvis"));
        assert_eq!(physics.body_count(), 11);
        assert_eq!(physics.joint_count(), 10);

        let mut b_ragdoll = RagdollInstance::spawn(
            &mut physics,
            &brute,
            Vec3::new(2.0, 0.0, 0.0),
            Quat::from_rotation_y(0.5),
            RagdollMode::FullRagdoll,
        )
        .expect("brute spawn should succeed");

        assert_eq!(b_ragdoll.body_count(), 12);
        assert_eq!(b_ragdoll.joint_count(), 11);
        assert!(b_ragdoll.bone_body("MuscularForearmL").is_some());
        assert!(b_ragdoll.bone_body("SkeletalClawR").is_some());
        assert_eq!(physics.body_count(), 23);
        assert_eq!(physics.joint_count(), 21);

        // Verify KinematicFollow drives limbs to explicit target poses.
        let mut target_poses = h_ragdoll.read_bone_poses(&physics);
        if let Some(head) = target_poses.get_mut("Head") {
            head.position += Vec3::new(0.0, 0.25, 0.1);
        }
        h_ragdoll.drive_towards_pose(&mut physics, &target_poses, DT);
        let head_state = physics
            .body(h_ragdoll.bone_body("Head").unwrap())
            .expect("head body exists");
        assert!((head_state.position - target_poses["Head"].position).length() < 1e-4);

        h_ragdoll.despawn(&mut physics);
        assert_eq!(h_ragdoll.body_count(), 0);
        assert_eq!(h_ragdoll.joint_count(), 0);
        assert!(h_ragdoll.root_body().is_none());
        assert_eq!(physics.body_count(), 12);
        assert_eq!(physics.joint_count(), 11);

        // Despawn is idempotent.
        h_ragdoll.despawn(&mut physics);
        b_ragdoll.despawn(&mut physics);
        assert_eq!(physics.body_count(), 0);
        assert_eq!(physics.joint_count(), 0);
    }

    #[test]
    fn full_ragdoll_falls_under_gravity_while_joints_keep_limbs_attached() {
        let blueprint = RagdollBlueprint::humanoid(1.0);
        let mut physics = PhysicsEngine::new();

        let ragdoll = RagdollInstance::spawn(
            &mut physics,
            &blueprint,
            Vec3::new(0.0, 2.5, 0.0),
            Quat::IDENTITY,
            RagdollMode::FullRagdoll,
        )
        .expect("spawn full ragdoll");

        let initial_pelvis_y = physics
            .body(ragdoll.root_body().unwrap())
            .unwrap()
            .position
            .y;

        for _ in 0..120 {
            physics.step(DT);
        }

        let poses = ragdoll.read_bone_poses(&physics);
        let final_pelvis_y = poses["Pelvis"].position.y;
        assert!(
            final_pelvis_y < initial_pelvis_y - 1.5,
            "expected ragdoll pelvis to fall under gravity: start={initial_pelvis_y}, end={final_pelvis_y}"
        );
        assert!(
            final_pelvis_y > -0.1,
            "expected ragdoll pelvis to stay above floor: end={final_pelvis_y}"
        );

        // Every child's world joint pivot must stay tightly attached to its parent's world anchor.
        let spec_by_name: HashMap<&str, &RagdollLimbSpec> = blueprint
            .limbs
            .iter()
            .map(|l| (l.bone_name.as_str(), l))
            .collect();
        for limb in &blueprint.limbs {
            let child_pose = poses[&limb.bone_name];
            assert!(child_pose.position.is_finite());
            assert!(child_pose.rotation.is_finite());
            if let Some(parent_name) = &limb.parent_bone {
                let parent_spec = spec_by_name[parent_name.as_str()];
                let parent_pose = poses[parent_name];

                let pivot_in_rig = limb.rest_position + limb.rest_rotation * limb.joint_pivot_local;
                let anchor_a = parent_spec.rest_rotation.conjugate()
                    * (pivot_in_rig - parent_spec.rest_position);
                let anchor_b = limb.joint_pivot_local;

                let world_anchor_a = parent_pose.position + parent_pose.rotation * anchor_a;
                let world_anchor_b = child_pose.position + child_pose.rotation * anchor_b;
                let separation = (world_anchor_a - world_anchor_b).length();
                assert!(
                    separation < 0.15,
                    "joint '{}' -> '{}' separated by {separation:.4}m",
                    parent_name,
                    limb.bone_name
                );
            }
        }
    }

    #[test]
    fn active_powered_ragdoll_holds_target_pose_against_gravity() {
        let blueprint = RagdollBlueprint::humanoid(1.0);
        let mut physics = PhysicsEngine::new();

        let active_mode = RagdollMode::ActivePowered {
            position_stiffness: 220.0,
            rotation_stiffness: 180.0,
            damping: 24.0,
        };
        let active = RagdollInstance::spawn(
            &mut physics,
            &blueprint,
            Vec3::new(-3.0, 2.0, 0.0),
            Quat::IDENTITY,
            active_mode,
        )
        .expect("spawn active ragdoll");

        let passive = RagdollInstance::spawn(
            &mut physics,
            &blueprint,
            Vec3::new(3.0, 2.0, 0.0),
            Quat::IDENTITY,
            RagdollMode::FullRagdoll,
        )
        .expect("spawn passive ragdoll");

        let target_poses = active.read_bone_poses(&physics);

        for _ in 0..90 {
            active.drive_towards_pose(&mut physics, &target_poses, DT);
            physics.step(DT);
        }

        let active_poses = active.read_bone_poses(&physics);
        let passive_poses = passive.read_bone_poses(&physics);

        for (bone, target) in &target_poses {
            let current = active_poses[bone];
            let pos_err = (current.position - target.position).length();
            let rot_dot = current.rotation.dot(target.rotation).abs();
            assert!(
                pos_err < 0.12,
                "active bone '{bone}' drifted {pos_err:.4}m from target pose"
            );
            assert!(
                rot_dot > 0.95,
                "active bone '{bone}' rotated too far from target (dot={rot_dot:.4})"
            );
        }

        let passive_drop = target_poses["Pelvis"].position.y - passive_poses["Pelvis"].position.y;
        assert!(
            passive_drop > 1.2,
            "comparison passive ragdoll should fall under gravity (drop={passive_drop:.4}m)"
        );
    }

    #[test]
    fn high_impulse_impact_collapses_active_ragdoll_into_full_ragdoll() {
        let blueprint = RagdollBlueprint::humanoid(1.0);
        let mut physics = PhysicsEngine::new();

        let active_mode = RagdollMode::ActivePowered {
            position_stiffness: 200.0,
            rotation_stiffness: 160.0,
            damping: 22.0,
        };
        let mut ragdoll = RagdollInstance::spawn(
            &mut physics,
            &blueprint,
            Vec3::new(0.0, 1.5, 0.0),
            Quat::IDENTITY,
            active_mode,
        )
        .expect("spawn active ragdoll");

        let target_poses = ragdoll.read_bone_poses(&physics);

        // Gentle impact below collapse threshold should not collapse the active ragdoll.
        let collapsed_low = ragdoll.apply_impact_and_check_collapse(
            &mut physics,
            "Torso",
            Vec3::new(15.0, 0.0, 0.0),
            120.0,
        );
        assert!(!collapsed_low);
        assert_eq!(ragdoll.mode(), active_mode);

        // Heavy impact exceeding collapse threshold transitions to FullRagdoll.
        let collapsed_high = ragdoll.apply_impact_and_check_collapse(
            &mut physics,
            "Torso",
            Vec3::new(260.0, 40.0, 0.0),
            120.0,
        );
        assert!(collapsed_high);
        assert_eq!(ragdoll.mode(), RagdollMode::FullRagdoll);

        // Driving pose is now a no-op so the ragdoll tumbles and falls under gravity.
        let initial_torso = physics
            .body(ragdoll.bone_body("Torso").unwrap())
            .unwrap()
            .position;
        for _ in 0..90 {
            ragdoll.drive_towards_pose(&mut physics, &target_poses, DT);
            physics.step(DT);
        }
        let final_torso = physics
            .body(ragdoll.bone_body("Torso").unwrap())
            .unwrap()
            .position;
        assert!(
            final_torso.x > initial_torso.x + 1.0,
            "expected torso to fly along impact direction: start_x={}, end_x={}",
            initial_torso.x,
            final_torso.x
        );
        assert!(
            final_torso.y < initial_torso.y - 1.0,
            "expected collapsed ragdoll to fall under gravity: start_y={}, end_y={}",
            initial_torso.y,
            final_torso.y
        );

        // Verify contact-based collapse from a high-speed projectile hit.
        let mut target_ragdoll = RagdollInstance::spawn(
            &mut physics,
            &blueprint,
            Vec3::new(0.0, 0.0, 6.0),
            Quat::IDENTITY,
            active_mode,
        )
        .expect("spawn target ragdoll");
        let target_stance = target_ragdoll.read_bone_poses(&physics);
        let torso_pos = target_stance["Torso"].position;

        let _projectile = physics.add_body(
            BodyDesc::dynamic_sphere(torso_pos - Vec3::new(2.0, 0.0, 0.0), 0.35, 30.0)
                .with_linear_velocity(Vec3::new(25.0, 0.0, 0.0)),
        );

        let mut contact_collapsed = false;
        for _ in 0..60 {
            target_ragdoll.drive_towards_pose(&mut physics, &target_stance, DT);
            physics.step(DT);
            if target_ragdoll.check_contact_collapse(&mut physics, 40.0) {
                contact_collapsed = true;
                break;
            }
        }
        assert!(
            contact_collapsed,
            "expected high-speed projectile contact to trigger check_contact_collapse"
        );
        assert_eq!(target_ragdoll.mode(), RagdollMode::FullRagdoll);
    }

    #[test]
    fn destructible_crate_fractures_on_high_speed_impact_into_dynamic_debris() {
        let mut physics = PhysicsEngine::new();
        let spec = DestructibleSpec::crate_box(Vec3::new(0.0, 0.5, 0.0), Vec3::splat(0.5), 35.0);
        let mut prop = DestructibleProp::spawn(&mut physics, spec);

        assert!(prop.is_intact());
        let intact_id = prop.intact_body().expect("intact crate body");
        assert!(prop.debris_bodies().is_empty());

        // Launch a heavy fast projectile directly into the crate.
        let _projectile = physics.add_body(
            BodyDesc::dynamic_sphere(Vec3::new(-2.5, 0.5, 0.0), 0.35, 25.0)
                .with_linear_velocity(Vec3::new(22.0, 0.0, 0.0)),
        );

        let mut fracture = None;
        for _ in 0..60 {
            physics.step(DT);
            if let Some(res) = prop.check_fracture(&mut physics) {
                fracture = Some(res);
                break;
            }
        }

        let res = fracture.expect("high-speed impact should fracture the crate");
        assert!(!prop.is_intact());
        assert!(prop.intact_body().is_none());
        assert!(physics.body(intact_id).is_none());
        assert_eq!(res.debris_bodies.len(), 8);
        assert_eq!(prop.debris_bodies().len(), 8);
        assert!(res.impact_impulse >= 35.0);

        let initial_positions: Vec<Vec3> = res
            .debris_bodies
            .iter()
            .map(|&id| physics.body(id).expect("debris exists").position)
            .collect();

        // Step forward and confirm dynamic debris scatters and stays numerically valid.
        for _ in 0..30 {
            physics.step(DT);
        }

        let mut moved_count = 0usize;
        for (&id, &start_pos) in res.debris_bodies.iter().zip(&initial_positions) {
            let state = physics.body(id).expect("debris body still exists");
            assert!(state.position.is_finite());
            if (state.position - start_pos).length() > 0.25 {
                moved_count += 1;
            }
        }
        assert_eq!(moved_count, 8, "all 8 debris shards should scatter");

        let before_despawn = physics.body_count();
        prop.despawn(&mut physics);
        assert_eq!(physics.body_count(), before_despawn - 8);
        assert!(prop.debris_bodies().is_empty());
    }

    #[test]
    fn destructible_prop_ignores_gentle_impacts_below_threshold() {
        let mut physics = PhysicsEngine::new();
        let spec = DestructibleSpec::crate_box(Vec3::new(0.0, 0.5, 0.0), Vec3::splat(0.5), 120.0);
        let mut prop = DestructibleProp::spawn(&mut physics, spec);
        let intact_id = prop.intact_body().expect("intact crate body");

        // Roll a light slow sphere gently into the crate.
        let _gentle_ball = physics.add_body(
            BodyDesc::dynamic_sphere(Vec3::new(-1.3, 0.5, 0.0), 0.2, 0.5)
                .with_linear_velocity(Vec3::new(2.0, 0.0, 0.0)),
        );

        let mut saw_contact = false;
        for _ in 0..60 {
            physics.step(DT);
            if physics
                .contact_events()
                .iter()
                .any(|e| e.body_a == intact_id || e.body_b == Some(intact_id))
            {
                saw_contact = true;
            }
            assert!(
                prop.check_fracture(&mut physics).is_none(),
                "gentle impact below threshold must not fracture prop"
            );
        }

        assert!(saw_contact, "expected gentle ball to contact the crate");
        assert!(prop.is_intact());
        assert_eq!(prop.intact_body(), Some(intact_id));
        assert!(prop.debris_bodies().is_empty());

        // Also verify pillar template constructs stacked chunks and fractures on demand.
        let pillar_spec =
            DestructibleSpec::pillar(Vec3::new(4.0, 1.5, 0.0), Vec3::new(0.4, 1.5, 0.4), 80.0);
        assert_eq!(pillar_spec.debris.len(), 6);
        let mut pillar = DestructibleProp::spawn(&mut physics, pillar_spec);
        let pillar_fracture = pillar
            .force_fracture(&mut physics, Vec3::new(3.6, 1.2, 0.0), 100.0)
            .expect("force_fracture should break intact pillar");
        assert_eq!(pillar_fracture.debris_bodies.len(), 6);
        assert!(!pillar.is_intact());
        assert!(pillar
            .force_fracture(&mut physics, Vec3::ZERO, 100.0)
            .is_none());
    }

    #[test]
    fn blueprint_validation_and_brute_mode_transitions() {
        // Empty blueprint fails validation.
        let empty = RagdollBlueprint {
            name: "Empty".to_string(),
            limbs: Vec::new(),
        };
        assert!(empty.validate().is_err());

        // Missing parent fails validation.
        let mut missing_parent = RagdollBlueprint::humanoid(1.0);
        missing_parent.limbs[1].parent_bone = Some("NonExistent".to_string());
        assert!(missing_parent.validate().is_err());

        // Cycle fails validation.
        let mut cyclic = RagdollBlueprint::humanoid(1.0);
        cyclic.limbs[1].parent_bone = Some("Head".to_string());
        cyclic.limbs[2].parent_bone = Some("Torso".to_string());
        assert!(cyclic.validate().is_err());

        // Duplicate bone fails validation.
        let mut duplicate = RagdollBlueprint::humanoid(1.0);
        duplicate.limbs[2].bone_name = "Torso".to_string();
        assert!(duplicate.validate().is_err());

        // Invalid extent or mass fails validation.
        let mut bad_mass = RagdollBlueprint::humanoid(1.0);
        bad_mass.limbs[0].mass = 0.0;
        assert!(bad_mass.validate().is_err());

        // Asymmetric brute switches cleanly from KinematicFollow to ActivePowered and holds pose.
        let brute_bp = RagdollBlueprint::asymmetric_brute(1.0);
        let mut physics = PhysicsEngine::new();
        let mut brute = RagdollInstance::spawn(
            &mut physics,
            &brute_bp,
            Vec3::new(0.0, 1.5, 0.0),
            Quat::IDENTITY,
            RagdollMode::KinematicFollow,
        )
        .expect("spawn brute");

        let target = brute.read_bone_poses(&physics);
        let powered = RagdollMode::ActivePowered {
            position_stiffness: 240.0,
            rotation_stiffness: 180.0,
            damping: 26.0,
        };
        brute.set_mode(&mut physics, powered);
        assert_eq!(brute.mode(), powered);

        for _ in 0..60 {
            brute.drive_towards_pose(&mut physics, &target, DT);
            physics.step(DT);
        }

        let poses = brute.read_bone_poses(&physics);
        for (bone, expected) in &target {
            let actual = poses[bone];
            let err = (actual.position - expected.position).length();
            assert!(
                err < 0.15,
                "brute active bone '{bone}' drifted {err:.4}m from target"
            );
        }

        brute.despawn(&mut physics);
        assert_eq!(physics.body_count(), 0);
        assert_eq!(physics.joint_count(), 0);
    }
}
