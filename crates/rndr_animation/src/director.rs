//! Multi-shot cutscene director and deterministic playback state machine.
//!
//! Composes [`crate::timing`], [`crate::camera`], [`crate::cel`], [`crate::cue`],
//! [`crate::skeleton`], [`crate::rig`], [`crate::deform`], [`crate::lipsync`],
//! and [`crate::onion`] into an authored [`Cutscene`] timeline and a deterministic
//! [`CutscenePlayer`] that steps time, emits [`FiredCue`]s in chronological
//! order, samples [`FrameSample`] snapshots, and paints complete anime frames
//! onto [`rndr_paint::Canvas`] without requiring a window or GPU.

use std::sync::Arc;

use rndr_core::{Color, Rect, World};
use rndr_paint::{Affine, Canvas, FillRule, Path, SceneLayer};

use crate::camera::{
    combine_shakes, CameraMotion, CameraPose, FitMode, Letterbox, ParallaxDepth, ShakeImpulse,
    ShakeOffset, StageCamera,
};
use crate::cel::{
    paint_afterimages, AfterimageConfig, CelFrame, ImpactFrame, ImpactPolarity, SlashRibbon,
    SmearArc, SpeedLines,
};
use crate::cue::{
    paint_subtitle, AudioCue, AudioTrack, EventCue, EventTrack, FiredCue, ShotTransition,
    SubtitleCue, SubtitleTrack,
};
use crate::deform::{Lattice2d, MeshCel};
use crate::fx_params::{AnimePostParams, AnimePostTrack, AnimeVfxParams, AnimeVfxTrack};
use crate::lipsync::{AnimeFaceRig, BlinkTrack, FacialExpression, LipSyncTrack};
use crate::math::{clamp01, smooth_noise_1d, Transform2d, Vec2};
use crate::onion::{onion_samples, paint_skeleton_debug, OnionSkinConfig, SkeletonDebugStyle};
use crate::rig::{
    BendDirection, FabrikChain, PoseTrack, RigSlot, SpringBoneChain, SpringBoneState, TwoBoneIk,
};
use crate::skeleton::{BoneId, BoneWorld, Pose2d, Skeleton2d};
use crate::timing::{
    apply_hit_stops, Cadence, Curve, FrameRate, HitStop, KeyTrack, LoopMode, TimeRemap, XSheet,
};

/// Deterministic seeds for hit-stop micro-jitter X/Y channels.
const HIT_STOP_JITTER_SEED_X: u64 = 0x4849_5453_544F_5001;
const HIT_STOP_JITTER_SEED_Y: u64 = 0x4849_5453_544F_5002;

/// Sub-micro-frame boundary snap tolerance accommodating nanosecond-quantized
/// [`std::time::Duration`] steps (for example `Duration::from_secs_f64(2.0 / 24.0)`).
const FRAME_SNAP_EPS: f64 = 1.0e-6;

/// Upper bound on integer frames rolled forward for deterministic Verlet spring-bone
/// evaluation inside [`RigLayer::evaluate`] (25 seconds at 24 fps).
const MAX_SPRING_ROLLFORWARD_STEPS: u64 = 600;

/// Default soft-extension limit for [`AnimatedTwoBoneIk`].
const DEFAULT_ANIMATED_TWO_BONE_SOFT_LIMIT: f32 = 0.995;

/// An animated cel layer composited inside a [`Shot`].
///
/// Combines a parallax plane depth, cel cadence (defaulting to
/// [`Cadence::OnTwos`] for authentic anime cel rhythm while camera motion
/// stays smooth on 1s), an [`XSheet`], keyframed transform and opacity tracks,
/// optional tinting, and optional spectral afterimage echoes.
#[derive(Clone, Debug)]
pub struct LayerAnimation {
    /// Human-readable layer name (e.g. `"hero"`, `"mid_trees"`, `"fg_debris"`).
    pub name: String,
    /// Multi-plane 2.5D parallax depth response.
    pub depth: ParallaxDepth,
    /// Cel-hold cadence (defaults to [`Cadence::OnTwos`]).
    pub cadence: Cadence,
    /// Boundary behavior when sampling the exposure sheet or cel list.
    pub loop_mode: LoopMode,
    /// Explicit exposure sheet mapping quantized shot-local frames to cel indices.
    ///
    /// When empty, cels in [`Self::cels`] are stepped sequentially at [`Self::cadence`].
    pub sheet: XSheet,
    /// Drawn [`CelFrame`] artwork referenced by [`Self::sheet`].
    pub cels: Vec<CelFrame>,
    /// Optional animated stage-local transform track evaluated over shot-local frames.
    pub transform: KeyTrack<Transform2d>,
    /// Optional cadence quantization applied to [`Self::transform`] sampling.
    ///
    /// When `None`, the transform interpolates smoothly on 1s / sub-frames.
    pub transform_cadence: Option<Cadence>,
    /// Optional animated layer opacity track evaluated over shot-local frames (defaults to `1.0`).
    pub opacity: KeyTrack<f32>,
    /// Optional color tint blended into the layer's cels (`tint.a` controls blend strength).
    pub tint: Option<Color>,
    /// Optional trailing ghost afterimage configuration.
    pub afterimage: Option<AfterimageConfig>,
    /// Painter order within the shot (lower values draw first; ties preserve insertion order).
    pub z_order: i32,
}

impl LayerAnimation {
    /// Create an empty cel layer named `name` on [`ParallaxDepth::STAGE`] with
    /// [`Cadence::OnTwos`] and [`LoopMode::Once`].
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            depth: ParallaxDepth::STAGE,
            cadence: Cadence::OnTwos,
            loop_mode: LoopMode::Once,
            sheet: XSheet::new(),
            cels: Vec::new(),
            transform: KeyTrack::new(),
            transform_cadence: None,
            opacity: KeyTrack::new(),
            tint: None,
            afterimage: None,
            z_order: 0,
        }
    }

    /// Set the [`ParallaxDepth`] plane of this layer.
    pub const fn with_depth(mut self, depth: ParallaxDepth) -> Self {
        self.depth = depth;
        self
    }

    /// Set the cel-hold [`Cadence`] of this layer.
    pub const fn with_cadence(mut self, cadence: Cadence) -> Self {
        self.cadence = cadence;
        self
    }

    /// Set the [`LoopMode`] used when sampling cels and exposure sheets.
    pub const fn with_loop_mode(mut self, loop_mode: LoopMode) -> Self {
        self.loop_mode = loop_mode;
        self
    }

    /// Set the list of drawn [`CelFrame`]s for this layer.
    pub fn with_cels(mut self, cels: Vec<CelFrame>) -> Self {
        self.cels = cels;
        self
    }

    /// Set the [`XSheet`] controlling cel holds and blank exposures.
    pub fn with_sheet(mut self, sheet: XSheet) -> Self {
        self.sheet = sheet;
        self
    }

    /// Set the shot-local [`Transform2d`] keyframe track.
    pub fn with_transform_track(mut self, transform: KeyTrack<Transform2d>) -> Self {
        self.transform = transform;
        self
    }

    /// Quantize [`Self::transform`] sampling to `cadence` (`None` = smooth on 1s).
    pub const fn with_transform_cadence(mut self, cadence: Option<Cadence>) -> Self {
        self.transform_cadence = cadence;
        self
    }

    /// Set the shot-local opacity keyframe track.
    pub fn with_opacity_track(mut self, opacity: KeyTrack<f32>) -> Self {
        self.opacity = opacity;
        self
    }

    /// Apply a color tint to all cels painted by this layer.
    pub const fn with_tint(mut self, tint: Color) -> Self {
        self.tint = Some(tint);
        self
    }

    /// Enable spectral trailing afterimages using `afterimage`.
    pub const fn with_afterimage(mut self, afterimage: AfterimageConfig) -> Self {
        self.afterimage = Some(afterimage);
        self
    }

    /// Set the painter `z_order` (lower values draw first).
    pub const fn with_z_order(mut self, z_order: i32) -> Self {
        self.z_order = z_order;
        self
    }

    /// Sample the active cel index at `effective_frame` respecting [`Self::cadence`],
    /// [`Self::sheet`], and [`Self::loop_mode`].
    pub fn sample_cel_index(&self, effective_frame: f64) -> Option<usize> {
        if self.cels.is_empty() {
            return None;
        }
        let frame_idx = frame_floor_u64(effective_frame);
        if !self.sheet.is_empty() {
            let snapped = self.cadence.quantize(frame_idx);
            self.sheet
                .sample(snapped, self.loop_mode)
                .filter(|&idx| idx < self.cels.len())
        } else {
            let step = self.cadence.step_size();
            let drawing_index = frame_idx / step;
            let resolved =
                self.loop_mode
                    .resolve_frame(drawing_index, self.cels.len() as u64) as usize;
            (resolved < self.cels.len()).then_some(resolved)
        }
    }

    /// Sample the active [`CelFrame`] at `effective_frame`, if visible.
    pub fn sample_cel(&self, effective_frame: f64) -> Option<&CelFrame> {
        let idx = self.sample_cel_index(effective_frame)?;
        self.cels.get(idx)
    }

    /// Sample this layer's [`Transform2d`] at `effective_frame`, optionally
    /// snapped by [`Self::transform_cadence`].
    pub fn sample_transform(&self, effective_frame: f64) -> Transform2d {
        let query = match self.transform_cadence {
            Some(cadence) => cadence.quantize(frame_floor_u64(effective_frame)) as f64,
            None => effective_frame,
        };
        self.transform.sample_or(query, Transform2d::IDENTITY)
    }

    /// Sample this layer's clamped opacity in `0.0..=1.0` at `effective_frame`.
    pub fn sample_opacity(&self, effective_frame: f64) -> f32 {
        clamp01(self.opacity.sample_or(effective_frame, 1.0))
    }
}

/// Keyframed wrapper around [`TwoBoneIk`] whose target position and blend
/// weight animate over shot-local frames inside a [`RigLayer`].
#[derive(Clone, Debug, PartialEq)]
pub struct AnimatedTwoBoneIk {
    /// Upper limb bone (shoulder / hip).
    pub root: BoneId,
    /// Lower limb bone (forearm / shin) whose tip reaches [`Self::target`].
    pub mid: BoneId,
    /// Shot-local keyframe track driving the world-space IK target position.
    pub target: KeyTrack<Vec2>,
    /// Preferred bend direction at [`Self::mid`].
    pub bend: BendDirection,
    /// Shot-local blend weight track in `0.0..=1.0` (defaults to `1.0` when empty).
    pub weight: KeyTrack<f32>,
    /// Fraction of maximum reach (`(l1 + l2) * soft_limit`, default `0.995`)
    /// softening straight-limb hyperextension pop.
    pub soft_limit: f32,
}

impl AnimatedTwoBoneIk {
    /// Construct an animated 2-bone IK constraint with [`BendDirection::Clockwise`],
    /// full weight (`1.0`), and default `soft_limit` (`0.995`).
    pub fn new(root: BoneId, mid: BoneId, target: KeyTrack<Vec2>) -> Self {
        Self {
            root,
            mid,
            target,
            bend: BendDirection::Clockwise,
            weight: KeyTrack::new(),
            soft_limit: DEFAULT_ANIMATED_TWO_BONE_SOFT_LIMIT,
        }
    }

    /// Builder setting the preferred [`BendDirection`].
    #[inline]
    pub const fn with_bend(mut self, bend: BendDirection) -> Self {
        self.bend = bend;
        self
    }

    /// Builder setting the shot-local IK blend [`Self::weight`] track.
    pub fn with_weight_track(mut self, weight: KeyTrack<f32>) -> Self {
        self.weight = weight;
        self
    }

    /// Builder setting [`Self::soft_limit`] (clamped to `0.01..=1.0`).
    #[inline]
    pub fn with_soft_limit(mut self, soft_limit: f32) -> Self {
        self.soft_limit = if soft_limit.is_finite() {
            soft_limit.clamp(0.01, 1.0)
        } else {
            DEFAULT_ANIMATED_TWO_BONE_SOFT_LIMIT
        };
        self
    }

    /// Sample a concrete [`TwoBoneIk`] solver for `frame`.
    ///
    /// Returns `None` if [`Self::target`] is empty, `frame` is non-finite, or
    /// the sampled target is non-finite.
    pub fn sample_solver(&self, frame: f64) -> Option<TwoBoneIk> {
        let target = self.target.sample(frame)?;
        if !is_finite_vec2(target) {
            return None;
        }
        let weight = clamp01(self.weight.sample_or(frame, 1.0));
        Some(
            TwoBoneIk::new(self.root, self.mid, target)
                .with_bend(self.bend)
                .with_weight(weight)
                .with_soft_limit(self.soft_limit),
        )
    }
}

/// Keyframed wrapper around [`FabrikChain`] whose target, optional pole hint,
/// and blend weight animate over shot-local frames inside a [`RigLayer`].
#[derive(Clone, Debug, PartialEq)]
pub struct AnimatedFabrikChain {
    /// Contiguous root-to-tip bone chain (must contain at least 2 bones).
    pub bones: Vec<BoneId>,
    /// Shot-local keyframe track driving the world-space tip target position.
    pub target: KeyTrack<Vec2>,
    /// Maximum forward/backward FABRIK iterations (default `10`).
    pub iterations: u32,
    /// Convergence tolerance in stage units (default `0.5`).
    pub tolerance: f32,
    /// Optional animated world-space pole hint track breaking collinear symmetry.
    pub pole_hint: Option<KeyTrack<Vec2>>,
    /// Shot-local blend weight track in `0.0..=1.0` (defaults to `1.0` when empty).
    pub weight: KeyTrack<f32>,
}

impl AnimatedFabrikChain {
    /// Construct an animated FABRIK chain with `10` iterations, `0.5` unit
    /// tolerance, no pole hint, and full weight (`1.0`).
    pub fn new(bones: Vec<BoneId>, target: KeyTrack<Vec2>) -> Self {
        Self {
            bones,
            target,
            iterations: 10,
            tolerance: 0.5,
            pole_hint: None,
            weight: KeyTrack::new(),
        }
    }

    /// Builder setting maximum solver [`Self::iterations`].
    #[inline]
    pub const fn with_iterations(mut self, iterations: u32) -> Self {
        self.iterations = iterations;
        self
    }

    /// Builder setting convergence [`Self::tolerance`] in stage units.
    #[inline]
    pub fn with_tolerance(mut self, tolerance: f32) -> Self {
        self.tolerance = if tolerance.is_finite() {
            tolerance.max(1.0e-4)
        } else {
            0.5
        };
        self
    }

    /// Builder setting an animated world-space [`Self::pole_hint`] track.
    pub fn with_pole_hint(mut self, pole_hint: KeyTrack<Vec2>) -> Self {
        self.pole_hint = Some(pole_hint);
        self
    }

    /// Builder setting the shot-local IK blend [`Self::weight`] track.
    pub fn with_weight_track(mut self, weight: KeyTrack<f32>) -> Self {
        self.weight = weight;
        self
    }

    /// Sample a concrete [`FabrikChain`] solver for `frame`.
    ///
    /// Returns `None` if fewer than 2 bones are configured, [`Self::target`] is
    /// empty, `frame` is non-finite, or the sampled target is non-finite.
    pub fn sample_solver(&self, frame: f64) -> Option<FabrikChain> {
        if self.bones.len() < 2 {
            return None;
        }
        let target = self.target.sample(frame)?;
        if !is_finite_vec2(target) {
            return None;
        }
        let weight = clamp01(self.weight.sample_or(frame, 1.0));
        let mut solver = FabrikChain::new(self.bones.clone(), target)
            .with_iterations(self.iterations)
            .with_tolerance(self.tolerance)
            .with_weight(weight);
        if let Some(ref pole_track) = self.pole_hint {
            if let Some(pole) = pole_track.sample(frame) {
                if is_finite_vec2(pole) {
                    solver = solver.with_pole_hint(pole);
                }
            }
        }
        Some(solver)
    }
}

/// A single timed [`Lattice2d`] deformation cage keyframe on a [`LatticeTrack`].
#[derive(Clone, Debug, PartialEq)]
pub struct LatticeKey {
    /// Timeline position in shot-local frames.
    pub frame: f64,
    /// Authored free-form deformation cage at [`Self::frame`].
    pub lattice: Lattice2d,
    /// Outgoing easing curve toward the next keyframe.
    pub curve: Curve,
}

impl LatticeKey {
    /// Construct a lattice keyframe at `frame` with `lattice` and outgoing `curve`.
    #[inline]
    pub fn new(frame: f64, lattice: Lattice2d, curve: Curve) -> Self {
        Self {
            frame,
            lattice,
            curve,
        }
    }
}

/// Sorted animation track of [`Lattice2d`] cages smoothly blended with
/// [`Lattice2d::lerp`] for squash-and-stretch, shear smears, and impact bulges.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LatticeTrack {
    /// Keyframes ordered by ascending [`LatticeKey::frame`].
    pub keys: Vec<LatticeKey>,
}

impl LatticeTrack {
    /// Construct an empty lattice track.
    #[inline]
    pub fn new() -> Self {
        Self { keys: Vec::new() }
    }

    /// Builder inserting a keyframe at `frame` with `lattice` and outgoing `curve`.
    pub fn with_key(mut self, frame: f64, lattice: Lattice2d, curve: Curve) -> Self {
        self.push(LatticeKey::new(frame, lattice, curve));
        self
    }

    /// Insert a [`LatticeKey`] while maintaining ascending order by `frame`.
    ///
    /// Keyframes with non-finite `frame` coordinates are ignored.
    pub fn push(&mut self, key: LatticeKey) {
        if !key.frame.is_finite() {
            return;
        }
        let idx = self.keys.partition_point(|k| k.frame <= key.frame);
        self.keys.insert(idx, key);
    }

    /// Number of authored lattice keyframes in this track.
    #[inline]
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Returns `true` when this track contains no keyframes.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Sample the smoothly interpolated [`Lattice2d`] at continuous `frame`.
    ///
    /// Returns `None` if the track is empty or `frame` is non-finite. Clamps to
    /// the first/last keyframe outside the authored range.
    pub fn sample(&self, frame: f64) -> Option<Lattice2d> {
        if self.keys.is_empty() || !frame.is_finite() {
            return None;
        }
        let is_sorted = self
            .keys
            .windows(2)
            .all(|w| w[0].frame.is_finite() && w[1].frame.is_finite() && w[0].frame <= w[1].frame);
        if is_sorted {
            sample_sorted_lattice_keys(&self.keys, frame)
        } else {
            let mut sorted: Vec<LatticeKey> = self
                .keys
                .iter()
                .filter(|k| k.frame.is_finite())
                .cloned()
                .collect();
            if sorted.is_empty() {
                return None;
            }
            sorted.sort_by(|a, b| a.frame.total_cmp(&b.frame));
            sample_sorted_lattice_keys(&sorted, frame)
        }
    }
}

fn sample_sorted_lattice_keys(keys: &[LatticeKey], frame: f64) -> Option<Lattice2d> {
    if keys.is_empty() {
        return None;
    }
    if keys.len() == 1 || frame <= keys[0].frame {
        return Some(keys[0].lattice.clone());
    }
    let last = &keys[keys.len() - 1];
    if frame >= last.frame {
        return Some(last.lattice.clone());
    }

    let idx = keys.partition_point(|k| k.frame <= frame);
    if idx == 0 {
        return Some(keys[0].lattice.clone());
    }
    if idx >= keys.len() {
        return Some(last.lattice.clone());
    }

    let k0 = &keys[idx - 1];
    let k1 = &keys[idx];
    let span = k1.frame - k0.frame;
    if frame == k0.frame || !span.is_finite() || span <= 0.0 {
        return Some(k0.lattice.clone());
    }
    let u = ((frame - k0.frame) / span) as f32;
    let eased = k0.curve.eval(u);
    Some(k0.lattice.lerp(&k1.lattice, eased))
}

/// Expressive anime face rig attached to a head bone of a [`RigLayer`].
///
/// Defaults to [`Self::use_global_frame`] = `true` so a [`LipSyncTrack`]
/// generated from global [`SubtitleCue`] frame ranges stays locked in sync
/// with cutscene subtitles across shots.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceAttachment {
    /// Head (or skull) bone driving this face's world-space transform.
    pub bone: BoneId,
    /// Local transform offset in bone space positioning the nose bridge.
    pub local_offset: Transform2d,
    /// Expressive anime facial cel rig.
    pub rig: AnimeFaceRig,
    /// Optional viseme lip-sync track (when `None`, mouth remains [`crate::lipsync::Viseme::Closed`]).
    pub lip_sync: Option<LipSyncTrack>,
    /// Natural blink scheduler, explicit eye overrides, and eyebrow mood track.
    pub blinks: BlinkTrack,
    /// Painter depth order relative to the parent [`RigLayer`]'s slots and meshes.
    pub z_order: i32,
    /// Per-face opacity multiplier in `0.0..=1.0`.
    pub opacity: f32,
    /// When `true` (default), samples [`Self::lip_sync`] and [`Self::blinks`]
    /// using global cutscene frame numbers; when `false`, uses shot-local frames.
    pub use_global_frame: bool,
}

impl FaceAttachment {
    /// Attach `rig` to `bone` with identity offset, default [`BlinkTrack`],
    /// `z_order = 0`, full opacity (`1.0`), and global-frame lip-sync enabled.
    pub fn new(bone: BoneId, rig: AnimeFaceRig) -> Self {
        Self {
            bone,
            local_offset: Transform2d::IDENTITY,
            rig,
            lip_sync: None,
            blinks: BlinkTrack::default(),
            z_order: 0,
            opacity: 1.0,
            use_global_frame: true,
        }
    }

    /// Builder setting [`Self::local_offset`] in bone space.
    #[inline]
    pub const fn with_offset(mut self, local_offset: Transform2d) -> Self {
        self.local_offset = local_offset;
        self
    }

    /// Builder attaching a [`LipSyncTrack`].
    pub fn with_lip_sync(mut self, lip_sync: LipSyncTrack) -> Self {
        self.lip_sync = Some(lip_sync);
        self
    }

    /// Builder setting [`Self::blinks`].
    pub fn with_blinks(mut self, blinks: BlinkTrack) -> Self {
        self.blinks = blinks;
        self
    }

    /// Builder setting [`Self::z_order`] relative to sibling slots and meshes.
    #[inline]
    pub const fn with_z_order(mut self, z_order: i32) -> Self {
        self.z_order = z_order;
        self
    }

    /// Builder setting [`Self::opacity`] (clamped to `0.0..=1.0`).
    #[inline]
    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = clamp01(opacity);
        self
    }

    /// Builder toggling [`Self::use_global_frame`] (`true` = global timeline
    /// frames matching [`SubtitleCue`], `false` = shot-local frames).
    #[inline]
    pub const fn with_global_frame_sync(mut self, use_global_frame: bool) -> Self {
        self.use_global_frame = use_global_frame;
        self
    }

    /// Evaluate the active [`FacialExpression`] for `shot_frame` / `global_frame`.
    pub fn sample_expression(&self, shot_frame: f64, global_frame: u64) -> FacialExpression {
        let query_frame = if self.use_global_frame {
            global_frame
        } else {
            frame_floor_u64(shot_frame)
        };
        self.blinks
            .sample_expression(query_frame, self.lip_sync.as_ref())
    }
}

/// Complete animated 2D rigged character or prop layer composited inside a [`Shot`].
///
/// Combines a hierarchical [`Skeleton2d`], cadence-aware [`PoseTrack`],
/// animated 2-bone and FABRIK IK solvers, deterministic Verlet
/// [`SpringBoneChain`] secondary physics (hair, capes, scarves), rigid
/// [`RigSlot`] cutouts, linear-blend skinned [`MeshCel`] ribbons/grids with
/// optional [`LatticeTrack`] deformation, a head-attached [`FaceAttachment`],
/// optional animator [`OnionSkinConfig`] ghosts, and optional
/// [`SkeletonDebugStyle`] overlays.
#[derive(Clone, Debug)]
pub struct RigLayer {
    /// Human-readable layer name (e.g. `"hero_rig"`, `"boss_cape"`).
    pub name: String,
    /// Multi-plane 2.5D parallax depth response (defaults to [`ParallaxDepth::STAGE`]).
    pub depth: ParallaxDepth,
    /// Painter order within the shot (interleaved stably with [`Shot::layers`]).
    pub z_order: i32,
    /// Hierarchical 2D bone skeleton in bind/rest space.
    pub skeleton: Skeleton2d,
    /// Primary skeletal pose keyframe track (falls back to rest pose when empty).
    pub poses: PoseTrack,
    /// Animated analytic 2-bone IK constraints solved in insertion order.
    pub two_bone_iks: Vec<AnimatedTwoBoneIk>,
    /// Animated multi-bone FABRIK constraints solved after [`Self::two_bone_iks`].
    pub fabrik_chains: Vec<AnimatedFabrikChain>,
    /// Secondary-motion Verlet spring-bone chains rolled forward deterministically.
    pub spring_chains: Vec<SpringBoneChain>,
    /// Shot-local ambient wind gust vector track fed into [`Self::spring_chains`].
    pub wind: KeyTrack<Vec2>,
    /// Rigidly bone-attached cel cutout slots.
    pub slots: Vec<RigSlot>,
    /// Linear-blend skinned triangle meshes with deformed vector ink outlines.
    pub meshes: Vec<MeshCel>,
    /// Optional animated free-form [`Lattice2d`] cage applied to [`Self::meshes`].
    pub lattice: Option<LatticeTrack>,
    /// Optional expressive anime face rig attached to a head bone.
    pub face: Option<FaceAttachment>,
    /// Shot-local stage transform track applied to the entire rig (defaults to identity).
    pub transform: KeyTrack<Transform2d>,
    /// Shot-local master opacity track in `0.0..=1.0` (defaults to `1.0`).
    pub opacity: KeyTrack<f32>,
    /// Optional color tint blended into the live rig (`tint.a` controls blend strength).
    pub tint: Option<Color>,
    /// Optional past/future animator onion-skinning ghost configuration.
    pub onion_skin: Option<OnionSkinConfig>,
    /// Optional skeletal debug visualization drawn on top of the live rig.
    pub debug_skeleton: Option<SkeletonDebugStyle>,
}

impl RigLayer {
    /// Construct a new rigged character layer on [`ParallaxDepth::STAGE`] with
    /// `z_order = 0` and empty animation tracks.
    pub fn new(name: impl Into<String>, skeleton: Skeleton2d) -> Self {
        Self {
            name: name.into(),
            depth: ParallaxDepth::STAGE,
            z_order: 0,
            skeleton,
            poses: PoseTrack::new(),
            two_bone_iks: Vec::new(),
            fabrik_chains: Vec::new(),
            spring_chains: Vec::new(),
            wind: KeyTrack::new(),
            slots: Vec::new(),
            meshes: Vec::new(),
            lattice: None,
            face: None,
            transform: KeyTrack::new(),
            opacity: KeyTrack::new(),
            tint: None,
            onion_skin: None,
            debug_skeleton: None,
        }
    }

    /// Set the [`ParallaxDepth`] plane of this rig layer.
    #[inline]
    pub const fn with_depth(mut self, depth: ParallaxDepth) -> Self {
        self.depth = depth;
        self
    }

    /// Set the shot-level painter `z_order` (lower values draw first).
    #[inline]
    pub const fn with_z_order(mut self, z_order: i32) -> Self {
        self.z_order = z_order;
        self
    }

    /// Set the skeletal [`PoseTrack`].
    pub fn with_poses(mut self, poses: PoseTrack) -> Self {
        self.poses = poses;
        self
    }

    /// Append an [`AnimatedTwoBoneIk`] solver.
    pub fn with_two_bone_ik(mut self, ik: AnimatedTwoBoneIk) -> Self {
        self.two_bone_iks.push(ik);
        self
    }

    /// Append an [`AnimatedFabrikChain`] solver.
    pub fn with_fabrik_chain(mut self, chain: AnimatedFabrikChain) -> Self {
        self.fabrik_chains.push(chain);
        self
    }

    /// Append a secondary-motion [`SpringBoneChain`].
    pub fn with_spring_chain(mut self, chain: SpringBoneChain) -> Self {
        self.spring_chains.push(chain);
        self
    }

    /// Set the shot-local wind gust [`KeyTrack<Vec2>`] for [`Self::spring_chains`].
    pub fn with_wind(mut self, wind: KeyTrack<Vec2>) -> Self {
        self.wind = wind;
        self
    }

    /// Append a rigidly bone-attached [`RigSlot`].
    pub fn with_slot(mut self, slot: RigSlot) -> Self {
        self.slots.push(slot);
        self
    }

    /// Append a skinned [`MeshCel`].
    pub fn with_mesh(mut self, mesh: MeshCel) -> Self {
        self.meshes.push(mesh);
        self
    }

    /// Set the animated [`LatticeTrack`] deforming [`Self::meshes`].
    pub fn with_lattice(mut self, lattice: LatticeTrack) -> Self {
        self.lattice = Some(lattice);
        self
    }

    /// Attach a head-mounted [`FaceAttachment`].
    pub fn with_face(mut self, face: FaceAttachment) -> Self {
        self.face = Some(face);
        self
    }

    /// Set the shot-local stage [`Transform2d`] keyframe track.
    pub fn with_transform_track(mut self, transform: KeyTrack<Transform2d>) -> Self {
        self.transform = transform;
        self
    }

    /// Set the shot-local opacity keyframe track.
    pub fn with_opacity_track(mut self, opacity: KeyTrack<f32>) -> Self {
        self.opacity = opacity;
        self
    }

    /// Apply a color tint to the live rig pass.
    #[inline]
    pub const fn with_tint(mut self, tint: Color) -> Self {
        self.tint = Some(tint);
        self
    }

    /// Enable animator onion-skinning ghost overlays.
    #[inline]
    pub const fn with_onion_skin(mut self, onion_skin: OnionSkinConfig) -> Self {
        self.onion_skin = Some(onion_skin);
        self
    }

    /// Enable skeletal bone/joint/IK debug overlays on top of the live rig.
    #[inline]
    pub const fn with_debug_skeleton(mut self, debug_skeleton: SkeletonDebugStyle) -> Self {
        self.debug_skeleton = Some(debug_skeleton);
        self
    }

    /// Sample this rig layer's stage [`Transform2d`] at `shot_frame`.
    pub fn sample_transform(&self, shot_frame: f64) -> Transform2d {
        self.transform.sample_or(shot_frame, Transform2d::IDENTITY)
    }

    /// Sample this rig layer's clamped opacity in `0.0..=1.0` at `shot_frame`.
    pub fn sample_opacity(&self, shot_frame: f64) -> f32 {
        clamp01(self.opacity.sample_or(shot_frame, 1.0))
    }

    /// Deterministically evaluate the posed skeleton, world bone transforms, and
    /// active skeleton-space IK targets at `shot_frame` and `fps`.
    ///
    /// Evaluation pipeline:
    /// 1. Sample base pose from [`Self::poses`] (falling back to rest pose).
    /// 2. Solve all active [`Self::two_bone_iks`] and [`Self::fabrik_chains`].
    /// 3. Deterministically roll forward all [`Self::spring_chains`] using
    ///    `dt = 1.0 / fps.max(1.0)` and [`Self::wind`] (bounded to at most
    ///    600 frames for fast scrubbing).
    /// 4. Evaluate forward kinematics via [`Skeleton2d::evaluate_world`].
    pub fn evaluate(&self, shot_frame: f64, fps: f64) -> (Pose2d, Vec<BoneWorld>, Vec<Vec2>) {
        let clamped_frame = if shot_frame.is_finite() {
            shot_frame.max(0.0)
        } else {
            0.0
        };
        let (mut final_pose, ik_targets) = self.evaluate_kinematic(clamped_frame);

        if !self.spring_chains.is_empty() && !self.skeleton.is_empty() {
            let safe_fps = if fps.is_finite() && fps > 0.0 {
                fps.max(1.0)
            } else {
                24.0
            };
            let dt = (1.0 / safe_fps) as f32;
            let target_step = frame_floor_u64(clamped_frame);
            let start_step = target_step.saturating_sub(MAX_SPRING_ROLLFORWARD_STEPS);
            let frac = (clamped_frame - target_step as f64).clamp(0.0, 1.0);

            let (start_pose, _) = self.evaluate_kinematic(start_step as f64);
            let mut states: Vec<SpringBoneState> = self
                .spring_chains
                .iter()
                .map(|chain| SpringBoneState::from_pose(chain, &self.skeleton, &start_pose))
                .collect();

            let mut last_step_pose = start_pose;
            for step in (start_step + 1)..=target_step {
                let step_f = step as f64;
                let (mut step_pose, _) = self.evaluate_kinematic(step_f);
                let gust = self.wind.sample_or(step_f, Vec2::ZERO);
                for (chain, state) in self.spring_chains.iter().zip(states.iter_mut()) {
                    chain.step(state, &self.skeleton, &mut step_pose, dt, gust);
                }
                last_step_pose = step_pose;
            }

            if frac > 1.0e-5 {
                let gust = self.wind.sample_or(clamped_frame, Vec2::ZERO);
                let sub_dt = dt * (frac as f32);
                for (chain, state) in self.spring_chains.iter().zip(states.iter_mut()) {
                    chain.step(state, &self.skeleton, &mut final_pose, sub_dt, gust);
                }
            } else if target_step > start_step {
                final_pose = last_step_pose;
            }
        }

        let world_bones = self.skeleton.evaluate_world(&final_pose);
        (final_pose, world_bones, ik_targets)
    }

    /// Paint this rigged character layer (optional onion-skinning ghosts,
    /// z-order interleaved slots/meshes/face, and optional skeleton debug
    /// overlay) onto `canvas`.
    pub fn paint(
        &self,
        shot_frame: f64,
        global_frame: u64,
        fps: f64,
        shot_duration_frames: u64,
        canvas: &mut Canvas,
        reduced_motion: bool,
    ) {
        let master_opacity = self.sample_opacity(shot_frame);
        if master_opacity <= 0.0 {
            return;
        }

        let rest_world = if self.meshes.is_empty() {
            Vec::new()
        } else {
            self.skeleton.evaluate_rest_world()
        };

        // 1. Optional past & future onion-skinning ghost passes (fast kinematic evaluation).
        if !reduced_motion {
            if let Some(ref onion_cfg) = self.onion_skin {
                let max_frame = (shot_duration_frames > 0)
                    .then_some(shot_duration_frames.saturating_sub(1) as f64);
                for ghost in onion_samples(onion_cfg, shot_frame, max_frame) {
                    let ghost_opacity = clamp01(ghost.alpha * master_opacity);
                    if ghost_opacity <= 0.0 {
                        continue;
                    }
                    let ghost_xform = self.sample_transform(ghost.frame);
                    if !is_finite_transform(ghost_xform) {
                        continue;
                    }
                    let (ghost_pose, _) = self.evaluate_kinematic(ghost.frame);
                    let ghost_world = self.skeleton.evaluate_world(&ghost_pose);
                    let ghost_lattice = self.lattice.as_ref().and_then(|l| l.sample(ghost.frame));
                    let ghost_global = shift_global_frame(global_frame, shot_frame, ghost.frame);

                    let affine = ghost_xform.to_affine();
                    let pushed = affine != Affine::IDENTITY;
                    if pushed {
                        canvas.push_transform(affine);
                    }
                    self.paint_rig_items(
                        &rest_world,
                        &ghost_world,
                        ghost_lattice.as_ref(),
                        ghost.frame,
                        ghost_global,
                        canvas,
                        ghost_opacity,
                        Some(ghost.tint),
                    );
                    if pushed {
                        canvas.pop_transform();
                    }
                }
            }
        }

        // 2. Live rig pass (full IK + deterministic Verlet spring-bone physics).
        let live_xform = self.sample_transform(shot_frame);
        if !is_finite_transform(live_xform) {
            return;
        }
        let (_pose, world_bones, ik_targets) = self.evaluate(shot_frame, fps);
        let live_lattice = self.lattice.as_ref().and_then(|l| l.sample(shot_frame));

        let live_affine = live_xform.to_affine();
        let pushed_live = live_affine != Affine::IDENTITY;
        if pushed_live {
            canvas.push_transform(live_affine);
        }

        self.paint_rig_items(
            &rest_world,
            &world_bones,
            live_lattice.as_ref(),
            shot_frame,
            global_frame,
            canvas,
            master_opacity,
            self.tint,
        );

        // 3. Optional skeleton & IK debug overlay painted over the live character.
        if let Some(ref style) = self.debug_skeleton {
            paint_skeleton_debug(&self.skeleton, &world_bones, &ik_targets, style, canvas);
        }

        if pushed_live {
            canvas.pop_transform();
        }
    }

    /// Evaluate base pose + all active IK solvers at `shot_frame` without running
    /// spring-bone roll-forward.
    fn evaluate_kinematic(&self, shot_frame: f64) -> (Pose2d, Vec<Vec2>) {
        let mut pose = self
            .poses
            .sample(shot_frame)
            .unwrap_or_else(|| self.skeleton.rest_pose());
        if pose.locals.len() < self.skeleton.len() {
            let start = pose.locals.len();
            pose.locals
                .extend(self.skeleton.bones()[start..].iter().map(|b| b.rest));
        }

        let mut ik_targets = Vec::with_capacity(self.two_bone_iks.len() + self.fabrik_chains.len());
        for ik in &self.two_bone_iks {
            if let Some(solver) = ik.sample_solver(shot_frame) {
                if solver.weight > 0.0 && solver.solve(&self.skeleton, &mut pose) {
                    ik_targets.push(solver.target);
                }
            }
        }
        for chain in &self.fabrik_chains {
            if let Some(solver) = chain.sample_solver(shot_frame) {
                if solver.weight > 0.0 && solver.solve(&self.skeleton, &mut pose) {
                    ik_targets.push(solver.target);
                }
            }
        }

        (pose, ik_targets)
    }

    /// Composite all slots, skinned meshes, and optional face attachment in
    /// unified stable ascending `z_order`.
    #[allow(clippy::too_many_arguments)]
    fn paint_rig_items(
        &self,
        rest_world: &[BoneWorld],
        world_bones: &[BoneWorld],
        lattice: Option<&Lattice2d>,
        shot_frame: f64,
        global_frame: u64,
        canvas: &mut Canvas,
        opacity: f32,
        tint: Option<Color>,
    ) {
        enum DrawItem {
            Slot(usize),
            Mesh(usize),
            Face,
        }

        let count = self.slots.len() + self.meshes.len() + usize::from(self.face.is_some());
        if count == 0 {
            return;
        }

        let mut items: Vec<(i32, DrawItem)> = Vec::with_capacity(count);
        for (idx, slot) in self.slots.iter().enumerate() {
            items.push((slot.z_order, DrawItem::Slot(idx)));
        }
        for (idx, mesh) in self.meshes.iter().enumerate() {
            items.push((mesh.z_order, DrawItem::Mesh(idx)));
        }
        if let Some(ref face) = self.face {
            items.push((face.z_order, DrawItem::Face));
        }
        items.sort_by_key(|&(z, _)| z);

        for (_, item) in items {
            match item {
                DrawItem::Slot(idx) => {
                    let slot = &self.slots[idx];
                    let Some(bone) = world_bones.get(slot.bone.0) else {
                        continue;
                    };
                    let slot_opacity = clamp01(slot.opacity) * opacity;
                    if slot_opacity <= 0.0
                        || slot.cel.shapes.is_empty()
                        || !is_finite_transform(slot.local_offset)
                    {
                        continue;
                    }
                    let affine = slot.local_offset.to_affine().then(bone.affine);
                    let pushed = affine != Affine::IDENTITY;
                    if pushed {
                        canvas.push_transform(affine);
                    }
                    slot.cel.paint(canvas, slot_opacity, tint);
                    if pushed {
                        canvas.pop_transform();
                    }
                }
                DrawItem::Mesh(idx) => {
                    self.meshes[idx].paint_skinned(
                        rest_world,
                        world_bones,
                        lattice,
                        canvas,
                        opacity,
                        tint,
                    );
                }
                DrawItem::Face => {
                    let Some(ref face) = self.face else {
                        continue;
                    };
                    let Some(bone) = world_bones.get(face.bone.0) else {
                        continue;
                    };
                    let face_opacity = clamp01(face.opacity) * opacity;
                    if face_opacity <= 0.0 || !is_finite_transform(face.local_offset) {
                        continue;
                    }
                    let expr = face.sample_expression(shot_frame, global_frame);
                    let affine = face.local_offset.to_affine().then(bone.affine);
                    let pushed = affine != Affine::IDENTITY;
                    if pushed {
                        canvas.push_transform(affine);
                    }
                    face.rig.paint(expr, canvas, face_opacity, tint);
                    if pushed {
                        canvas.pop_transform();
                    }
                }
            }
        }
    }
}

/// Timed manga/anime speedline FX clip inside a [`Shot`].
#[derive(Clone, Debug)]
pub struct SpeedLineClip {
    /// Shot-local frame at which the speedlines become active (inclusive).
    pub start_frame: f64,
    /// Shot-local frame at which the speedlines end (exclusive).
    pub end_frame: f64,
    /// Speedline geometry and visual style.
    pub lines: SpeedLines,
    /// Cadence at which speedline phase refreshes (e.g. [`Cadence::OnTwos`]).
    pub cadence: Cadence,
    /// Shot-local intensity keyframe track (empty defaults to `1.0`).
    pub intensity: KeyTrack<f32>,
    /// When `true`, anchored to screen space (ignoring camera pan/zoom/roll/shake).
    pub screen_space: bool,
}

impl SpeedLineClip {
    /// Construct a speedline clip active over `[start_frame, end_frame)` on 2s in screen space.
    pub fn new(start_frame: f64, end_frame: f64, lines: SpeedLines) -> Self {
        Self {
            start_frame,
            end_frame,
            lines,
            cadence: Cadence::OnTwos,
            intensity: KeyTrack::new(),
            screen_space: true,
        }
    }

    /// Override the refresh [`Cadence`] of the speedlines.
    pub const fn with_cadence(mut self, cadence: Cadence) -> Self {
        self.cadence = cadence;
        self
    }

    /// Set the shot-local intensity track.
    pub fn with_intensity(mut self, intensity: KeyTrack<f32>) -> Self {
        self.intensity = intensity;
        self
    }

    /// Set whether the speedlines are locked to screen space (`true`) or follow the stage camera (`false`).
    pub const fn with_screen_space(mut self, screen_space: bool) -> Self {
        self.screen_space = screen_space;
        self
    }

    /// Returns `true` when `frame` falls inside `[start_frame, end_frame)`.
    #[inline]
    pub fn is_active(&self, frame: f64) -> bool {
        frame.is_finite()
            && self.start_frame.is_finite()
            && self.end_frame.is_finite()
            && frame >= self.start_frame
            && frame < self.end_frame
    }
}

/// Timed sword or energy slash ribbon FX clip inside a [`Shot`].
#[derive(Clone, Debug)]
pub struct SlashClip {
    /// Shot-local frame at which the slash starts (inclusive).
    pub start_frame: f64,
    /// Shot-local frame at which the slash ends (exclusive).
    pub end_frame: f64,
    /// Curved slash ribbon geometry and colors.
    pub ribbon: SlashRibbon,
    /// Fraction of the clip's tail (`0.0..=1.0`) over which the ribbon fades to zero.
    pub fade_tail_ratio: f32,
    /// Parallax plane on which the slash is composited.
    pub depth: ParallaxDepth,
}

impl SlashClip {
    /// Construct a slash clip over `[start_frame, end_frame)` on [`ParallaxDepth::STAGE`].
    pub fn new(start_frame: f64, end_frame: f64, ribbon: SlashRibbon) -> Self {
        Self {
            start_frame,
            end_frame,
            ribbon,
            fade_tail_ratio: 0.35,
            depth: ParallaxDepth::STAGE,
        }
    }

    /// Set the trailing fade-out ratio (`0.0..=1.0`).
    pub fn with_fade_tail_ratio(mut self, ratio: f32) -> Self {
        self.fade_tail_ratio = clamp01(ratio);
        self
    }

    /// Set the [`ParallaxDepth`] plane of this slash clip.
    pub const fn with_depth(mut self, depth: ParallaxDepth) -> Self {
        self.depth = depth;
        self
    }

    /// Returns `true` when `frame` falls inside `[start_frame, end_frame)`.
    #[inline]
    pub fn is_active(&self, frame: f64) -> bool {
        frame.is_finite()
            && self.start_frame.is_finite()
            && self.end_frame.is_finite()
            && self.end_frame > self.start_frame
            && frame >= self.start_frame
            && frame < self.end_frame
    }
}

/// Timed curved sakuga smear arc FX clip inside a [`Shot`].
#[derive(Clone, Debug)]
pub struct SmearClip {
    /// Shot-local frame at which the smear appears (inclusive).
    pub start_frame: f64,
    /// Shot-local frame at which the smear disappears (exclusive).
    pub end_frame: f64,
    /// Curved multi-band smear geometry.
    pub smear: SmearArc,
    /// Shot-local opacity keyframe track (empty defaults to `1.0`).
    pub opacity: KeyTrack<f32>,
    /// Parallax plane on which the smear is composited.
    pub depth: ParallaxDepth,
}

impl SmearClip {
    /// Construct a smear clip over `[start_frame, end_frame)` on [`ParallaxDepth::STAGE`].
    pub fn new(start_frame: f64, end_frame: f64, smear: SmearArc) -> Self {
        Self {
            start_frame,
            end_frame,
            smear,
            opacity: KeyTrack::new(),
            depth: ParallaxDepth::STAGE,
        }
    }

    /// Set the shot-local opacity keyframe track.
    pub fn with_opacity(mut self, opacity: KeyTrack<f32>) -> Self {
        self.opacity = opacity;
        self
    }

    /// Set the [`ParallaxDepth`] plane of this smear clip.
    pub const fn with_depth(mut self, depth: ParallaxDepth) -> Self {
        self.depth = depth;
        self
    }

    /// Returns `true` when `frame` falls inside `[start_frame, end_frame)`.
    #[inline]
    pub fn is_active(&self, frame: f64) -> bool {
        frame.is_finite()
            && self.start_frame.is_finite()
            && self.end_frame.is_finite()
            && frame >= self.start_frame
            && frame < self.end_frame
    }
}

/// Timed 1–2 frame high-contrast sakuga impact flash inside a [`Shot`].
///
/// Evaluated against raw shot-local frames so polarity alternation fires crisply
/// even while a concurrent [`HitStop`] holds story animation frozen.
#[derive(Clone, Copy, Debug)]
pub struct ImpactClip {
    /// Raw shot-local frame index at which the impact flash begins (inclusive).
    pub start_frame: u64,
    /// Number of raw shot-local frames the impact flash remains active.
    pub duration_frames: u32,
    /// Impact burst geometry and base polarity.
    pub impact: ImpactFrame,
    /// When `true`, flips [`ImpactPolarity`] on consecutive odd frames for an
    /// authentic 2-frame anime black/white inversion flash.
    pub polarity_alternate: bool,
}

impl ImpactClip {
    /// Construct an impact clip starting at `start_frame` lasting `duration_frames`
    /// with polarity alternation enabled.
    pub const fn new(start_frame: u64, duration_frames: u32, impact: ImpactFrame) -> Self {
        Self {
            start_frame,
            duration_frames,
            impact,
            polarity_alternate: true,
        }
    }

    /// Toggle frame-by-frame polarity alternation.
    pub const fn with_polarity_alternate(mut self, alternate: bool) -> Self {
        self.polarity_alternate = alternate;
        self
    }

    /// Evaluate the active [`ImpactFrame`] (with polarity flipped on odd offsets
    /// when [`Self::polarity_alternate`] is enabled) at raw shot-local `frame_idx`.
    pub fn active_impact(&self, frame_idx: u64) -> Option<ImpactFrame> {
        if self.duration_frames == 0 || frame_idx < self.start_frame {
            return None;
        }
        let offset = frame_idx - self.start_frame;
        if offset >= u64::from(self.duration_frames) {
            return None;
        }
        let mut frame = self.impact;
        if self.polarity_alternate && (offset % 2) == 1 {
            frame.polarity = invert_polarity(frame.polarity);
        }
        Some(frame)
    }
}

/// A single authored camera cut / shot within a [`Cutscene`].
#[derive(Clone, Debug)]
pub struct Shot {
    /// Human-readable shot name emitted in [`FiredCue::ShotChanged`].
    pub name: String,
    /// Duration of this shot in timeline frames (always `>= 1`).
    pub duration_frames: u64,
    /// Solid sky or backdrop clear color painted across the viewport first.
    pub background: Color,
    /// Camera motion evaluated over normalized shot progress `0.0..=1.0`.
    pub camera: CameraMotion,
    /// Optional per-shot [`Letterbox`] override; falls back to [`Cutscene::letterbox`].
    pub letterbox: Option<Letterbox>,
    /// Impact freeze-frame windows active within this shot.
    pub hit_stops: Vec<HitStop>,
    /// Monotonic playback time-remapping curve for slow-motion or speed-ramps.
    pub time_remap: TimeRemap,
    /// Frame-indexed deterministic camera shake impulses.
    pub shakes: Vec<ShakeImpulse>,
    /// Animated cel layers interleaved stably by `z_order` with [`Self::rig_layers`].
    pub layers: Vec<LayerAnimation>,
    /// Animated 2D rigged character and prop layers interleaved stably by `z_order`
    /// with [`Self::layers`].
    pub rig_layers: Vec<RigLayer>,
    /// Timed speedline FX clips.
    pub speed_lines: Vec<SpeedLineClip>,
    /// Timed slash ribbon FX clips.
    pub slashes: Vec<SlashClip>,
    /// Timed curved smear arc FX clips.
    pub smears: Vec<SmearClip>,
    /// Timed high-contrast impact frame flashes.
    pub impacts: Vec<ImpactClip>,
    /// Transition overlay opening this shot (`progress` sweeps `0.5 -> 1.0`).
    pub transition_in: ShotTransition,
    /// Transition overlay closing this shot (`progress` sweeps `0.0 -> 0.5`).
    pub transition_out: ShotTransition,
    /// Keyframed GPU anime post-processing track evaluated over raw shot-local frames.
    pub post_fx: AnimePostTrack,
    /// Keyframed GPU procedural anime VFX track evaluated over raw shot-local frames.
    pub vfx: AnimeVfxTrack,
}

impl Shot {
    /// Construct a shot with `name` and `duration_frames` (clamped to at least `1`).
    ///
    /// Defaults to a dark navy backdrop and a static camera centered on the
    /// standard `1280 x 720` stage (`(640, 360)`).
    pub fn new(name: impl Into<String>, duration_frames: u64) -> Self {
        Self {
            name: name.into(),
            duration_frames: duration_frames.max(1),
            background: crate::style::STAGE_BACKDROP,
            camera: CameraMotion::Static(CameraPose::at(Vec2::new(640.0, 360.0))),
            letterbox: None,
            hit_stops: Vec::new(),
            time_remap: TimeRemap::identity(),
            shakes: Vec::new(),
            layers: Vec::new(),
            rig_layers: Vec::new(),
            speed_lines: Vec::new(),
            slashes: Vec::new(),
            smears: Vec::new(),
            impacts: Vec::new(),
            transition_in: ShotTransition::Cut,
            transition_out: ShotTransition::Cut,
            post_fx: AnimePostTrack::new(),
            vfx: AnimeVfxTrack::new(),
        }
    }

    /// Set the backdrop clear color for this shot.
    pub const fn with_background(mut self, background: Color) -> Self {
        self.background = background;
        self
    }

    /// Set the [`CameraMotion`] for this shot.
    pub fn with_camera(mut self, camera: CameraMotion) -> Self {
        self.camera = camera;
        self
    }

    /// Override the [`Cutscene::letterbox`] framing for this shot.
    pub const fn with_letterbox(mut self, letterbox: Letterbox) -> Self {
        self.letterbox = Some(letterbox);
        self
    }

    /// Add an animated cel [`LayerAnimation`] to this shot.
    pub fn with_layer(mut self, layer: LayerAnimation) -> Self {
        self.layers.push(layer);
        self
    }

    /// Add an animated 2D rigged [`RigLayer`] to this shot.
    pub fn with_rig_layer(mut self, layer: RigLayer) -> Self {
        self.rig_layers.push(layer);
        self
    }

    /// Add a [`HitStop`] impact freeze-frame to this shot.
    pub fn with_hit_stop(mut self, hit_stop: HitStop) -> Self {
        self.hit_stops.push(hit_stop);
        self
    }

    /// Set the [`TimeRemap`] curve for this shot.
    pub fn with_time_remap(mut self, time_remap: TimeRemap) -> Self {
        self.time_remap = time_remap;
        self
    }

    /// Add a deterministic [`ShakeImpulse`] to this shot.
    pub fn with_shake(mut self, shake: ShakeImpulse) -> Self {
        self.shakes.push(shake);
        self
    }

    /// Add a timed [`SpeedLineClip`] to this shot.
    pub fn with_speed_lines(mut self, clip: SpeedLineClip) -> Self {
        self.speed_lines.push(clip);
        self
    }

    /// Add a timed [`SlashClip`] to this shot.
    pub fn with_slash(mut self, clip: SlashClip) -> Self {
        self.slashes.push(clip);
        self
    }

    /// Add a timed [`SmearClip`] to this shot.
    pub fn with_smear(mut self, clip: SmearClip) -> Self {
        self.smears.push(clip);
        self
    }

    /// Add a timed [`ImpactClip`] to this shot.
    pub fn with_impact(mut self, clip: ImpactClip) -> Self {
        self.impacts.push(clip);
        self
    }

    /// Set the opening [`ShotTransition`] overlay for this shot.
    pub const fn with_transition_in(mut self, transition: ShotTransition) -> Self {
        self.transition_in = transition;
        self
    }

    /// Set the closing [`ShotTransition`] overlay for this shot.
    pub const fn with_transition_out(mut self, transition: ShotTransition) -> Self {
        self.transition_out = transition;
        self
    }

    /// Set the keyframed [`AnimePostTrack`] driving this shot's post-processing pass.
    pub fn with_post_fx(mut self, track: AnimePostTrack) -> Self {
        self.post_fx = track;
        self
    }

    /// Set the keyframed [`AnimeVfxTrack`] driving this shot's procedural VFX overlay pass.
    pub fn with_vfx(mut self, track: AnimeVfxTrack) -> Self {
        self.vfx = track;
        self
    }
}

/// Resolved location of a global timeline frame inside a [`Cutscene`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShotLocation {
    /// Zero-based index of the active shot in [`Cutscene::shots`].
    pub shot_index: usize,
    /// Global timeline frame where this shot begins.
    pub shot_start_frame: u64,
    /// Continuous frame offset relative to the start of this shot.
    pub local_frame: f64,
}

/// Complete multi-shot anime cutscene definition with timeline tracks.
#[derive(Clone, Debug)]
pub struct Cutscene {
    /// Human-readable cutscene title or identifier.
    pub name: String,
    /// Rational timeline frame rate (defaults to [`FrameRate::FPS_24`]).
    pub frame_rate: FrameRate,
    /// Virtual stage dimensions in logical units (defaults to `1280 x 720`).
    pub stage_size: Vec2,
    /// Aspect-preserving viewport fit mode (defaults to [`FitMode::Contain`]).
    pub fit: FitMode,
    /// Default letterbox framing bars (defaults to [`Letterbox::CINEMASCOPE`]).
    pub letterbox: Letterbox,
    /// Global playback boundary behavior (defaults to [`LoopMode::Once`]).
    pub loop_mode: LoopMode,
    /// Ordered sequence of shots comprising the cutscene.
    pub shots: Vec<Shot>,
    /// Timed subtitle and title-card cues across the cutscene.
    pub subtitles: SubtitleTrack,
    /// Frame-accurate audio and SFX trigger cues across the cutscene.
    pub audio: AudioTrack,
    /// Frame-accurate application event cues across the cutscene.
    pub events: EventTrack,
}

impl Cutscene {
    /// Construct an empty cutscene with anime cinema defaults (`24 fps`,
    /// `1280 x 720` stage, [`FitMode::Contain`], [`Letterbox::CINEMASCOPE`],
    /// [`LoopMode::Once`]).
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            frame_rate: FrameRate::FPS_24,
            stage_size: Vec2::new(1280.0, 720.0),
            fit: FitMode::Contain,
            letterbox: Letterbox::CINEMASCOPE,
            loop_mode: LoopMode::Once,
            shots: Vec::new(),
            subtitles: SubtitleTrack::new(),
            audio: AudioTrack::new(),
            events: EventTrack::new(),
        }
    }

    /// Set the rational [`FrameRate`].
    pub const fn with_frame_rate(mut self, frame_rate: FrameRate) -> Self {
        self.frame_rate = frame_rate;
        self
    }

    /// Set the virtual stage dimensions in logical units.
    pub const fn with_stage_size(mut self, stage_size: Vec2) -> Self {
        self.stage_size = stage_size;
        self
    }

    /// Set the [`FitMode`] mapping the virtual stage into the viewport.
    pub const fn with_fit(mut self, fit: FitMode) -> Self {
        self.fit = fit;
        self
    }

    /// Set the default [`Letterbox`] framing bars.
    pub const fn with_letterbox(mut self, letterbox: Letterbox) -> Self {
        self.letterbox = letterbox;
        self
    }

    /// Set the cutscene-wide [`LoopMode`].
    pub const fn with_loop_mode(mut self, loop_mode: LoopMode) -> Self {
        self.loop_mode = loop_mode;
        self
    }

    /// Append a [`Shot`] to the cutscene timeline.
    pub fn add_shot(mut self, shot: Shot) -> Self {
        self.shots.push(shot);
        self
    }

    /// Append a [`SubtitleCue`] to [`Self::subtitles`].
    pub fn add_subtitle(mut self, cue: SubtitleCue) -> Self {
        self.subtitles.push(cue);
        self
    }

    /// Append an [`AudioCue`] to [`Self::audio`].
    pub fn add_audio(mut self, cue: AudioCue) -> Self {
        self.audio.push(cue);
        self
    }

    /// Append an [`EventCue`] to [`Self::events`].
    pub fn add_event(mut self, cue: EventCue) -> Self {
        self.events.push(cue);
        self
    }

    /// Total duration of all shots combined in timeline frames (`0` when empty).
    pub fn total_frames(&self) -> u64 {
        self.shots.iter().fold(0u64, |acc, shot| {
            acc.saturating_add(shot.duration_frames.max(1))
        })
    }

    /// Total duration of the cutscene in seconds at [`Self::frame_rate`].
    pub fn duration_secs(&self) -> f64 {
        self.frame_rate.frame_to_secs(self.total_frames())
    }

    /// Locate which [`Shot`] owns `global_frame` and compute its shot-local frame offset.
    ///
    /// Returns `None` if [`Self::shots`] is empty or `global_frame` is non-finite.
    /// Negative frames clamp to `0.0`; frames at or beyond [`Self::total_frames`]
    /// clamp to the final frame of the last shot.
    pub fn locate_shot(&self, global_frame: f64) -> Option<ShotLocation> {
        if self.shots.is_empty() || !global_frame.is_finite() {
            return None;
        }
        let frame = global_frame.max(0.0);
        let mut cursor = 0u64;
        for (shot_index, shot) in self.shots.iter().enumerate() {
            let dur = shot.duration_frames.max(1);
            let next = cursor.saturating_add(dur);
            if frame + FRAME_SNAP_EPS < next as f64 {
                return Some(ShotLocation {
                    shot_index,
                    shot_start_frame: cursor,
                    local_frame: (frame - cursor as f64).max(0.0),
                });
            }
            cursor = next;
        }

        let last_index = self.shots.len() - 1;
        let last_dur = self.shots[last_index].duration_frames.max(1);
        let last_start = cursor.saturating_sub(last_dur);
        Some(ShotLocation {
            shot_index: last_index,
            shot_start_frame: last_start,
            local_frame: last_dur.saturating_sub(1) as f64,
        })
    }
}

/// Transport state of a [`CutscenePlayer`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlaybackState {
    /// Actively advancing timeline frames on [`CutscenePlayer::step`].
    #[default]
    Playing,
    /// Frozen at the current timestamp until [`CutscenePlayer::play`] is called.
    Paused,
    /// Reached the end of a [`LoopMode::Once`] cutscene.
    Finished,
}

/// Evaluated snapshot of a [`CutscenePlayer`] at its current timestamp.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameSample {
    /// Continuous global timeline frame resolved under [`Cutscene::loop_mode`].
    pub global_frame: f64,
    /// Discrete global timeline frame index in `0..total_frames`.
    pub global_frame_index: u64,
    /// Zero-based index of the currently active shot.
    pub shot_index: usize,
    /// Name of the currently active shot.
    pub shot_name: String,
    /// Continuous raw shot-local frame before hit-stop and time-remap.
    pub shot_local_frame: f64,
    /// Effective story shot-local frame after hit-stops and [`TimeRemap`].
    pub effective_shot_frame: f64,
    /// `true` when an impact [`HitStop`] is currently freezing story time.
    pub hit_stop_active: bool,
    /// Evaluated camera pose for the active shot.
    pub camera_pose: CameraPose,
    /// Evaluated deterministic camera shake offset (zeroed under `reduced_motion`).
    pub camera_shake: ShakeOffset,
    /// Effective letterbox framing bars for the active shot.
    pub letterbox: Letterbox,
    /// Currently active [`SubtitleCue`] at [`Self::global_frame_index`], if any.
    pub active_subtitle: Option<SubtitleCue>,
    /// Evaluated anime GPU post-processing parameters for the active shot.
    pub post_fx: AnimePostParams,
    /// Evaluated procedural anime GPU VFX parameters for the active shot.
    pub vfx: AnimeVfxParams,
}

/// Deterministic playback engine for an [`Arc<Cutscene>`].
///
/// Cheap to [`Clone`] because the authored [`Cutscene`] is reference-counted,
/// making it straightforward to share snapshots with a [`rndr_paint::CanvasPainter`].
#[derive(Clone, Debug)]
pub struct CutscenePlayer {
    cutscene: Arc<Cutscene>,
    elapsed_secs: f64,
    playback_rate: f64,
    state: PlaybackState,
    last_fired_frame: Option<u64>,
    last_shot_index: Option<usize>,
}

impl CutscenePlayer {
    /// Create a new player at `t = 0.0` in [`PlaybackState::Playing`] (or
    /// [`PlaybackState::Finished`] if the cutscene has zero shots).
    pub fn new(cutscene: Arc<Cutscene>) -> Self {
        let state = if cutscene.total_frames() == 0 {
            PlaybackState::Finished
        } else {
            PlaybackState::Playing
        };
        Self {
            cutscene,
            elapsed_secs: 0.0,
            playback_rate: 1.0,
            state,
            last_fired_frame: None,
            last_shot_index: None,
        }
    }

    /// Start or resume playback.
    ///
    /// If the player is [`PlaybackState::Finished`] at the end of a non-empty
    /// cutscene, this restarts from frame `0`.
    pub fn play(&mut self) {
        let total = self.cutscene.total_frames();
        if total == 0 {
            self.state = PlaybackState::Finished;
            return;
        }
        if self.state == PlaybackState::Finished {
            self.restart();
            return;
        }
        self.state = PlaybackState::Playing;
    }

    /// Pause playback at the current timestamp.
    pub fn pause(&mut self) {
        if self.state == PlaybackState::Playing {
            self.state = PlaybackState::Paused;
        }
    }

    /// Rewind to frame `0`, reset cue emission history, and begin playing.
    pub fn restart(&mut self) {
        self.elapsed_secs = 0.0;
        self.last_fired_frame = None;
        self.last_shot_index = None;
        self.state = if self.cutscene.total_frames() == 0 {
            PlaybackState::Finished
        } else {
            PlaybackState::Playing
        };
    }

    /// Seek directly to continuous global `frame`.
    ///
    /// Seeking to `0.0` resets cue emission tracking so frame `0` cues fire on
    /// the next [`Self::step`]. Seeking to a positive frame primes cue history
    /// at that frame so prior cues are not retroactively dumped.
    pub fn seek_frame(&mut self, frame: f64) {
        let total = self.cutscene.total_frames();
        if total == 0 {
            self.elapsed_secs = 0.0;
            self.last_fired_frame = None;
            self.last_shot_index = None;
            self.state = PlaybackState::Finished;
            return;
        }

        let target = if frame.is_finite() && frame > 0.0 {
            match self.cutscene.loop_mode {
                LoopMode::Once | LoopMode::Hold => frame.min(total as f64),
                LoopMode::Loop | LoopMode::PingPong => frame,
            }
        } else {
            0.0
        };

        self.elapsed_secs = target * self.cutscene.frame_rate.frame_duration_secs();

        if target <= 0.0 {
            self.last_fired_frame = None;
            self.last_shot_index = None;
        } else {
            let resolved = self.global_frame();
            let frame_idx = frame_floor_u64(resolved).min(total - 1);
            self.last_fired_frame = Some(frame_idx);
            self.last_shot_index = self
                .cutscene
                .locate_shot(resolved)
                .map(|loc| loc.shot_index);
        }

        if self.state == PlaybackState::Finished && target < total as f64 {
            self.state = PlaybackState::Paused;
        }
    }

    /// Seek directly to `secs` seconds from the start of the cutscene.
    pub fn seek_secs(&mut self, secs: f64) {
        let frame = self.cutscene.frame_rate.secs_to_frame_f64(secs);
        self.seek_frame(frame);
    }

    /// Set the playback speed multiplier (non-finite or negative values clamp to `0.0`).
    pub fn set_playback_rate(&mut self, rate: f64) {
        self.playback_rate = if rate.is_finite() && rate >= 0.0 {
            rate
        } else {
            0.0
        };
    }

    /// Current playback speed multiplier (`1.0` = real-time).
    #[inline]
    pub fn playback_rate(&self) -> f64 {
        self.playback_rate
    }

    /// Current [`PlaybackState`].
    #[inline]
    pub fn state(&self) -> PlaybackState {
        self.state
    }

    /// Returns `true` when [`Self::state`] is [`PlaybackState::Playing`].
    #[inline]
    pub fn is_playing(&self) -> bool {
        self.state == PlaybackState::Playing
    }

    /// Elapsed playback time in seconds since start (or since the most recent loop wrap).
    #[inline]
    pub fn elapsed_secs(&self) -> f64 {
        self.elapsed_secs
    }

    /// Continuous global timeline frame resolved under [`Cutscene::loop_mode`].
    pub fn global_frame(&self) -> f64 {
        let total = self.cutscene.total_frames();
        if total == 0 {
            return 0.0;
        }
        let raw = self
            .cutscene
            .frame_rate
            .secs_to_frame_f64(self.elapsed_secs);
        if !raw.is_finite() || raw <= 0.0 {
            return 0.0;
        }
        let total_f = total as f64;
        match self.cutscene.loop_mode {
            LoopMode::Once | LoopMode::Hold => raw.min(total_f),
            LoopMode::Loop => {
                let wrapped = raw.rem_euclid(total_f);
                if (total_f - wrapped).abs() <= FRAME_SNAP_EPS {
                    0.0
                } else {
                    wrapped
                }
            }
            LoopMode::PingPong => {
                if total <= 1 {
                    return 0.0;
                }
                let span = (total - 1) as f64;
                let period = span * 2.0;
                let pos = raw.rem_euclid(period);
                if pos <= span {
                    pos
                } else {
                    period - pos
                }
            }
        }
    }

    /// Borrow the underlying shared [`Cutscene`].
    #[inline]
    pub fn cutscene(&self) -> &Arc<Cutscene> {
        &self.cutscene
    }

    /// Advance playback deterministically by `dt_secs` seconds and return all
    /// [`FiredCue`]s triggered during this step in chronological order.
    ///
    /// Calling `step(0.0)` while playing on frame `0` emits frame-`0` cues
    /// (including the opening [`FiredCue::ShotChanged`]) without double-firing
    /// on subsequent zero-delta calls.
    pub fn step(&mut self, dt_secs: f64) -> Vec<FiredCue> {
        if self.state != PlaybackState::Playing {
            return Vec::new();
        }
        let total = self.cutscene.total_frames();
        if total == 0 {
            self.state = PlaybackState::Finished;
            return Vec::new();
        }

        let dt = if dt_secs.is_finite() && dt_secs > 0.0 {
            dt_secs
        } else {
            0.0
        };
        let rate = if self.playback_rate.is_finite() && self.playback_rate > 0.0 {
            self.playback_rate
        } else {
            0.0
        };

        let next_elapsed = self.elapsed_secs + dt * rate;
        let dur_secs = self.cutscene.duration_secs();
        let last_valid = total - 1;
        let mut emitted = Vec::new();

        match self.cutscene.loop_mode {
            LoopMode::Once | LoopMode::Hold => {
                let next_frame_idx = secs_to_frame_snapped(self.cutscene.frame_rate, next_elapsed);
                let reached_end = next_frame_idx >= total;
                if reached_end {
                    self.elapsed_secs = dur_secs;
                    self.collect_window_cues(self.last_fired_frame, last_valid, &mut emitted);
                    if self.cutscene.loop_mode == LoopMode::Once {
                        self.state = PlaybackState::Finished;
                    }
                } else {
                    self.elapsed_secs = next_elapsed;
                    let curr = next_frame_idx.min(last_valid);
                    self.collect_window_cues(self.last_fired_frame, curr, &mut emitted);
                }
            }
            LoopMode::Loop => {
                let next_frame_idx = secs_to_frame_snapped(self.cutscene.frame_rate, next_elapsed);
                if next_frame_idx < total {
                    self.elapsed_secs = next_elapsed;
                    let curr = next_frame_idx.min(last_valid);
                    self.collect_window_cues(self.last_fired_frame, curr, &mut emitted);
                } else if dur_secs > 0.0 {
                    // Complete the current pass up to the final frame.
                    self.collect_window_cues(self.last_fired_frame, last_valid, &mut emitted);

                    // Wrap into the new pass and emit cues from frame 0 onward.
                    let mut wrapped_secs = next_elapsed.rem_euclid(dur_secs);
                    let wrapped_frame = self.cutscene.frame_rate.secs_to_frame_f64(wrapped_secs);
                    if (total as f64 - wrapped_frame).abs() <= FRAME_SNAP_EPS
                        || wrapped_secs >= dur_secs
                    {
                        wrapped_secs = 0.0;
                    }
                    self.elapsed_secs = wrapped_secs;
                    self.last_fired_frame = None;
                    self.last_shot_index = None;
                    let curr = secs_to_frame_snapped(self.cutscene.frame_rate, self.elapsed_secs)
                        .min(last_valid);
                    self.collect_window_cues(None, curr, &mut emitted);
                }
            }
            LoopMode::PingPong => {
                self.elapsed_secs = next_elapsed;
                let resolved = self.global_frame();
                let curr = frame_floor_u64(resolved).min(last_valid);
                match self.last_fired_frame {
                    None => {
                        self.collect_window_cues(None, curr, &mut emitted);
                    }
                    Some(prev) if curr > prev => {
                        self.collect_window_cues(Some(prev), curr, &mut emitted);
                    }
                    Some(prev) if curr < prev => {
                        // Moving backward during ping-pong: still report shot changes cleanly.
                        if let Some(loc) = self.cutscene.locate_shot(curr as f64) {
                            if self.last_shot_index != Some(loc.shot_index) {
                                emitted.push(FiredCue::ShotChanged {
                                    shot_index: loc.shot_index,
                                    shot_name: self.cutscene.shots[loc.shot_index].name.clone(),
                                });
                                self.last_shot_index = Some(loc.shot_index);
                            }
                        }
                        self.last_fired_frame = Some(curr);
                    }
                    Some(_) => {}
                }
            }
        }

        emitted
    }

    /// Evaluate the current cutscene state as a deterministic [`FrameSample`].
    ///
    /// Returns `None` if the cutscene contains no shots.
    pub fn sample(&self, reduced_motion: bool) -> Option<FrameSample> {
        let evaluated = self.evaluate_internal(reduced_motion)?;
        Some(evaluated.sample)
    }

    /// Render the complete anime frame into `canvas` inside `viewport`:
    ///
    /// 1. Shot backdrop clear rectangle across `viewport`.
    /// 2. Sorted cel layers ([`LayerAnimation`]) and rigged character layers
    ///    ([`RigLayer`]) interleaved back-to-front by `z_order` with parallax
    ///    camera transforms, hit-stop micro-jitter, keyframed layer transforms,
    ///    optional afterimages / onion-skinning, and cadence-snapped cels / rigs.
    /// 3. Active [`SmearClip`]s, [`SlashClip`]s, and [`SpeedLineClip`]s.
    /// 4. Active [`ImpactClip`] flashes (with optional alternating polarity).
    /// 5. Active [`Shot::transition_in`] / [`Shot::transition_out`] overlays.
    /// 6. [`Letterbox`] bars.
    /// 7. Active [`SubtitleCue`] positioned safely above the bottom letterbox bar.
    pub fn paint(&self, world: &World, canvas: &mut Canvas, viewport: Rect, reduced_motion: bool) {
        if !rect_is_valid(viewport) {
            return;
        }
        let Some(eval) = self.evaluate_internal(reduced_motion) else {
            return;
        };

        let sample = &eval.sample;
        let shot = &self.cutscene.shots[sample.shot_index];

        let stage_camera = StageCamera::new(self.cutscene.stage_size)
            .with_pose(sample.camera_pose)
            .with_fit(self.cutscene.fit);

        let mut effective_shake = sample.camera_shake;
        if eval.hit_stop_frozen && eval.hit_stop_jitter > 0.0 && !reduced_motion {
            let phase = sample.shot_local_frame as f32 * 3.7;
            let jx = smooth_noise_1d(HIT_STOP_JITTER_SEED_X, phase) * eval.hit_stop_jitter;
            let jy = smooth_noise_1d(HIT_STOP_JITTER_SEED_Y, phase) * eval.hit_stop_jitter;
            effective_shake.offset += Vec2::new(jx, jy);
        }

        canvas.push_layer(SceneLayer::scissor(viewport));

        // 1. Shot backdrop clear rect.
        if shot.background.a > 0.0 {
            canvas.fill(rect_path(viewport), shot.background, FillRule::NonZero);
        }

        // 2. Interleaved cel & rig layers (stable sort back-to-front by z_order).
        enum ShotLayerRef {
            Cel(usize),
            Rig(usize),
        }

        let mut combined_layers: Vec<(i32, ShotLayerRef)> =
            Vec::with_capacity(shot.layers.len() + shot.rig_layers.len());
        for (i, layer) in shot.layers.iter().enumerate() {
            combined_layers.push((layer.z_order, ShotLayerRef::Cel(i)));
        }
        for (i, layer) in shot.rig_layers.iter().enumerate() {
            combined_layers.push((layer.z_order, ShotLayerRef::Rig(i)));
        }
        combined_layers.sort_by_key(|&(z, _)| z);

        let cutscene_fps = self.cutscene.frame_rate.fps();

        for (_, layer_ref) in combined_layers {
            match layer_ref {
                ShotLayerRef::Cel(layer_idx) => {
                    let layer = &shot.layers[layer_idx];
                    let opacity = layer.sample_opacity(sample.effective_shot_frame);
                    if opacity <= 0.0 {
                        continue;
                    }

                    let plane_affine =
                        stage_camera.plane_affine(viewport, layer.depth, effective_shake);
                    let pushed_plane = plane_affine != Affine::IDENTITY;
                    if pushed_plane {
                        canvas.push_transform(plane_affine);
                    }

                    // Optional trailing afterimage ghost echoes behind the live cel.
                    if let Some(mut afterimage_cfg) = layer.afterimage {
                        afterimage_cfg.initial_alpha =
                            clamp01(afterimage_cfg.initial_alpha * opacity);
                        if afterimage_cfg.echo_count > 0 && afterimage_cfg.initial_alpha > 0.0 {
                            let step = layer.cadence.step_size() as f64;
                            let mut echoes: Vec<(&CelFrame, Transform2d)> =
                                Vec::with_capacity(usize::from(afterimage_cfg.echo_count));
                            for k in 1..=u64::from(afterimage_cfg.echo_count) {
                                let past_frame = sample.effective_shot_frame - (k as f64) * step;
                                if past_frame < 0.0 {
                                    break;
                                }
                                if let Some(past_cel) = layer.sample_cel(past_frame) {
                                    let past_xform = layer.sample_transform(past_frame);
                                    echoes.push((past_cel, past_xform));
                                }
                            }
                            if echoes.is_empty()
                                && afterimage_cfg.offset_step.length_squared() > 1.0e-6
                            {
                                if let Some(cur_cel) = layer.sample_cel(sample.effective_shot_frame)
                                {
                                    echoes.push((
                                        cur_cel,
                                        layer.sample_transform(sample.effective_shot_frame),
                                    ));
                                }
                            }
                            if !echoes.is_empty() {
                                paint_afterimages(canvas, &echoes, afterimage_cfg);
                            }
                        }
                    }

                    // Live cel at the effective shot frame.
                    if let Some(cel) = layer.sample_cel(sample.effective_shot_frame) {
                        let xform = layer.sample_transform(sample.effective_shot_frame);
                        let xform_affine = xform.to_affine();
                        let pushed_xform = xform_affine != Affine::IDENTITY;
                        if pushed_xform {
                            canvas.push_transform(xform_affine);
                        }
                        cel.paint(canvas, opacity, layer.tint);
                        if pushed_xform {
                            canvas.pop_transform();
                        }
                    }

                    if pushed_plane {
                        canvas.pop_transform();
                    }
                }
                ShotLayerRef::Rig(rig_idx) => {
                    let rig_layer = &shot.rig_layers[rig_idx];
                    let opacity = rig_layer.sample_opacity(sample.effective_shot_frame);
                    if opacity <= 0.0 {
                        continue;
                    }

                    let plane_affine =
                        stage_camera.plane_affine(viewport, rig_layer.depth, effective_shake);
                    let pushed_plane = plane_affine != Affine::IDENTITY;
                    if pushed_plane {
                        canvas.push_transform(plane_affine);
                    }

                    rig_layer.paint(
                        sample.effective_shot_frame,
                        sample.global_frame_index,
                        cutscene_fps,
                        shot.duration_frames,
                        canvas,
                        reduced_motion,
                    );

                    if pushed_plane {
                        canvas.pop_transform();
                    }
                }
            }
        }

        // 3a. Active SmearClips.
        for clip in &shot.smears {
            if !clip.is_active(sample.effective_shot_frame) {
                continue;
            }
            let opacity = clamp01(clip.opacity.sample_or(sample.effective_shot_frame, 1.0));
            if opacity <= 0.0 {
                continue;
            }
            let plane_affine = stage_camera.plane_affine(viewport, clip.depth, effective_shake);
            let pushed = plane_affine != Affine::IDENTITY;
            if pushed {
                canvas.push_transform(plane_affine);
            }
            clip.smear.paint(canvas, opacity);
            if pushed {
                canvas.pop_transform();
            }
        }

        // 3b. Active SlashClips.
        for clip in &shot.slashes {
            if !clip.is_active(sample.effective_shot_frame) {
                continue;
            }
            let span = clip.end_frame - clip.start_frame;
            let progress =
                clamp01(((sample.effective_shot_frame - clip.start_frame) / span) as f32);
            let tail = clamp01(clip.fade_tail_ratio);
            let fade = if tail > 0.0 && progress > 1.0 - tail {
                clamp01((1.0 - progress) / tail)
            } else {
                1.0
            };
            if fade <= 0.0 || progress <= 0.0 {
                continue;
            }
            let plane_affine = stage_camera.plane_affine(viewport, clip.depth, effective_shake);
            let pushed = plane_affine != Affine::IDENTITY;
            if pushed {
                canvas.push_transform(plane_affine);
            }
            clip.ribbon.paint(canvas, progress, fade);
            if pushed {
                canvas.pop_transform();
            }
        }

        // 3c. Active SpeedLineClips.
        for clip in &shot.speed_lines {
            if !clip.is_active(sample.effective_shot_frame) {
                continue;
            }
            let raw_intensity = clamp01(clip.intensity.sample_or(sample.effective_shot_frame, 1.0));
            let intensity = if reduced_motion {
                raw_intensity * 0.35
            } else {
                raw_intensity
            };
            if intensity <= 0.0 {
                continue;
            }
            let phase_step = if reduced_motion {
                0
            } else {
                let frame_idx = frame_floor_u64(sample.effective_shot_frame);
                frame_idx / clip.cadence.step_size()
            };
            let plane_affine = if clip.screen_space {
                stage_camera.plane_affine(viewport, ParallaxDepth::HUD, ShakeOffset::ZERO)
            } else {
                stage_camera.plane_affine(viewport, ParallaxDepth::STAGE, effective_shake)
            };
            let pushed = plane_affine != Affine::IDENTITY;
            if pushed {
                canvas.push_transform(plane_affine);
            }
            clip.lines.paint(canvas, phase_step, intensity);
            if pushed {
                canvas.pop_transform();
            }
        }

        // 4. Active ImpactClips (raw shot-local frame so 2-frame flashes alternate during hit-stops).
        let raw_local_idx = frame_floor_u64(sample.shot_local_frame);
        let fit_scale = stage_camera.fit_scale(viewport);
        for clip in &shot.impacts {
            let Some(mut impact) = clip.active_impact(raw_local_idx) else {
                continue;
            };
            impact.center = stage_camera.stage_to_viewport(
                viewport,
                ParallaxDepth::STAGE,
                effective_shake,
                impact.center,
            );
            impact.inner_radius *= fit_scale;
            impact.outer_radius *= fit_scale;
            impact.ring_radius *= fit_scale;
            impact.paint(canvas, viewport, 1.0, reduced_motion);
        }

        // 5. Active transition_in / transition_out overlays.
        let in_dur = shot.transition_in.duration_frames();
        if in_dur > 0 && sample.shot_local_frame < f64::from(in_dur) {
            let progress = 0.5 + 0.5 * (sample.shot_local_frame / f64::from(in_dur)) as f32;
            shot.transition_in
                .paint_overlay(canvas, viewport, progress, reduced_motion);
        }

        let out_dur = shot.transition_out.duration_frames();
        if out_dur > 0 {
            let shot_len = shot.duration_frames.max(1) as f64;
            let out_start = (shot_len - f64::from(out_dur)).max(0.0);
            if sample.shot_local_frame > out_start {
                let progress =
                    0.5 * ((sample.shot_local_frame - out_start) / f64::from(out_dur)) as f32;
                shot.transition_out
                    .paint_overlay(canvas, viewport, progress, reduced_motion);
            }
        }

        // 6. Letterbox bars.
        sample.letterbox.paint(canvas, viewport);

        // 7. Active subtitle positioned cleanly above the bottom letterbox bar.
        if let Some(ref cue) = sample.active_subtitle {
            let bar_h = sample.letterbox.bar_height(viewport.h);
            paint_subtitle(world, canvas, viewport, cue, sample.global_frame, bar_h);
        }

        canvas.pop_layer();
    }

    fn evaluate_internal(&self, reduced_motion: bool) -> Option<EvaluatedFrame> {
        let total = self.cutscene.total_frames();
        if total == 0 {
            return None;
        }
        let global_frame = self.global_frame();
        let global_frame_index = frame_floor_u64(global_frame).min(total - 1);
        let loc = self.cutscene.locate_shot(global_frame)?;
        let shot = &self.cutscene.shots[loc.shot_index];

        let hit_stop = apply_hit_stops(loc.local_frame, &shot.hit_stops);
        let effective_shot_frame = shot.time_remap.remap_frame(hit_stop.effective_frame);

        let shot_span = shot.duration_frames.saturating_sub(1);
        let u = if shot_span == 0 {
            0.0
        } else {
            clamp01((effective_shot_frame / shot_span as f64) as f32)
        };
        let camera_sample = shot.camera.sample(u);
        let camera_shake = combine_shakes(loc.local_frame, &shot.shakes, reduced_motion);
        let letterbox = shot.letterbox.unwrap_or(self.cutscene.letterbox);
        let active_subtitle = self.cutscene.subtitles.active(global_frame_index).cloned();

        let mut post_fx = shot.post_fx.sample(loc.local_frame);
        if post_fx.grain_phase == 0.0 {
            post_fx.grain_phase = global_frame.floor() as f32;
        }
        if reduced_motion {
            post_fx = post_fx.for_reduced_motion();
        }

        let fps = self.cutscene.frame_rate.fps();
        let mut vfx = shot.vfx.sample(loc.local_frame);
        if vfx.phase == 0.0 {
            vfx.phase = (loc.local_frame / fps.max(1.0)) as f32;
        }
        if reduced_motion {
            vfx = vfx.for_reduced_motion();
        }

        Some(EvaluatedFrame {
            sample: FrameSample {
                global_frame,
                global_frame_index,
                shot_index: loc.shot_index,
                shot_name: shot.name.clone(),
                shot_local_frame: loc.local_frame,
                effective_shot_frame,
                hit_stop_active: hit_stop.frozen,
                camera_pose: camera_sample.pose,
                camera_shake,
                letterbox,
                active_subtitle,
                post_fx,
                vfx,
            },
            hit_stop_frozen: hit_stop.frozen,
            hit_stop_jitter: hit_stop.micro_jitter,
        })
    }

    fn collect_window_cues(
        &mut self,
        prev_excl: Option<u64>,
        curr_incl: u64,
        out: &mut Vec<FiredCue>,
    ) {
        if let Some(prev) = prev_excl {
            if curr_incl <= prev {
                return;
            }
        }

        // Tagged entries sorted chronologically by (frame, kind_priority).
        // Kind order at the same frame: ShotChanged (0), Audio (1), Event (2), SubtitleStarted (3).
        let mut tagged: Vec<(u64, u8, FiredCue)> = Vec::new();

        // Shot boundaries crossed in (prev_excl, curr_incl].
        let mut cursor = 0u64;
        for (shot_index, shot) in self.cutscene.shots.iter().enumerate() {
            if frame_in_window(cursor, prev_excl, curr_incl)
                && self.last_shot_index != Some(shot_index)
            {
                tagged.push((
                    cursor,
                    0,
                    FiredCue::ShotChanged {
                        shot_index,
                        shot_name: shot.name.clone(),
                    },
                ));
            }
            cursor = cursor.saturating_add(shot.duration_frames.max(1));
        }

        for cue in self.cutscene.audio.triggered_between(prev_excl, curr_incl) {
            tagged.push((cue.trigger_frame, 1, FiredCue::Audio(cue.clone())));
        }
        for cue in self.cutscene.events.triggered_between(prev_excl, curr_incl) {
            tagged.push((cue.trigger_frame, 2, FiredCue::Event(cue.clone())));
        }
        for cue in self
            .cutscene
            .subtitles
            .started_between(prev_excl, curr_incl)
        {
            tagged.push((cue.start_frame, 3, FiredCue::SubtitleStarted(cue.clone())));
        }

        tagged.sort_by_key(|(frame, priority, _)| (*frame, *priority));
        out.extend(tagged.into_iter().map(|(_, _, cue)| cue));

        self.last_fired_frame = Some(curr_incl);
        self.last_shot_index = self
            .cutscene
            .locate_shot(curr_incl as f64)
            .map(|loc| loc.shot_index);
    }
}

struct EvaluatedFrame {
    sample: FrameSample,
    hit_stop_frozen: bool,
    hit_stop_jitter: f32,
}

#[inline]
fn frame_floor_u64(frame: f64) -> u64 {
    if !frame.is_finite() || frame <= 0.0 {
        return 0;
    }
    let adjusted = frame + FRAME_SNAP_EPS;
    if adjusted >= u64::MAX as f64 {
        u64::MAX
    } else {
        adjusted.floor() as u64
    }
}

#[inline]
fn secs_to_frame_snapped(frame_rate: FrameRate, secs: f64) -> u64 {
    frame_floor_u64(frame_rate.secs_to_frame_f64(secs))
}

#[inline]
fn frame_in_window(frame: u64, prev_excl: Option<u64>, curr_incl: u64) -> bool {
    match prev_excl {
        None => frame <= curr_incl,
        Some(prev) => curr_incl > prev && frame > prev && frame <= curr_incl,
    }
}

#[inline]
fn invert_polarity(polarity: ImpactPolarity) -> ImpactPolarity {
    match polarity {
        ImpactPolarity::BlackOnWhite => ImpactPolarity::WhiteOnBlack,
        ImpactPolarity::WhiteOnBlack => ImpactPolarity::BlackOnWhite,
        ImpactPolarity::Accent {
            background,
            foreground,
        } => ImpactPolarity::Accent {
            background: foreground,
            foreground: background,
        },
    }
}

#[inline]
fn rect_is_valid(rect: Rect) -> bool {
    rect.x.is_finite()
        && rect.y.is_finite()
        && rect.w.is_finite()
        && rect.h.is_finite()
        && rect.w > 0.0
        && rect.h > 0.0
}

fn rect_path(rect: Rect) -> Path {
    Path::polygon(&[
        [rect.x, rect.y],
        [rect.x + rect.w, rect.y],
        [rect.x + rect.w, rect.y + rect.h],
        [rect.x, rect.y + rect.h],
    ])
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
fn shift_global_frame(global_frame: u64, current_shot_frame: f64, ghost_shot_frame: f64) -> u64 {
    if !current_shot_frame.is_finite() || !ghost_shot_frame.is_finite() {
        return global_frame;
    }
    if ghost_shot_frame >= current_shot_frame {
        global_frame.saturating_add(frame_floor_u64(ghost_shot_frame - current_shot_frame))
    } else {
        global_frame.saturating_sub(frame_floor_u64(current_shot_frame - ghost_shot_frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cel::{CelShape, InkOutline};
    use crate::cue::{AudioChannel, SubtitleEmphasis};
    use rndr_paint::Op;

    fn assert_balanced_ops(ops: &[Op]) {
        let mut transform_depth = 0i32;
        let mut layer_depth = 0i32;
        for op in ops {
            match op {
                Op::PushTransform(_) => transform_depth += 1,
                Op::PopTransform => {
                    transform_depth -= 1;
                    assert!(transform_depth >= 0, "unmatched PopTransform");
                }
                Op::PushLayer(_) => layer_depth += 1,
                Op::PopLayer => {
                    layer_depth -= 1;
                    assert!(layer_depth >= 0, "unmatched PopLayer");
                }
                _ => {}
            }
        }
        assert_eq!(transform_depth, 0, "unbalanced PushTransform/PopTransform");
        assert_eq!(layer_depth, 0, "unbalanced PushLayer/PopLayer");
    }

    fn make_cel(radius: f32, color: Color) -> CelFrame {
        CelFrame::new().with_shape(
            CelShape::new(Path::ellipse([0.0, 0.0], [radius, radius]))
                .with_fill(color)
                .with_outline(InkOutline::new(Color::BLACK, 2.0)),
        )
    }

    #[test]
    fn multi_shot_cutscene_playback_and_fired_cues_order() {
        let shot0 = Shot::new("establishing", 12)
            .with_background(Color::rgb(0.08, 0.10, 0.18))
            .with_transition_in(ShotTransition::fade_black(4))
            .with_transition_out(ShotTransition::flash_white(4));
        let shot1 = Shot::new("clash", 12)
            .with_background(Color::rgb(0.14, 0.04, 0.06))
            .with_transition_in(ShotTransition::flash_white(4));

        let cutscene = Arc::new(
            Cutscene::new("duel_intro")
                .with_frame_rate(FrameRate::FPS_24)
                .add_shot(shot0)
                .add_shot(shot1)
                .add_audio(AudioCue::new("bgm_start", AudioChannel::Bgm, 0))
                .add_event(EventCue::new("title_ready", 0))
                .add_subtitle(SubtitleCue::new("Watch closely.", 0, 10).with_speaker("Kira"))
                .add_audio(AudioCue::new("blade_draw", AudioChannel::Sfx, 12))
                .add_event(EventCue::new("clash_begin", 12).with_payload("s1"))
                .add_subtitle(
                    SubtitleCue::new("Here it comes!", 12, 24)
                        .with_emphasis(SubtitleEmphasis::Dramatic),
                ),
        );

        assert_eq!(cutscene.total_frames(), 24);
        assert!((cutscene.duration_secs() - 1.0).abs() < 1.0e-9);

        let loc0 = cutscene.locate_shot(5.5).expect("shot 0");
        assert_eq!(loc0.shot_index, 0);
        assert_eq!(loc0.shot_start_frame, 0);
        assert!((loc0.local_frame - 5.5).abs() < 1.0e-9);

        let loc1 = cutscene.locate_shot(14.0).expect("shot 1");
        assert_eq!(loc1.shot_index, 1);
        assert_eq!(loc1.shot_start_frame, 12);
        assert!((loc1.local_frame - 2.0).abs() < 1.0e-9);

        let mut player = CutscenePlayer::new(Arc::clone(&cutscene));
        assert_eq!(player.state(), PlaybackState::Playing);

        // Frame 0 step fires ShotChanged -> Audio -> Event -> SubtitleStarted in deterministic order.
        let cues_f0 = player.step(0.0);
        assert_eq!(cues_f0.len(), 4);
        assert!(matches!(
            &cues_f0[0],
            FiredCue::ShotChanged {
                shot_index: 0,
                shot_name
            } if shot_name == "establishing"
        ));
        assert!(matches!(&cues_f0[1], FiredCue::Audio(a) if a.id == "bgm_start"));
        assert!(matches!(&cues_f0[2], FiredCue::Event(e) if e.name == "title_ready"));
        assert!(matches!(&cues_f0[3], FiredCue::SubtitleStarted(s) if s.text == "Watch closely."));

        // Repeating dt = 0.0 does not double-fire frame 0 cues.
        assert!(player.step(0.0).is_empty());

        // Step across shot boundary (12 frames = 0.5s).
        let cues_shot1 = player.step(0.5);
        assert_eq!(cues_shot1.len(), 4);
        assert!(matches!(
            &cues_shot1[0],
            FiredCue::ShotChanged {
                shot_index: 1,
                shot_name
            } if shot_name == "clash"
        ));
        assert!(matches!(&cues_shot1[1], FiredCue::Audio(a) if a.id == "blade_draw"));
        assert!(matches!(&cues_shot1[2], FiredCue::Event(e) if e.name == "clash_begin"));
        assert!(
            matches!(&cues_shot1[3], FiredCue::SubtitleStarted(s) if s.text == "Here it comes!")
        );

        let sample = player.sample(false).expect("sample at shot 1");
        assert_eq!(sample.shot_index, 1);
        assert_eq!(sample.shot_name, "clash");
        assert_eq!(sample.global_frame_index, 12);
        assert_eq!(
            sample.active_subtitle.as_ref().map(|s| s.text.as_str()),
            Some("Here it comes!")
        );

        // Advance remaining 0.5s -> LoopMode::Once finishes cleanly.
        let _ = player.step(0.5);
        assert_eq!(player.state(), PlaybackState::Finished);
        assert!(!player.is_playing());
        assert!(player.step(0.25).is_empty());
    }

    #[test]
    fn loop_mode_loop_wraps_and_reemits_cues() {
        let cutscene = Arc::new(
            Cutscene::new("looping_bg")
                .with_frame_rate(FrameRate::FPS_24)
                .with_loop_mode(LoopMode::Loop)
                .add_shot(Shot::new("cycle", 6))
                .add_event(EventCue::new("loop_start", 0))
                .add_event(EventCue::new("loop_mid", 3)),
        );

        let mut player = CutscenePlayer::new(cutscene);
        let c0 = player.step(0.0);
        assert!(c0
            .iter()
            .any(|c| matches!(c, FiredCue::Event(e) if e.name == "loop_start")));

        // Advance 4 frames (0 -> 4): fires loop_mid.
        let c1 = player.step(4.0 / 24.0);
        assert!(c1
            .iter()
            .any(|c| matches!(c, FiredCue::Event(e) if e.name == "loop_mid")));
        assert_eq!(player.state(), PlaybackState::Playing);

        // Advance 3 more frames (4 -> 7 -> wraps mod 6 to 1): re-emits ShotChanged and loop_start!
        let c2 = player.step(3.0 / 24.0);
        assert_eq!(player.state(), PlaybackState::Playing);
        assert!(
            (player.global_frame() - 1.0).abs() < 1.0e-6,
            "expected wrapped frame 1.0, got {}",
            player.global_frame()
        );
        assert!(c2
            .iter()
            .any(|c| matches!(c, FiredCue::Event(e) if e.name == "loop_start")));
        assert!(c2
            .iter()
            .any(|c| matches!(c, FiredCue::ShotChanged { shot_index: 0, .. })));
    }

    #[test]
    fn hit_stop_freezes_story_frame_and_resumes_without_teleport() {
        let shot = Shot::new("impact_shot", 20)
            .with_hit_stop(HitStop::new(5, 4).with_micro_jitter(3.0))
            .with_camera(CameraMotion::Dolly {
                from: CameraPose::at(Vec2::new(600.0, 360.0)),
                to: CameraPose::at(Vec2::new(790.0, 360.0)),
                ease_power: 1.0,
            });
        let cutscene = Arc::new(Cutscene::new("hitstop").add_shot(shot));
        let mut player = CutscenePlayer::new(cutscene);

        // Raw frames 5, 6, 7, 8 are frozen at effective frame 5.0.
        for raw in 5..9 {
            player.seek_frame(raw as f64);
            let s = player.sample(false).expect("sample");
            assert!(s.hit_stop_active, "expected hit_stop_active at raw={raw}");
            assert!((s.effective_shot_frame - 5.0).abs() < 1.0e-9);
        }

        // At raw frame 9, hit-stop releases seamlessly at effective frame 5.0 (no jump to 9!).
        player.seek_frame(9.0);
        let resumed = player.sample(false).expect("resumed");
        assert!(!resumed.hit_stop_active);
        assert!((resumed.effective_shot_frame - 5.0).abs() < 1.0e-9);

        // At raw frame 10, effective frame advances to 6.0.
        player.seek_frame(10.0);
        let next = player.sample(false).expect("next");
        assert!(!next.hit_stop_active);
        assert!((next.effective_shot_frame - 6.0).abs() < 1.0e-9);
    }

    #[test]
    fn cel_cadence_on_twos_while_camera_dollies_smoothly_on_ones() {
        let layer = LayerAnimation::new("hero")
            .with_cadence(Cadence::OnTwos)
            .with_loop_mode(LoopMode::Loop)
            .with_cels(vec![
                make_cel(20.0, Color::rgb(1.0, 0.2, 0.2)),
                make_cel(25.0, Color::rgb(0.2, 1.0, 0.2)),
                make_cel(30.0, Color::rgb(0.2, 0.4, 1.0)),
            ]);

        // Cel steps on 2s: frames 0,1 -> cel 0; 2,3 -> cel 1; 4,5 -> cel 2.
        assert_eq!(layer.sample_cel_index(0.0), Some(0));
        assert_eq!(layer.sample_cel_index(1.0), Some(0));
        assert_eq!(layer.sample_cel_index(2.0), Some(1));
        assert_eq!(layer.sample_cel_index(3.0), Some(1));
        assert_eq!(layer.sample_cel_index(4.0), Some(2));
        assert_eq!(layer.sample_cel_index(5.0), Some(2));

        let shot = Shot::new("dolly_on_ones", 12)
            .with_camera(CameraMotion::Dolly {
                from: CameraPose::at(Vec2::new(500.0, 360.0)),
                to: CameraPose::at(Vec2::new(720.0, 360.0)),
                ease_power: 1.0,
            })
            .with_layer(layer);

        let cutscene = Arc::new(Cutscene::new("cadence_check").add_shot(shot));
        let mut player = CutscenePlayer::new(cutscene);

        // Camera moves every single frame (on 1s), including between frame 0 and frame 1!
        player.seek_frame(0.0);
        let f0_focus = player.sample(false).unwrap().camera_pose.focus.x;
        player.seek_frame(1.0);
        let f1_focus = player.sample(false).unwrap().camera_pose.focus.x;
        player.seek_frame(2.0);
        let f2_focus = player.sample(false).unwrap().camera_pose.focus.x;

        assert!(f1_focus > f0_focus + 1.0, "camera must move on frame 1");
        assert!(f2_focus > f1_focus + 1.0, "camera must move on frame 2");
    }

    #[test]
    fn paint_emits_balanced_canvas_ops_across_all_sakuga_layers() {
        let hero_layer = LayerAnimation::new("hero")
            .with_depth(ParallaxDepth::STAGE)
            .with_cadence(Cadence::OnTwos)
            .with_loop_mode(LoopMode::Loop)
            .with_cels(vec![
                make_cel(40.0, Color::rgb(0.95, 0.25, 0.30)),
                make_cel(42.0, Color::rgb(1.0, 0.45, 0.35)),
            ])
            .with_transform_track(
                KeyTrack::new()
                    .with_key(
                        0.0,
                        Transform2d::from_position(Vec2::new(400.0, 360.0)),
                        Curve::ANIME_SNAP,
                    )
                    .with_key(
                        12.0,
                        Transform2d::from_position(Vec2::new(820.0, 360.0)),
                        Curve::Linear,
                    ),
            )
            .with_afterimage(AfterimageConfig {
                echo_count: 3,
                initial_alpha: 0.5,
                tint: Color::rgba(0.3, 0.85, 1.0, 0.7),
                offset_step: Vec2::new(-18.0, 0.0),
            })
            .with_z_order(10);

        let bg_layer = LayerAnimation::new("far_mountains")
            .with_depth(ParallaxDepth::FAR_BG)
            .with_cels(vec![make_cel(180.0, Color::rgb(0.15, 0.18, 0.32))])
            .with_z_order(-10);

        let slash = SlashClip::new(
            2.0,
            10.0,
            SlashRibbon {
                center: Vec2::new(640.0, 360.0),
                radius_x: 200.0,
                radius_y: 120.0,
                rotation: -0.3,
                start_angle: -1.6,
                end_angle: 1.2,
                max_width: 40.0,
                core_color: Color::WHITE,
                edge_color: Color::rgb(0.25, 0.8, 1.0),
                segments: 12,
            },
        );

        let smear = SmearClip::new(
            2.0,
            10.0,
            SmearArc {
                center: Vec2::new(640.0, 360.0),
                inner_radius: 60.0,
                outer_radius: 150.0,
                start_angle: -0.8,
                end_angle: 0.8,
                bands: vec![Color::rgba(0.4, 0.7, 1.0, 0.6), Color::WHITE],
                ink_edges: Some(InkOutline::new(Color::BLACK, 2.0)),
                segments: 10,
            },
        );

        let speed_lines = SpeedLineClip::new(
            0.0,
            12.0,
            SpeedLines::radial(Vec2::new(640.0, 360.0), 140.0, 700.0),
        );

        let impact = ImpactClip::new(
            6,
            2,
            ImpactFrame::new(ImpactPolarity::BlackOnWhite, Vec2::new(640.0, 360.0)),
        );

        // Verify alternating polarity on consecutive frames.
        assert_eq!(
            impact.active_impact(6).unwrap().polarity,
            ImpactPolarity::BlackOnWhite
        );
        assert_eq!(
            impact.active_impact(7).unwrap().polarity,
            ImpactPolarity::WhiteOnBlack
        );
        assert!(impact.active_impact(8).is_none());

        let shot = Shot::new("climax", 16)
            .with_background(Color::rgb(0.04, 0.05, 0.10))
            .with_layer(hero_layer)
            .with_layer(bg_layer)
            .with_hit_stop(HitStop::new(6, 2).with_micro_jitter(4.0))
            .with_shake(ShakeImpulse::new(6.0, 0.9))
            .with_slash(slash)
            .with_smear(smear)
            .with_speed_lines(speed_lines)
            .with_impact(impact)
            .with_transition_in(ShotTransition::fade_black(4))
            .with_transition_out(ShotTransition::iris_black(4));

        let cutscene = Arc::new(
            Cutscene::new("sakuga_paint_test")
                .add_shot(shot)
                .add_subtitle(SubtitleCue::new("Limit break!", 0, 16).with_speaker("Ren")),
        );

        let world = World::new();
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            w: 1280.0,
            h: 720.0,
        };
        let mut player = CutscenePlayer::new(cutscene);

        for frame in [0.0, 4.0, 6.0, 7.0, 14.0] {
            player.seek_frame(frame);
            for reduced in [false, true] {
                let mut canvas = Canvas::new();
                player.paint(&world, &mut canvas, viewport, reduced);
                let ops = &canvas.scene().commands;
                assert!(
                    !ops.is_empty(),
                    "expected non-empty paint ops at frame {frame}"
                );
                assert_balanced_ops(ops);
            }
        }
    }

    #[test]
    fn rig_layer_evaluates_ik_fabrik_spring_rollforward_and_lattice_track() {
        use crate::rig::SpringBoneConfig;
        use crate::skeleton::{BoneDef, BoneLocal};

        let mut skel = Skeleton2d::new();
        let torso = skel.add_bone(
            BoneDef::new("torso", None, 60.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(300.0, 300.0))),
        );
        let upper_arm = skel.add_bone(
            BoneDef::new("upper_arm", Some(torso), 50.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(20.0, 0.0))),
        );
        let forearm = skel.add_bone(
            BoneDef::new("forearm", Some(upper_arm), 50.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(50.0, 0.0))),
        );
        let whip0 = skel.add_bone(
            BoneDef::new("whip_0", Some(torso), 30.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(0.0, 10.0))),
        );
        let whip1 = skel.add_bone(
            BoneDef::new("whip_1", Some(whip0), 30.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(30.0, 0.0))),
        );
        let whip2 = skel.add_bone(
            BoneDef::new("whip_2", Some(whip1), 30.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(30.0, 0.0))),
        );
        let scarf0 = skel.add_bone(
            BoneDef::new("scarf_0", Some(torso), 30.0)
                .with_rest(BoneLocal::IDENTITY.with_rotation(std::f32::consts::FRAC_PI_2)),
        );
        let scarf1 = skel.add_bone(
            BoneDef::new("scarf_1", Some(scarf0), 30.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(30.0, 0.0))),
        );

        let p0 = skel.rest_pose();
        let mut p10 = skel.rest_pose();
        p10.set_translation(torso, Vec2::new(380.0, 300.0));
        let poses = PoseTrack::new()
            .with_key(0.0, p0.clone(), Curve::Linear)
            .with_key(10.0, p10, Curve::Linear);
        assert_eq!(p0.len(), skel.len());

        let arm_target_f0 = Vec2::new(380.0, 340.0);
        let arm_target_f10 = Vec2::new(460.0, 260.0);
        let arm_ik = AnimatedTwoBoneIk::new(
            upper_arm,
            forearm,
            KeyTrack::new()
                .with_key(0.0, arm_target_f0, Curve::Linear)
                .with_key(10.0, arm_target_f10, Curve::Linear),
        )
        .with_bend(BendDirection::CounterClockwise)
        .with_weight_track(KeyTrack::new().with_key(0.0, 1.0, Curve::Hold).with_key(
            20.0,
            0.0,
            Curve::Hold,
        ))
        .with_soft_limit(0.995);

        let whip_target_f10 = Vec2::new(430.0, 355.0);
        let whip_ik = AnimatedFabrikChain::new(
            vec![whip0, whip1, whip2],
            KeyTrack::new().with_key(0.0, whip_target_f10, Curve::Linear),
        )
        .with_iterations(12)
        .with_tolerance(0.25)
        .with_pole_hint(KeyTrack::new().with_key(
            0.0,
            Vec2::new(350.0, 420.0),
            Curve::Linear,
        ));

        let scarf_spring =
            SpringBoneChain::new("scarf", vec![scarf0, scarf1], SpringBoneConfig::scarf());
        let wind = KeyTrack::new().with_key(0.0, Vec2::new(500.0, 0.0), Curve::Linear);

        let bounds = Rect {
            x: 200.0,
            y: 200.0,
            w: 300.0,
            h: 200.0,
        };
        let lat_rest = Lattice2d::new(bounds, 3, 3);
        let lat_stretch = Lattice2d::squash_stretch(bounds, Vec2::new(0.5, 1.0), 1.35);
        let lattice_track = LatticeTrack::new()
            .with_key(0.0, lat_rest.clone(), Curve::Linear)
            .with_key(10.0, lat_stretch.clone(), Curve::Linear);

        let mid_lattice = lattice_track.sample(5.0).expect("mid lattice");
        let top_center_rest = lat_rest.control_point(1, 0).unwrap();
        let top_center_stretch = lat_stretch.control_point(1, 0).unwrap();
        let top_center_mid = mid_lattice.control_point(1, 0).unwrap();
        assert!(
            (top_center_mid.y - (top_center_rest.y + top_center_stretch.y) * 0.5).abs() < 1.0e-3
        );
        assert!(lattice_track.sample(f64::NAN).is_none());

        let rig_layer = RigLayer::new("hero_rig", skel)
            .with_poses(poses)
            .with_two_bone_ik(arm_ik)
            .with_fabrik_chain(whip_ik)
            .with_spring_chain(scarf_spring)
            .with_wind(wind)
            .with_lattice(lattice_track);

        // Deterministic evaluation at frame 10.
        let (pose_a, world_a, targets_a) = rig_layer.evaluate(10.0, 24.0);
        let (pose_b, world_b, targets_b) = rig_layer.evaluate(10.0, 24.0);
        assert_eq!(pose_a, pose_b);
        assert_eq!(world_a, world_b);
        assert_eq!(targets_a, targets_b);
        assert_eq!(targets_a.len(), 2);

        // 2-bone IK tip reaches animated target.
        let arm_err = (world_a[forearm.0].tip - arm_target_f10).length();
        assert!(arm_err < 1.5, "expected forearm near target, err={arm_err}");

        // FABRIK tip reaches target.
        let whip_err = (world_a[whip2.0].tip - whip_target_f10).length();
        assert!(
            whip_err < 1.5,
            "expected whip tip near target, err={whip_err}"
        );

        // Spring scarf visibly deflects horizontally under strong +X wind & torso motion.
        let (_, world_f0, _) = rig_layer.evaluate(0.0, 24.0);
        let scarf_rel_x_f0 = world_f0[scarf1.0].tip.x - world_f0[scarf0.0].origin.x;
        let scarf_rel_x_f10 = world_a[scarf1.0].tip.x - world_a[scarf0.0].origin.x;
        assert!(
            (scarf_rel_x_f10 - scarf_rel_x_f0).abs() > 2.0,
            "expected spring scarf to deflect under wind/inertia (f0={scarf_rel_x_f0}, f10={scarf_rel_x_f10})"
        );

        // At frame 20, arm IK weight drops to 0.0 so only FABRIK target remains active.
        let (_, _, targets_f20) = rig_layer.evaluate(20.0, 24.0);
        assert_eq!(targets_f20.len(), 1);
    }

    #[test]
    fn rig_layer_face_lip_sync_and_internal_sub_item_z_order() {
        use crate::deform::DeformMesh;
        use crate::lipsync::{BrowMood, EyeState, Viseme};
        use crate::skeleton::{BoneDef, BoneLocal};

        let mut skel = Skeleton2d::new();
        let root = skel.add_bone(
            BoneDef::new("root", None, 40.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(640.0, 360.0))),
        );
        let head = skel.add_bone(
            BoneDef::new("head", Some(root), 40.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(0.0, -50.0))),
        );

        // Subtitle plays in Shot 1 (global frames 12..24).
        let cue = SubtitleCue::new("Aaaah strike now", 12, 24);
        let lip_track = LipSyncTrack::from_subtitle(&cue, FrameRate::FPS_24, Cadence::OnTwos);
        let blinks = BlinkTrack::new(0, 1)
            .with_eye_override(14, 18, EyeState::Glare)
            .with_brow_key(12, BrowMood::Fierce);

        let face_global = FaceAttachment::new(head, AnimeFaceRig::default())
            .with_offset(Transform2d::from_position(Vec2::new(0.0, -10.0)))
            .with_lip_sync(lip_track.clone())
            .with_blinks(blinks.clone())
            .with_z_order(10)
            .with_opacity(1.0);
        assert!(face_global.use_global_frame);

        // At shot_frame=3.0 of Shot 1 (global_frame=15), global sync picks up Glare + Fierce + active speech.
        let expr_global = face_global.sample_expression(3.0, 15);
        assert_eq!(expr_global.eyes, EyeState::Glare);
        assert_eq!(expr_global.brows, BrowMood::Fierce);
        assert_eq!(expr_global.viseme, lip_track.sample(15));
        assert_ne!(expr_global.viseme, Viseme::Closed);

        // With global_frame_sync(false), shot_frame=3.0 queries frame 3 (before frame 12).
        let face_local = face_global.clone().with_global_frame_sync(false);
        let expr_local = face_local.sample_expression(3.0, 15);
        assert_eq!(expr_local.eyes, EyeState::Open);
        assert_eq!(expr_local.brows, BrowMood::Neutral);
        assert_eq!(expr_local.viseme, Viseme::Closed);

        // Verify internal z-order sorting:
        // rear cape MeshCel (z=-10) -> torso RigSlot (z=0) -> FaceAttachment (z=10) -> front scarf MeshCel (z=20).
        let rear_color = Color::rgb(0.11, 0.22, 0.33);
        let torso_color = Color::rgb(0.44, 0.55, 0.66);
        let front_color = Color::rgb(0.88, 0.12, 0.24);

        let rear_cape = MeshCel::new(DeformMesh::quad_grid(
            Rect {
                x: 600.0,
                y: 340.0,
                w: 80.0,
                h: 90.0,
            },
            2,
            2,
            rear_color,
            root,
        ))
        .with_z_order(-10);

        let front_scarf = MeshCel::new(DeformMesh::quad_grid(
            Rect {
                x: 620.0,
                y: 350.0,
                w: 60.0,
                h: 25.0,
            },
            2,
            1,
            front_color,
            root,
        ))
        .with_z_order(20);

        let torso_slot = RigSlot::new("torso", root, make_cel(30.0, torso_color)).with_z_order(0);

        // Intentionally insert out-of-order to prove stable z-order sorting.
        let rig_layer = RigLayer::new("layered_hero", skel)
            .with_mesh(front_scarf)
            .with_face(face_global)
            .with_slot(torso_slot)
            .with_mesh(rear_cape);

        let mut canvas = Canvas::new();
        rig_layer.paint(3.0, 15, 24.0, 12, &mut canvas, false);
        let ops = &canvas.scene().commands;
        assert_balanced_ops(ops);

        let rear_pos = ops
            .iter()
            .position(|op| matches!(op, Op::Triangles(t) if t.colors.first() == Some(&rear_color)))
            .expect("rear cape mesh op");
        let torso_pos = ops
            .iter()
            .position(|op| {
                matches!(
                    op,
                    Op::Path(p) if p.fill.as_ref().map(|f| f.color) == Some(torso_color)
                )
            })
            .expect("torso slot op");
        let front_pos = ops
            .iter()
            .position(|op| matches!(op, Op::Triangles(t) if t.colors.first() == Some(&front_color)))
            .expect("front scarf mesh op");

        assert!(
            rear_pos < torso_pos,
            "rear cape must draw before torso slot"
        );
        assert!(
            torso_pos < front_pos,
            "torso slot (and face) must draw before front scarf"
        );
        // Face draws between torso_pos and front_pos (many eye/brow/mouth Path ops).
        let face_ops_between = ops[(torso_pos + 1)..front_pos]
            .iter()
            .filter(|op| matches!(op, Op::Path(_)))
            .count();
        assert!(
            face_ops_between >= 4,
            "expected AnimeFaceRig paths composited between torso and front scarf, got {face_ops_between}"
        );
    }

    #[test]
    fn cutscene_player_interleaves_rig_and_cel_layers_with_onion_skin_and_debug() {
        use crate::skeleton::{BoneDef, BoneLocal};

        let mut skel = Skeleton2d::new();
        let root = skel.add_bone(
            BoneDef::new("root", None, 60.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(640.0, 360.0))),
        );
        let arm = skel.add_bone(
            BoneDef::new("arm", Some(root), 45.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(60.0, 0.0))),
        );

        let bg_color = Color::rgb(0.10, 0.20, 0.80);
        let rig_color = Color::rgb(0.95, 0.35, 0.15);
        let fg_color = Color::rgb(0.15, 0.90, 0.35);

        let bg_cel_layer = LayerAnimation::new("bg_cel")
            .with_depth(ParallaxDepth::FAR_BG)
            .with_cels(vec![make_cel(120.0, bg_color)])
            .with_z_order(-10);

        let fg_cel_layer = LayerAnimation::new("fg_cel")
            .with_depth(ParallaxDepth::FOREGROUND)
            .with_cels(vec![make_cel(40.0, fg_color)])
            .with_z_order(10);

        let mut pose0 = skel.rest_pose();
        pose0.set_rotation(root, -0.2);
        let mut pose12 = skel.rest_pose();
        pose12.set_rotation(root, 0.4);

        let rig_layer = RigLayer::new("mid_rig", skel)
            .with_depth(ParallaxDepth::STAGE)
            .with_z_order(0)
            .with_poses(
                PoseTrack::new()
                    .with_key(0.0, pose0, Curve::Linear)
                    .with_key(12.0, pose12, Curve::Linear),
            )
            .with_two_bone_ik(AnimatedTwoBoneIk::new(
                root,
                arm,
                KeyTrack::new().with_key(0.0, Vec2::new(720.0, 340.0), Curve::Linear),
            ))
            .with_slot(RigSlot::new("body", root, make_cel(32.0, rig_color)))
            .with_onion_skin(
                OnionSkinConfig::default()
                    .with_range(2, 1)
                    .with_frame_step(2),
            )
            .with_debug_skeleton(SkeletonDebugStyle::default());

        let shot = Shot::new("interleaved", 16)
            .with_layer(fg_cel_layer)
            .with_layer(bg_cel_layer)
            .with_rig_layer(rig_layer);

        let cutscene = Arc::new(Cutscene::new("rig_interleave").add_shot(shot));
        let mut player = CutscenePlayer::new(cutscene);
        player.seek_frame(6.0);

        let world = World::new();
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            w: 1280.0,
            h: 720.0,
        };

        let mut canvas_full = Canvas::new();
        player.paint(&world, &mut canvas_full, viewport, false);
        let ops_full = &canvas_full.scene().commands;
        assert_balanced_ops(ops_full);

        let mut canvas_reduced = Canvas::new();
        player.paint(&world, &mut canvas_reduced, viewport, true);
        let ops_reduced = &canvas_reduced.scene().commands;
        assert_balanced_ops(ops_reduced);

        // Onion-skinning emits extra ghost ops when reduced_motion == false.
        assert!(
            ops_full.len() > ops_reduced.len(),
            "expected onion-skin ghosts in full motion ({} > {})",
            ops_full.len(),
            ops_reduced.len()
        );

        // Verify unified z-order interleaving in CutscenePlayer::paint:
        // bg_cel (z=-10) -> mid_rig live slot (z=0) -> fg_cel (z=10).
        let find_fill = |ops: &[Op], color: Color| {
            ops.iter().position(|op| {
                matches!(
                    op,
                    Op::Path(p) if p.fill.as_ref().map(|f| f.color) == Some(color)
                )
            })
        };
        let bg_idx = find_fill(ops_reduced, bg_color).expect("bg cel op");
        let rig_idx = find_fill(ops_reduced, rig_color).expect("rig slot op");
        let fg_idx = find_fill(ops_reduced, fg_color).expect("fg cel op");

        assert!(bg_idx < rig_idx, "bg cel layer must paint before rig layer");
        assert!(rig_idx < fg_idx, "rig layer must paint before fg cel layer");

        // Skeleton debug overlay draws root marker in SkeletonDebugStyle::default().root_color
        // after the live rig slot and before the foreground cel layer.
        let debug_root_color = SkeletonDebugStyle::default().root_color;
        let debug_idx = find_fill(ops_reduced, debug_root_color).expect("skeleton debug root op");
        assert!(debug_idx > rig_idx && debug_idx < fg_idx);
    }

    #[test]
    fn sample_evaluates_post_fx_and_vfx_through_hit_stop_with_phases_and_reduced_motion() {
        let post_track = AnimePostTrack::new()
            .with_key(0.0, AnimePostParams::CLEAN, Curve::Linear)
            .with_key(12.0, AnimePostParams::IMPACT_SHOCKWAVE, Curve::Linear);
        let vfx_track = AnimeVfxTrack::new()
            .with_key(0.0, AnimeVfxParams::NONE, Curve::Linear)
            .with_key(12.0, AnimeVfxParams::SHOCKWAVE_BURST, Curve::Linear);

        let shot0 = Shot::new("lead_in", 4);
        let shot1 = Shot::new("impact", 16)
            .with_hit_stop(HitStop::new(2, 6))
            .with_post_fx(post_track)
            .with_vfx(vfx_track);

        let cutscene = Arc::new(
            Cutscene::new("gpu_fx_sample")
                .with_frame_rate(FrameRate::FPS_24)
                .add_shot(shot0)
                .add_shot(shot1),
        );
        let mut player = CutscenePlayer::new(cutscene);

        // Global frame 10 -> shot1 raw local_frame = 6.0 (middle of HitStop 2..8!).
        // Story time is frozen at effective_shot_frame == 2.0, while post_fx and vfx
        // keep advancing on raw loc.local_frame == 6.0 (50% of 0..12 ramp).
        player.seek_frame(10.0);
        let full = player.sample(false).expect("sample");
        assert!(full.hit_stop_active);
        assert!((full.shot_local_frame - 6.0).abs() < 1e-6);
        assert!((full.effective_shot_frame - 2.0).abs() < 1e-6);

        assert!((full.post_fx.shockwave_strength - 0.425).abs() < 1e-4);
        assert!((full.post_fx.grain_phase - 10.0).abs() < 1e-4);
        assert!((full.vfx.ring_intensity - 0.60).abs() < 1e-4);
        assert!((full.vfx.phase - 0.25).abs() < 1e-4); // 6 / 24 fps = 0.25s

        // Reduced motion calms shockwave/invert/speedlines and zeroes vfx phase.
        let calm = player.sample(true).expect("reduced sample");
        assert_eq!(calm.post_fx.shockwave_strength, 0.0);
        assert_eq!(calm.post_fx.impact_invert, 0.0);
        assert!(calm.post_fx.bloom_intensity > 0.0);
        assert_eq!(calm.vfx.phase, 0.0);
        assert!(calm.vfx.speedlines_intensity < full.vfx.speedlines_intensity);

        // Explicit non-zero grain_phase and vfx phase are preserved verbatim.
        let mut custom_post = AnimePostParams::CINEMA_BLOOM;
        custom_post.grain_phase = 42.5;
        let custom_vfx = AnimeVfxParams::KI_CHARGE.with_phase(9.25);
        let custom_cutscene = Arc::new(
            Cutscene::new("explicit_phases")
                .with_frame_rate(FrameRate::FPS_24)
                .add_shot(
                    Shot::new("s0", 8)
                        .with_post_fx(AnimePostTrack::constant(custom_post))
                        .with_vfx(AnimeVfxTrack::constant(custom_vfx)),
                ),
        );
        let mut custom_player = CutscenePlayer::new(custom_cutscene);
        custom_player.seek_frame(3.0);
        let custom = custom_player.sample(false).expect("custom sample");
        assert!((custom.post_fx.grain_phase - 42.5).abs() < 1e-5);
        assert!((custom.vfx.phase - 9.25).abs() < 1e-5);
    }
}
