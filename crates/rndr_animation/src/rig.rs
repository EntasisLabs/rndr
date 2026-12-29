//! 2D skeletal rigging: analytic 2-bone IK, FABRIK multi-bone chains,
//! Verlet spring-bone secondary motion (hair, scarves, capes, ribbons),
//! cadence-aware pose keyframe tracks, and rigid cel slot attachments.
//!
//! All solvers and physics routines in this module are 100% deterministic,
//! headless, and guarded against `NaN` / infinite inputs so cutscene playback
//! and frame-sequence exports are bit-reproducible.

use std::f32::consts::PI;

use rndr_core::Color;
use rndr_paint::{Affine, Canvas};
use serde::{Deserialize, Serialize};

use crate::cel::CelFrame;
use crate::math::{clamp01, Transform2d, Vec2};
use crate::skeleton::{blend_poses, lerp_angle, wrap_angle, BoneId, BoneWorld, Pose2d, Skeleton2d};
use crate::timing::{Cadence, Curve, LoopMode};

/// Default soft-extension limit for [`TwoBoneIk`] to avoid hyperextension pop
/// when a limb stretches straight.
const DEFAULT_TWO_BONE_SOFT_LIMIT: f32 = 0.995;

/// Maximum fixed substep duration (seconds) for [`SpringBoneChain::step`].
const SPRING_MAX_SUBSTEP_SECS: f32 = 1.0 / 120.0;

/// Maximum substeps executed in a single [`SpringBoneChain::step`] call.
const SPRING_MAX_SUBSTEPS: u32 = 16;

// ---------------------------------------------------------------------------
// 1. Analytic 2-Bone IK
// ---------------------------------------------------------------------------

/// Preferred joint bend direction for [`TwoBoneIk`] in y-down stage space.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BendDirection {
    /// The mid joint bends clockwise (positive angle in y-down stage space),
    /// placing the elbow/knee on the counter-clockwise side of the
    /// root-to-target ray.
    #[default]
    Clockwise,
    /// The mid joint bends counter-clockwise (negative angle in y-down stage
    /// space), placing the elbow/knee on the clockwise side of the
    /// root-to-target ray.
    CounterClockwise,
}

/// Analytic 2-bone inverse kinematics constraint solved via the Law of Cosines.
///
/// Ideal for anime arms, legs, and grounded feet where exact joint placement
/// and crisp elbow/knee bend direction are required.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TwoBoneIk {
    /// Upper limb bone (shoulder / hip).
    pub root: BoneId,
    /// Lower limb bone (forearm / shin) whose tip reaches [`Self::target`].
    pub mid: BoneId,
    /// Desired world-space tip position in skeleton/stage units.
    pub target: Vec2,
    /// Preferred bend direction at [`Self::mid`].
    pub bend: BendDirection,
    /// Blend weight in `0.0..=1.0` between the current pose (`0.0`) and the
    /// full IK solution (`1.0`).
    pub weight: f32,
    /// Fraction of maximum reach (`(l1 + l2) * soft_limit`, default `0.995`)
    /// used to soften straight-limb hyperextension pop.
    pub soft_limit: f32,
}

impl TwoBoneIk {
    /// Construct a 2-bone IK constraint with [`BendDirection::Clockwise`],
    /// full `weight` (`1.0`), and `soft_limit` (`0.995`).
    #[inline]
    pub const fn new(root: BoneId, mid: BoneId, target: Vec2) -> Self {
        Self {
            root,
            mid,
            target,
            bend: BendDirection::Clockwise,
            weight: 1.0,
            soft_limit: DEFAULT_TWO_BONE_SOFT_LIMIT,
        }
    }

    /// Builder setting the preferred [`BendDirection`].
    #[inline]
    pub const fn with_bend(mut self, bend: BendDirection) -> Self {
        self.bend = bend;
        self
    }

    /// Builder setting blend [`Self::weight`] (clamped to `0.0..=1.0`).
    #[inline]
    pub fn with_weight(mut self, weight: f32) -> Self {
        self.weight = clamp01(weight);
        self
    }

    /// Builder setting [`Self::soft_limit`] (clamped to `0.01..=1.0`).
    #[inline]
    pub fn with_soft_limit(mut self, soft_limit: f32) -> Self {
        self.soft_limit = finite_or(soft_limit, DEFAULT_TWO_BONE_SOFT_LIMIT).clamp(0.01, 1.0);
        self
    }

    /// Solve the 2-bone chain analytically and write blended local rotations
    /// into `pose`.
    ///
    /// Returns `false` if either bone index is out of bounds, the bone IDs are
    /// identical, [`Self::target`] is non-finite, or either segment has zero
    /// length.
    pub fn solve(&self, skeleton: &Skeleton2d, pose: &mut Pose2d) -> bool {
        let count = skeleton.len();
        if self.root.0 >= count || self.mid.0 >= count || self.root == self.mid {
            return false;
        }
        if !is_finite_vec2(self.target) {
            return false;
        }

        ensure_pose_len(skeleton, pose);
        let world = skeleton.evaluate_world(pose);

        let root_world = world[self.root.0];
        let mid_world = world[self.mid.0];
        let root_def = &skeleton.bones()[self.root.0];
        let mid_def = &skeleton.bones()[self.mid.0];

        let seg1 = mid_world.origin - root_world.origin;
        let seg1_len_raw = seg1.length();
        let l1 = if seg1_len_raw.is_finite() && seg1_len_raw > 1.0e-5 {
            seg1_len_raw
        } else {
            root_def.length
        };

        let seg2 = mid_world.tip - mid_world.origin;
        let seg2_len_raw = seg2.length();
        let l2 = if seg2_len_raw.is_finite() && seg2_len_raw > 1.0e-5 {
            seg2_len_raw
        } else {
            mid_def.length
        };

        if !l1.is_finite() || !l2.is_finite() || l1 <= 1.0e-5 || l2 <= 1.0e-5 {
            return false;
        }

        let weight = clamp01(self.weight);
        if weight <= 0.0 {
            return true;
        }

        let seg1_offset = if seg1.length_squared() > 1.0e-12 {
            wrap_angle(seg1.y.atan2(seg1.x) - root_world.world_rotation)
        } else {
            0.0
        };
        let seg2_offset = if seg2.length_squared() > 1.0e-12 {
            wrap_angle(seg2.y.atan2(seg2.x) - mid_world.world_rotation)
        } else {
            0.0
        };

        let to_target = self.target - root_world.origin;
        let dist = to_target.length();
        let target_angle = if dist.is_finite() && dist > 1.0e-5 {
            to_target.y.atan2(to_target.x)
        } else {
            root_world.world_rotation + seg1_offset
        };

        let soft = finite_or(self.soft_limit, DEFAULT_TWO_BONE_SOFT_LIMIT).clamp(0.01, 1.0);
        let min_possible = (l1 - l2).abs();
        let max_reach = ((l1 + l2) * soft).max(min_possible);
        let min_reach = (min_possible + 1.0e-4).min(max_reach);
        let d = if dist.is_finite() {
            dist.clamp(min_reach, max_reach)
        } else {
            max_reach
        };

        // Law of Cosines:
        //   alpha = interior angle at root between (root->target) and (root->mid)
        //   gamma = interior angle at mid between (mid->root) and (mid->target)
        //   beta  = pi - gamma = signed exterior bend of the lower bone
        let denom_alpha = 2.0 * l1 * d;
        let cos_alpha = if denom_alpha > 1.0e-9 {
            ((l1 * l1 + d * d - l2 * l2) / denom_alpha).clamp(-1.0, 1.0)
        } else {
            1.0
        };
        let alpha = cos_alpha.acos();

        let denom_gamma = 2.0 * l1 * l2;
        let cos_gamma = if denom_gamma > 1.0e-9 {
            ((l1 * l1 + l2 * l2 - d * d) / denom_gamma).clamp(-1.0, 1.0)
        } else {
            -1.0
        };
        let beta = PI - cos_gamma.acos();

        let (desired_seg1_angle, desired_seg2_angle) = match self.bend {
            BendDirection::Clockwise => (target_angle - alpha, target_angle - alpha + beta),
            BendDirection::CounterClockwise => (target_angle + alpha, target_angle + alpha - beta),
        };

        let desired_root_world = wrap_angle(desired_seg1_angle - seg1_offset);
        let desired_mid_world = wrap_angle(desired_seg2_angle - seg2_offset);

        apply_solved_world_rotations(
            skeleton,
            &world,
            &[self.root, self.mid],
            &[desired_root_world, desired_mid_world],
            weight,
            pose,
        );
        true
    }
}

// ---------------------------------------------------------------------------
// 2. FABRIK Multi-Bone IK
// ---------------------------------------------------------------------------

/// Multi-bone inverse kinematics solver using Forward-And-Backward Reaching
/// Inverse Kinematics (FABRIK).
///
/// Preserves exact segment lengths across arbitrary bone chains (tails, whips,
/// spines, tendrils, multi-jointed limbs) and supports an optional pole hint
/// to break collinear symmetry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FabrikChain {
    /// Contiguous root-to-tip bone chain (must contain at least 2 bones).
    pub bones: Vec<BoneId>,
    /// Desired world-space position for the tip of the final bone.
    pub target: Vec2,
    /// Maximum forward/backward solver iterations (default `10`).
    pub iterations: u32,
    /// Convergence tolerance in stage units (default `0.5`).
    pub tolerance: f32,
    /// Optional world-space pole hint nudging interior joints when collinear
    /// or bent toward the opposite side.
    pub pole_hint: Option<Vec2>,
    /// Blend weight in `0.0..=1.0` between the current pose (`0.0`) and the
    /// solved chain (`1.0`).
    pub weight: f32,
}

impl FabrikChain {
    /// Construct a FABRIK chain targeting `target` with `10` iterations,
    /// `0.5` unit tolerance, no pole hint, and full `weight` (`1.0`).
    pub fn new(bones: Vec<BoneId>, target: Vec2) -> Self {
        Self {
            bones,
            target,
            iterations: 10,
            tolerance: 0.5,
            pole_hint: None,
            weight: 1.0,
        }
    }

    /// Builder setting the maximum solver [`Self::iterations`].
    #[inline]
    pub fn with_iterations(mut self, iterations: u32) -> Self {
        self.iterations = iterations;
        self
    }

    /// Builder setting the convergence [`Self::tolerance`] in stage units.
    #[inline]
    pub fn with_tolerance(mut self, tolerance: f32) -> Self {
        self.tolerance = finite_or(tolerance, 0.5).max(1.0e-4);
        self
    }

    /// Builder setting an optional world-space [`Self::pole_hint`].
    #[inline]
    pub fn with_pole_hint(mut self, pole_hint: Vec2) -> Self {
        self.pole_hint = Some(pole_hint);
        self
    }

    /// Builder setting blend [`Self::weight`] (clamped to `0.0..=1.0`).
    #[inline]
    pub fn with_weight(mut self, weight: f32) -> Self {
        self.weight = clamp01(weight);
        self
    }

    /// Run FABRIK on the chain and write blended local bone rotations back
    /// into `pose`.
    ///
    /// Returns `false` if fewer than 2 bones are provided, any bone index is
    /// out of bounds, [`Self::target`] is non-finite, or the chain has zero
    /// total length.
    pub fn solve(&self, skeleton: &Skeleton2d, pose: &mut Pose2d) -> bool {
        let n = self.bones.len();
        let count = skeleton.len();
        if n < 2 || !is_finite_vec2(self.target) {
            return false;
        }
        if self.bones.iter().any(|b| b.0 >= count) {
            return false;
        }

        ensure_pose_len(skeleton, pose);
        let world = skeleton.evaluate_world(pose);

        // Build joint positions: origin of each bone plus tip of the last bone.
        let mut joints = Vec::with_capacity(n + 1);
        for &bone_id in &self.bones {
            joints.push(world[bone_id.0].origin);
        }
        joints.push(world[self.bones[n - 1].0].tip);

        let mut lengths = Vec::with_capacity(n);
        let mut seg_offsets = Vec::with_capacity(n);
        let mut total_len = 0.0_f32;

        for i in 0..n {
            let bone_id = self.bones[i];
            let seg = joints[i + 1] - joints[i];
            let raw_len = seg.length();
            let len = if raw_len.is_finite() && raw_len > 1.0e-5 {
                raw_len
            } else {
                skeleton.bones()[bone_id.0].length
            };
            let len = if len.is_finite() { len.max(0.0) } else { 0.0 };
            lengths.push(len);
            total_len += len;

            let offset = if seg.length_squared() > 1.0e-12 {
                wrap_angle(seg.y.atan2(seg.x) - world[bone_id.0].world_rotation)
            } else {
                0.0
            };
            seg_offsets.push(offset);
        }

        if !total_len.is_finite() || total_len <= 1.0e-5 {
            return false;
        }

        let weight = clamp01(self.weight);
        if weight <= 0.0 {
            return true;
        }

        let root_pos = joints[0];
        let to_target = self.target - root_pos;
        let dist_to_target = to_target.length();
        let tol = finite_or(self.tolerance, 0.5).max(1.0e-4);

        if dist_to_target >= total_len - 1.0e-5 {
            // Unreachable target: extend smoothly along the root-to-target ray.
            let dir = to_target.normalize_or_zero();
            let dir = if dir.length_squared() > 0.5 {
                dir
            } else {
                Vec2::from_angle(world[self.bones[0].0].world_rotation)
            };
            joints[0] = root_pos;
            for i in 0..n {
                joints[i + 1] = joints[i] + dir * lengths[i];
            }
        } else if (joints[n] - self.target).length() > tol {
            // Break collinear symmetry and optionally bias toward pole_hint.
            let axis_dir = if dist_to_target > 1.0e-5 {
                to_target * (1.0 / dist_to_target)
            } else {
                Vec2::from_angle(world[self.bones[0].0].world_rotation)
            };
            let perp = axis_dir.perp();

            let max_off_axis = joints[1..n]
                .iter()
                .map(|&p| (p - root_pos).dot(perp).abs())
                .fold(0.0_f32, f32::max);

            if let Some(pole) = self.pole_hint.filter(|&p| is_finite_vec2(p)) {
                let pole_side = (pole - root_pos).dot(perp);
                if max_off_axis < 0.02 * total_len {
                    let nudge_dir = if pole_side.abs() > 1.0e-4 {
                        perp * pole_side.signum()
                    } else {
                        let raw = (pole - root_pos).normalize_or_zero();
                        if raw.length_squared() > 0.5 {
                            raw
                        } else {
                            perp
                        }
                    };
                    for (idx, joint) in joints[1..n].iter_mut().enumerate() {
                        let frac = (idx + 1) as f32 / n as f32;
                        *joint += nudge_dir * (0.1 * total_len * (frac * PI).sin());
                    }
                } else if pole_side.abs() > 1.0e-4 {
                    // Reflect interior joints across the root->target axis if
                    // they currently bend away from pole_hint.
                    let avg_side: f32 =
                        joints[1..n].iter().map(|&p| (p - root_pos).dot(perp)).sum();
                    if avg_side * pole_side < 0.0 {
                        for joint in &mut joints[1..n] {
                            let d = (*joint - root_pos).dot(perp);
                            *joint -= perp * (2.0 * d);
                        }
                    }
                }
            } else if max_off_axis < 1.0e-3 * total_len {
                for (idx, joint) in joints[1..n].iter_mut().enumerate() {
                    let frac = (idx + 1) as f32 / n as f32;
                    *joint += perp * (0.05 * total_len * (frac * PI).sin());
                }
            }

            let max_iters = self.iterations.max(1);
            for _ in 0..max_iters {
                if (joints[n] - self.target).length() <= tol {
                    break;
                }

                // Forward reaching: pin tip to target, pull parents toward children.
                joints[n] = self.target;
                for i in (0..n).rev() {
                    let dir = (joints[i] - joints[i + 1]).normalize_or_zero();
                    let dir = if dir.length_squared() > 0.5 {
                        dir
                    } else {
                        -axis_dir
                    };
                    joints[i] = joints[i + 1] + dir * lengths[i];
                }

                // Backward reaching: pin root to root_pos, pull children toward parents.
                joints[0] = root_pos;
                for i in 0..n {
                    let dir = (joints[i + 1] - joints[i]).normalize_or_zero();
                    let dir = if dir.length_squared() > 0.5 {
                        dir
                    } else {
                        axis_dir
                    };
                    joints[i + 1] = joints[i] + dir * lengths[i];
                }
            }
        }

        // Convert solved world segment directions back into desired world bone rotations.
        let mut desired_world_rots = Vec::with_capacity(n);
        for i in 0..n {
            let seg = joints[i + 1] - joints[i];
            let seg_angle = if seg.length_squared() > 1.0e-12 {
                seg.y.atan2(seg.x)
            } else {
                world[self.bones[i].0].world_rotation + seg_offsets[i]
            };
            desired_world_rots.push(wrap_angle(seg_angle - seg_offsets[i]));
        }

        apply_solved_world_rotations(
            skeleton,
            &world,
            &self.bones,
            &desired_world_rots,
            weight,
            pose,
        );
        true
    }
}

// ---------------------------------------------------------------------------
// 3. Secondary Motion Spring-Bone Physics
// ---------------------------------------------------------------------------

/// Tunable physical parameters for a [`SpringBoneChain`].
///
/// Designed for anime hair strands, flowing scarves, cape hems, and ribbons
/// simulated via fixed-substep Verlet integration.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpringBoneConfig {
    /// Angular/positional restoring spring stiffness toward the bone's rest
    /// orientation (higher values snap back faster; units `s^-2`).
    pub stiffness: f32,
    /// Velocity drag per 60 Hz reference frame in `0.0..=1.0` (`0.0` = undamped,
    /// `1.0` = instant stop).
    pub damping: f32,
    /// Stage-space gravity acceleration in y-down units (`units / s^2`).
    pub gravity: Vec2,
    /// Steady ambient breeze acceleration in stage space (`units / s^2`).
    pub wind: Vec2,
    /// Maximum allowed swing deflection in radians on either side of each
    /// bone's rest local angle (`0.0..=PI`).
    pub max_angle_rad: f32,
    /// Coupling factor controlling how strongly parent-root translation whips
    /// the chain (`0.0` = rigidly tracks root with no lag, `1.0` = full
    /// physical inertia, `> 1.0` = exaggerated anime whip).
    pub inertia: f32,
}

impl Default for SpringBoneConfig {
    fn default() -> Self {
        Self {
            stiffness: 18.0,
            damping: 0.15,
            gravity: Vec2::new(0.0, 240.0),
            wind: Vec2::ZERO,
            max_angle_rad: 1.2,
            inertia: 1.0,
        }
    }
}

impl SpringBoneConfig {
    /// Responsive anime hair strand preset with snappy shape retention.
    #[inline]
    pub const fn hair() -> Self {
        Self {
            stiffness: 28.0,
            damping: 0.16,
            gravity: Vec2::new(0.0, 220.0),
            wind: Vec2::ZERO,
            max_angle_rad: 0.95,
            inertia: 1.0,
        }
    }

    /// Flowing scarf / ribbon preset with supple lag and expressive wind sweep.
    #[inline]
    pub const fn scarf() -> Self {
        Self {
            stiffness: 12.0,
            damping: 0.12,
            gravity: Vec2::new(0.0, 200.0),
            wind: Vec2::ZERO,
            max_angle_rad: 1.45,
            inertia: 1.1,
        }
    }

    /// Heavy dramatic cape hem preset with strong gravity and measured swing.
    #[inline]
    pub const fn cape() -> Self {
        Self {
            stiffness: 10.0,
            damping: 0.18,
            gravity: Vec2::new(0.0, 320.0),
            wind: Vec2::ZERO,
            max_angle_rad: 1.15,
            inertia: 1.0,
        }
    }

    /// Builder setting [`Self::stiffness`].
    #[inline]
    pub fn with_stiffness(mut self, stiffness: f32) -> Self {
        self.stiffness = finite_or(stiffness, 18.0).max(0.0);
        self
    }

    /// Builder setting [`Self::damping`] (clamped to `0.0..=1.0`).
    #[inline]
    pub fn with_damping(mut self, damping: f32) -> Self {
        self.damping = clamp01(damping);
        self
    }

    /// Builder setting stage-space [`Self::gravity`].
    #[inline]
    pub fn with_gravity(mut self, gravity: Vec2) -> Self {
        self.gravity = sanitize_vec2(gravity);
        self
    }

    /// Builder setting steady ambient [`Self::wind`].
    #[inline]
    pub fn with_wind(mut self, wind: Vec2) -> Self {
        self.wind = sanitize_vec2(wind);
        self
    }

    /// Builder setting [`Self::max_angle_rad`] (clamped to `0.0..=PI`).
    #[inline]
    pub fn with_max_angle_rad(mut self, max_angle_rad: f32) -> Self {
        self.max_angle_rad = finite_or(max_angle_rad, 1.2).clamp(0.0, PI);
        self
    }

    /// Builder setting root-motion [`Self::inertia`] (clamped to `0.0..=2.0`).
    #[inline]
    pub fn with_inertia(mut self, inertia: f32) -> Self {
        self.inertia = finite_or(inertia, 1.0).clamp(0.0, 2.0);
        self
    }
}

/// Deterministic Verlet integration state for one [`SpringBoneChain`].
///
/// Storing world-space current and previous tip positions preserves exact bone
/// lengths while naturally producing lag during dashes, forward whip on sudden
/// stops, and wind flutter.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SpringBoneState {
    /// Current world-space tip position for each bone in the chain.
    pub tip_positions: Vec<Vec2>,
    /// Previous substep world-space tip position for each bone (encodes velocity).
    pub prev_tip_positions: Vec<Vec2>,
    /// Previous world-space origin of the chain's first bone (for inertia coupling).
    pub prev_root_origin: Vec2,
}

impl SpringBoneState {
    /// Initialize spring-bone Verlet state at rest velocity from `pose`.
    pub fn from_pose(chain: &SpringBoneChain, skeleton: &Skeleton2d, pose: &Pose2d) -> Self {
        let world = skeleton.evaluate_world(pose);
        let tip_positions: Vec<Vec2> = chain
            .bones
            .iter()
            .map(|b| world.get(b.0).map_or(Vec2::ZERO, |w| w.tip))
            .collect();
        let prev_root_origin = chain
            .bones
            .first()
            .and_then(|b| world.get(b.0))
            .map_or(Vec2::ZERO, |w| w.origin);

        Self {
            prev_tip_positions: tip_positions.clone(),
            tip_positions,
            prev_root_origin,
        }
    }
}

/// Secondary-motion spring-bone chain attached to a [`Skeleton2d`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpringBoneChain {
    /// Ordered parent-to-child chain of spring-driven bones.
    pub bones: Vec<BoneId>,
    /// Physical stiffness, damping, gravity, wind, swing limit, and inertia.
    pub config: SpringBoneConfig,
    /// Human-readable chain name (e.g. `"hair_left"`, `"scarf"`, `"cape_hem"`).
    pub name: String,
}

impl SpringBoneChain {
    /// Construct a named spring-bone chain with `bones` and `config`.
    pub fn new(name: impl Into<String>, bones: Vec<BoneId>, config: SpringBoneConfig) -> Self {
        Self {
            bones,
            config,
            name: name.into(),
        }
    }

    /// Builder replacing [`Self::config`].
    #[inline]
    pub fn with_config(mut self, config: SpringBoneConfig) -> Self {
        self.config = config;
        self
    }

    /// Advance the spring chain deterministically by `dt_secs` with an
    /// instantaneous wind `gust`, updating `state` and writing solved local
    /// bone rotations back into `pose`.
    pub fn step(
        &self,
        state: &mut SpringBoneState,
        skeleton: &Skeleton2d,
        pose: &mut Pose2d,
        dt_secs: f32,
        gust: Vec2,
    ) {
        let m = self.bones.len();
        let count = skeleton.len();
        if m == 0 || !dt_secs.is_finite() || dt_secs <= 0.0 {
            return;
        }
        if self.bones.iter().any(|b| b.0 >= count) {
            return;
        }

        ensure_pose_len(skeleton, pose);
        if state.tip_positions.len() != m || state.prev_tip_positions.len() != m {
            *state = SpringBoneState::from_pose(self, skeleton, pose);
        }

        let input_world = skeleton.evaluate_world(pose);
        let curr_root = sanitize_vec2(input_world[self.bones[0].0].origin);
        let prev_root = if is_finite_vec2(state.prev_root_origin) {
            state.prev_root_origin
        } else {
            curr_root
        };

        // Precompute bone lengths and parent-to-child attachment offsets.
        let mut lengths = Vec::with_capacity(m);
        let mut link_from_prev = Vec::with_capacity(m);
        for i in 0..m {
            let b_id = self.bones[i];
            let def = &skeleton.bones()[b_id.0];
            let w = input_world[b_id.0];
            let world_len = (w.tip - w.origin).length();
            let len = if world_len.is_finite() && world_len > 1.0e-5 {
                world_len
            } else {
                def.length
            };
            lengths.push(if len.is_finite() {
                len.max(1.0e-4)
            } else {
                1.0
            });

            if i > 0 && def.parent == Some(self.bones[i - 1]) {
                let prev_w = input_world[self.bones[i - 1].0];
                let rel = w.origin - prev_w.origin;
                let rel_len = rel.length();
                let rel_offset = if rel.length_squared() > 1.0e-12 {
                    wrap_angle(rel.y.atan2(rel.x) - prev_w.world_rotation)
                } else {
                    0.0
                };
                link_from_prev.push(Some((
                    if rel_len.is_finite() {
                        rel_len
                    } else {
                        lengths[i - 1]
                    },
                    rel_offset,
                )));
            } else {
                link_from_prev.push(None);
            }
        }

        let stiffness = finite_or(self.config.stiffness, 18.0).max(0.0);
        let damping = clamp01(self.config.damping);
        let ext_accel = sanitize_vec2(self.config.gravity)
            + sanitize_vec2(self.config.wind)
            + sanitize_vec2(gust);
        let max_angle = finite_or(self.config.max_angle_rad, 1.2).clamp(0.0, PI);
        let inertia = finite_or(self.config.inertia, 1.0).clamp(0.0, 2.0);

        let substeps =
            ((dt_secs / SPRING_MAX_SUBSTEP_SECS).ceil() as u32).clamp(1, SPRING_MAX_SUBSTEPS);
        let sub_dt = (dt_secs / substeps as f32).min(0.05);
        let sub_dt_sq = sub_dt * sub_dt;
        let retain = (1.0 - damping).clamp(0.0, 1.0).powf(sub_dt * 60.0);
        let spring_factor = (stiffness * sub_dt_sq).min(0.5);
        let root_step_delta = (curr_root - prev_root) * (1.0 / substeps as f32);
        let follow_shift = root_step_delta * (1.0 - inertia);

        let mut origins = vec![Vec2::ZERO; m];
        let mut curr_world_rot = vec![0.0_f32; m];

        for substep in 0..substeps {
            let frac = (substep + 1) as f32 / substeps as f32;
            let sub_root = prev_root.lerp(curr_root, frac);

            for i in 0..m {
                let b_id = self.bones[i];
                let def = &skeleton.bones()[b_id.0];

                let origin = if i == 0 {
                    sub_root
                } else if let Some((link_len, link_offset)) = link_from_prev[i] {
                    origins[i - 1]
                        + Vec2::from_angle(curr_world_rot[i - 1] + link_offset) * link_len
                } else {
                    input_world[b_id.0].origin
                };
                origins[i] = origin;

                let parent_world_rot = if i > 0 && def.parent == Some(self.bones[i - 1]) {
                    curr_world_rot[i - 1]
                } else if let Some(parent_id) = def.parent {
                    input_world
                        .get(parent_id.0)
                        .map_or(0.0, |w| w.world_rotation)
                } else {
                    0.0
                };

                let rest_world_rot = wrap_angle(parent_world_rot + def.rest.rotation);
                let len = lengths[i];
                let rest_tip = origin + Vec2::from_angle(rest_world_rot) * len;

                let raw_tip = if is_finite_vec2(state.tip_positions[i]) {
                    state.tip_positions[i]
                } else {
                    rest_tip
                };
                let raw_prev = if is_finite_vec2(state.prev_tip_positions[i]) {
                    state.prev_tip_positions[i]
                } else {
                    raw_tip
                };

                // Apply root-follow coupling according to `inertia`.
                let tip = raw_tip + follow_shift;
                let prev = raw_prev + follow_shift;

                // Verlet position update: inertia + external forces + rest-pose spring.
                let vel = (tip - prev) * retain;
                let candidate =
                    tip + vel + ext_accel * sub_dt_sq + (rest_tip - tip) * spring_factor;

                // Distance constraint + max-angle swing clamp around rest angle.
                let dir = (candidate - origin).normalize_or_zero();
                let raw_angle = if dir.length_squared() > 0.5 {
                    dir.y.atan2(dir.x)
                } else {
                    rest_world_rot
                };
                let clamped_rel =
                    wrap_angle(raw_angle - rest_world_rot).clamp(-max_angle, max_angle);
                let final_angle = wrap_angle(rest_world_rot + clamped_rel);
                let next_tip = origin + Vec2::from_angle(final_angle) * len;

                curr_world_rot[i] = final_angle;
                state.prev_tip_positions[i] = tip;
                state.tip_positions[i] = next_tip;
            }
        }

        state.prev_root_origin = curr_root;

        // Write resulting local rotations back into `pose`.
        for i in 0..m {
            let b_id = self.bones[i];
            let def = &skeleton.bones()[b_id.0];
            let parent_rot = if i > 0 && def.parent == Some(self.bones[i - 1]) {
                curr_world_rot[i - 1]
            } else if let Some(parent_id) = def.parent {
                input_world
                    .get(parent_id.0)
                    .map_or(0.0, |w| w.world_rotation)
            } else {
                0.0
            };
            pose.locals[b_id.0].rotation = wrap_angle(curr_world_rot[i] - parent_rot);
        }
    }

    /// Deterministically simulate the spring chain from step `0` through `steps`
    /// using stateless pose and wind callbacks, returning the simulated [`Pose2d`]
    /// at `steps`.
    ///
    /// Suitable for timeline scrubbing and offline frame-sequence rendering
    /// without mutating persistent physics state.
    pub fn simulate_over_poses(
        &self,
        skeleton: &Skeleton2d,
        pose_at_step: impl Fn(u64) -> Pose2d,
        steps: u64,
        dt_secs: f32,
        wind_at_step: impl Fn(u64) -> Vec2,
    ) -> Pose2d {
        let mut pose = pose_at_step(0);
        let mut state = SpringBoneState::from_pose(self, skeleton, &pose);
        for step_idx in 1..=steps {
            pose = pose_at_step(step_idx);
            let gust = wind_at_step(step_idx);
            self.step(&mut state, skeleton, &mut pose, dt_secs, gust);
        }
        pose
    }
}

// ---------------------------------------------------------------------------
// 4. Pose Keyframe Track
// ---------------------------------------------------------------------------

/// A single authored skeletal [`Pose2d`] keyframe on a [`PoseTrack`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PoseKeyframe {
    /// Timeline position in frames.
    pub frame: f64,
    /// Authored skeletal pose at [`Self::frame`].
    pub pose: Pose2d,
    /// Outgoing easing curve from this keyframe toward the next keyframe.
    pub curve: Curve,
}

impl PoseKeyframe {
    /// Construct a pose keyframe at `frame` with `pose` and outgoing `curve`.
    #[inline]
    pub fn new(frame: f64, pose: Pose2d, curve: Curve) -> Self {
        Self { frame, pose, curve }
    }
}

/// Skeletal pose animation track supporting anime cel-hold [`Cadence`]
/// (1s/2s/3s), [`LoopMode`] wrapping, and [`Curve`]-eased shortest-arc pose
/// blending via [`blend_poses`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PoseTrack {
    /// Keyframes ordered by ascending [`PoseKeyframe::frame`].
    pub keys: Vec<PoseKeyframe>,
    /// Frame quantization cadence (e.g. [`Cadence::OnTwos`] for 12fps anime holds).
    pub cadence: Cadence,
    /// Playback behavior outside `[first_frame, last_frame]`.
    pub loop_mode: LoopMode,
}

impl PoseTrack {
    /// Construct an empty pose track with [`Cadence::OnOnes`] and [`LoopMode::Once`].
    #[inline]
    pub fn new() -> Self {
        Self {
            keys: Vec::new(),
            cadence: Cadence::OnOnes,
            loop_mode: LoopMode::Once,
        }
    }

    /// Builder setting [`Self::cadence`].
    #[inline]
    pub fn with_cadence(mut self, cadence: Cadence) -> Self {
        self.cadence = cadence;
        self
    }

    /// Builder setting [`Self::loop_mode`].
    #[inline]
    pub fn with_loop_mode(mut self, loop_mode: LoopMode) -> Self {
        self.loop_mode = loop_mode;
        self
    }

    /// Builder inserting a keyframe at `frame` with `pose` and `curve`.
    pub fn with_key(mut self, frame: f64, pose: Pose2d, curve: Curve) -> Self {
        self.push(PoseKeyframe::new(frame, pose, curve));
        self
    }

    /// Insert a [`PoseKeyframe`] while keeping [`Self::keys`] sorted by ascending `frame`.
    ///
    /// Keyframes with non-finite `frame` coordinates are ignored.
    pub fn push(&mut self, key: PoseKeyframe) {
        if !key.frame.is_finite() {
            return;
        }
        let idx = self.keys.partition_point(|k| k.frame <= key.frame);
        self.keys.insert(idx, key);
    }

    /// Number of authored pose keyframes in this track.
    #[inline]
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Returns `true` if this track contains no keyframes.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Sample the pose at timeline `frame`, honoring [`Self::loop_mode`] and
    /// [`Self::cadence`], and blending neighboring keys with [`blend_poses`].
    ///
    /// Returns `None` if the track is empty or `frame` is non-finite.
    pub fn sample(&self, frame: f64) -> Option<Pose2d> {
        if self.keys.is_empty() || !frame.is_finite() {
            return None;
        }

        let is_sorted = self
            .keys
            .windows(2)
            .all(|w| w[0].frame.is_finite() && w[1].frame.is_finite() && w[0].frame <= w[1].frame);
        if is_sorted {
            sample_sorted_pose_keys(&self.keys, self.cadence, self.loop_mode, frame)
        } else {
            let mut sorted: Vec<PoseKeyframe> = self
                .keys
                .iter()
                .filter(|k| k.frame.is_finite())
                .cloned()
                .collect();
            if sorted.is_empty() {
                return None;
            }
            sorted.sort_by(|a, b| a.frame.total_cmp(&b.frame));
            sample_sorted_pose_keys(&sorted, self.cadence, self.loop_mode, frame)
        }
    }
}

fn sample_sorted_pose_keys(
    keys: &[PoseKeyframe],
    cadence: Cadence,
    loop_mode: LoopMode,
    frame: f64,
) -> Option<Pose2d> {
    if keys.is_empty() {
        return None;
    }
    if keys.len() == 1 {
        return Some(keys[0].pose.clone());
    }

    let first_frame = keys[0].frame;
    let last_frame = keys[keys.len() - 1].frame;
    let span = last_frame - first_frame;
    if !span.is_finite() || span <= 0.0 {
        return Some(keys[keys.len() - 1].pose.clone());
    }

    let step = cadence.step_size();
    let quantize_rel = |rel: f64| -> f64 {
        if step <= 1 {
            rel
        } else {
            let s = step as f64;
            (rel / s).floor() * s
        }
    };

    let sampled_frame = match loop_mode {
        LoopMode::Once | LoopMode::Hold => {
            if frame <= first_frame {
                return Some(keys[0].pose.clone());
            }
            if frame >= last_frame {
                return Some(keys[keys.len() - 1].pose.clone());
            }
            first_frame + quantize_rel(frame - first_frame)
        }
        LoopMode::Loop => {
            let rel = (frame - first_frame).rem_euclid(span);
            first_frame + quantize_rel(rel)
        }
        LoopMode::PingPong => {
            let period = span * 2.0;
            let pos = (frame - first_frame).rem_euclid(period);
            let rel = if pos <= span { pos } else { period - pos };
            first_frame + quantize_rel(rel).clamp(0.0, span)
        }
    };

    let idx = keys.partition_point(|k| k.frame <= sampled_frame);
    if idx == 0 {
        return Some(keys[0].pose.clone());
    }
    if idx >= keys.len() {
        return Some(keys[keys.len() - 1].pose.clone());
    }

    let k0 = &keys[idx - 1];
    let k1 = &keys[idx];
    if sampled_frame == k0.frame {
        return Some(k0.pose.clone());
    }

    let seg_span = k1.frame - k0.frame;
    if !seg_span.is_finite() || seg_span <= 0.0 {
        return Some(k0.pose.clone());
    }

    let u = ((sampled_frame - k0.frame) / seg_span) as f32;
    let eased = k0.curve.eval(u);
    Some(blend_poses(&k0.pose, &k1.pose, eased))
}

// ---------------------------------------------------------------------------
// 5. Rigid Bone Attachments
// ---------------------------------------------------------------------------

/// A drawn [`CelFrame`] rigidly attached to one bone in a [`Skeleton2d`].
///
/// Useful for cutout/rigged anime parts (torso plates, weapons, shields, head
/// accessories, hands) painted in explicit [`Self::z_order`] back-to-front.
#[derive(Clone, Debug)]
pub struct RigSlot {
    /// Human-readable slot name (e.g. `"cape_back"`, `"katana"`, `"head"`).
    pub name: String,
    /// Bone whose evaluated [`BoneWorld`] drives this slot's transform.
    pub bone: BoneId,
    /// Cel art painted in the slot's local coordinates.
    pub cel: CelFrame,
    /// Local offset applied in bone space before the bone's world affine.
    pub local_offset: Transform2d,
    /// Painter depth ordering (lower values draw behind higher values).
    pub z_order: i32,
    /// Per-slot opacity multiplier in `0.0..=1.0`.
    pub opacity: f32,
}

impl RigSlot {
    /// Construct a rig slot attached to `bone` with identity offset, `z_order = 0`,
    /// and full opacity (`1.0`).
    pub fn new(name: impl Into<String>, bone: BoneId, cel: CelFrame) -> Self {
        Self {
            name: name.into(),
            bone,
            cel,
            local_offset: Transform2d::IDENTITY,
            z_order: 0,
            opacity: 1.0,
        }
    }

    /// Builder setting [`Self::local_offset`].
    #[inline]
    pub fn with_offset(mut self, local_offset: Transform2d) -> Self {
        self.local_offset = local_offset;
        self
    }

    /// Builder setting [`Self::z_order`].
    #[inline]
    pub fn with_z_order(mut self, z_order: i32) -> Self {
        self.z_order = z_order;
        self
    }

    /// Builder setting [`Self::opacity`] (clamped to `0.0..=1.0`).
    #[inline]
    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = clamp01(opacity);
        self
    }
}

/// Paint rigid [`RigSlot`] attachments onto `canvas` in stable ascending
/// [`RigSlot::z_order`] order.
///
/// Each visible slot pushes `slot.local_offset.to_affine().then(bone.affine)`,
/// paints its [`CelFrame`] with `clamp01(slot.opacity) * clamp01(opacity)` and
/// `tint`, and balances its transform stack cleanly.
pub fn paint_rig_slots(
    world_bones: &[BoneWorld],
    slots: &[RigSlot],
    canvas: &mut Canvas,
    opacity: f32,
    tint: Option<Color>,
) {
    let master_opacity = clamp01(opacity);
    if master_opacity <= 0.0 || slots.is_empty() {
        return;
    }

    let mut order: Vec<usize> = (0..slots.len()).collect();
    order.sort_by_key(|&idx| slots[idx].z_order);

    for idx in order {
        let slot = &slots[idx];
        let Some(bone) = world_bones.get(slot.bone.0) else {
            continue;
        };
        let slot_opacity = clamp01(slot.opacity) * master_opacity;
        if slot_opacity <= 0.0 || slot.cel.shapes.is_empty() {
            continue;
        }

        let affine = slot.local_offset.to_affine().then(bone.affine);
        let pushed_transform = affine != Affine::IDENTITY;
        if pushed_transform {
            canvas.push_transform(affine);
        }

        slot.cel.paint(canvas, slot_opacity, tint);

        if pushed_transform {
            canvas.pop_transform();
        }
    }
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

#[inline]
fn is_finite_vec2(v: Vec2) -> bool {
    v.x.is_finite() && v.y.is_finite()
}

#[inline]
fn sanitize_vec2(v: Vec2) -> Vec2 {
    Vec2::new(
        if v.x.is_finite() { v.x } else { 0.0 },
        if v.y.is_finite() { v.y } else { 0.0 },
    )
}

#[inline]
fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

fn ensure_pose_len(skeleton: &Skeleton2d, pose: &mut Pose2d) {
    let count = skeleton.len();
    if pose.locals.len() < count {
        let start = pose.locals.len();
        pose.locals
            .extend(skeleton.bones()[start..count].iter().map(|def| def.rest));
    }
}

/// Convert a chain of desired world bone rotations back into local rotations in
/// `pose`, blended smoothly by `weight` via [`lerp_angle`].
fn apply_solved_world_rotations(
    skeleton: &Skeleton2d,
    world: &[BoneWorld],
    bones: &[BoneId],
    desired_world_rots: &[f32],
    weight: f32,
    pose: &mut Pose2d,
) {
    let mut solved_world_rots: Vec<f32> = world.iter().map(|w| w.world_rotation).collect();

    for (&bone_id, &desired_world_rot) in bones.iter().zip(desired_world_rots.iter()) {
        let def = &skeleton.bones()[bone_id.0];
        let old_parent_rot = def
            .parent
            .and_then(|p| world.get(p.0))
            .map_or(0.0, |w| w.world_rotation);
        let new_parent_rot = def
            .parent
            .and_then(|p| solved_world_rots.get(p.0))
            .copied()
            .unwrap_or(0.0);

        let current_local_rot = pose.locals[bone_id.0].rotation;
        let current_offset =
            wrap_angle(world[bone_id.0].world_rotation - (old_parent_rot + current_local_rot));
        let solved_local_rot = wrap_angle(desired_world_rot - new_parent_rot - current_offset);

        pose.locals[bone_id.0].rotation = lerp_angle(current_local_rot, solved_local_rot, weight);
        solved_world_rots[bone_id.0] = desired_world_rot;
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cel::CelShape;
    use crate::skeleton::{BoneDef, BoneLocal};
    use rndr_paint::{Op, Path};
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};

    fn make_two_bone_arm(l1: f32, l2: f32) -> (Skeleton2d, BoneId, BoneId) {
        let mut skel = Skeleton2d::new();
        let root = skel.add_bone(
            BoneDef::new("upper_arm", None, l1)
                .with_rest(BoneLocal::from_translation(Vec2::new(50.0, 40.0))),
        );
        let mid = skel.add_bone(
            BoneDef::new("forearm", Some(root), l2)
                .with_rest(BoneLocal::from_translation(Vec2::new(l1, 0.0))),
        );
        (skel, root, mid)
    }

    fn make_four_bone_chain(seg_len: f32) -> (Skeleton2d, Vec<BoneId>) {
        let mut skel = Skeleton2d::new();
        let b0 = skel.add_bone(
            BoneDef::new("seg_0", None, seg_len)
                .with_rest(BoneLocal::from_translation(Vec2::new(20.0, 30.0))),
        );
        let b1 = skel.add_bone(
            BoneDef::new("seg_1", Some(b0), seg_len)
                .with_rest(BoneLocal::from_translation(Vec2::new(seg_len, 0.0))),
        );
        let b2 = skel.add_bone(
            BoneDef::new("seg_2", Some(b1), seg_len)
                .with_rest(BoneLocal::from_translation(Vec2::new(seg_len, 0.0))),
        );
        let b3 = skel.add_bone(
            BoneDef::new("seg_3", Some(b2), seg_len)
                .with_rest(BoneLocal::from_translation(Vec2::new(seg_len, 0.0))),
        );
        (skel, vec![b0, b1, b2, b3])
    }

    fn make_scarf_rig() -> (Skeleton2d, BoneId, Vec<BoneId>) {
        let mut skel = Skeleton2d::new();
        let torso = skel.add_bone(
            BoneDef::new("torso", None, 40.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(100.0, 100.0))),
        );
        let s0 = skel.add_bone(
            BoneDef::new("scarf_0", Some(torso), 30.0)
                .with_rest(BoneLocal::IDENTITY.with_rotation(FRAC_PI_2)),
        );
        let s1 = skel.add_bone(
            BoneDef::new("scarf_1", Some(s0), 30.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(30.0, 0.0))),
        );
        let s2 = skel.add_bone(
            BoneDef::new("scarf_2", Some(s1), 30.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(30.0, 0.0))),
        );
        (skel, torso, vec![s0, s1, s2])
    }

    fn assert_balanced_stacks(ops: &[Op]) -> (usize, usize) {
        let mut transform_depth = 0i32;
        let mut layer_depth = 0i32;
        let mut transform_pushes = 0usize;
        let mut layer_pushes = 0usize;

        for op in ops {
            match op {
                Op::PushTransform(_) => {
                    transform_depth += 1;
                    transform_pushes += 1;
                }
                Op::PopTransform => {
                    transform_depth -= 1;
                    assert!(transform_depth >= 0, "unmatched PopTransform");
                }
                Op::PushLayer(_) => {
                    layer_depth += 1;
                    layer_pushes += 1;
                }
                Op::PopLayer => {
                    layer_depth -= 1;
                    assert!(layer_depth >= 0, "unmatched PopLayer");
                }
                _ => {}
            }
        }
        assert_eq!(transform_depth, 0, "unbalanced PushTransform/PopTransform");
        assert_eq!(layer_depth, 0, "unbalanced PushLayer/PopLayer");
        (transform_pushes, layer_pushes)
    }

    #[test]
    fn two_bone_ik_reaches_interior_targets_respects_bend_and_clamps_unreachable() {
        let (skel, root, mid) = make_two_bone_arm(100.0, 80.0);
        let target = Vec2::new(170.0, 80.0); // distance ~126.5 inside [20, 180]

        // Solve with Clockwise bend.
        let mut pose_cw = skel.rest_pose();
        let ik_cw = TwoBoneIk::new(root, mid, target).with_bend(BendDirection::Clockwise);
        assert!(ik_cw.solve(&skel, &mut pose_cw));
        let world_cw = skel.evaluate_world(&pose_cw);
        assert!(
            (world_cw[mid.0].tip - target).length() < 0.5,
            "CW tip {:?} missed target {:?}",
            world_cw[mid.0].tip,
            target
        );
        // Bone lengths preserved.
        assert!(((world_cw[mid.0].origin - world_cw[root.0].origin).length() - 100.0).abs() < 1e-3);
        assert!(((world_cw[mid.0].tip - world_cw[mid.0].origin).length() - 80.0).abs() < 1e-3);

        // Solve with CounterClockwise bend.
        let mut pose_ccw = skel.rest_pose();
        let ik_ccw = TwoBoneIk::new(root, mid, target).with_bend(BendDirection::CounterClockwise);
        assert!(ik_ccw.solve(&skel, &mut pose_ccw));
        let world_ccw = skel.evaluate_world(&pose_ccw);
        assert!(
            (world_ccw[mid.0].tip - target).length() < 0.5,
            "CCW tip {:?} missed target {:?}",
            world_ccw[mid.0].tip,
            target
        );

        // Elbow joints sit on opposite sides of the root-to-target ray.
        let ray = (target - world_cw[root.0].origin).normalize_or_zero();
        let perp = ray.perp();
        let side_cw = (world_cw[mid.0].origin - world_cw[root.0].origin).dot(perp);
        let side_ccw = (world_ccw[mid.0].origin - world_ccw[root.0].origin).dot(perp);
        assert!(side_cw < -1.0, "CW bend elbow should lie on -perp side");
        assert!(side_ccw > 1.0, "CCW bend elbow should lie on +perp side");
        assert!(wrap_angle(pose_cw.locals[mid.0].rotation) > 0.0);
        assert!(wrap_angle(pose_ccw.locals[mid.0].rotation) < 0.0);

        // Unreachable target beyond max reach clamps smoothly along the target ray.
        let far_target = Vec2::new(550.0, 40.0);
        let mut pose_far = skel.rest_pose();
        assert!(TwoBoneIk::new(root, mid, far_target).solve(&skel, &mut pose_far));
        let world_far = skel.evaluate_world(&pose_far);
        let reach = (world_far[mid.0].tip - world_far[root.0].origin).length();
        assert!(reach <= 180.0 + 1e-3);
        assert!((reach - 180.0 * 0.995).abs() < 0.5);
        assert!((world_far[mid.0].tip.y - 40.0).abs() < 0.5);

        // Degenerate / too-close target remains finite without NaN.
        let mut pose_close = skel.rest_pose();
        assert!(TwoBoneIk::new(root, mid, Vec2::new(50.0, 40.0)).solve(&skel, &mut pose_close));
        for local in &pose_close.locals {
            assert!(local.rotation.is_finite());
        }

        // Partial weight blends smoothly between original pose and solved pose.
        let mut pose_half = skel.rest_pose();
        assert!(TwoBoneIk::new(root, mid, target)
            .with_weight(0.5)
            .solve(&skel, &mut pose_half));
        let expected_root = lerp_angle(0.0, pose_cw.locals[root.0].rotation, 0.5);
        assert!((wrap_angle(pose_half.locals[root.0].rotation - expected_root)).abs() < 1e-4);

        // Non-finite target rejected cleanly.
        let mut pose_nan = skel.rest_pose();
        assert!(!TwoBoneIk::new(root, mid, Vec2::new(f32::NAN, 0.0)).solve(&skel, &mut pose_nan));
    }

    #[test]
    fn fabrik_four_bone_chain_reaches_target_and_preserves_lengths() {
        let seg_len = 50.0;
        let (skel, chain_bones) = make_four_bone_chain(seg_len);
        let mut pose = skel.rest_pose();
        let target = Vec2::new(140.0, 125.0);

        let solver = FabrikChain::new(chain_bones.clone(), target)
            .with_iterations(16)
            .with_tolerance(0.25)
            .with_pole_hint(Vec2::new(100.0, -80.0));
        assert!(solver.solve(&skel, &mut pose));

        let world = skel.evaluate_world(&pose);
        let end_tip = world[chain_bones[3].0].tip;
        assert!(
            (end_tip - target).length() <= 0.25,
            "FABRIK tip {:?} did not reach target {:?} within tolerance",
            end_tip,
            target
        );

        // Verify exact bone segment lengths are preserved across all 4 bones.
        for i in 0..chain_bones.len() {
            let w = world[chain_bones[i].0];
            assert!(
                ((w.tip - w.origin).length() - seg_len).abs() < 1e-3,
                "bone {i} length drifted: {}",
                (w.tip - w.origin).length()
            );
            if i + 1 < chain_bones.len() {
                let next_origin = world[chain_bones[i + 1].0].origin;
                assert!(
                    (w.tip - next_origin).length() < 1e-3,
                    "chain gap between bone {i} and {}",
                    i + 1
                );
            }
        }

        // Collinear target straight back along +X still converges cleanly.
        let mut pose_collinear = skel.rest_pose();
        let collinear_target = Vec2::new(120.0, 30.0);
        let collinear_solver = FabrikChain::new(chain_bones.clone(), collinear_target)
            .with_iterations(20)
            .with_tolerance(0.5);
        assert!(collinear_solver.solve(&skel, &mut pose_collinear));
        let world_col = skel.evaluate_world(&pose_collinear);
        assert!((world_col[chain_bones[3].0].tip - collinear_target).length() <= 0.5);
    }

    #[test]
    fn spring_bone_chain_deterministic_wind_whip_clamp_and_settle() {
        let (skel, torso, scarf_bones) = make_scarf_rig();
        let dt = 1.0 / 60.0;

        let chain = SpringBoneChain::new(
            "scarf",
            scarf_bones.clone(),
            SpringBoneConfig::scarf()
                .with_stiffness(22.0)
                .with_damping(0.16)
                .with_gravity(Vec2::new(0.0, 240.0))
                .with_max_angle_rad(1.1)
                .with_inertia(1.0),
        );

        // 1. Determinism: identical outputs across two independent runs.
        let dash_pose = |step: u64| {
            let mut p = skel.rest_pose();
            let dash_steps = step.min(20) as f32;
            p.set_translation(torso, Vec2::new(100.0 + dash_steps * 14.0, 100.0));
            p
        };
        let wind_fn = |step: u64| Vec2::new(((step as f32) * 0.2).sin() * 120.0, 0.0);

        let run_a = chain.simulate_over_poses(&skel, dash_pose, 45, dt, wind_fn);
        let run_b = chain.simulate_over_poses(&skel, dash_pose, 45, dt, wind_fn);
        assert_eq!(run_a, run_b, "spring simulation must be bit-deterministic");

        // 2. Responds to wind force (pushes scarf tips downwind in +X).
        let rest = skel.rest_pose();
        let windy_pose =
            chain.simulate_over_poses(&skel, |_| rest.clone(), 40, dt, |_| Vec2::new(450.0, 0.0));
        let windy_world = skel.evaluate_world(&windy_pose);
        assert!(
            windy_world[scarf_bones[2].0].tip.x > 110.0,
            "wind should push scarf tip rightward, got {:?}",
            windy_world[scarf_bones[2].0].tip
        );

        // 3. Whips backward (-X) when root dashes forward (+X).
        let mid_dash_pose = chain.simulate_over_poses(&skel, dash_pose, 20, dt, |_| Vec2::ZERO);
        let mid_dash_world = skel.evaluate_world(&mid_dash_pose);
        let root_x = mid_dash_world[torso.0].origin.x;
        let tip_x = mid_dash_world[scarf_bones[2].0].tip.x;
        assert!(
            tip_x < root_x - 15.0,
            "scarf tip x={tip_x} should trail behind dashing root x={root_x}"
        );

        // 4. Settles smoothly back to rest hang after root stops.
        let settled_pose = chain.simulate_over_poses(&skel, dash_pose, 220, dt, |_| Vec2::ZERO);
        let settled_world = skel.evaluate_world(&settled_pose);
        let settled_tip = settled_world[scarf_bones[2].0].tip;
        let rest_target_tip = Vec2::new(root_x, 190.0);
        assert!(
            (settled_tip - rest_target_tip).length() < 2.0,
            "scarf should settle smoothly near {:?}, got {:?}",
            rest_target_tip,
            settled_tip
        );

        // 5. Respects max_angle_rad clamp even under extreme gale wind.
        let clamp_limit = 0.35;
        let clamped_chain = SpringBoneChain::new(
            "clamped_scarf",
            scarf_bones.clone(),
            SpringBoneConfig::default().with_max_angle_rad(clamp_limit),
        );
        let gale_pose = clamped_chain.simulate_over_poses(
            &skel,
            |_| rest.clone(),
            50,
            dt,
            |_| Vec2::new(12_000.0, -4_000.0),
        );
        for &b in &scarf_bones {
            let local_rot = gale_pose.get(b).expect("bone in pose").rotation;
            let rest_rot = skel.get(b).expect("bone in skeleton").rest.rotation;
            let delta = wrap_angle(local_rot - rest_rot).abs();
            assert!(
                delta <= clamp_limit + 1.0e-4,
                "bone {:?} exceeded max_angle_rad: {delta} > {clamp_limit}",
                b
            );
        }
    }

    #[test]
    fn pose_track_respects_on_twos_cadence_curves_and_looping() {
        let (skel, root, mid) = make_two_bone_arm(80.0, 60.0);
        let pose_a = skel.rest_pose();
        let mut pose_b = skel.rest_pose();
        pose_b.set_rotation(root, FRAC_PI_2);
        pose_b.set_rotation(mid, FRAC_PI_4);

        let track = PoseTrack::new()
            .with_cadence(Cadence::OnTwos)
            .with_loop_mode(LoopMode::Once)
            .with_key(0.0, pose_a.clone(), Curve::Linear)
            .with_key(8.0, pose_b.clone(), Curve::Linear);

        // Cadence::OnTwos holds even/odd pairs identically.
        let f0 = track.sample(0.0).expect("frame 0");
        let f1 = track.sample(1.0).expect("frame 1");
        let f2 = track.sample(2.0).expect("frame 2");
        let f3 = track.sample(3.0).expect("frame 3");
        let f4 = track.sample(4.0).expect("frame 4");
        let f8 = track.sample(8.0).expect("frame 8");

        assert_eq!(f0, f1);
        assert_eq!(f2, f3);
        assert_ne!(f1, f2);
        assert!((f4.locals[root.0].rotation - FRAC_PI_4).abs() < 1e-4);
        assert!((f8.locals[root.0].rotation - FRAC_PI_2).abs() < 1e-4);

        // Curve easing (Curve::ANIME_SNAP advances much faster than linear at midpoint).
        let snap_track = PoseTrack::new()
            .with_cadence(Cadence::OnOnes)
            .with_key(0.0, pose_a.clone(), Curve::ANIME_SNAP)
            .with_key(8.0, pose_b.clone(), Curve::Linear);
        let snap_mid = snap_track.sample(4.0).expect("snap mid");
        assert!(snap_mid.locals[root.0].rotation > f4.locals[root.0].rotation + 0.2);

        // LoopMode::Loop wraps frame 10 back to frame 2.
        let loop_track = track.clone().with_loop_mode(LoopMode::Loop);
        assert_eq!(loop_track.sample(10.0), loop_track.sample(2.0));
        assert_eq!(loop_track.sample(11.0), loop_track.sample(2.0));

        // Empty track and NaN frames return None.
        assert!(PoseTrack::new().sample(0.0).is_none());
        assert!(track.sample(f64::NAN).is_none());
    }

    #[test]
    fn paint_rig_slots_sorts_by_z_order_with_balanced_transforms() {
        let (skel, root, mid) = make_two_bone_arm(90.0, 70.0);
        let mut pose = skel.rest_pose();
        pose.set_rotation(root, 0.3);
        pose.set_rotation(mid, 0.5);
        let world = skel.evaluate_world(&pose);

        let red = Color::rgb(0.95, 0.2, 0.2);
        let green = Color::rgb(0.2, 0.9, 0.3);
        let blue = Color::rgb(0.2, 0.4, 0.95);

        let make_cel = |color: Color| {
            CelFrame::new()
                .with_shape(CelShape::new(Path::ellipse([0.0, 0.0], [18.0, 12.0])).with_fill(color))
        };

        // Intentionally supply out-of-order z_order values plus a tied z_order
        // to verify stable sorting (red z=-5, green z=0 first, blue z=0 second).
        let slots = vec![
            RigSlot::new("front_a", mid, make_cel(green))
                .with_z_order(0)
                .with_offset(Transform2d::from_position(Vec2::new(10.0, 0.0))),
            RigSlot::new("back", root, make_cel(red)).with_z_order(-5),
            RigSlot::new("front_b", mid, make_cel(blue))
                .with_z_order(0)
                .with_offset(Transform2d::from_position(Vec2::new(20.0, 0.0))),
            RigSlot::new("invalid_bone", BoneId(99), make_cel(Color::WHITE)).with_z_order(10),
        ];

        let mut canvas = Canvas::new();
        paint_rig_slots(&world, &slots, &mut canvas, 1.0, None);
        let ops = &canvas.scene().commands;
        let (xform_pushes, _) = assert_balanced_stacks(ops);
        assert_eq!(xform_pushes, 3);

        let fill_colors: Vec<Color> = ops
            .iter()
            .filter_map(|op| match op {
                Op::Path(path_op) => path_op.fill.as_ref().map(|f| f.color),
                _ => None,
            })
            .collect();
        assert_eq!(fill_colors, vec![red, green, blue]);

        // Zero master opacity emits no draw commands.
        let mut hidden = Canvas::new();
        paint_rig_slots(&world, &slots, &mut hidden, 0.0, None);
        assert!(hidden.scene().commands.is_empty());
    }
}
