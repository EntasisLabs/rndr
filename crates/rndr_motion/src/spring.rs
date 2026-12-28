//! Skeletal blend trees (1D/2D blend spaces, additive layers, state machine) and
//! spring-damper secondary motion chains for hair, capes, tails, and cloth ribbons.

// Module is kept private until Phase 2 re-exports its public API in `lib.rs`.

use std::collections::BTreeMap;
use std::f32::consts::{FRAC_PI_2, PI};

use glam::{Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};

/// Sanitizes a weight into the unit interval `[0.0, 1.0]`, mapping non-finite values to `0.0`.
#[inline]
fn sanitize_unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Normalizes a quaternion, returning [`Quat::IDENTITY`] for degenerate or non-finite inputs.
#[inline]
fn normalize_quat(q: Quat) -> Quat {
    let len_sq = q.length_squared();
    if len_sq.is_finite() && len_sq > 1e-12 {
        q / len_sq.sqrt()
    } else {
        Quat::IDENTITY
    }
}

/// Normalizes a vector, returning `fallback` when degenerate or non-finite.
#[inline]
fn normalize_or(v: Vec3, fallback: Vec3) -> Vec3 {
    let len_sq = v.length_squared();
    if len_sq.is_finite() && len_sq > 1e-12 {
        v / len_sq.sqrt()
    } else {
        fallback
    }
}

/// Returns an arbitrary unit vector orthogonal to a unit vector `dir`.
#[inline]
fn any_orthogonal(dir: Vec3) -> Vec3 {
    let axis = if dir.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    normalize_or(dir.cross(axis), Vec3::Z)
}

/// Shortest-path spherical linear interpolation between two quaternions.
///
/// Explicitly aligns the hemisphere when `a.dot(b) < 0.0` so antipodal
/// representations (`q` and `-q`) never spin the long way around.
fn slerp_shortest(a: Quat, b: Quat, t: f32) -> Quat {
    let t = sanitize_unit(t);
    let qa = normalize_quat(a);
    let mut qb = normalize_quat(b);
    let mut dot = qa.dot(qb);
    if dot < 0.0 {
        qb = -qb;
        dot = -dot;
    }
    dot = dot.clamp(-1.0, 1.0);
    if dot > 0.999_995 {
        return normalize_quat(Quat::from_xyzw(
            qa.x + (qb.x - qa.x) * t,
            qa.y + (qb.y - qa.y) * t,
            qa.z + (qb.z - qa.z) * t,
            qa.w + (qb.w - qa.w) * t,
        ));
    }
    let theta = dot.acos();
    let sin_theta = theta.sin();
    let w0 = ((1.0 - t) * theta).sin() / sin_theta;
    let w1 = (t * theta).sin() / sin_theta;
    normalize_quat(Quat::from_xyzw(
        qa.x * w0 + qb.x * w1,
        qa.y * w0 + qb.y * w1,
        qa.z * w0 + qb.z * w1,
        qa.w * w0 + qb.w * w1,
    ))
}

/// Smoothstep cubic ease-in-out on `[0.0, 1.0]`.
#[inline]
fn cubic_ease(t: f32) -> f32 {
    let t = sanitize_unit(t);
    t * t * (3.0 - 2.0 * t)
}

/// Local-space TRS transform of a single skeleton bone.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoneTransform {
    /// Local translation relative to the bone's parent.
    pub translation: Vec3,
    /// Local unit orientation quaternion relative to the bone's parent.
    pub rotation: Quat,
    /// Local scale factor relative to the bone's parent.
    pub scale: Vec3,
}

impl Default for BoneTransform {
    fn default() -> Self {
        Self::identity()
    }
}

impl BoneTransform {
    /// Returns the identity bone transform (zero translation, identity rotation, unit scale).
    pub const fn identity() -> Self {
        Self {
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        }
    }

    /// Converts this TRS transform into a 4x4 affine transformation matrix.
    pub fn to_mat4(self) -> Mat4 {
        Mat4::from_scale_rotation_translation(
            self.scale,
            normalize_quat(self.rotation),
            self.translation,
        )
    }

    /// Interpolates between two bone transforms using linear translation/scale
    /// and shortest-path spherical linear interpolation for rotation.
    pub fn lerp(a: Self, b: Self, t: f32) -> Self {
        let t = sanitize_unit(t);
        if t <= 0.0 {
            return a;
        }
        if t >= 1.0 {
            return b;
        }
        Self {
            translation: a.translation.lerp(b.translation, t),
            rotation: slerp_shortest(a.rotation, b.rotation, t),
            scale: a.scale.lerp(b.scale, t),
        }
    }

    /// Applies an additive bone layer `(delta - ref_bone)` scaled by `weight` onto `base`.
    ///
    /// When `weight == 0.0` or `delta == ref_bone`, `base` is returned unchanged.
    pub fn additive(base: Self, delta: Self, ref_bone: Self, weight: f32) -> Self {
        let weight = sanitize_unit(weight);
        if weight <= 0.0 {
            return base;
        }
        if delta == ref_bone {
            return base;
        }
        let translation = base.translation + (delta.translation - ref_bone.translation) * weight;
        let scale = base.scale + (delta.scale - ref_bone.scale) * weight;

        let diff_rot =
            normalize_quat(delta.rotation) * normalize_quat(ref_bone.rotation).conjugate();
        let weighted_diff = slerp_shortest(Quat::IDENTITY, diff_rot, weight);
        let rotation = normalize_quat(weighted_diff * normalize_quat(base.rotation));

        Self {
            translation,
            rotation,
            scale,
        }
    }
}

/// Per-bone weight mask used for partial-body blending and additive layers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BoneMask {
    /// Per-bone blend weights clamped to `[0.0, 1.0]`.
    pub weights: Vec<f32>,
}

impl BoneMask {
    /// Creates a mask of `count` bones with every weight set to `1.0`.
    pub fn all(count: usize) -> Self {
        Self {
            weights: vec![1.0; count],
        }
    }

    /// Creates a mask of `count` bones with every weight set to `0.0`.
    pub fn none(count: usize) -> Self {
        Self {
            weights: vec![0.0; count],
        }
    }

    /// Creates a mask from explicit weights, clamping each entry into `[0.0, 1.0]`.
    pub fn from_weights(weights: Vec<f32>) -> Self {
        Self {
            weights: weights.into_iter().map(sanitize_unit).collect(),
        }
    }

    /// Sets the blend weight for `bone_index` (clamped to `[0.0, 1.0]`).
    ///
    /// Out-of-range indices are ignored.
    pub fn set(&mut self, bone_index: usize, weight: f32) {
        if let Some(slot) = self.weights.get_mut(bone_index) {
            *slot = sanitize_unit(weight);
        }
    }

    /// Returns the weight for `bone_index`, or `0.0` if out of range.
    pub fn weight(&self, bone_index: usize) -> f32 {
        self.weights
            .get(bone_index)
            .copied()
            .map(sanitize_unit)
            .unwrap_or(0.0)
    }
}

/// A full skeleton pose consisting of local-space [`BoneTransform`]s.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pose {
    /// Local transforms ordered by skeleton bone index.
    pub bones: Vec<BoneTransform>,
}

impl Pose {
    /// Creates an identity pose with `count` bones.
    pub fn new(count: usize) -> Self {
        Self {
            bones: vec![BoneTransform::identity(); count],
        }
    }

    /// Returns the number of bones in this pose.
    pub fn len(&self) -> usize {
        self.bones.len()
    }

    /// Returns `true` when this pose contains zero bones.
    pub fn is_empty(&self) -> bool {
        self.bones.is_empty()
    }

    /// Interpolates between two poses with blend factor `t` in `[0.0, 1.0]`.
    ///
    /// If poses have different bone counts, missing bones default to [`BoneTransform::identity`].
    pub fn lerp(a: &Self, b: &Self, t: f32) -> Self {
        let t = sanitize_unit(t);
        let count = a.bones.len().max(b.bones.len());
        if t <= 0.0 && a.bones.len() == count {
            return a.clone();
        }
        if t >= 1.0 && b.bones.len() == count {
            return b.clone();
        }
        let mut bones = Vec::with_capacity(count);
        for i in 0..count {
            let ba = a.bones.get(i).copied().unwrap_or_default();
            let bb = b.bones.get(i).copied().unwrap_or_default();
            bones.push(BoneTransform::lerp(ba, bb, t));
        }
        Self { bones }
    }

    /// Interpolates from `a` toward `b` modulated per-bone by `mask` and overall `weight`.
    ///
    /// Bones whose effective weight is `0.0` copy `a` verbatim (bit-exact).
    pub fn lerp_masked(a: &Self, b: &Self, mask: &BoneMask, weight: f32) -> Self {
        let global_w = sanitize_unit(weight);
        let count = a.bones.len().max(b.bones.len());
        let mut bones = Vec::with_capacity(count);
        for i in 0..count {
            let ba = a.bones.get(i).copied().unwrap_or_default();
            let eff_w = sanitize_unit(mask.weight(i) * global_w);
            if eff_w <= 0.0 {
                bones.push(ba);
            } else {
                let bb = b.bones.get(i).copied().unwrap_or_default();
                bones.push(BoneTransform::lerp(ba, bb, eff_w));
            }
        }
        Self { bones }
    }

    /// Applies an additive layer `(delta - ref_pose)` scaled by `weight` and optional `mask` onto `base`.
    ///
    /// Bones with zero effective weight copy `base` verbatim (bit-exact).
    pub fn apply_additive(
        base: &Self,
        delta: &Self,
        ref_pose: &Self,
        weight: f32,
        mask: Option<&BoneMask>,
    ) -> Self {
        let global_w = sanitize_unit(weight);
        let count = base
            .bones
            .len()
            .max(delta.bones.len())
            .max(ref_pose.bones.len());
        let mut bones = Vec::with_capacity(count);
        for i in 0..count {
            let b = base.bones.get(i).copied().unwrap_or_default();
            let mask_w = mask.map_or(1.0, |m| m.weight(i));
            let eff_w = sanitize_unit(mask_w * global_w);
            if eff_w <= 0.0 {
                bones.push(b);
            } else {
                let d = delta.bones.get(i).copied().unwrap_or_default();
                let r = ref_pose.bones.get(i).copied().unwrap_or_default();
                bones.push(BoneTransform::additive(b, d, r, eff_w));
            }
        }
        Self { bones }
    }
}

/// Blends an arbitrary number of `(pose, weight)` pairs whose weights are non-negative and sum to `1.0`.
fn blend_weighted_poses(entries: &[(&Pose, f32)]) -> Pose {
    let mut active: Vec<(&Pose, f32)> = entries
        .iter()
        .copied()
        .filter(|(_, w)| w.is_finite() && *w > 0.0)
        .collect();
    if active.is_empty() {
        return Pose::default();
    }
    if active.len() == 1 {
        return active[0].0.clone();
    }

    let weight_sum: f32 = active.iter().map(|(_, w)| *w).sum();
    if weight_sum <= 1e-12 {
        return active[0].0.clone();
    }
    for (_, w) in &mut active {
        *w /= weight_sum;
    }

    if active.len() == 2 {
        return Pose::lerp(active[0].0, active[1].0, active[1].1);
    }

    let bone_count = active
        .iter()
        .map(|(pose, _)| pose.bones.len())
        .max()
        .unwrap_or(0);

    // Pick the highest-weight entry as the hemisphere reference for rotation alignment.
    let ref_idx = active
        .iter()
        .enumerate()
        .max_by(|(_, (_, a)), (_, (_, b))| a.total_cmp(b))
        .map(|(idx, _)| idx)
        .unwrap_or(0);

    let mut bones = Vec::with_capacity(bone_count);
    for bone_i in 0..bone_count {
        let ref_q = normalize_quat(
            active[ref_idx]
                .0
                .bones
                .get(bone_i)
                .map_or(Quat::IDENTITY, |b| b.rotation),
        );
        let mut translation = Vec3::ZERO;
        let mut scale = Vec3::ZERO;
        let mut qx = 0.0_f32;
        let mut qy = 0.0_f32;
        let mut qz = 0.0_f32;
        let mut qw = 0.0_f32;

        for &(pose, w) in &active {
            let b = pose.bones.get(bone_i).copied().unwrap_or_default();
            translation += b.translation * w;
            scale += b.scale * w;
            let mut q = normalize_quat(b.rotation);
            if q.dot(ref_q) < 0.0 {
                q = -q;
            }
            qx += q.x * w;
            qy += q.y * w;
            qz += q.z * w;
            qw += q.w * w;
        }

        bones.push(BoneTransform {
            translation,
            rotation: normalize_quat(Quat::from_xyzw(qx, qy, qz, qw)),
            scale,
        });
    }

    Pose { bones }
}

/// A pose sample positioned along a 1D parameter axis.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BlendSample1D {
    /// Scalar parameter coordinate for this sample (for example, forward speed).
    pub param: f32,
    /// Skeletal pose authored at `param`.
    pub pose: Pose,
}

/// 1D parametric blend space that smoothly interpolates between sorted pose knots.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BlendSpace1D {
    samples: Vec<BlendSample1D>,
}

impl BlendSpace1D {
    /// Constructs a 1D blend space, sorting `samples` by ascending [`BlendSample1D::param`].
    pub fn new(mut samples: Vec<BlendSample1D>) -> Self {
        samples.retain(|s| s.param.is_finite());
        samples.sort_by(|a, b| a.param.total_cmp(&b.param));
        Self { samples }
    }

    /// Returns the sorted samples stored in this blend space.
    pub fn samples(&self) -> &[BlendSample1D] {
        &self.samples
    }

    /// Evaluates the blended pose at `param`, clamping at the outer knots and
    /// interpolating between the adjacent bracketed knots.
    pub fn evaluate(&self, param: f32) -> Pose {
        let Some(first) = self.samples.first() else {
            return Pose::default();
        };
        if self.samples.len() == 1 || !param.is_finite() || param <= first.param {
            return first.pose.clone();
        }
        let last = &self.samples[self.samples.len() - 1];
        if param >= last.param {
            return last.pose.clone();
        }
        let hi_idx = self.samples.partition_point(|s| s.param <= param);
        if hi_idx == 0 {
            return first.pose.clone();
        }
        let lo = &self.samples[hi_idx - 1];
        let hi = &self.samples[hi_idx];
        let span = hi.param - lo.param;
        if span <= 1e-12 {
            return lo.pose.clone();
        }
        let t = ((param - lo.param) / span).clamp(0.0, 1.0);
        Pose::lerp(&lo.pose, &hi.pose, t)
    }
}

/// A pose sample positioned in a 2D parameter plane.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BlendSample2D {
    /// Two-dimensional parameter coordinate `[x, y]` for this sample.
    pub position: [f32; 2],
    /// Skeletal pose authored at `position`.
    pub pose: Pose,
}

/// 2D parametric blend space using Freeform Cartesian gradient-band interpolation.
///
/// Guarantees exact reproduction at every sample point, continuous response
/// across the entire plane, and normalized weights summing to `1.0`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BlendSpace2D {
    samples: Vec<BlendSample2D>,
}

impl BlendSpace2D {
    /// Constructs a 2D blend space from a set of positioned pose samples.
    pub fn new(mut samples: Vec<BlendSample2D>) -> Self {
        samples.retain(|s| s.position[0].is_finite() && s.position[1].is_finite());
        Self { samples }
    }

    /// Returns the samples stored in this 2D blend space.
    pub fn samples(&self) -> &[BlendSample2D] {
        &self.samples
    }

    /// Computes normalized per-sample blend weights at `coord` summing to `1.0`.
    pub fn weights(&self, coord: [f32; 2]) -> Vec<f32> {
        let n = self.samples.len();
        if n == 0 {
            return Vec::new();
        }
        if n == 1 || !coord[0].is_finite() || !coord[1].is_finite() {
            let mut w = vec![0.0; n];
            w[0] = 1.0;
            return w;
        }

        // Exact hit check (handles coincident samples cleanly by splitting weight equally).
        const EXACT_EPS_SQ: f32 = 1e-12;
        let mut exact_indices = Vec::new();
        for (i, sample) in self.samples.iter().enumerate() {
            let dx = coord[0] - sample.position[0];
            let dy = coord[1] - sample.position[1];
            if dx * dx + dy * dy <= EXACT_EPS_SQ {
                exact_indices.push(i);
            }
        }
        if !exact_indices.is_empty() {
            let mut w = vec![0.0; n];
            let share = 1.0 / exact_indices.len() as f32;
            for idx in exact_indices {
                w[idx] = share;
            }
            return w;
        }

        // Johansen Freeform Cartesian gradient-band weights:
        // h_i(p) = clamp(min_{j != i} (1 - ((p - p_i) . (p_j - p_i)) / ||p_j - p_i||^2), 0, 1).
        let mut raw = vec![0.0_f32; n];
        for (i, si) in self.samples.iter().enumerate() {
            let px = coord[0] - si.position[0];
            let py = coord[1] - si.position[1];
            let mut min_band = 1.0_f32;
            for (j, sj) in self.samples.iter().enumerate() {
                if i == j {
                    continue;
                }
                let vx = sj.position[0] - si.position[0];
                let vy = sj.position[1] - si.position[1];
                let len_sq = vx * vx + vy * vy;
                if len_sq <= EXACT_EPS_SQ {
                    continue;
                }
                let influence = 1.0 - (px * vx + py * vy) / len_sq;
                if influence < min_band {
                    min_band = influence;
                }
            }
            raw[i] = min_band.clamp(0.0, 1.0);
        }

        let sum: f32 = raw.iter().sum();
        if sum > 1e-12 {
            for w in &mut raw {
                *w /= sum;
            }
            return raw;
        }

        // Degenerate fallback (e.g. all samples coincident away from coord): inverse-distance.
        let mut idw_sum = 0.0_f32;
        for (i, sample) in self.samples.iter().enumerate() {
            let dx = coord[0] - sample.position[0];
            let dy = coord[1] - sample.position[1];
            let inv = 1.0 / (dx * dx + dy * dy).max(EXACT_EPS_SQ);
            raw[i] = inv;
            idw_sum += inv;
        }
        if idw_sum > 1e-12 {
            for w in &mut raw {
                *w /= idw_sum;
            }
        } else {
            raw[0] = 1.0;
        }
        raw
    }

    /// Evaluates the blended pose at 2D parameter coordinate `coord`.
    pub fn evaluate(&self, coord: [f32; 2]) -> Pose {
        if self.samples.is_empty() {
            return Pose::default();
        }
        let weights = self.weights(coord);
        let pairs: Vec<(&Pose, f32)> = self
            .samples
            .iter()
            .zip(weights)
            .map(|(sample, w)| (&sample.pose, w))
            .collect();
        blend_weighted_poses(&pairs)
    }
}

/// Pose generator driving a single state inside an [`AnimStateMachine`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AnimClipSource {
    /// A static skeletal pose.
    Static(Pose),
    /// A 1D parametric blend space paired with its live scalar parameter.
    Blend1D {
        /// Underlying 1D blend space.
        blend: BlendSpace1D,
        /// Live scalar parameter value evaluated each frame.
        param: f32,
    },
    /// A 2D parametric blend space paired with its live 2D coordinate.
    Blend2D {
        /// Underlying 2D blend space.
        blend: BlendSpace2D,
        /// Live `[x, y]` coordinate evaluated each frame.
        coord: [f32; 2],
    },
}

impl AnimClipSource {
    /// Evaluates this source into a concrete [`Pose`].
    pub fn evaluate(&self) -> Pose {
        match self {
            Self::Static(pose) => pose.clone(),
            Self::Blend1D { blend, param } => blend.evaluate(*param),
            Self::Blend2D { blend, coord } => blend.evaluate(*coord),
        }
    }
}

impl From<Pose> for AnimClipSource {
    fn from(pose: Pose) -> Self {
        Self::Static(pose)
    }
}

impl From<BlendSpace1D> for AnimClipSource {
    fn from(blend: BlendSpace1D) -> Self {
        Self::Blend1D { blend, param: 0.0 }
    }
}

impl From<BlendSpace2D> for AnimClipSource {
    fn from(blend: BlendSpace2D) -> Self {
        Self::Blend2D {
            blend,
            coord: [0.0, 0.0],
        }
    }
}

/// A named animation state stored in an [`AnimStateMachine`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimState {
    /// Unique name of the state within its state machine.
    pub name: String,
    /// Pose or parametric blend space evaluated when this state is active.
    pub source: AnimClipSource,
}

impl AnimState {
    /// Creates a new state backed by `source`.
    pub fn new(name: impl Into<String>, source: impl Into<AnimClipSource>) -> Self {
        Self {
            name: name.into(),
            source: source.into(),
        }
    }

    /// Evaluates this state's current pose.
    pub fn evaluate(&self) -> Pose {
        self.source.evaluate()
    }
}

/// Origin pose for an active crossfade transition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum TransitionOrigin {
    /// Live evaluation of the departing state.
    State(String),
    /// Frozen blended pose captured when an in-flight transition was interrupted.
    Snapshot(Pose),
}

/// Active crossfade transition between two poses.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct ActiveTransition {
    origin: TransitionOrigin,
    target: String,
    elapsed: f32,
    duration: f32,
}

/// Finite state machine for skeletal animation with smooth cubic-eased crossfades.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AnimStateMachine {
    states: BTreeMap<String, AnimState>,
    current: Option<String>,
    transition: Option<ActiveTransition>,
}

impl AnimStateMachine {
    /// Creates an empty animation state machine with no active state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers or replaces a named state backed by a pose or blend space.
    pub fn add_state(&mut self, name: impl Into<String>, source: impl Into<AnimClipSource>) {
        let name = name.into();
        let state = AnimState {
            name: name.clone(),
            source: source.into(),
        };
        self.states.insert(name, state);
    }

    /// Immediately activates `name`, canceling any active crossfade.
    ///
    /// Returns `true` if `name` exists in the state machine.
    pub fn set_state(&mut self, name: &str) -> bool {
        if !self.states.contains_key(name) {
            return false;
        }
        self.current = Some(name.to_owned());
        self.transition = None;
        true
    }

    /// Begins a smooth cubic-eased crossfade to `name` over `duration_secs` seconds.
    ///
    /// If `duration_secs <= 0.0` or no state is currently active, switches immediately.
    /// Returns `true` if `name` exists in the state machine.
    pub fn transition_to(&mut self, name: &str, duration_secs: f32) -> bool {
        if !self.states.contains_key(name) {
            return false;
        }
        if !duration_secs.is_finite() || duration_secs <= 0.0 || self.current.is_none() {
            return self.set_state(name);
        }
        if let Some(active) = &self.transition {
            if active.target == name {
                return true;
            }
        } else if self.current.as_deref() == Some(name) {
            return true;
        }

        let origin = if self.transition.is_some() {
            TransitionOrigin::Snapshot(self.sample_current_pose())
        } else {
            TransitionOrigin::State(self.current.clone().unwrap_or_default())
        };

        self.transition = Some(ActiveTransition {
            origin,
            target: name.to_owned(),
            elapsed: 0.0,
            duration: duration_secs,
        });
        true
    }

    /// Updates the live 1D blend parameter of a [`AnimClipSource::Blend1D`] state.
    ///
    /// Returns `true` if `state` exists and is backed by a 1D blend space.
    pub fn set_param_1d(&mut self, state: &str, value: f32) -> bool {
        if !value.is_finite() {
            return false;
        }
        if let Some(entry) = self.states.get_mut(state) {
            if let AnimClipSource::Blend1D { param, .. } = &mut entry.source {
                *param = value;
                return true;
            }
        }
        false
    }

    /// Updates the live 2D blend coordinate of a [`AnimClipSource::Blend2D`] state.
    ///
    /// Returns `true` if `state` exists and is backed by a 2D blend space.
    pub fn set_param_2d(&mut self, state: &str, coord: [f32; 2]) -> bool {
        if !coord[0].is_finite() || !coord[1].is_finite() {
            return false;
        }
        if let Some(entry) = self.states.get_mut(state) {
            if let AnimClipSource::Blend2D { coord: target, .. } = &mut entry.source {
                *target = coord;
                return true;
            }
        }
        false
    }

    /// Returns the currently active state name, if any.
    pub fn current_state(&self) -> Option<&str> {
        self.current.as_deref()
    }

    /// Returns the destination state name if a crossfade is currently in progress.
    pub fn target_state(&self) -> Option<&str> {
        self.transition.as_ref().map(|t| t.target.as_str())
    }

    /// Returns `true` while a crossfade transition is in progress.
    pub fn is_transitioning(&self) -> bool {
        self.transition.is_some()
    }

    /// Advances active transitions by `dt` seconds and returns the evaluated [`Pose`].
    pub fn advance(&mut self, dt: f32) -> Pose {
        let step_dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
        if let Some(active) = &mut self.transition {
            active.elapsed += step_dt;
            if active.elapsed >= active.duration {
                let target = active.target.clone();
                self.current = Some(target);
                self.transition = None;
            }
        }
        self.sample_current_pose()
    }

    /// Evaluates the pose at the current instant without advancing time.
    fn sample_current_pose(&self) -> Pose {
        if let Some(active) = &self.transition {
            let from_pose = match &active.origin {
                TransitionOrigin::State(name) => self
                    .states
                    .get(name)
                    .map(AnimState::evaluate)
                    .unwrap_or_default(),
                TransitionOrigin::Snapshot(pose) => pose.clone(),
            };
            let to_pose = self
                .states
                .get(&active.target)
                .map(AnimState::evaluate)
                .unwrap_or_default();
            let raw_t = if active.duration > 0.0 {
                (active.elapsed / active.duration).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let alpha = cubic_ease(raw_t);
            return Pose::lerp(&from_pose, &to_pose, alpha);
        }

        self.current
            .as_deref()
            .and_then(|name| self.states.get(name))
            .map(AnimState::evaluate)
            .unwrap_or_default()
    }
}

/// Spherical obstacle collider used to keep secondary-motion chains out of character geometry.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpringCollider {
    /// World-space center of the obstacle sphere.
    pub center: Vec3,
    /// Spherical boundary distance from `center` (outer surface extent).
    pub extent: f32,
}

/// Physical simulation parameters for a [`SpringChain`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpringConfig {
    /// Elastic spring stiffness pulling nodes toward their animated rest pose (`1/s²`).
    pub stiffness: f32,
    /// Exponential velocity damping coefficient (`1/s`).
    pub damping: f32,
    /// World-space gravitational acceleration (`m/s²`).
    pub gravity: Vec3,
    /// World-space wind acceleration (`m/s²`).
    pub wind: Vec3,
    /// Maximum bend angle in radians relative to each segment's parent rest direction.
    pub max_angle: f32,
    /// Number of fixed Verlet substeps per [`SpringChain::step`] call (clamped to `1..=16`).
    pub substeps: u32,
}

impl Default for SpringConfig {
    fn default() -> Self {
        Self {
            stiffness: 80.0,
            damping: 6.0,
            gravity: Vec3::new(0.0, -9.81, 0.0),
            wind: Vec3::ZERO,
            max_angle: FRAC_PI_2,
            substeps: 4,
        }
    }
}

impl SpringConfig {
    /// Preset tuned for soft hair strands and ponytails.
    pub fn hair() -> Self {
        Self {
            stiffness: 45.0,
            damping: 4.5,
            gravity: Vec3::new(0.0, -9.81, 0.0),
            wind: Vec3::ZERO,
            max_angle: 1.2,
            substeps: 4,
        }
    }

    /// Preset tuned for flowing capes, scarves, and cloth ribbons.
    pub fn cape() -> Self {
        Self {
            stiffness: 20.0,
            damping: 3.0,
            gravity: Vec3::new(0.0, -9.81, 0.0),
            wind: Vec3::ZERO,
            max_angle: 1.4,
            substeps: 4,
        }
    }

    /// Preset tuned for springy character tails and flexible antennas.
    pub fn tail() -> Self {
        Self {
            stiffness: 120.0,
            damping: 7.0,
            gravity: Vec3::new(0.0, -9.81, 0.0),
            wind: Vec3::ZERO,
            max_angle: 1.0,
            substeps: 4,
        }
    }
}

/// Simulated particle state for one bone segment in a [`SpringChain`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpringNode {
    /// Rest offset from this node's parent in parent-local rest space.
    pub rest_local: Vec3,
    /// Current simulated world-space position.
    pub position: Vec3,
    /// Previous substep world-space position used for Verlet velocity integration.
    pub prev_position: Vec3,
    /// Exact segment length from this node's parent.
    pub bone_length: f32,
    /// Solved world-space orientation aligning the rest direction to the simulated segment.
    pub world_rotation: Quat,
}

/// Secondary-motion bone chain driven by substepped Verlet/XPBD spring-damper physics.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpringChain {
    /// Simulation parameters (stiffness, damping, gravity, wind, cone limit, substeps).
    pub config: SpringConfig,
    nodes: Vec<SpringNode>,
    #[serde(default)]
    prev_sub_dt: Option<f32>,
}

impl SpringChain {
    /// Constructs a spring chain from a rest `root` anchor and ordered child rest `points`.
    ///
    /// Computes each segment's local rest offset and exact length, initializing all
    /// particles at rest with zero velocity.
    pub fn from_rest_points(root: Vec3, points: &[Vec3], config: SpringConfig) -> Self {
        let mut nodes = Vec::with_capacity(points.len());
        let mut parent = root;
        for &point in points {
            let rest_local = point - parent;
            let bone_length = rest_local.length();
            nodes.push(SpringNode {
                rest_local,
                position: point,
                prev_position: point,
                bone_length,
                world_rotation: Quat::IDENTITY,
            });
            parent = point;
        }
        Self {
            config,
            nodes,
            prev_sub_dt: None,
        }
    }

    /// Snaps the chain back to its rest pose anchored at `(root_pos, root_rot)` with zero velocity.
    pub fn reset(&mut self, root_pos: Vec3, root_rot: Quat) {
        let root_rot = normalize_quat(root_rot);
        let mut parent_pos = root_pos;
        for node in &mut self.nodes {
            let pos = parent_pos + root_rot * node.rest_local;
            node.position = pos;
            node.prev_position = pos;
            node.world_rotation = root_rot;
            parent_pos = pos;
        }
        self.prev_sub_dt = None;
    }

    /// Advances the spring chain by `dt` seconds anchored to `(root_pos, root_rot)`
    /// while resolving spherical obstacle `colliders`.
    pub fn step(&mut self, root_pos: Vec3, root_rot: Quat, dt: f32, colliders: &[SpringCollider]) {
        if self.nodes.is_empty() || !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let root_rot = normalize_quat(root_rot);
        let substeps = self.config.substeps.clamp(1, 16);
        let sub_dt = dt / substeps as f32;
        let sub_dt_sq = sub_dt * sub_dt;

        let stiffness = if self.config.stiffness.is_finite() {
            self.config.stiffness.max(0.0)
        } else {
            0.0
        };
        let damping = if self.config.damping.is_finite() {
            self.config.damping.max(0.0)
        } else {
            0.0
        };
        let max_angle = if self.config.max_angle.is_finite() {
            self.config.max_angle.clamp(0.0, PI)
        } else {
            PI
        };
        let gravity = if self.config.gravity.is_finite() {
            self.config.gravity
        } else {
            Vec3::ZERO
        };
        let wind = if self.config.wind.is_finite() {
            self.config.wind
        } else {
            Vec3::ZERO
        };

        let damp_factor = (-damping * sub_dt).exp();
        let ext_disp = (gravity + wind) * sub_dt_sq;
        // Implicit XPBD spring pull: exact k*dt^2 for small k*dt^2, unconditionally stable for all k >= 0.
        let k_dt_sq = stiffness * sub_dt_sq;
        let spring_alpha = k_dt_sq / (1.0 + k_dt_sq);
        let first_dt_scale = self
            .prev_sub_dt
            .filter(|&prev| prev.is_finite() && prev > 1e-8)
            .map_or(1.0, |prev| sub_dt / prev);

        for substep in 0..substeps {
            let dt_scale = if substep == 0 { first_dt_scale } else { 1.0 };
            let mut parent_pos = root_pos;
            let mut parent_rot = root_rot;

            for node in &mut self.nodes {
                let old_pos = node.position;
                let bone_len = node.bone_length;

                if !bone_len.is_finite() || bone_len <= 1e-8 {
                    node.prev_position = old_pos;
                    node.position = parent_pos;
                    node.world_rotation = parent_rot;
                    continue;
                }

                let rest_dir = normalize_or(parent_rot * node.rest_local, Vec3::Y);
                let rest_target = parent_pos + rest_dir * bone_len;

                // 1. Time-scaled damped Verlet prediction + external accelerations + implicit spring pull.
                let velocity = (old_pos - node.prev_position) * (dt_scale * damp_factor);
                let predicted = old_pos + velocity + ext_disp;
                let mut next_pos = predicted + (rest_target - predicted) * spring_alpha;

                // 2. Cone angle clamping relative to the parent-transformed rest direction.
                let mut dir = normalize_or(next_pos - parent_pos, rest_dir);
                let cos_angle = rest_dir.dot(dir).clamp(-1.0, 1.0);
                let angle = cos_angle.acos();
                if angle > max_angle {
                    if max_angle <= 1e-6 {
                        dir = rest_dir;
                    } else {
                        let perp = dir - rest_dir * cos_angle;
                        let tangent = if perp.length_squared() > 1e-12 {
                            perp.normalize()
                        } else {
                            any_orthogonal(rest_dir)
                        };
                        dir = (rest_dir * max_angle.cos() + tangent * max_angle.sin()).normalize();
                    }
                }

                // 3. Exact parent-to-child segment length projection.
                next_pos = parent_pos + dir * bone_len;

                // 4. Sphere collider push-out preserving exact segment length when geometrically reachable.
                if !colliders.is_empty() {
                    next_pos =
                        resolve_colliders(next_pos, parent_pos, bone_len, rest_dir, colliders);
                }

                // 5. Commit particle state and compute world orientation from rest to solved direction.
                let solved_dir = normalize_or(next_pos - parent_pos, rest_dir);
                let delta_rot = Quat::from_rotation_arc(rest_dir, solved_dir);
                let world_rot = normalize_quat(delta_rot * parent_rot);

                node.prev_position = old_pos;
                node.position = next_pos;
                node.world_rotation = world_rot;

                parent_pos = next_pos;
                parent_rot = world_rot;
            }
        }
        self.prev_sub_dt = Some(sub_dt);
    }

    /// Returns the current world-space positions of all nodes in the chain.
    pub fn positions(&self) -> Vec<Vec3> {
        self.nodes.iter().map(|n| n.position).collect()
    }

    /// Returns the current world-space rotations of all nodes in the chain.
    pub fn rotations(&self) -> Vec<Quat> {
        self.nodes.iter().map(|n| n.world_rotation).collect()
    }

    /// Returns a read-only slice of the chain's simulated [`SpringNode`]s.
    pub fn nodes(&self) -> &[SpringNode] {
        &self.nodes
    }
}

/// Pushes `pos` outside every sphere collider while maintaining distance `bone_len` from `parent_pos`
/// whenever the reachable bone sphere intersects the collider's exterior.
fn resolve_colliders(
    mut pos: Vec3,
    parent_pos: Vec3,
    bone_len: f32,
    fallback_dir: Vec3,
    colliders: &[SpringCollider],
) -> Vec3 {
    const PASSES: usize = 3;
    for _ in 0..PASSES {
        let mut any_hit = false;
        for collider in colliders {
            if !collider.extent.is_finite()
                || collider.extent <= 0.0
                || !collider.center.is_finite()
            {
                continue;
            }
            let min_clear = collider.extent + (collider.extent * 1e-5).max(1e-5);
            let to_node = pos - collider.center;
            let dist_sq = to_node.length_squared();
            if dist_sq >= min_clear * min_clear {
                continue;
            }
            any_hit = true;

            let parent_to_center = collider.center - parent_pos;
            let d = parent_to_center.length();

            if d > 1e-8 && d + bone_len > min_clear {
                // Project onto the intersection circle of |p - parent| == bone_len and |p - center| == min_clear.
                let u = parent_to_center / d;
                let cos_max = ((bone_len * bone_len + d * d - min_clear * min_clear)
                    / (2.0 * bone_len * d))
                    .clamp(-1.0, 1.0);
                let sin_max = (1.0 - cos_max * cos_max).max(0.0).sqrt();

                let rel = pos - parent_pos;
                let perp = rel - u * rel.dot(u);
                let tangent = if perp.length_squared() > 1e-12 {
                    perp.normalize()
                } else {
                    any_orthogonal(u)
                };
                pos = parent_pos + (u * cos_max + tangent * sin_max) * bone_len;
            } else {
                // Collider completely encloses the reachable bone sphere (or is centered on parent):
                // push radially outside the collider surface.
                let push_dir = if dist_sq > 1e-12 {
                    to_node / dist_sq.sqrt()
                } else {
                    fallback_dir
                };
                pos = collider.center + push_dir * min_clear;
            }
        }
        if !any_hit {
            break;
        }
    }
    pos
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_4;

    fn make_pose_single(translation: Vec3, rotation: Quat, scale: Vec3) -> Pose {
        Pose {
            bones: vec![BoneTransform {
                translation,
                rotation,
                scale,
            }],
        }
    }

    #[test]
    fn shortest_path_quaternion_lerp_handles_antipodal_sign() {
        let q = Quat::from_axis_angle(Vec3::Y, 0.7).normalize();
        let neg_q = -q;
        let a = BoneTransform {
            translation: Vec3::new(1.0, 2.0, 3.0),
            rotation: q,
            scale: Vec3::ONE,
        };
        let b = BoneTransform {
            translation: Vec3::new(3.0, 4.0, 5.0),
            rotation: neg_q,
            scale: Vec3::splat(2.0),
        };

        let mid = BoneTransform::lerp(a, b, 0.5);
        assert!((mid.translation - Vec3::new(2.0, 3.0, 4.0)).length() < 1e-5);
        assert!((mid.scale - Vec3::splat(1.5)).length() < 1e-5);
        // q and -q represent the same orientation; midpoint must NOT flip 180/360 degrees.
        assert!(mid.rotation.dot(q).abs() > 0.999_99);

        // Also test a small rotation with negated target quaternion.
        let q2 = Quat::from_axis_angle(Vec3::Y, 0.9).normalize();
        let b2 = BoneTransform { rotation: -q2, ..b };
        let mid2 = BoneTransform::lerp(a, b2, 0.5);
        let expected = Quat::from_axis_angle(Vec3::Y, 0.8).normalize();
        assert!(
            mid2.rotation.dot(expected).abs() > 0.999_99,
            "expected shortest-path midpoint near 0.8 rad, got {:?}",
            mid2.rotation
        );
    }

    #[test]
    fn additive_pose_blending_and_bit_exact_bone_mask() {
        let base = Pose {
            bones: vec![
                BoneTransform {
                    translation: Vec3::new(0.1, 0.2, 0.3),
                    rotation: Quat::from_axis_angle(Vec3::X, 0.35),
                    scale: Vec3::new(1.0, 1.0, 1.0),
                },
                BoneTransform {
                    translation: Vec3::new(1.5, -0.4, 2.2),
                    rotation: Quat::from_axis_angle(Vec3::Y, 0.6),
                    scale: Vec3::new(1.1, 0.9, 1.0),
                },
                BoneTransform {
                    translation: Vec3::new(-0.3, 1.0, 0.5),
                    rotation: Quat::from_axis_angle(Vec3::Z, -0.25),
                    scale: Vec3::ONE,
                },
            ],
        };
        let ref_pose = Pose {
            bones: vec![
                BoneTransform::identity(),
                BoneTransform {
                    translation: Vec3::new(0.0, 1.0, 0.0),
                    rotation: Quat::from_axis_angle(Vec3::Y, 0.2),
                    scale: Vec3::ONE,
                },
                BoneTransform::identity(),
            ],
        };

        // 1. delta == ref_pose leaves base unchanged.
        let unchanged = Pose::apply_additive(&base, &ref_pose, &ref_pose, 1.0, None);
        assert_eq!(unchanged, base);

        // 2. Non-zero delta applies scaled translation and rotation offsets.
        let mut delta = ref_pose.clone();
        delta.bones[1].translation += Vec3::new(2.0, 0.0, -4.0);
        delta.bones[1].rotation = Quat::from_axis_angle(Vec3::Y, 0.4) * ref_pose.bones[1].rotation;
        delta.bones[2].translation += Vec3::new(0.0, 0.8, 0.0);

        let half = Pose::apply_additive(&base, &delta, &ref_pose, 0.5, None);
        assert!(
            (half.bones[1].translation - (base.bones[1].translation + Vec3::new(1.0, 0.0, -2.0)))
                .length()
                < 1e-5
        );
        let expected_rot = Quat::from_axis_angle(Vec3::Y, 0.2) * base.bones[1].rotation;
        assert!(half.bones[1].rotation.dot(expected_rot).abs() > 0.999_99);

        // 3. BoneMask isolates upper-body bones (index 1, 2) while leaving bone 0 bit-exact.
        let mut mask = BoneMask::none(3);
        mask.set(1, 1.0);
        mask.set(2, 0.5);
        let masked = Pose::apply_additive(&base, &delta, &ref_pose, 1.0, Some(&mask));
        assert_eq!(
            masked.bones[0].translation.to_array().map(f32::to_bits),
            base.bones[0].translation.to_array().map(f32::to_bits)
        );
        assert_eq!(
            masked.bones[0].rotation.to_array().map(f32::to_bits),
            base.bones[0].rotation.to_array().map(f32::to_bits)
        );
        assert_eq!(
            masked.bones[0].scale.to_array().map(f32::to_bits),
            base.bones[0].scale.to_array().map(f32::to_bits)
        );
        assert!(
            (masked.bones[1].translation - (base.bones[1].translation + Vec3::new(2.0, 0.0, -4.0)))
                .length()
                < 1e-5
        );
        assert!(
            (masked.bones[2].translation - (base.bones[2].translation + Vec3::new(0.0, 0.4, 0.0)))
                .length()
                < 1e-5
        );

        // Also check Pose::lerp_masked bit-exact isolation.
        let lerped_masked = Pose::lerp_masked(&base, &delta, &mask, 1.0);
        assert_eq!(lerped_masked.bones[0], base.bones[0]);
        assert_eq!(lerped_masked.bones[1], delta.bones[1]);
    }

    #[test]
    fn blend_space_1d_knots_midpoint_and_clamping() {
        let idle = make_pose_single(Vec3::ZERO, Quat::IDENTITY, Vec3::ONE);
        let walk = make_pose_single(
            Vec3::new(1.0, 0.0, 0.0),
            Quat::from_axis_angle(Vec3::Y, FRAC_PI_4),
            Vec3::ONE,
        );
        let run = make_pose_single(
            Vec3::new(4.0, 0.0, 0.0),
            Quat::from_axis_angle(Vec3::Y, FRAC_PI_2),
            Vec3::ONE,
        );

        // Deliberately unsorted input to verify auto-sorting.
        let bs = BlendSpace1D::new(vec![
            BlendSample1D {
                param: 6.0,
                pose: run.clone(),
            },
            BlendSample1D {
                param: 0.0,
                pose: idle.clone(),
            },
            BlendSample1D {
                param: 2.0,
                pose: walk.clone(),
            },
        ]);

        // Exact values at knots.
        assert_eq!(bs.evaluate(0.0), idle);
        assert_eq!(bs.evaluate(2.0), walk);
        assert_eq!(bs.evaluate(6.0), run);

        // Clamping beyond ends.
        assert_eq!(bs.evaluate(-5.0), idle);
        assert_eq!(bs.evaluate(20.0), run);

        // Smooth midpoint interpolation between idle (0.0) and walk (2.0).
        let mid_iw = bs.evaluate(1.0);
        assert!((mid_iw.bones[0].translation - Vec3::new(0.5, 0.0, 0.0)).length() < 1e-5);
        let expected_rot = Quat::from_axis_angle(Vec3::Y, FRAC_PI_4 * 0.5);
        assert!(mid_iw.bones[0].rotation.dot(expected_rot).abs() > 0.999_99);

        // Smooth midpoint between walk (2.0) and run (6.0).
        let mid_wr = bs.evaluate(4.0);
        assert!((mid_wr.bones[0].translation - Vec3::new(2.5, 0.0, 0.0)).length() < 1e-5);
    }

    #[test]
    fn blend_space_2d_corners_center_and_continuity() {
        let bl = make_pose_single(Vec3::new(-1.0, -1.0, 0.0), Quat::IDENTITY, Vec3::ONE);
        let br = make_pose_single(Vec3::new(1.0, -1.0, 0.0), Quat::IDENTITY, Vec3::ONE);
        let tl = make_pose_single(Vec3::new(-1.0, 1.0, 0.0), Quat::IDENTITY, Vec3::ONE);
        let tr = make_pose_single(Vec3::new(1.0, 1.0, 0.0), Quat::IDENTITY, Vec3::ONE);

        let bs = BlendSpace2D::new(vec![
            BlendSample2D {
                position: [-1.0, -1.0],
                pose: bl.clone(),
            },
            BlendSample2D {
                position: [1.0, -1.0],
                pose: br.clone(),
            },
            BlendSample2D {
                position: [-1.0, 1.0],
                pose: tl.clone(),
            },
            BlendSample2D {
                position: [1.0, 1.0],
                pose: tr.clone(),
            },
        ]);

        // Exact hits at corners.
        assert_eq!(bs.evaluate([-1.0, -1.0]), bl);
        assert_eq!(bs.evaluate([1.0, -1.0]), br);
        assert_eq!(bs.evaluate([-1.0, 1.0]), tl);
        assert_eq!(bs.evaluate([1.0, 1.0]), tr);

        // Centered average at (0, 0) with normalized weights summing to 1.0.
        let center_w = bs.weights([0.0, 0.0]);
        assert!((center_w.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        for w in &center_w {
            assert!((*w - 0.25).abs() < 1e-5);
        }
        let center = bs.evaluate([0.0, 0.0]);
        assert!(center.bones[0].translation.length() < 1e-5);

        // Continuous response along a diagonal sweep across the blend space.
        let mut prev = bs.evaluate([-1.0, -1.0]).bones[0].translation;
        for step in 1..=40 {
            let s = -1.0 + 2.0 * (step as f32 / 40.0);
            let w = bs.weights([s, s]);
            assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-5);
            let cur = bs.evaluate([s, s]).bones[0].translation;
            let delta = (cur - prev).length();
            assert!(
                delta < 0.2,
                "discontinuity detected at s={s}: delta={delta}"
            );
            prev = cur;
        }
    }

    #[test]
    fn anim_state_machine_smooth_crossfade_and_completion() {
        let pose_a = make_pose_single(Vec3::ZERO, Quat::IDENTITY, Vec3::ONE);
        let pose_b = make_pose_single(
            Vec3::new(10.0, 0.0, 0.0),
            Quat::from_axis_angle(Vec3::Y, FRAC_PI_2),
            Vec3::ONE,
        );

        let mut sm = AnimStateMachine::new();
        sm.add_state("idle", pose_a.clone());
        sm.add_state("sprint", pose_b.clone());
        assert!(sm.set_state("idle"));
        assert_eq!(sm.current_state(), Some("idle"));
        assert!(!sm.is_transitioning());

        assert!(sm.transition_to("sprint", 1.0));
        assert!(sm.is_transitioning());
        assert_eq!(sm.target_state(), Some("sprint"));

        // At t = 0.25, cubic ease = 0.25^2 * (3 - 0.5) = 0.15625.
        let p_quarter = sm.advance(0.25);
        assert!(sm.is_transitioning());
        assert!((p_quarter.bones[0].translation.x - 1.5625).abs() < 1e-4);

        // At t = 0.50, cubic ease = 0.5.
        let p_half = sm.advance(0.25);
        assert!(sm.is_transitioning());
        assert!((p_half.bones[0].translation.x - 5.0).abs() < 1e-4);
        let expected_mid_rot = Quat::from_axis_angle(Vec3::Y, FRAC_PI_4);
        assert!(p_half.bones[0].rotation.dot(expected_mid_rot).abs() > 0.999_99);

        // Completing the transition settles cleanly on "sprint".
        let p_done = sm.advance(0.5);
        assert!(!sm.is_transitioning());
        assert_eq!(sm.current_state(), Some("sprint"));
        assert_eq!(p_done, pose_b);
    }

    #[test]
    fn anim_state_machine_live_blend_space_params() {
        let low = make_pose_single(Vec3::ZERO, Quat::IDENTITY, Vec3::ONE);
        let high = make_pose_single(Vec3::new(4.0, 0.0, 0.0), Quat::IDENTITY, Vec3::ONE);
        let bs1 = BlendSpace1D::new(vec![
            BlendSample1D {
                param: 0.0,
                pose: low.clone(),
            },
            BlendSample1D {
                param: 1.0,
                pose: high.clone(),
            },
        ]);
        let bs2 = BlendSpace2D::new(vec![
            BlendSample2D {
                position: [0.0, 0.0],
                pose: low,
            },
            BlendSample2D {
                position: [1.0, 0.0],
                pose: high,
            },
        ]);

        let mut sm = AnimStateMachine::new();
        sm.add_state("move_1d", bs1);
        sm.add_state("move_2d", bs2);
        sm.set_state("move_1d");
        assert!(sm.set_param_1d("move_1d", 0.75));
        let p1 = sm.advance(0.016);
        assert!((p1.bones[0].translation.x - 3.0).abs() < 1e-4);

        sm.set_state("move_2d");
        assert!(sm.set_param_2d("move_2d", [0.5, 0.0]));
        let p2 = sm.advance(0.016);
        assert!((p2.bones[0].translation.x - 2.0).abs() < 1e-4);
    }

    #[test]
    fn spring_chain_gravity_droop_preserves_exact_lengths() {
        let root = Vec3::ZERO;
        let rest_points = [
            Vec3::new(0.25, 0.0, 0.0),
            Vec3::new(0.50, 0.0, 0.0),
            Vec3::new(0.75, 0.0, 0.0),
            Vec3::new(1.00, 0.0, 0.0),
        ];
        let config = SpringConfig {
            stiffness: 25.0,
            damping: 5.0,
            gravity: Vec3::new(0.0, -9.81, 0.0),
            wind: Vec3::ZERO,
            max_angle: FRAC_PI_2,
            substeps: 4,
        };
        let mut chain = SpringChain::from_rest_points(root, &rest_points, config);

        for _ in 0..180 {
            chain.step(root, Quat::IDENTITY, 1.0 / 60.0, &[]);
        }

        let positions = chain.positions();
        let nodes = chain.nodes();
        let mut parent = root;
        for (i, pos) in positions.iter().enumerate() {
            assert!(pos.is_finite(), "node {i} became non-finite");
            assert!(
                pos.y < -0.02,
                "horizontal tail node {i} should droop downward under gravity, got y={}",
                pos.y
            );
            let seg_len = (*pos - parent).length();
            assert!(
                (seg_len - nodes[i].bone_length).abs() < 1e-4,
                "node {i} segment length drifted: got {seg_len}, expected {}",
                nodes[i].bone_length
            );
            parent = *pos;
        }
    }

    #[test]
    fn spring_chain_cone_constraint_bounds_segment_angle() {
        let root = Vec3::ZERO;
        let rest_points = [
            Vec3::new(0.3, 0.0, 0.0),
            Vec3::new(0.6, 0.0, 0.0),
            Vec3::new(0.9, 0.0, 0.0),
        ];
        let max_angle = 0.35_f32;
        let config = SpringConfig {
            stiffness: 1.0,
            damping: 4.0,
            gravity: Vec3::new(0.0, -40.0, 0.0),
            wind: Vec3::ZERO,
            max_angle,
            substeps: 4,
        };
        let mut chain = SpringChain::from_rest_points(root, &rest_points, config);

        for _ in 0..120 {
            chain.step(root, Quat::IDENTITY, 1.0 / 60.0, &[]);
        }

        let nodes = chain.nodes();
        let mut parent_pos = root;
        let mut parent_rot = Quat::IDENTITY;
        for (i, node) in nodes.iter().enumerate() {
            let rest_dir = (parent_rot * node.rest_local).normalize();
            let solved_dir = (node.position - parent_pos).normalize();
            let angle = rest_dir.dot(solved_dir).clamp(-1.0, 1.0).acos();
            assert!(
                angle <= max_angle + 1e-4,
                "node {i} exceeded cone max_angle: {angle} > {max_angle}"
            );
            parent_pos = node.position;
            parent_rot = node.world_rotation;
        }
    }

    #[test]
    fn spring_chain_sphere_collider_keeps_nodes_strictly_outside() {
        let root = Vec3::new(0.0, 1.0, 0.0);
        let rest_points = [
            Vec3::new(0.0, 0.75, 0.0),
            Vec3::new(0.0, 0.50, 0.0),
            Vec3::new(0.0, 0.25, 0.0),
            Vec3::new(0.0, 0.00, 0.0),
        ];
        let collider = SpringCollider {
            center: Vec3::new(0.05, 0.45, 0.0),
            extent: 0.22,
        };
        let config = SpringConfig {
            wind: Vec3::new(8.0, 0.0, 0.0),
            ..SpringConfig::cape()
        };
        let mut chain = SpringChain::from_rest_points(root, &rest_points, config);

        for _ in 0..150 {
            chain.step(root, Quat::IDENTITY, 1.0 / 60.0, &[collider]);
            let mut parent = root;
            for (i, node) in chain.nodes().iter().enumerate() {
                let dist = (node.position - collider.center).length();
                assert!(
                    dist > collider.extent,
                    "node {i} penetrated collider: dist={dist} <= extent={}",
                    collider.extent
                );
                let seg_len = (node.position - parent).length();
                assert!(
                    (seg_len - node.bone_length).abs() < 1e-4,
                    "node {i} length drifted during collision: {seg_len} vs {}",
                    node.bone_length
                );
                parent = node.position;
            }
        }
    }

    #[test]
    fn spring_chain_high_stiffness_settles_to_rest_without_divergence() {
        let root = Vec3::ZERO;
        let rest_points = [
            Vec3::new(0.25, 0.0, 0.0),
            Vec3::new(0.50, 0.0, 0.0),
            Vec3::new(0.75, 0.0, 0.0),
        ];
        let config = SpringConfig {
            stiffness: 5000.0,
            damping: 20.0,
            gravity: Vec3::ZERO,
            wind: Vec3::ZERO,
            max_angle: PI,
            substeps: 4,
        };
        let mut chain = SpringChain::from_rest_points(root, &rest_points, config);

        // Perturb by stepping with rotated root, then return root to identity.
        let tilted = Quat::from_axis_angle(Vec3::Z, 0.8);
        for _ in 0..30 {
            chain.step(root, tilted, 1.0 / 60.0, &[]);
        }
        for _ in 0..180 {
            chain.step(root, Quat::IDENTITY, 1.0 / 60.0, &[]);
        }

        for (i, (pos, &rest)) in chain.positions().iter().zip(rest_points.iter()).enumerate() {
            assert!(pos.is_finite(), "node {i} diverged to NaN/inf");
            assert!(
                (*pos - rest).length() < 1e-3,
                "node {i} did not settle back to rest: pos={pos:?}, rest={rest:?}"
            );
        }

        // Verify rotations stay unit-length and close to identity at rest.
        for (i, rot) in chain.rotations().iter().enumerate() {
            assert!(rot.is_finite(), "rotation {i} non-finite");
            assert!((rot.length() - 1.0).abs() < 1e-4);
            assert!(rot.dot(Quat::IDENTITY).abs() > 0.999);
        }

        // Verify reset restores exact rest pose.
        let offset_root = Vec3::new(1.0, 2.0, 3.0);
        let turn = Quat::from_axis_angle(Vec3::Y, FRAC_PI_2);
        chain.reset(offset_root, turn);
        for (i, pos) in chain.positions().iter().enumerate() {
            let expected = offset_root + turn * rest_points[i];
            assert!((*pos - expected).length() < 1e-5);
        }
    }

    #[test]
    fn bone_mat4_mask_presets_and_interrupted_transition() {
        let tf = BoneTransform {
            translation: Vec3::new(1.0, -2.0, 3.0),
            rotation: Quat::from_axis_angle(Vec3::Y, FRAC_PI_2),
            scale: Vec3::new(2.0, 2.0, 2.0),
        };
        let m = tf.to_mat4();
        let transformed = m.transform_point3(Vec3::X);
        // Scale X by 2 -> (2, 0, 0), rotate +90° around Y -> (0, 0, -2), translate -> (1, -2, 1).
        assert!((transformed - Vec3::new(1.0, -2.0, 1.0)).length() < 1e-5);

        let pose = Pose::new(3);
        assert_eq!(pose.len(), 3);
        assert!(!pose.is_empty());
        assert!(Pose::default().is_empty());

        let mask_all = BoneMask::all(3);
        assert_eq!(mask_all.weights, vec![1.0, 1.0, 1.0]);
        let mask_clamped = BoneMask::from_weights(vec![-0.5, 0.5, 2.0, f32::NAN]);
        assert_eq!(mask_clamped.weights, vec![0.0, 0.5, 1.0, 0.0]);

        // Verify SpringConfig presets are well-formed and distinct.
        let presets = [
            SpringConfig::default(),
            SpringConfig::hair(),
            SpringConfig::cape(),
            SpringConfig::tail(),
        ];
        for cfg in presets {
            assert!(cfg.stiffness > 0.0);
            assert!(cfg.damping > 0.0);
            assert!(cfg.substeps >= 1);
            assert!(cfg.max_angle > 0.0 && cfg.max_angle <= PI);
        }

        // Verify interrupting an active crossfade captures current blended pose without popping.
        let a = make_pose_single(Vec3::new(0.0, 0.0, 0.0), Quat::IDENTITY, Vec3::ONE);
        let b = make_pose_single(Vec3::new(10.0, 0.0, 0.0), Quat::IDENTITY, Vec3::ONE);
        let c = make_pose_single(Vec3::new(10.0, 10.0, 0.0), Quat::IDENTITY, Vec3::ONE);
        let mut sm = AnimStateMachine::new();
        sm.add_state("a", a);
        sm.add_state("b", b);
        sm.add_state("c", c);
        sm.set_state("a");
        sm.transition_to("b", 1.0);
        let mid = sm.advance(0.5);
        assert!((mid.bones[0].translation.x - 5.0).abs() < 1e-4);

        // Interrupt mid-transition toward C: at dt=0, pose must match `mid` (no discontinuity).
        sm.transition_to("c", 1.0);
        let right_after = sm.advance(0.0);
        assert!((right_after.bones[0].translation - mid.bones[0].translation).length() < 1e-5);
        let done = sm.advance(1.0);
        assert!(!sm.is_transitioning());
        assert_eq!(sm.current_state(), Some("c"));
        assert!((done.bones[0].translation - Vec3::new(10.0, 10.0, 0.0)).length() < 1e-5);
    }

    #[test]
    fn repeated_transition_to_same_target_completes_crossfade() {
        // Regression test for 252-1: calling transition_to("run", 0.3) every frame must not
        // restart the fade from t = 0.
        let idle = make_pose_single(Vec3::ZERO, Quat::IDENTITY, Vec3::ONE);
        let run = make_pose_single(Vec3::new(10.0, 0.0, 0.0), Quat::IDENTITY, Vec3::ONE);
        let mut sm = AnimStateMachine::new();
        sm.add_state("idle", idle);
        sm.add_state("run", run);
        sm.set_state("idle");

        for _ in 0..25 {
            assert!(sm.transition_to("run", 0.3));
            sm.advance(1.0 / 60.0);
        }

        assert_eq!(sm.current_state(), Some("run"));
        assert!(!sm.is_transitioning());
        let pose = sm.advance(0.0);
        assert!(
            (pose.bones[0].translation.x - 10.0).abs() < 1e-3,
            "pose should reach run target: {:?}",
            pose.bones[0].translation
        );
    }

    #[test]
    fn spring_chain_scales_verlet_velocity_across_variable_dt() {
        // Regression test for 252-7: a hitch (dt = 0.1) followed by a normal frame (dt = 0.016)
        // must not multiply velocity by 6x and whip the chain to its angle limit.
        let cfg = SpringConfig {
            stiffness: 0.0,
            damping: 0.0,
            gravity: Vec3::ZERO,
            wind: Vec3::ZERO,
            max_angle: PI,
            substeps: 4,
        };
        let mut chain =
            SpringChain::from_rest_points(Vec3::ZERO, &[Vec3::new(0.0, -1.0, 0.0)], cfg);
        chain.step(Vec3::new(0.1, 0.0, 0.0), Quat::IDENTITY, 0.1, &[]);
        let after_hitch = chain.positions()[0];
        chain.step(Vec3::new(0.116, 0.0, 0.0), Quat::IDENTITY, 0.016, &[]);
        let after_normal = chain.positions()[0];
        let speed_after_normal = (after_normal - after_hitch).length() / 0.016;
        assert!(
            speed_after_normal < 2.0,
            "velocity after dt drop 0.1->0.016 should stay physically bounded, got speed={speed_after_normal}"
        );
    }
}
