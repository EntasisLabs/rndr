//! Animator onion-skinning ghost overlays, skeleton debug visualization, and reusable pose libraries.
//!
//! All primitives in this module are deterministic, headless, and project cleanly
//! onto [`rndr_paint::Canvas`] without requiring a window or GPU.

use std::collections::BTreeMap;

use rndr_core::Color;
use rndr_paint::{Affine, Canvas, Cap, FillRule, Join, Path, Stroke};
use serde::{Deserialize, Serialize};

use crate::cel::CelFrame;
use crate::cue::color_from_rgba;
use crate::math::{clamp01, lerp, Transform2d, Vec2};
use crate::skeleton::{apply_additive_pose, blend_poses, BoneWorld, Pose2d, Skeleton2d};
use crate::timing::Cadence;

const FRAME_DEDUP_EPS: f64 = 1.0e-9;

/// Configuration for animator onion-skinning ghost overlays computed by
/// [`onion_samples`] and painted by [`paint_cel_onion_skin`].
///
/// Colors are stored as serializable `[r, g, b, a]` RGBA arrays (where the alpha
/// channel controls tint blend strength via [`color_from_rgba`]), while overall
/// ghost opacity decays from [`Self::max_alpha`] to [`Self::min_alpha`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct OnionSkinConfig {
    /// Number of past ghost frames to sample before the current frame.
    pub past_frames: u8,
    /// Number of future ghost frames to sample after the current frame.
    pub future_frames: u8,
    /// Timeline frame interval between successive ghost samples (clamped to `>= 1`).
    pub frame_step: u32,
    /// Optional animation [`Cadence`] used to quantize sampled ghost frames and
    /// deduplicate frames landing on the same held drawing.
    pub cadence: Option<Cadence>,
    /// Tint color `[r, g, b, a]` applied to past ghosts (defaults to cool cyan-blue).
    pub past_rgba: [f32; 4],
    /// Tint color `[r, g, b, a]` applied to future ghosts (defaults to warm magenta-rose).
    pub future_rgba: [f32; 4],
    /// Opacity of the nearest ghost (`step_distance == 1`) in `0.0..=1.0`.
    pub max_alpha: f32,
    /// Opacity of the farthest ghost in `0.0..=1.0`.
    pub min_alpha: f32,
    /// Exponent controlling alpha falloff with distance (`> 1.0` fades steeper).
    pub fade_power: f32,
}

impl Default for OnionSkinConfig {
    fn default() -> Self {
        Self {
            past_frames: 3,
            future_frames: 2,
            frame_step: 2,
            cadence: None,
            past_rgba: [0.18, 0.72, 1.0, 0.85],
            future_rgba: [1.0, 0.30, 0.62, 0.85],
            max_alpha: 0.42,
            min_alpha: 0.10,
            fade_power: 1.35,
        }
    }
}

impl OnionSkinConfig {
    /// Resolved [`Color`] tint for past ghost frames.
    #[inline]
    pub fn past_tint(&self) -> Color {
        color_from_rgba(self.past_rgba)
    }

    /// Resolved [`Color`] tint for future ghost frames.
    #[inline]
    pub fn future_tint(&self) -> Color {
        color_from_rgba(self.future_rgba)
    }

    /// Builder setting [`Self::past_frames`] and [`Self::future_frames`].
    #[inline]
    pub const fn with_range(mut self, past_frames: u8, future_frames: u8) -> Self {
        self.past_frames = past_frames;
        self.future_frames = future_frames;
        self
    }

    /// Builder setting [`Self::frame_step`].
    #[inline]
    pub const fn with_frame_step(mut self, frame_step: u32) -> Self {
        self.frame_step = frame_step;
        self
    }

    /// Builder setting [`Self::cadence`].
    #[inline]
    pub const fn with_cadence(mut self, cadence: Option<Cadence>) -> Self {
        self.cadence = cadence;
        self
    }
}

/// One resolved onion-skin ghost sample produced by [`onion_samples`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OnionSample {
    /// Sampled timeline frame (always finite and `>= 0.0`).
    pub frame: f64,
    /// Discrete step offset from the current frame (`1` = closest ghost, larger = farther).
    pub step_distance: u8,
    /// `true` for a ghost before the current frame, `false` for a future ghost.
    pub is_past: bool,
    /// Resolved layer opacity in `0.0..=1.0`, decaying with [`Self::step_distance`].
    pub alpha: f32,
    /// Tint color blended onto the ghost's shapes.
    pub tint: Color,
}

/// Compute ordered past and future onion-skin ghost samples around `current_frame`.
///
/// - Negative frames and frames strictly exceeding `max_frame` are skipped.
/// - When [`OnionSkinConfig::cadence`] is `Some(cadence)`, each candidate frame is
///   quantized to the start of its held cadence step via [`Cadence::quantize`].
/// - Ghosts landing on the quantized current frame or duplicating an already-selected
///   closer ghost frame are omitted.
/// - Returned samples are sorted **farthest-to-nearest** (descending
///   [`OnionSample::step_distance`], past before future on ties) so painting them in
///   order layers nearer ghosts cleanly on top of farther ghosts.
pub fn onion_samples(
    config: &OnionSkinConfig,
    current_frame: f64,
    max_frame: Option<f64>,
) -> Vec<OnionSample> {
    if !current_frame.is_finite() || max_frame.is_some_and(f64::is_nan) {
        return Vec::new();
    }

    let max_steps = config.past_frames.max(config.future_frames);
    if max_steps == 0 {
        return Vec::new();
    }

    let step_size = f64::from(config.frame_step.max(1));
    let max_a = clamp01(config.max_alpha);
    let min_a = clamp01(config.min_alpha).min(max_a);
    let power = if config.fade_power.is_finite() && config.fade_power > 0.0 {
        config.fade_power
    } else {
        1.0
    };

    let past_tint = config.past_tint();
    let future_tint = config.future_tint();

    let quantize = |frame: f64| -> f64 {
        match config.cadence {
            Some(cadence) => {
                let discrete = frame.floor().clamp(0.0, u64::MAX as f64) as u64;
                cadence.quantize(discrete) as f64
            }
            None => frame,
        }
    };

    let current_ref = if current_frame >= 0.0 {
        Some(quantize(current_frame))
    } else {
        None
    };

    let alpha_for_distance = |distance: u8| -> f32 {
        if max_steps <= 1 {
            max_a
        } else {
            let t = f32::from(distance - 1) / f32::from(max_steps - 1);
            let weight = (1.0 - t).clamp(0.0, 1.0).powf(power);
            lerp(min_a, max_a, weight)
        }
    };

    let capacity = usize::from(config.past_frames) + usize::from(config.future_frames);
    let mut samples = Vec::with_capacity(capacity);
    let mut seen_frames = Vec::with_capacity(capacity);

    let mut try_push = |raw_frame: f64, distance: u8, is_past: bool, tint: Color| {
        if !raw_frame.is_finite()
            || raw_frame < 0.0
            || max_frame.is_some_and(|limit| raw_frame > limit)
        {
            return;
        }
        let frame = quantize(raw_frame);
        if !frame.is_finite()
            || frame < 0.0
            || max_frame.is_some_and(|limit| frame > limit)
            || current_ref.is_some_and(|cur| (frame - cur).abs() <= FRAME_DEDUP_EPS)
        {
            return;
        }
        if seen_frames
            .iter()
            .any(|&existing: &f64| (existing - frame).abs() <= FRAME_DEDUP_EPS)
        {
            return;
        }
        seen_frames.push(frame);
        samples.push(OnionSample {
            frame,
            step_distance: distance,
            is_past,
            alpha: alpha_for_distance(distance),
            tint,
        });
    };

    // Probe nearest-to-farthest so deduplication always preserves the closest ghost.
    for dist in 1..=config.past_frames {
        let raw = current_frame - f64::from(dist) * step_size;
        try_push(raw, dist, true, past_tint);
    }
    for dist in 1..=config.future_frames {
        let raw = current_frame + f64::from(dist) * step_size;
        try_push(raw, dist, false, future_tint);
    }

    // Order farthest-to-nearest (past before future at equal distance) for back-to-front paint.
    samples.sort_by(|a, b| {
        b.step_distance
            .cmp(&a.step_distance)
            .then_with(|| b.is_past.cmp(&a.is_past))
    });

    samples
}

/// Paint past and future onion-skin ghost cels onto `canvas` in farthest-to-nearest order.
///
/// The `sample_cel` closure is invoked once per surviving [`OnionSample`] with its
/// resolved frame number and returns `Some((cel, transform))` when a drawing is visible
/// at that frame. The caller should paint the crisp live frame on top afterwards.
pub fn paint_cel_onion_skin(
    config: &OnionSkinConfig,
    current_frame: f64,
    max_frame: Option<f64>,
    canvas: &mut Canvas,
    mut sample_cel: impl FnMut(f64) -> Option<(CelFrame, Transform2d)>,
) {
    for sample in onion_samples(config, current_frame, max_frame) {
        if sample.alpha <= 0.0 {
            continue;
        }
        let Some((cel, transform)) = sample_cel(sample.frame) else {
            continue;
        };
        if cel.shapes.is_empty() || !is_finite_transform(transform) {
            continue;
        }

        let affine = transform.to_affine();
        let pushed_transform = affine != Affine::IDENTITY;
        if pushed_transform {
            canvas.push_transform(affine);
        }

        cel.paint(canvas, sample.alpha, Some(sample.tint));

        if pushed_transform {
            canvas.pop_transform();
        }
    }
}

/// Visual styling for [`paint_skeleton_debug`] rig overlays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkeletonDebugStyle {
    /// Interior fill color of each tapered bone diamond.
    pub bone_fill: Color,
    /// Contour stroke color of each bone diamond and joint ring.
    pub bone_outline: Color,
    /// Fill color for non-root joint circles.
    pub joint_color: Color,
    /// Highlight fill and outer ring color for root bone joints (`parent == None`).
    pub root_color: Color,
    /// Stroke color for IK target crosshairs.
    pub ik_target_color: Color,
    /// Maximum cross-sectional width of a bone diamond at its 20% shoulder (local units).
    pub bone_width: f32,
    /// Radius of standard joint circles in local units.
    pub joint_radius: f32,
    /// Stroke thickness for bone outlines, root highlight rings, and IK crosshairs.
    pub outline_width: f32,
}

impl Default for SkeletonDebugStyle {
    fn default() -> Self {
        Self {
            bone_fill: crate::style::SKELETON_BONE_FILL,
            bone_outline: crate::style::SKELETON_BONE_OUTLINE,
            joint_color: crate::style::SKELETON_JOINT,
            root_color: crate::style::SKELETON_ROOT,
            ik_target_color: crate::style::SKELETON_IK_TARGET,
            bone_width: 12.0,
            joint_radius: crate::style::SKELETON_JOINT_RADIUS,
            outline_width: 1.5,
        }
    }
}

/// Paint a classic 2D animation-rig debug overlay onto `canvas`.
///
/// Renders in three clean passes so indicators stay readable under overlap:
/// 1. Tapered bone diamonds (base origin → wide shoulder at 20% length → sharp tip).
/// 2. Joint circles at each bone origin, with root bones highlighted by a larger
///    marker and outer ring in [`SkeletonDebugStyle::root_color`].
/// 3. Crisp IK target crosshairs (ring + horizontal & vertical arms) for every finite
///    target in `ik_targets`.
pub fn paint_skeleton_debug(
    skeleton: &Skeleton2d,
    world_bones: &[BoneWorld],
    ik_targets: &[Vec2],
    style: &SkeletonDebugStyle,
    canvas: &mut Canvas,
) {
    let bone_width = sanitize_non_negative(style.bone_width);
    let joint_radius = sanitize_non_negative(style.joint_radius);
    let outline_width = sanitize_non_negative(style.outline_width);

    let bone_stroke = Stroke::solid(outline_width)
        .with_cap(Cap::Round)
        .with_join(Join::Round);

    // Pass 1: Tapered diamond bone bodies.
    for world in world_bones.iter().take(skeleton.len()) {
        if !is_finite_vec2(world.origin) || !is_finite_vec2(world.tip) {
            continue;
        }
        let delta = world.tip - world.origin;
        let len = delta.length();
        if !len.is_finite() || len <= 1.0e-3 {
            continue;
        }

        let dir = delta * (1.0 / len);
        let perp = dir.perp();
        let half_w = (bone_width * 0.5).min(len * 0.35);

        if half_w > 1.0e-3 {
            let shoulder = world.origin + delta * 0.20;
            let shoulder_pos = shoulder + perp * half_w;
            let shoulder_neg = shoulder - perp * half_w;
            let diamond = Path::polygon(&[
                world.origin.to_array(),
                shoulder_pos.to_array(),
                world.tip.to_array(),
                shoulder_neg.to_array(),
            ]);
            if outline_width > 0.0 {
                canvas.fill_stroke(
                    diamond,
                    style.bone_fill,
                    FillRule::NonZero,
                    style.bone_outline,
                    bone_stroke.clone(),
                );
            } else {
                canvas.fill(diamond, style.bone_fill, FillRule::NonZero);
            }
        } else if outline_width > 0.0 {
            let stick = Path::line(world.origin.to_array(), world.tip.to_array());
            canvas.stroke(stick, style.bone_outline, bone_stroke.clone());
        }
    }

    // Pass 2: Joint circles with highlighted root joints on top of bone bases.
    if joint_radius > 0.0 {
        for (def, world) in skeleton.bones().iter().zip(world_bones.iter()) {
            if !is_finite_vec2(world.origin) {
                continue;
            }
            let is_root = def.parent.is_none();
            let radius = if is_root {
                joint_radius * 1.35
            } else {
                joint_radius
            };
            let fill_color = if is_root {
                style.root_color
            } else {
                style.joint_color
            };

            if is_root && outline_width > 0.0 {
                let halo_r = joint_radius * 1.85;
                canvas.stroke(
                    Path::ellipse(world.origin.to_array(), [halo_r, halo_r]),
                    style.root_color,
                    bone_stroke.clone(),
                );
            }

            let circle = Path::ellipse(world.origin.to_array(), [radius, radius]);
            if outline_width > 0.0 {
                canvas.fill_stroke(
                    circle,
                    fill_color,
                    FillRule::NonZero,
                    style.bone_outline,
                    bone_stroke.clone(),
                );
            } else {
                canvas.fill(circle, fill_color, FillRule::NonZero);
            }
        }
    }

    // Pass 3: Crisp IK target crosshairs.
    if !ik_targets.is_empty() {
        let arm = (joint_radius.max(3.0) * 2.2).max(6.0);
        let ring_r = arm * 0.55;
        let crosshair_stroke = Stroke::solid(outline_width.max(1.0))
            .with_cap(Cap::Round)
            .with_join(Join::Round);

        for &target in ik_targets {
            if !is_finite_vec2(target) {
                continue;
            }
            canvas.stroke(
                Path::ellipse(target.to_array(), [ring_r, ring_r]),
                style.ik_target_color,
                crosshair_stroke.clone(),
            );
            canvas.stroke(
                Path::line([target.x - arm, target.y], [target.x + arm, target.y]),
                style.ik_target_color,
                crosshair_stroke.clone(),
            );
            canvas.stroke(
                Path::line([target.x, target.y - arm], [target.x, target.y + arm]),
                style.ik_target_color,
                crosshair_stroke.clone(),
            );
        }
    }
}

/// A named character pose stored inside a [`PoseLibrary`] with optional search tags.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PoseEntry {
    /// Unique pose name within its library (e.g. `"idle"`, `"slash_windup"`).
    pub name: String,
    /// Free-form classification tags (e.g. `"locomotion"`, `"combat"`, `"additive"`).
    pub tags: Vec<String>,
    /// Authored local-space skeleton pose.
    pub pose: Pose2d,
}

impl PoseEntry {
    /// Construct an untagged pose entry.
    pub fn new(name: impl Into<String>, pose: Pose2d) -> Self {
        Self {
            name: name.into(),
            tags: Vec::new(),
            pose,
        }
    }

    /// Returns `true` if [`Self::tags`] contains `tag`.
    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }
}

/// Deterministic, serializable library of reusable named character poses.
///
/// Backed by a [`BTreeMap`] so listing names, tag queries, and serialized output are
/// always canonically sorted by pose name.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PoseLibrary {
    entries: BTreeMap<String, PoseEntry>,
}

impl PoseLibrary {
    /// Construct an empty pose library.
    pub fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
        }
    }

    /// Insert or replace an untagged pose under `name`, returning any previous entry.
    pub fn insert(&mut self, name: impl Into<String>, pose: Pose2d) -> Option<PoseEntry> {
        let key = name.into();
        let entry = PoseEntry {
            name: key.clone(),
            tags: Vec::new(),
            pose,
        };
        self.entries.insert(key, entry)
    }

    /// Insert or replace a tagged pose under `name`, returning any previous entry.
    pub fn insert_tagged(
        &mut self,
        name: impl Into<String>,
        tags: impl IntoIterator<Item = impl AsRef<str>>,
        pose: Pose2d,
    ) -> Option<PoseEntry> {
        let key = name.into();
        let tags: Vec<String> = tags.into_iter().map(|t| t.as_ref().to_owned()).collect();
        let entry = PoseEntry {
            name: key.clone(),
            tags,
            pose,
        };
        self.entries.insert(key, entry)
    }

    /// Remove and return the pose entry stored under `name`, if present.
    pub fn remove(&mut self, name: &str) -> Option<PoseEntry> {
        self.entries.remove(name)
    }

    /// Look up a full [`PoseEntry`] by `name`.
    #[inline]
    pub fn get(&self, name: &str) -> Option<&PoseEntry> {
        self.entries.get(name)
    }

    /// Look up the [`Pose2d`] stored under `name`.
    #[inline]
    pub fn pose(&self, name: &str) -> Option<&Pose2d> {
        self.entries.get(name).map(|entry| &entry.pose)
    }

    /// Return all stored pose names in deterministic lexicographical order.
    pub fn names(&self) -> Vec<&str> {
        self.entries.keys().map(String::as_str).collect()
    }

    /// Return all pose entries carrying `tag`, ordered lexicographically by name.
    pub fn by_tag(&self, tag: &str) -> Vec<&PoseEntry> {
        self.entries
            .values()
            .filter(|entry| entry.has_tag(tag))
            .collect()
    }

    /// Number of poses stored in this library.
    #[inline]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when this library contains no poses.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Blend two named poses at parameter `t` via [`blend_poses`].
    ///
    /// Returns `None` if either `from_name` or `to_name` is missing from the library.
    pub fn blend(&self, from_name: &str, to_name: &str, t: f32) -> Option<Pose2d> {
        let from = self.pose(from_name)?;
        let to = self.pose(to_name)?;
        Some(blend_poses(from, to, t))
    }

    /// Layer an additive pose (`additive - reference`) onto `base` scaled by `weight`
    /// via [`apply_additive_pose`].
    ///
    /// Returns `None` if any of `base_name`, `reference_name`, or `additive_name` is
    /// missing from the library.
    pub fn apply_additive(
        &self,
        base_name: &str,
        reference_name: &str,
        additive_name: &str,
        weight: f32,
    ) -> Option<Pose2d> {
        let base = self.pose(base_name)?;
        let reference = self.pose(reference_name)?;
        let additive = self.pose(additive_name)?;
        Some(apply_additive_pose(base, reference, additive, weight))
    }
}

#[inline]
fn is_finite_vec2(v: Vec2) -> bool {
    v.x.is_finite() && v.y.is_finite()
}

#[inline]
fn is_finite_transform(t: Transform2d) -> bool {
    is_finite_vec2(t.position)
        && t.rotation.is_finite()
        && is_finite_vec2(t.scale)
        && is_finite_vec2(t.pivot)
}

#[inline]
fn sanitize_non_negative(v: f32) -> f32 {
    if v.is_finite() {
        v.max(0.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cel::{CelShape, InkOutline};
    use crate::skeleton::{BoneDef, BoneLocal};
    use rndr_paint::Op;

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
    fn onion_samples_omits_negative_and_clamps_to_max_frame() {
        let config = OnionSkinConfig::default();

        // At frame 0, all past ghosts are negative and omitted; future ghosts survive
        // ordered farthest-to-nearest.
        let at_zero = onion_samples(&config, 0.0, None);
        assert_eq!(at_zero.len(), 2);
        assert_eq!(at_zero[0].frame, 4.0);
        assert_eq!(at_zero[0].step_distance, 2);
        assert!(!at_zero[0].is_past);
        assert_eq!(at_zero[1].frame, 2.0);
        assert_eq!(at_zero[1].step_distance, 1);
        assert!(!at_zero[1].is_past);
        assert!(at_zero[0].alpha < at_zero[1].alpha);
        assert!((at_zero[1].alpha - config.max_alpha).abs() < 1.0e-5);

        // Near max_frame = 12.0, future frame 14.0 is omitted while 12.0 stays in range.
        let clamped = onion_samples(&config, 10.0, Some(12.0));
        let frames: Vec<f64> = clamped.iter().map(|s| s.frame).collect();
        let distances: Vec<u8> = clamped.iter().map(|s| s.step_distance).collect();
        assert_eq!(frames, vec![4.0, 6.0, 8.0, 12.0]);
        assert_eq!(distances, vec![3, 2, 1, 1]);
        assert!(clamped[2].is_past);
        assert!(!clamped[3].is_past);

        // Non-finite inputs gracefully produce no samples.
        assert!(onion_samples(&config, f64::NAN, None).is_empty());
        assert!(onion_samples(&config, f64::INFINITY, None).is_empty());
        assert!(onion_samples(&config, 4.0, Some(f64::NAN)).is_empty());
    }

    #[test]
    fn onion_samples_quantizes_cadence_deduplicates_and_decays_alpha() {
        let config = OnionSkinConfig {
            past_frames: 4,
            future_frames: 4,
            frame_step: 1,
            cadence: Some(Cadence::OnTwos),
            max_alpha: 0.45,
            min_alpha: 0.10,
            fade_power: 1.5,
            ..OnionSkinConfig::default()
        };

        // At frame 5.0 (quantized current = 4.0):
        // Past probes 4->4(skip current), 3->2(d=2), 2->2(dup), 1->0(d=4).
        // Future probes 6->6(d=1), 7->6(dup), 8->8(d=3), 9->8(dup).
        let samples = onion_samples(&config, 5.0, Some(10.0));
        assert_eq!(samples.len(), 4);

        let frames: Vec<f64> = samples.iter().map(|s| s.frame).collect();
        let distances: Vec<u8> = samples.iter().map(|s| s.step_distance).collect();
        assert_eq!(frames, vec![0.0, 8.0, 2.0, 6.0]);
        assert_eq!(distances, vec![4, 3, 2, 1]);

        // No sample matches the quantized current frame (4.0) and all are even steps.
        for sample in &samples {
            assert_ne!(sample.frame, 4.0);
            assert_eq!((sample.frame as u64) % 2, 0);
            let expected_tint = if sample.is_past {
                config.past_tint()
            } else {
                config.future_tint()
            };
            assert_eq!(sample.tint, expected_tint);
        }

        // Alpha strictly decays with distance (so strictly increases in farthest-to-nearest order).
        for pair in samples.windows(2) {
            assert!(pair[0].step_distance > pair[1].step_distance);
            assert!(
                pair[0].alpha < pair[1].alpha,
                "expected {} < {}",
                pair[0].alpha,
                pair[1].alpha
            );
        }
        assert!((samples[0].alpha - config.min_alpha).abs() < 1.0e-5);
        assert!((samples[3].alpha - config.max_alpha).abs() < 1.0e-5);
    }

    #[test]
    fn paint_cel_onion_skin_emits_balanced_ops_and_tinted_layers() {
        let config = OnionSkinConfig::default()
            .with_range(2, 1)
            .with_frame_step(2);
        let mut sampled_frames = Vec::new();
        let mut canvas = Canvas::new();

        paint_cel_onion_skin(&config, 6.0, Some(12.0), &mut canvas, |frame| {
            sampled_frames.push(frame);
            let cel = CelFrame::new().with_shape(
                CelShape::new(Path::ellipse([0.0, 0.0], [20.0, 20.0]))
                    .with_fill(Color::WHITE)
                    .with_outline(InkOutline::new(Color::BLACK, 2.0)),
            );
            let xform = Transform2d::from_position(Vec2::new(frame as f32 * 10.0, 0.0));
            Some((cel, xform))
        });

        assert_eq!(sampled_frames, vec![2.0, 4.0, 8.0]);

        let ops = &canvas.scene().commands;
        let (xforms, layers) = assert_balanced_stacks(ops);
        assert_eq!(xforms, 3);
        assert_eq!(layers, 3);

        let opacities: Vec<f32> = ops
            .iter()
            .filter_map(|op| match op {
                Op::PushLayer(layer) => Some(layer.opacity),
                _ => None,
            })
            .collect();
        assert_eq!(opacities.len(), 3);
        assert!(opacities[0] < opacities[1]);
        assert!((opacities[1] - config.max_alpha).abs() < 1.0e-5);
        assert!((opacities[2] - config.max_alpha).abs() < 1.0e-5);

        let fill_colors: Vec<Color> = ops
            .iter()
            .filter_map(|op| match op {
                Op::Path(path_op) => path_op.fill.as_ref().map(|f| f.color),
                _ => None,
            })
            .collect();
        assert_eq!(fill_colors.len(), 3);
        // Past ghosts (cyan-blue): blue dominates red.
        assert!(fill_colors[0].b > fill_colors[0].r);
        assert!(fill_colors[1].b > fill_colors[1].r);
        // Future ghost (magenta-rose): red dominates green.
        assert!(fill_colors[2].r > fill_colors[2].g);
    }

    #[test]
    fn paint_skeleton_debug_draws_diamonds_joints_root_and_ik_crosshairs() {
        let mut skel = Skeleton2d::new();
        let root = skel.add_bone(
            BoneDef::new("root", None, 80.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(100.0, 100.0))),
        );
        let arm = skel.add_bone(
            BoneDef::new("arm", Some(root), 60.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(80.0, 0.0))),
        );
        let _hand = skel.add_bone(
            BoneDef::new("hand", Some(arm), 40.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(60.0, 0.0))),
        );

        let world = skel.evaluate_rest_world();
        let ik_targets = [Vec2::new(280.0, 100.0), Vec2::new(150.0, 220.0)];
        let style = SkeletonDebugStyle::default();

        let mut canvas = Canvas::new();
        paint_skeleton_debug(&skel, &world, &ik_targets, &style, &mut canvas);

        let ops = &canvas.scene().commands;
        assert_balanced_stacks(ops);

        // 3 bone diamonds + 1 root highlight ring + 3 joint circles + 2*3 IK crosshair ops = 13.
        assert_eq!(ops.len(), 13);

        let bone_diamond_ops: Vec<_> = ops
            .iter()
            .filter_map(|op| match op {
                Op::Path(p)
                    if p.fill.as_ref().is_some_and(|f| f.color == style.bone_fill)
                        && p.stroke
                            .as_ref()
                            .is_some_and(|s| s.color == style.bone_outline) =>
                {
                    Some(p)
                }
                _ => None,
            })
            .collect();
        assert_eq!(bone_diamond_ops.len(), 3);

        // First bone runs horizontally from (100, 100) to (180, 100) with bone_width = 12.0.
        let root_bounds = bone_diamond_ops[0]
            .path
            .bounds()
            .expect("root bone diamond should have bounds");
        assert!((root_bounds.x - 100.0).abs() < 1.0e-3);
        assert!((root_bounds.y - 94.0).abs() < 1.0e-3);
        assert!((root_bounds.w - 80.0).abs() < 1.0e-3);
        assert!((root_bounds.h - 12.0).abs() < 1.0e-3);

        let root_joint_fills = ops
            .iter()
            .filter(|op| {
                matches!(
                    op,
                    Op::Path(p) if p.fill.as_ref().is_some_and(|f| f.color == style.root_color)
                )
            })
            .count();
        let regular_joint_fills = ops
            .iter()
            .filter(|op| {
                matches!(
                    op,
                    Op::Path(p) if p.fill.as_ref().is_some_and(|f| f.color == style.joint_color)
                )
            })
            .count();
        let ik_strokes = ops
            .iter()
            .filter(|op| {
                matches!(
                    op,
                    Op::Path(p)
                        if p.fill.is_none()
                            && p.stroke
                                .as_ref()
                                .is_some_and(|s| s.color == style.ik_target_color)
                )
            })
            .count();

        assert_eq!(root_joint_fills, 1);
        assert_eq!(regular_joint_fills, 2);
        assert_eq!(ik_strokes, 6);

        let mut empty_canvas = Canvas::new();
        paint_skeleton_debug(&Skeleton2d::new(), &[], &[], &style, &mut empty_canvas);
        assert!(empty_canvas.scene().commands.is_empty());
    }

    #[test]
    fn pose_library_lookup_tags_blending_additive_and_json_roundtrip() {
        let mut lib = PoseLibrary::new();
        assert!(lib.is_empty());
        assert_eq!(lib.len(), 0);

        let idle = Pose2d {
            locals: vec![
                BoneLocal::from_translation(Vec2::new(0.0, 0.0)).with_rotation(0.0),
                BoneLocal::from_translation(Vec2::new(50.0, 0.0)).with_rotation(0.1),
            ],
        };
        let run = Pose2d {
            locals: vec![
                BoneLocal::from_translation(Vec2::new(20.0, -8.0)).with_rotation(0.4),
                BoneLocal::from_translation(Vec2::new(50.0, 0.0)).with_rotation(0.9),
            ],
        };
        let breathe = Pose2d {
            locals: vec![
                BoneLocal::from_translation(Vec2::new(0.0, -6.0)).with_rotation(0.0),
                BoneLocal::from_translation(Vec2::new(50.0, 0.0)).with_rotation(0.3),
            ],
        };

        assert!(lib
            .insert_tagged("run", ["locomotion", "action"], run.clone())
            .is_none());
        assert!(lib
            .insert_tagged("idle", ["locomotion", "standing"], idle.clone())
            .is_none());
        assert!(lib.insert("breathe", breathe.clone()).is_none());

        assert!(!lib.is_empty());
        assert_eq!(lib.len(), 3);
        assert_eq!(lib.names(), vec!["breathe", "idle", "run"]);
        assert_eq!(lib.pose("idle"), Some(&idle));
        assert_eq!(lib.get("run").map(|e| e.name.as_str()), Some("run"));
        assert!(lib.get("missing").is_none());

        let locomotion: Vec<&str> = lib
            .by_tag("locomotion")
            .into_iter()
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(locomotion, vec!["idle", "run"]);
        assert!(lib.by_tag("nonexistent").is_empty());

        let blended = lib.blend("idle", "run", 0.5).expect("both poses exist");
        assert_eq!(blended, blend_poses(&idle, &run, 0.5));
        assert!((blended.locals[0].translation.x - 10.0).abs() < 1.0e-5);
        assert!((blended.locals[1].rotation - 0.5).abs() < 1.0e-5);
        assert!(lib.blend("idle", "missing", 0.5).is_none());

        let layered = lib
            .apply_additive("run", "idle", "breathe", 0.5)
            .expect("all three poses exist");
        assert_eq!(layered, apply_additive_pose(&run, &idle, &breathe, 0.5));
        assert!((layered.locals[0].translation.y - (-11.0)).abs() < 1.0e-5);
        assert!((layered.locals[1].rotation - 1.0).abs() < 1.0e-5);
        assert!(lib.apply_additive("run", "idle", "missing", 0.5).is_none());

        // JSON round-trip fidelity for PoseLibrary and OnionSkinConfig.
        let lib_json = serde_json::to_string(&lib).expect("serialize PoseLibrary");
        let decoded_lib: PoseLibrary =
            serde_json::from_str(&lib_json).expect("deserialize PoseLibrary");
        assert_eq!(decoded_lib, lib);

        let cfg = OnionSkinConfig {
            cadence: Some(Cadence::OnTwos),
            ..OnionSkinConfig::default()
        };
        let cfg_json = serde_json::to_string(&cfg).expect("serialize OnionSkinConfig");
        let decoded_cfg: OnionSkinConfig =
            serde_json::from_str(&cfg_json).expect("deserialize OnionSkinConfig");
        assert_eq!(decoded_cfg, cfg);

        let removed = lib.remove("breathe").expect("breathe should exist");
        assert_eq!(removed.pose, breathe);
        assert_eq!(lib.len(), 2);
        assert!(lib.remove("breathe").is_none());
    }
}
