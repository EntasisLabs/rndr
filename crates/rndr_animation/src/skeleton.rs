//! Core 2D skeleton hierarchy, pose storage, forward kinematics, and pose blending.
//!
//! Shared across [`crate::rig`] (IK & spring-bone physics), [`crate::deform`]
//! (weighted 2D mesh skinning), [`crate::lipsync`] (head-attached facial rigs),
//! and [`crate::onion`] (onion-skinning & pose libraries).

use crate::math::{clamp01, lerp, Vec2};
use rndr_paint::Affine;
use serde::{Deserialize, Serialize};

/// Stable handle identifying a bone inside a [`Skeleton2d`].
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct BoneId(pub usize);

/// Local rest or posed transform of one bone relative to its parent.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoneLocal {
    /// Local translation relative to parent bone origin (or skeleton root).
    pub translation: Vec2,
    /// Local clockwise rotation in radians (y-down stage space).
    pub rotation: f32,
    /// Local non-uniform scale around the bone's origin.
    pub scale: Vec2,
}

impl Default for BoneLocal {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl BoneLocal {
    /// Identity local bone transform.
    pub const IDENTITY: Self = Self {
        translation: Vec2::ZERO,
        rotation: 0.0,
        scale: Vec2::ONE,
    };

    /// Pure local translation.
    #[inline]
    pub const fn from_translation(translation: Vec2) -> Self {
        Self {
            translation,
            ..Self::IDENTITY
        }
    }

    /// Builder setting [`Self::rotation`] in radians.
    #[inline]
    pub const fn with_rotation(mut self, rotation: f32) -> Self {
        self.rotation = rotation;
        self
    }

    /// Builder setting [`Self::scale`].
    #[inline]
    pub const fn with_scale(mut self, scale: Vec2) -> Self {
        self.scale = scale;
        self
    }

    /// Convert to a local [`Affine`] (`scale -> rotate -> translate`).
    #[inline]
    pub fn to_affine(self) -> Affine {
        Affine::scale_xy(self.scale.x, self.scale.y)
            .then(Affine::rotate(self.rotation))
            .then(Affine::translate(self.translation.x, self.translation.y))
    }

    /// Shortest-arc linear interpolation between two local bone transforms.
    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            translation: self.translation.lerp(other.translation, t),
            rotation: lerp_angle(self.rotation, other.rotation, t),
            scale: self.scale.lerp(other.scale, t),
        }
    }
}

/// Static definition of a single bone in a [`Skeleton2d`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoneDef {
    /// Human-readable bone name (e.g. `"torso"`, `"head"`, `"scarf_01"`).
    pub name: String,
    /// Parent bone in the skeleton (`None` for a root bone).
    pub parent: Option<BoneId>,
    /// Rest (bind) local transform relative to parent.
    pub rest: BoneLocal,
    /// Visual/kinematic length along the bone's local `+X` axis (in stage units).
    pub length: f32,
}

impl BoneDef {
    /// Construct a new bone definition with identity rest transform.
    pub fn new(name: impl Into<String>, parent: Option<BoneId>, length: f32) -> Self {
        Self {
            name: name.into(),
            parent,
            rest: BoneLocal::IDENTITY,
            length: if length.is_finite() {
                length.max(0.0)
            } else {
                0.0
            },
        }
    }

    /// Builder setting the bone's [`Self::rest`] transform.
    pub fn with_rest(mut self, rest: BoneLocal) -> Self {
        self.rest = rest;
        self
    }
}

/// Evaluated world-space transform of a bone in skeleton space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoneWorld {
    /// Combined affine transform mapping bone-local points into skeleton/stage space.
    pub affine: Affine,
    /// World-space origin (head/joint position) of the bone.
    pub origin: Vec2,
    /// World-space tip position (`origin + local(+length, 0)`).
    pub tip: Vec2,
    /// Accumulated world-space angle in radians along local `+X`.
    pub world_rotation: f32,
}

impl BoneWorld {
    /// Identity world bone transform at the origin.
    pub const IDENTITY: Self = Self {
        affine: Affine::IDENTITY,
        origin: Vec2::ZERO,
        tip: Vec2::ZERO,
        world_rotation: 0.0,
    };

    /// Transform a point from bone-local coordinates into skeleton/stage space.
    #[inline]
    pub fn transform_point(self, local: Vec2) -> Vec2 {
        Vec2::from_array(self.affine.transform_point(local.to_array()))
    }

    /// Inverse of [`Self::affine`], if invertible.
    #[inline]
    pub fn inverse_affine(self) -> Option<Affine> {
        self.affine.inverse()
    }
}

/// A 2D hierarchical bone skeleton stored in topological parent-before-child order.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Skeleton2d {
    bones: Vec<BoneDef>,
}

impl Skeleton2d {
    /// Empty skeleton with no bones.
    pub fn new() -> Self {
        Self { bones: Vec::new() }
    }

    /// Append a bone and return its [`BoneId`].
    ///
    /// Parent indices should refer to bones already added so forward kinematics
    /// evaluates in a single linear pass.
    pub fn add_bone(&mut self, def: BoneDef) -> BoneId {
        let id = BoneId(self.bones.len());
        self.bones.push(def);
        id
    }

    /// All bone definitions in index order.
    #[inline]
    pub fn bones(&self) -> &[BoneDef] {
        &self.bones
    }

    /// Number of bones in this skeleton.
    #[inline]
    pub fn len(&self) -> usize {
        self.bones.len()
    }

    /// Whether the skeleton has zero bones.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.bones.is_empty()
    }

    /// Look up a bone definition by [`BoneId`].
    #[inline]
    pub fn get(&self, id: BoneId) -> Option<&BoneDef> {
        self.bones.get(id.0)
    }

    /// Find the first bone matching `name`.
    pub fn find_bone(&self, name: &str) -> Option<BoneId> {
        self.bones.iter().position(|b| b.name == name).map(BoneId)
    }

    /// Build the default rest (bind) [`Pose2d`] copying every bone's [`BoneDef::rest`].
    pub fn rest_pose(&self) -> Pose2d {
        Pose2d {
            locals: self.bones.iter().map(|b| b.rest).collect(),
        }
    }

    /// Evaluate forward kinematics for `pose`, returning one [`BoneWorld`] per bone.
    ///
    /// Missing pose entries fall back to each bone's rest transform.
    pub fn evaluate_world(&self, pose: &Pose2d) -> Vec<BoneWorld> {
        let count = self.bones.len();
        let mut out = vec![BoneWorld::IDENTITY; count];
        let mut visited = vec![false; count];

        for idx in 0..count {
            self.eval_bone_recursive(idx, pose, &mut out, &mut visited, 0);
        }
        out
    }

    fn eval_bone_recursive(
        &self,
        idx: usize,
        pose: &Pose2d,
        out: &mut [BoneWorld],
        visited: &mut [bool],
        depth: usize,
    ) {
        if visited[idx] || depth > self.bones.len() {
            return;
        }
        let def = &self.bones[idx];
        let local = pose.locals.get(idx).copied().unwrap_or(def.rest);
        let local_affine = local.to_affine();

        let world_affine = match def.parent {
            Some(parent_id) if parent_id.0 < self.bones.len() && parent_id.0 != idx => {
                if !visited[parent_id.0] {
                    self.eval_bone_recursive(parent_id.0, pose, out, visited, depth + 1);
                }
                local_affine.then(out[parent_id.0].affine)
            }
            _ => local_affine,
        };

        let origin = Vec2::from_array(world_affine.transform_point([0.0, 0.0]));
        let tip = Vec2::from_array(world_affine.transform_point([def.length, 0.0]));
        let axis = Vec2::from_array(world_affine.transform_point([1.0, 0.0])) - origin;
        let world_rotation = if axis.length_squared() > 1.0e-12 {
            axis.y.atan2(axis.x)
        } else {
            0.0
        };

        out[idx] = BoneWorld {
            affine: world_affine,
            origin,
            tip,
            world_rotation,
        };
        visited[idx] = true;
    }

    /// Convenience helper evaluating the rest (bind) world transforms.
    pub fn evaluate_rest_world(&self) -> Vec<BoneWorld> {
        let rest = self.rest_pose();
        self.evaluate_world(&rest)
    }
}

/// Complete local pose for a [`Skeleton2d`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pose2d {
    /// Local bone transforms indexed by [`BoneId::0`].
    pub locals: Vec<BoneLocal>,
}

impl Pose2d {
    /// Empty pose with zero bones.
    pub fn new() -> Self {
        Self { locals: Vec::new() }
    }

    /// Read the local transform for `id`, if present.
    #[inline]
    pub fn get(&self, id: BoneId) -> Option<BoneLocal> {
        self.locals.get(id.0).copied()
    }

    /// Mutable access to the local transform for `id`, if present.
    #[inline]
    pub fn get_mut(&mut self, id: BoneId) -> Option<&mut BoneLocal> {
        self.locals.get_mut(id.0)
    }

    /// Replace the local transform for `id`, returning `true` if in bounds.
    pub fn set(&mut self, id: BoneId, local: BoneLocal) -> bool {
        if let Some(slot) = self.locals.get_mut(id.0) {
            *slot = local;
            true
        } else {
            false
        }
    }

    /// Set only the local rotation (radians) of `id`.
    pub fn set_rotation(&mut self, id: BoneId, radians: f32) -> bool {
        if let Some(slot) = self.locals.get_mut(id.0) {
            slot.rotation = radians;
            true
        } else {
            false
        }
    }

    /// Set only the local translation of `id`.
    pub fn set_translation(&mut self, id: BoneId, translation: Vec2) -> bool {
        if let Some(slot) = self.locals.get_mut(id.0) {
            slot.translation = translation;
            true
        } else {
            false
        }
    }

    /// Set only the local scale of `id`.
    pub fn set_scale(&mut self, id: BoneId, scale: Vec2) -> bool {
        if let Some(slot) = self.locals.get_mut(id.0) {
            slot.scale = scale;
            true
        } else {
            false
        }
    }

    /// Number of bone entries stored in this pose.
    #[inline]
    pub fn len(&self) -> usize {
        self.locals.len()
    }

    /// Whether this pose holds zero bones.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.locals.is_empty()
    }
}

/// Wrap an angle in radians into `(-PI, PI]`.
#[inline]
pub fn wrap_angle(mut rad: f32) -> f32 {
    if !rad.is_finite() {
        return 0.0;
    }
    let tau = std::f32::consts::TAU;
    let pi = std::f32::consts::PI;
    rad = (rad + pi).rem_euclid(tau) - pi;
    rad
}

/// Shortest-arc angular interpolation from `a` to `b` at parameter `t`.
#[inline]
pub fn lerp_angle(a: f32, b: f32, t: f32) -> f32 {
    let delta = wrap_angle(b - a);
    a + delta * t
}

/// Blend two [`Pose2d`]s bone-by-bone using shortest-arc rotation interpolation.
pub fn blend_poses(a: &Pose2d, b: &Pose2d, t: f32) -> Pose2d {
    let len = a.locals.len().max(b.locals.len());
    let mut locals = Vec::with_capacity(len);
    for i in 0..len {
        let la = a.locals.get(i).copied().unwrap_or(BoneLocal::IDENTITY);
        let lb = b.locals.get(i).copied().unwrap_or(BoneLocal::IDENTITY);
        locals.push(la.lerp(lb, t));
    }
    Pose2d { locals }
}

/// Layer an additive delta pose (`additive - reference`) onto `base` scaled by `weight`.
///
/// Useful for layering subtle breathing, weapon recoil, or wind sway on top of
/// any primary action pose.
pub fn apply_additive_pose(
    base: &Pose2d,
    reference: &Pose2d,
    additive: &Pose2d,
    weight: f32,
) -> Pose2d {
    let w = clamp01(weight);
    let len = base
        .locals
        .len()
        .max(reference.locals.len())
        .max(additive.locals.len());
    let mut locals = Vec::with_capacity(len);
    for i in 0..len {
        let b = base.locals.get(i).copied().unwrap_or(BoneLocal::IDENTITY);
        let r = reference
            .locals
            .get(i)
            .copied()
            .unwrap_or(BoneLocal::IDENTITY);
        let a = additive
            .locals
            .get(i)
            .copied()
            .unwrap_or(BoneLocal::IDENTITY);
        locals.push(BoneLocal {
            translation: b.translation + (a.translation - r.translation) * w,
            rotation: b.rotation + wrap_angle(a.rotation - r.rotation) * w,
            scale: Vec2::new(
                lerp(b.scale.x, b.scale.x * safe_ratio(a.scale.x, r.scale.x), w),
                lerp(b.scale.y, b.scale.y * safe_ratio(a.scale.y, r.scale.y), w),
            ),
        });
    }
    Pose2d { locals }
}

#[inline]
fn safe_ratio(num: f32, den: f32) -> f32 {
    if den.is_finite() && den.abs() > 1.0e-5 && num.is_finite() {
        num / den
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    #[test]
    fn forward_kinematics_chains_parent_and_child() {
        let mut skel = Skeleton2d::new();
        let root = skel.add_bone(
            BoneDef::new("root", None, 100.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(10.0, 20.0))),
        );
        let child = skel.add_bone(
            BoneDef::new("child", Some(root), 50.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(100.0, 0.0))),
        );

        let mut pose = skel.rest_pose();
        pose.set_rotation(root, FRAC_PI_2);
        let world = skel.evaluate_world(&pose);

        assert!((world[root.0].origin.x - 10.0).abs() < 1e-4);
        assert!((world[root.0].origin.y - 20.0).abs() < 1e-4);
        assert!((world[root.0].tip.x - 10.0).abs() < 1e-4);
        assert!((world[root.0].tip.y - 120.0).abs() < 1e-4);
        assert!((world[child.0].origin.x - 10.0).abs() < 1e-4);
        assert!((world[child.0].origin.y - 120.0).abs() < 1e-4);
        assert!((world[child.0].tip.x - 10.0).abs() < 1e-4);
        assert!((world[child.0].tip.y - 170.0).abs() < 1e-4);
    }

    #[test]
    fn blend_and_additive_pose_respect_shortest_arc() {
        let mut a = Pose2d {
            locals: vec![BoneLocal::IDENTITY.with_rotation(3.0)],
        };
        let b = Pose2d {
            locals: vec![BoneLocal::IDENTITY.with_rotation(-3.0)],
        };
        let mid = blend_poses(&a, &b, 0.5);
        // Shortest path from +3.0 to -3.0 crosses +/-PI rather than 0.
        assert!(mid.locals[0].rotation.abs() > 3.0);

        let ref_pose = Pose2d {
            locals: vec![BoneLocal::IDENTITY],
        };
        let add_pose = Pose2d {
            locals: vec![BoneLocal::from_translation(Vec2::new(0.0, -10.0)).with_rotation(0.4)],
        };
        a.locals[0] = BoneLocal::from_translation(Vec2::new(50.0, 100.0)).with_rotation(0.2);
        let layered = apply_additive_pose(&a, &ref_pose, &add_pose, 0.5);
        assert!((layered.locals[0].translation.y - 95.0).abs() < 1e-4);
        assert!((layered.locals[0].rotation - 0.4).abs() < 1e-4);
    }
}
