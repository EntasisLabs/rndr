//! Multi-plane 2.5D parallax stage camera, deterministic trauma shake, and letterbox framing.
//!
//! All camera transforms, shake evaluators, and motion presets in this module are
//! 100% deterministic and headless: they project stage-space coordinates onto
//! [`rndr_paint::Affine`] transforms and draw screen-space overlays directly to
//! [`rndr_paint::Canvas`] without wall-clock state or GPU dependencies.

use crate::math::{clamp01, lerp, smooth_noise_1d, Vec2};
use rndr_core::{Color, Rect};
use rndr_paint::{Affine, Canvas, FillRule, Path};
use serde::{Deserialize, Serialize};

/// Minimum allowed camera zoom factor to avoid degenerate or inverted transforms.
pub const MIN_CAMERA_ZOOM: f32 = 0.01;

/// Distinct seed offsets for deterministic X, Y, and roll shake noise channels.
const SHAKE_SEED_X: u64 = 0x9E37_79B9_7F4A_7C15;
const SHAKE_SEED_Y: u64 = 0xBF58_476D_1CE4_E5B9;
const SHAKE_SEED_ROLL: u64 = 0x94D0_49BB_1331_11EB;

#[inline]
fn sanitize_finite(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

#[inline]
fn sanitize_zoom(zoom: f32) -> f32 {
    if zoom.is_finite() {
        zoom.max(MIN_CAMERA_ZOOM)
    } else {
        1.0
    }
}

/// Semantic parallax depth of a composited stage plane.
///
/// A [`Self::factor`] of `0.0` anchors a backdrop against pan and zoom, `1.0`
/// tracks the main character/action plane (`STAGE`), and values above `1.0`
/// move foreground silhouettes faster across the frame. Setting
/// [`Self::screen_locked`] excludes the plane from all camera transforms
/// including roll and trauma shake (used for HUD and subtitles).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParallaxDepth {
    /// Parallax response multiplier relative to the main stage plane.
    pub factor: f32,
    /// When `true`, maps stage coordinates directly to the viewport without
    /// pan, zoom, roll, or camera shake.
    pub screen_locked: bool,
}

impl Default for ParallaxDepth {
    fn default() -> Self {
        Self::STAGE
    }
}

impl ParallaxDepth {
    /// Distant sky or horizon backdrop unaffected by pan and zoom, while still
    /// participating in camera roll and shake.
    pub const SKY: Self = Self {
        factor: 0.0,
        screen_locked: false,
    };

    /// Far background plane (mountains, distant skyline).
    pub const FAR_BG: Self = Self {
        factor: 0.25,
        screen_locked: false,
    };

    /// Mid-ground background plane (buildings, trees, secondary props).
    pub const MID_BG: Self = Self {
        factor: 0.6,
        screen_locked: false,
    };

    /// Main action and character plane (`1:1` camera response).
    pub const STAGE: Self = Self {
        factor: 1.0,
        screen_locked: false,
    };

    /// Foreground framing silhouettes and debris passing in front of the action.
    pub const FOREGROUND: Self = Self {
        factor: 1.35,
        screen_locked: false,
    };

    /// Screen-locked HUD and overlay plane unaffected by pan, zoom, roll, or shake.
    pub const HUD: Self = Self {
        factor: 0.0,
        screen_locked: true,
    };

    /// Construct a parallax plane with the given response `factor`.
    #[inline]
    pub const fn new(factor: f32) -> Self {
        Self {
            factor,
            screen_locked: false,
        }
    }

    /// Construct a screen-locked plane unaffected by camera motion and shake.
    #[inline]
    pub const fn screen_locked() -> Self {
        Self::HUD
    }
}

/// Instantaneous stage-space camera pose.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraPose {
    /// Stage-space point framed at the center of the viewport on [`ParallaxDepth::STAGE`].
    pub focus: Vec2,
    /// Camera magnification factor (clamped to at least [`MIN_CAMERA_ZOOM`], default `1.0`).
    pub zoom: f32,
    /// Dutch-angle camera roll in radians (clockwise camera roll rotates stage counter-clockwise).
    pub roll: f32,
}

impl Default for CameraPose {
    fn default() -> Self {
        Self {
            focus: Vec2::ZERO,
            zoom: 1.0,
            roll: 0.0,
        }
    }
}

impl CameraPose {
    /// Construct a neutral-zoom, zero-roll pose centered on `focus`.
    #[inline]
    pub const fn at(focus: Vec2) -> Self {
        Self {
            focus,
            zoom: 1.0,
            roll: 0.0,
        }
    }

    /// Return a copy of this pose with [`Self::zoom`] set and clamped to at least [`MIN_CAMERA_ZOOM`].
    #[inline]
    pub fn with_zoom(mut self, zoom: f32) -> Self {
        self.zoom = sanitize_zoom(zoom);
        self
    }

    /// Return a copy of this pose with [`Self::roll`] set (in radians).
    #[inline]
    pub fn with_roll(mut self, roll: f32) -> Self {
        self.roll = sanitize_finite(roll, 0.0);
        self
    }

    /// Effective zoom factor clamped safely above zero.
    #[inline]
    pub fn clamped_zoom(self) -> f32 {
        sanitize_zoom(self.zoom)
    }

    /// Linearly interpolate between `self` and `other` at parameter `t`.
    #[inline]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = sanitize_finite(t, 0.0);
        Self {
            focus: self.focus.lerp(other.focus, t),
            zoom: sanitize_zoom(lerp(self.clamped_zoom(), other.clamped_zoom(), t)),
            roll: lerp(
                sanitize_finite(self.roll, 0.0),
                sanitize_finite(other.roll, 0.0),
                t,
            ),
        }
    }
}

/// Evaluated camera shake offset for a single frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ShakeOffset {
    /// Translational shake displacement in virtual stage units.
    pub offset: Vec2,
    /// Rotational shake displacement in radians.
    pub roll: f32,
    /// Active remaining trauma level in `[0.0, 1.0]`.
    pub active_trauma: f32,
}

impl ShakeOffset {
    /// Zero shake offset with zero trauma.
    pub const ZERO: Self = Self {
        offset: Vec2::ZERO,
        roll: 0.0,
        active_trauma: 0.0,
    };

    /// Returns `true` when translational, rotational, and trauma components are all zero.
    #[inline]
    pub fn is_zero(&self) -> bool {
        self.offset.x == 0.0
            && self.offset.y == 0.0
            && self.roll == 0.0
            && self.active_trauma == 0.0
    }
}

/// Deterministic trauma-based anime camera shake profile.
///
/// Trauma decays linearly while the actual shake amplitude scales by
/// `trauma.powf(power)` (default `power = 2.0`), producing sharp impact jolts
/// that settle cleanly without lingering jitter.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TraumaShake {
    /// Base deterministic seed for noise channels.
    pub seed: u64,
    /// Maximum translational displacement in virtual stage units at trauma `1.0`.
    pub max_offset: Vec2,
    /// Maximum roll angle in radians at trauma `1.0`.
    pub max_roll_rad: f32,
    /// Noise sample frequency in cycles per second.
    pub frequency_hz: f32,
    /// Linear trauma decay rate per second.
    pub decay_per_sec: f32,
    /// Response exponent applied to trauma (default `2.0`).
    pub power: f32,
}

impl Default for TraumaShake {
    fn default() -> Self {
        Self {
            seed: 1,
            max_offset: Vec2::new(24.0, 18.0),
            max_roll_rad: 0.035,
            frequency_hz: 18.0,
            decay_per_sec: 1.8,
            power: 2.0,
        }
    }
}

impl TraumaShake {
    /// Heavy anime impact preset with brisk decay and noticeable dutch-angle kick.
    pub const fn heavy_impact(seed: u64) -> Self {
        Self {
            seed,
            max_offset: Vec2::new(36.0, 26.0),
            max_roll_rad: 0.055,
            frequency_hz: 24.0,
            decay_per_sec: 2.2,
            power: 2.0,
        }
    }

    /// Subtle low-frequency rumble preset suitable for charging or ground tremor.
    pub const fn subtle_rumble(seed: u64) -> Self {
        Self {
            seed,
            max_offset: Vec2::new(8.0, 6.0),
            max_roll_rad: 0.01,
            frequency_hz: 12.0,
            decay_per_sec: 1.0,
            power: 2.0,
        }
    }

    /// Evaluate the shake offset at `elapsed_sec` for an explicit `trauma` in `[0.0, 1.0]`.
    pub fn evaluate(&self, elapsed_sec: f32, trauma: f32) -> ShakeOffset {
        let active_trauma = clamp01(trauma);
        if active_trauma <= 0.0 || !elapsed_sec.is_finite() {
            return ShakeOffset::ZERO;
        }
        let power = sanitize_finite(self.power, 2.0).max(0.1);
        let intensity = active_trauma.powf(power);
        let freq = sanitize_finite(self.frequency_hz, 0.0).max(0.0);
        let sample_x = elapsed_sec * freq;
        sample_shake_channels(
            self.seed,
            sample_x,
            self.max_offset,
            self.max_roll_rad,
            intensity,
            active_trauma,
        )
    }

    /// Evaluate a hit that began `elapsed_since_hit_sec` seconds ago with `initial_trauma`.
    pub fn evaluate_decayed(&self, elapsed_since_hit_sec: f32, initial_trauma: f32) -> ShakeOffset {
        if !elapsed_since_hit_sec.is_finite() || elapsed_since_hit_sec < 0.0 {
            return ShakeOffset::ZERO;
        }
        let decay = sanitize_finite(self.decay_per_sec, 0.0).max(0.0);
        let remaining = clamp01(clamp01(initial_trauma) - elapsed_since_hit_sec * decay);
        self.evaluate(elapsed_since_hit_sec, remaining)
    }

    /// Convert this time-based shake profile into a frame-indexed [`ShakeImpulse`].
    pub fn to_impulse(&self, start_frame: f64, trauma: f32, fps: f64) -> ShakeImpulse {
        let fps = if fps.is_finite() && fps > 1.0e-3 {
            fps
        } else {
            24.0
        };
        ShakeImpulse {
            start_frame,
            trauma: clamp01(trauma),
            decay_per_frame: (sanitize_finite(self.decay_per_sec, 0.0).max(0.0) as f64 / fps)
                as f32,
            max_offset: self.max_offset,
            max_roll_rad: self.max_roll_rad,
            frequency: (sanitize_finite(self.frequency_hz, 0.0).max(0.0) as f64 / fps) as f32,
            seed: self.seed,
        }
    }
}

/// Frame-indexed deterministic camera shake impulse for timeline and exposure-sheet playback.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShakeImpulse {
    /// Timeline frame at which the impulse starts.
    pub start_frame: f64,
    /// Initial trauma intensity in `[0.0, 1.0]`.
    pub trauma: f32,
    /// Linear trauma decay per timeline frame.
    pub decay_per_frame: f32,
    /// Maximum translational shake offset in virtual stage units at trauma `1.0`.
    pub max_offset: Vec2,
    /// Maximum rotational shake angle in radians at trauma `1.0`.
    pub max_roll_rad: f32,
    /// Noise frequency in cycles per timeline frame.
    pub frequency: f32,
    /// Deterministic seed distinguishing this impulse from concurrent shakes.
    pub seed: u64,
}

impl ShakeImpulse {
    /// Construct a punchy default shake impulse starting at `start_frame`.
    pub fn new(start_frame: f64, trauma: f32) -> Self {
        Self {
            start_frame,
            trauma: clamp01(trauma),
            decay_per_frame: 0.06,
            max_offset: Vec2::new(24.0, 18.0),
            max_roll_rad: 0.035,
            frequency: 0.75,
            seed: 1,
        }
    }

    /// Evaluate this shake impulse at timeline `frame`.
    ///
    /// Returns [`ShakeOffset::ZERO`] before [`Self::start_frame`] or once trauma
    /// has decayed to zero. Uses quadratic trauma falloff (`trauma * trauma`)
    /// with distinct deterministic noise seeds for X, Y, and roll.
    pub fn evaluate(&self, frame: f64) -> ShakeOffset {
        if !frame.is_finite() || !self.start_frame.is_finite() || frame < self.start_frame {
            return ShakeOffset::ZERO;
        }
        let elapsed = (frame - self.start_frame) as f32;
        let initial = clamp01(self.trauma);
        let decay = sanitize_finite(self.decay_per_frame, 0.0).max(0.0);
        let active_trauma = clamp01(initial - elapsed * decay);
        if active_trauma <= 0.0 {
            return ShakeOffset::ZERO;
        }
        let intensity = active_trauma * active_trauma;
        let freq = sanitize_finite(self.frequency, 0.0).max(0.0);
        let sample_x = elapsed * freq;
        sample_shake_channels(
            self.seed,
            sample_x,
            self.max_offset,
            self.max_roll_rad,
            intensity,
            active_trauma,
        )
    }
}

#[inline]
fn sample_shake_channels(
    seed: u64,
    sample_x: f32,
    max_offset: Vec2,
    max_roll_rad: f32,
    intensity: f32,
    active_trauma: f32,
) -> ShakeOffset {
    let nx = smooth_noise_1d(seed.wrapping_add(SHAKE_SEED_X), sample_x);
    let ny = smooth_noise_1d(seed.wrapping_add(SHAKE_SEED_Y), sample_x);
    let nr = smooth_noise_1d(seed.wrapping_add(SHAKE_SEED_ROLL), sample_x);
    let max_x = sanitize_finite(max_offset.x, 0.0);
    let max_y = sanitize_finite(max_offset.y, 0.0);
    let max_r = sanitize_finite(max_roll_rad, 0.0);
    ShakeOffset {
        offset: Vec2::new(nx * max_x * intensity, ny * max_y * intensity),
        roll: nr * max_r * intensity,
        active_trauma,
    }
}

/// Evaluate and sum all active [`ShakeImpulse`] entries at `frame`.
///
/// When `reduced_motion` is `true`, returns [`ShakeOffset::ZERO`] immediately.
pub fn combine_shakes(frame: f64, impulses: &[ShakeImpulse], reduced_motion: bool) -> ShakeOffset {
    if reduced_motion || impulses.is_empty() {
        return ShakeOffset::ZERO;
    }
    let mut total_offset = Vec2::ZERO;
    let mut total_roll = 0.0_f32;
    let mut total_trauma = 0.0_f32;
    for impulse in impulses {
        let sample = impulse.evaluate(frame);
        if sample.active_trauma > 0.0 {
            total_offset += sample.offset;
            total_roll += sample.roll;
            total_trauma = clamp01(total_trauma + sample.active_trauma);
        }
    }
    ShakeOffset {
        offset: total_offset,
        roll: total_roll,
        active_trauma: total_trauma,
    }
}

/// Cinemascope top-and-bottom letterbox framing bars.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Letterbox {
    /// Fraction of viewport height covered by each bar (clamped to `0.0..=0.45`).
    pub ratio: f32,
    /// Bar fill color as straight-alpha sRGB `[r, g, b, a]`.
    pub bar_color_rgba: [f32; 4],
}

impl Default for Letterbox {
    fn default() -> Self {
        Self::NONE
    }
}

impl Letterbox {
    /// Maximum supported per-bar height ratio (`0.45`, leaving at least 10% open frame).
    pub const MAX_RATIO: f32 = 0.45;

    /// Full-frame presentation with no letterbox bars.
    pub const NONE: Self = Self {
        ratio: 0.0,
        bar_color_rgba: [0.0, 0.0, 0.0, 1.0],
    };

    /// Classic widescreen 2.39:1 anime cinemascope bars (`12%` top and bottom).
    pub const CINEMASCOPE: Self = Self {
        ratio: 0.12,
        bar_color_rgba: [0.0, 0.0, 0.0, 1.0],
    };

    /// Tight dramatic eye-cut-in strip (`22%` top and bottom).
    pub const DRAMATIC_STRIP: Self = Self {
        ratio: 0.22,
        bar_color_rgba: [0.0, 0.0, 0.0, 1.0],
    };

    /// Construct opaque black letterbox bars with `ratio` clamped to `0.0..=0.45`.
    #[inline]
    pub fn new(ratio: f32) -> Self {
        Self {
            ratio: sanitize_finite(ratio, 0.0).clamp(0.0, Self::MAX_RATIO),
            bar_color_rgba: [0.0, 0.0, 0.0, 1.0],
        }
    }

    /// Return a copy of this letterbox using `color` for the bars.
    #[inline]
    pub const fn with_color(mut self, color: Color) -> Self {
        self.bar_color_rgba = [color.r, color.g, color.b, color.a];
        self
    }

    /// Bar ratio sanitized and clamped to `0.0..=0.45`.
    #[inline]
    pub fn clamped_ratio(&self) -> f32 {
        sanitize_finite(self.ratio, 0.0).clamp(0.0, Self::MAX_RATIO)
    }

    /// Linearly interpolate bar ratio and color between `self` and `other` at `t` in `[0, 1]`.
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = clamp01(t);
        Self {
            ratio: lerp(self.clamped_ratio(), other.clamped_ratio(), t).clamp(0.0, Self::MAX_RATIO),
            bar_color_rgba: [
                clamp01(lerp(self.bar_color_rgba[0], other.bar_color_rgba[0], t)),
                clamp01(lerp(self.bar_color_rgba[1], other.bar_color_rgba[1], t)),
                clamp01(lerp(self.bar_color_rgba[2], other.bar_color_rgba[2], t)),
                clamp01(lerp(self.bar_color_rgba[3], other.bar_color_rgba[3], t)),
            ],
        }
    }

    /// Height of a single letterbox bar (top or bottom) in viewport units.
    #[inline]
    pub fn bar_height(&self, viewport_height: f32) -> f32 {
        if !viewport_height.is_finite() || viewport_height <= 0.0 {
            return 0.0;
        }
        viewport_height * self.clamped_ratio()
    }

    /// Paint top and bottom letterbox bars onto `canvas` inside `viewport`.
    ///
    /// Emits nothing when [`Self::clamped_ratio`] is zero or `viewport` has
    /// non-positive extent.
    pub fn paint(&self, canvas: &mut Canvas, viewport: Rect) {
        if !viewport.x.is_finite()
            || !viewport.y.is_finite()
            || !viewport.w.is_finite()
            || !viewport.h.is_finite()
            || viewport.w <= 0.0
            || viewport.h <= 0.0
        {
            return;
        }
        let bar_h = self.bar_height(viewport.h);
        if bar_h <= 0.0 {
            return;
        }
        let alpha = clamp01(self.bar_color_rgba[3]);
        if alpha <= 0.0 {
            return;
        }
        let color = Color::rgba(
            // design-lint: Decodes serialized letterbox bar RGBA.
            clamp01(self.bar_color_rgba[0]),
            clamp01(self.bar_color_rgba[1]),
            clamp01(self.bar_color_rgba[2]),
            alpha,
        );
        let x0 = viewport.x;
        let x1 = viewport.x + viewport.w;
        let y0 = viewport.y;
        let y1 = viewport.y + viewport.h;

        let top = Path::polygon(&[[x0, y0], [x1, y0], [x1, y0 + bar_h], [x0, y0 + bar_h]]);
        canvas.fill(top, color, FillRule::NonZero);

        let bottom_y = y1 - bar_h;
        let bottom = Path::polygon(&[[x0, bottom_y], [x1, bottom_y], [x1, y1], [x0, y1]]);
        canvas.fill(bottom, color, FillRule::NonZero);
    }
}

/// How [`StageCamera`] fits the virtual stage into an arbitrary viewport aspect ratio.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FitMode {
    /// Uniformly scale so the entire virtual stage fits inside the viewport.
    #[default]
    Contain,
    /// Uniformly scale so the virtual stage completely covers the viewport.
    Cover,
}

/// 2.5D multi-plane anime stage camera projecting virtual stage coordinates into a viewport.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StageCamera {
    /// Virtual stage dimensions in logical stage units (for example `1280 x 720`).
    pub stage_size: Vec2,
    /// Current camera pose in stage coordinates.
    pub pose: CameraPose,
    /// Aspect-preserving fit mode between [`Self::stage_size`] and the target viewport.
    pub fit: FitMode,
}

impl Default for StageCamera {
    fn default() -> Self {
        Self::new(Vec2::new(1280.0, 720.0))
    }
}

impl StageCamera {
    /// Construct an identity stage camera centered on `stage_size * 0.5` with [`FitMode::Contain`].
    pub fn new(stage_size: Vec2) -> Self {
        let size = Vec2::new(
            sanitize_finite(stage_size.x, 1280.0).max(1.0),
            sanitize_finite(stage_size.y, 720.0).max(1.0),
        );
        Self {
            stage_size: size,
            pose: CameraPose::at(size * 0.5),
            fit: FitMode::Contain,
        }
    }

    /// Return a copy of this camera with [`Self::pose`] replaced.
    #[inline]
    pub const fn with_pose(mut self, pose: CameraPose) -> Self {
        self.pose = pose;
        self
    }

    /// Return a copy of this camera with [`Self::fit`] replaced.
    #[inline]
    pub const fn with_fit(mut self, fit: FitMode) -> Self {
        self.fit = fit;
        self
    }

    /// Center point of the virtual stage (`stage_size * 0.5`).
    #[inline]
    pub fn stage_center(&self) -> Vec2 {
        Vec2::new(
            sanitize_finite(self.stage_size.x, 0.0) * 0.5,
            sanitize_finite(self.stage_size.y, 0.0) * 0.5,
        )
    }

    /// Uniform aspect-preserving scale factor mapping virtual stage units to `viewport` units.
    pub fn fit_scale(&self, viewport: Rect) -> f32 {
        if !viewport.w.is_finite()
            || !viewport.h.is_finite()
            || !self.stage_size.x.is_finite()
            || !self.stage_size.y.is_finite()
            || viewport.w <= 0.0
            || viewport.h <= 0.0
            || self.stage_size.x <= 0.0
            || self.stage_size.y <= 0.0
        {
            return 1.0;
        }
        let sx = viewport.w / self.stage_size.x;
        let sy = viewport.h / self.stage_size.y;
        match self.fit {
            FitMode::Contain => sx.min(sy),
            FitMode::Cover => sx.max(sy),
        }
    }

    /// Compute the stage-to-viewport [`Affine`] transform for a layer at `depth` with `shake`.
    ///
    /// - Screen-locked planes (`depth.screen_locked == true`) map `(0..stage_size.x, 0..stage_size.y)`
    ///   directly into `viewport` without camera pan, zoom, roll, or shake.
    /// - Parallax planes scale pan by `depth.factor`, blend zoom smoothly via
    ///   `lerp(1.0, zoom, depth.factor.clamp(0.0, 1.5))`, and apply camera roll plus
    ///   shake around the viewport center.
    pub fn plane_affine(&self, viewport: Rect, depth: ParallaxDepth, shake: ShakeOffset) -> Affine {
        let stage_center = self.stage_center();
        let viewport_center = Vec2::new(
            sanitize_finite(viewport.x, 0.0) + sanitize_finite(viewport.w, 0.0) * 0.5,
            sanitize_finite(viewport.y, 0.0) + sanitize_finite(viewport.h, 0.0) * 0.5,
        );
        let fit = self.fit_scale(viewport);

        if depth.screen_locked {
            return Affine::translate(-stage_center.x, -stage_center.y)
                .then(Affine::scale(fit))
                .then(Affine::translate(viewport_center.x, viewport_center.y));
        }

        let factor = sanitize_finite(depth.factor, 1.0);
        let focus = Vec2::new(
            sanitize_finite(self.pose.focus.x, stage_center.x),
            sanitize_finite(self.pose.focus.y, stage_center.y),
        );
        let pan = focus - stage_center;
        let plane_focus = stage_center + pan * factor;

        let zoom = self.pose.clamped_zoom();
        let plane_zoom = lerp(1.0, zoom, factor.clamp(0.0, 1.5)).max(MIN_CAMERA_ZOOM);

        let total_roll = sanitize_finite(self.pose.roll, 0.0) + sanitize_finite(shake.roll, 0.0);
        let shake_offset = Vec2::new(
            sanitize_finite(shake.offset.x, 0.0),
            sanitize_finite(shake.offset.y, 0.0),
        );

        Affine::translate(-plane_focus.x, -plane_focus.y)
            .then(Affine::scale(plane_zoom * fit))
            .then(Affine::rotate(-total_roll))
            .then(Affine::translate(
                viewport_center.x + shake_offset.x * fit,
                viewport_center.y + shake_offset.y * fit,
            ))
    }

    /// Transform a stage-space `point` on plane `depth` into viewport coordinates.
    #[inline]
    pub fn stage_to_viewport(
        &self,
        viewport: Rect,
        depth: ParallaxDepth,
        shake: ShakeOffset,
        point: Vec2,
    ) -> Vec2 {
        let mapped = self
            .plane_affine(viewport, depth, shake)
            .transform_point(point.to_array());
        Vec2::from_array(mapped)
    }

    /// Transform a viewport-space `point` back into stage coordinates on plane `depth`.
    #[inline]
    pub fn viewport_to_stage(
        &self,
        viewport: Rect,
        depth: ParallaxDepth,
        shake: ShakeOffset,
        point: Vec2,
    ) -> Option<Vec2> {
        let inv = self.plane_affine(viewport, depth, shake).inverse()?;
        Some(Vec2::from_array(inv.transform_point(point.to_array())))
    }
}

/// Sampled output of a [`CameraMotion`] at normalized shot progress `u`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CameraSample {
    /// Camera pose at the sampled normalized shot progress.
    pub pose: CameraPose,
    /// Instantaneous derivative of [`CameraPose::focus`] with respect to normalized progress `u`,
    /// useful for driving directional sakuga motion smear.
    pub velocity: Vec2,
}

/// Reusable cinematic camera motion presets evaluated over normalized shot progress `u in 0..=1`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CameraMotion {
    /// Locked static shot at a fixed pose.
    Static(CameraPose),
    /// Smooth ease-in-out push-in, pull-out, pan, and dutch tilt.
    Dolly {
        /// Starting camera pose at `u = 0.0`.
        from: CameraPose,
        /// Ending camera pose at `u = 1.0`.
        to: CameraPose,
        /// Symmetric ease-in-out exponent (`1.0` = linear, `2.0` = smooth quadratic, `3.0` = cubic).
        ease_power: f32,
    },
    /// High-speed anime whip pan with peak velocity at mid-shot for directional smear.
    WhipPan {
        /// Starting camera pose at `u = 0.0`.
        from: CameraPose,
        /// Ending camera pose at `u = 1.0`.
        to: CameraPose,
        /// S-curve steepness controlling how sharply the whip accelerates through `u = 0.5`.
        snap_sharpness: f32,
    },
    /// Multi-point normalized keyframe camera path (`u in 0..=1`).
    Track {
        /// Keyframe `(progress, pose)` pairs along the shot.
        keys: Vec<(f32, CameraPose)>,
    },
}

impl CameraMotion {
    /// Evaluate the camera pose and focus velocity at normalized shot progress `u in 0..=1`.
    pub fn sample(&self, u: f32) -> CameraSample {
        let u = clamp01(u);
        match self {
            Self::Static(pose) => CameraSample {
                pose: *pose,
                velocity: Vec2::ZERO,
            },
            Self::Dolly {
                from,
                to,
                ease_power,
            } => {
                let p = sanitize_finite(*ease_power, 2.0).clamp(1.0, 16.0);
                let (e, de_du) = if (p - 1.0).abs() <= 1.0e-6 {
                    (u, 1.0)
                } else if u < 0.5 {
                    let two_u = 2.0 * u;
                    (0.5 * two_u.powf(p), p * two_u.powf(p - 1.0))
                } else {
                    let two_inv = 2.0 * (1.0 - u);
                    (1.0 - 0.5 * two_inv.powf(p), p * two_inv.powf(p - 1.0))
                };
                CameraSample {
                    pose: from.lerp(*to, e),
                    velocity: (to.focus - from.focus) * de_du,
                }
            }
            Self::WhipPan {
                from,
                to,
                snap_sharpness,
            } => {
                let k = sanitize_finite(*snap_sharpness, 8.0).clamp(0.5, 40.0);
                let half_span = (0.5 * k).tanh();
                let t_raw = (k * (u - 0.5)).tanh();
                let e = 0.5 * (t_raw / half_span + 1.0);
                let de_du = 0.5 * k * (1.0 - t_raw * t_raw) / half_span;
                CameraSample {
                    pose: from.lerp(*to, e),
                    velocity: (to.focus - from.focus) * de_du,
                }
            }
            Self::Track { keys } => sample_track(keys, u),
        }
    }
}

fn sample_track(keys: &[(f32, CameraPose)], u: f32) -> CameraSample {
    if keys.is_empty() {
        return CameraSample::default();
    }
    if keys.len() == 1 {
        return CameraSample {
            pose: keys[0].1,
            velocity: Vec2::ZERO,
        };
    }

    let is_clean_sorted = keys.iter().all(|(t, _)| t.is_finite())
        && keys.windows(2).all(|pair| pair[0].0 <= pair[1].0);

    if is_clean_sorted {
        return sample_sorted_track(keys, u);
    }

    let mut sorted: Vec<(f32, CameraPose)> = keys
        .iter()
        .copied()
        .filter(|(t, _)| t.is_finite())
        .collect();
    if sorted.is_empty() {
        return CameraSample::default();
    }
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    sample_sorted_track(&sorted, u)
}

fn sample_sorted_track(keys: &[(f32, CameraPose)], u: f32) -> CameraSample {
    let first = keys[0];
    if u <= first.0 {
        return CameraSample {
            pose: first.1,
            velocity: Vec2::ZERO,
        };
    }
    let last = keys[keys.len() - 1];
    if u >= last.0 {
        return CameraSample {
            pose: last.1,
            velocity: Vec2::ZERO,
        };
    }

    for pair in keys.windows(2) {
        let (t0, p0) = pair[0];
        let (t1, p1) = pair[1];
        if u <= t1 {
            let span = t1 - t0;
            if span <= 1.0e-6 {
                return CameraSample {
                    pose: p1,
                    velocity: Vec2::ZERO,
                };
            }
            let local_t = clamp01((u - t0) / span);
            return CameraSample {
                pose: p0.lerp(p1, local_t),
                velocity: (p1.focus - p0.focus) * (1.0 / span),
            };
        }
    }

    CameraSample {
        pose: last.1,
        velocity: Vec2::ZERO,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rndr_paint::Op;

    fn assert_vec2_near(actual: Vec2, expected: Vec2, eps: f32) {
        assert!(
            (actual.x - expected.x).abs() <= eps && (actual.y - expected.y).abs() <= eps,
            "expected {expected:?} (+/- {eps}), got {actual:?}"
        );
    }

    #[test]
    fn identity_stage_camera_maps_stage_center_to_viewport_center() {
        let stage_size = Vec2::new(1280.0, 720.0);
        let cam = StageCamera::new(stage_size);
        let viewport = Rect {
            x: 100.0,
            y: 50.0,
            w: 800.0,
            h: 600.0,
        };
        let viewport_center = Vec2::new(500.0, 350.0);
        let stage_center = Vec2::new(640.0, 360.0);

        for depth in [
            ParallaxDepth::SKY,
            ParallaxDepth::FAR_BG,
            ParallaxDepth::MID_BG,
            ParallaxDepth::STAGE,
            ParallaxDepth::FOREGROUND,
            ParallaxDepth::HUD,
        ] {
            let mapped = cam.stage_to_viewport(viewport, depth, ShakeOffset::ZERO, stage_center);
            assert_vec2_near(mapped, viewport_center, 1.0e-3);
        }

        // Contain fits width (800/1280 = 0.625) vs height (600/720 = 0.8333) -> 0.625.
        assert!((cam.fit_scale(viewport) - 0.625).abs() < 1.0e-5);
        // Cover picks the larger ratio -> 600/720.
        let cover_cam = cam.with_fit(FitMode::Cover);
        assert!((cover_cam.fit_scale(viewport) - (600.0 / 720.0)).abs() < 1.0e-5);
    }

    #[test]
    fn parallax_ordering_when_camera_pans_right() {
        let stage_size = Vec2::new(1280.0, 720.0);
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            w: 1280.0,
            h: 720.0,
        };
        let stage_center = Vec2::new(640.0, 360.0);
        let cam = StageCamera::new(stage_size).with_pose(CameraPose::at(Vec2::new(740.0, 360.0)));

        let shift_x = |depth: ParallaxDepth| {
            let p = cam.stage_to_viewport(viewport, depth, ShakeOffset::ZERO, stage_center);
            (p.x - stage_center.x).abs()
        };

        let fg = shift_x(ParallaxDepth::FOREGROUND);
        let stage = shift_x(ParallaxDepth::STAGE);
        let mid_bg = shift_x(ParallaxDepth::MID_BG);
        let far_bg = shift_x(ParallaxDepth::FAR_BG);
        let sky = shift_x(ParallaxDepth::SKY);
        let hud = shift_x(ParallaxDepth::HUD);

        assert!((fg - 135.0).abs() < 1.0e-3, "fg={fg}");
        assert!((stage - 100.0).abs() < 1.0e-3, "stage={stage}");
        assert!((mid_bg - 60.0).abs() < 1.0e-3, "mid_bg={mid_bg}");
        assert!((far_bg - 25.0).abs() < 1.0e-3, "far_bg={far_bg}");
        assert!(sky.abs() < 1.0e-5, "sky={sky}");
        assert!(hud.abs() < 1.0e-5, "hud={hud}");
        assert!(fg > stage && stage > mid_bg && mid_bg > far_bg && far_bg > sky);

        // The focused stage point lands at the viewport center on the main STAGE plane.
        let focus_on_stage = cam.stage_to_viewport(
            viewport,
            ParallaxDepth::STAGE,
            ShakeOffset::ZERO,
            cam.pose.focus,
        );
        assert_vec2_near(focus_on_stage, Vec2::new(640.0, 360.0), 1.0e-3);
    }

    #[test]
    fn screen_locked_hud_ignores_pan_zoom_roll_and_shake() {
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            w: 1280.0,
            h: 720.0,
        };
        let cam = StageCamera::new(Vec2::new(1280.0, 720.0)).with_pose(
            CameraPose::at(Vec2::new(900.0, 220.0))
                .with_zoom(1.75)
                .with_roll(0.25),
        );
        let shake = ShakeOffset {
            offset: Vec2::new(18.0, -14.0),
            roll: 0.04,
            active_trauma: 0.8,
        };
        let corner = Vec2::new(40.0, 30.0);

        let hud_pt = cam.stage_to_viewport(viewport, ParallaxDepth::HUD, shake, corner);
        assert_vec2_near(hud_pt, corner, 1.0e-4);

        // Stage plane transforms and round-trips through viewport_to_stage.
        let stage_pt = cam.stage_to_viewport(viewport, ParallaxDepth::STAGE, shake, corner);
        assert!((stage_pt.x - corner.x).abs() > 1.0 || (stage_pt.y - corner.y).abs() > 1.0);
        let back = cam
            .viewport_to_stage(viewport, ParallaxDepth::STAGE, shake, stage_pt)
            .expect("invertible stage transform");
        assert_vec2_near(back, corner, 1.0e-2);
    }

    #[test]
    fn shake_impulse_is_deterministic_decays_and_respects_reduced_motion() {
        let impulse = ShakeImpulse {
            start_frame: 10.0,
            trauma: 1.0,
            decay_per_frame: 0.1,
            max_offset: Vec2::new(20.0, 15.0),
            max_roll_rad: 0.05,
            frequency: 0.65,
            seed: 42,
        };

        // Before start_frame there is no shake.
        assert_eq!(impulse.evaluate(9.99), ShakeOffset::ZERO);

        // Same frame evaluates identically every time.
        let s_a = impulse.evaluate(12.5);
        let s_b = impulse.evaluate(12.5);
        assert_eq!(s_a, s_b);
        assert!(s_a.active_trauma > 0.7 && s_a.active_trauma < 0.8);
        assert!(s_a.offset.length() > 0.0);

        // Trauma decays toward zero and reaches zero after 10 frames (1.0 / 0.1).
        let s_mid = impulse.evaluate(15.0);
        let s_late = impulse.evaluate(18.0);
        assert!(s_mid.active_trauma > s_late.active_trauma);
        assert_eq!(impulse.evaluate(20.0), ShakeOffset::ZERO);
        assert_eq!(impulse.evaluate(35.0), ShakeOffset::ZERO);

        // Reduced motion zeroes combined shake unconditionally.
        let impulses = [impulse];
        let active = combine_shakes(12.5, &impulses, false);
        assert_eq!(active, s_a);
        let reduced = combine_shakes(12.5, &impulses, true);
        assert_eq!(reduced, ShakeOffset::ZERO);
        assert!(reduced.is_zero());
    }

    #[test]
    fn trauma_shake_profile_and_conversion() {
        let profile = TraumaShake::heavy_impact(777);
        let at_hit = profile.evaluate_decayed(0.0, 1.0);
        let later = profile.evaluate_decayed(0.25, 1.0);
        let settled = profile.evaluate_decayed(2.0, 1.0);

        assert!((at_hit.active_trauma - 1.0).abs() < 1.0e-6);
        assert!(later.active_trauma < at_hit.active_trauma && later.active_trauma > 0.0);
        assert_eq!(settled, ShakeOffset::ZERO);

        let impulse = profile.to_impulse(24.0, 0.9, 24.0);
        assert!((impulse.start_frame - 24.0).abs() < 1.0e-9);
        assert!(impulse.evaluate(24.0).active_trauma > 0.89);
        assert_eq!(impulse.evaluate(100.0), ShakeOffset::ZERO);
    }

    #[test]
    fn letterbox_bar_height_lerp_and_paint_commands() {
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            w: 1280.0,
            h: 720.0,
        };

        assert!(Letterbox::NONE.bar_height(720.0).abs() < 1.0e-5);
        assert!((Letterbox::CINEMASCOPE.bar_height(720.0) - 86.4).abs() < 1.0e-3);
        assert!((Letterbox::new(0.9).clamped_ratio() - Letterbox::MAX_RATIO).abs() < 1.0e-6);

        let mid = Letterbox::NONE.lerp(Letterbox::DRAMATIC_STRIP, 0.5);
        assert!((mid.ratio - 0.11).abs() < 1.0e-5);

        // Ratio == 0 emits zero commands.
        let mut canvas_none = Canvas::new();
        Letterbox::NONE.paint(&mut canvas_none, viewport);
        assert!(canvas_none.into_scene().commands.is_empty());

        // Ratio > 0 emits exactly 2 filled Path ops (top and bottom bars).
        let mut canvas_bars = Canvas::new();
        Letterbox::CINEMASCOPE.paint(&mut canvas_bars, viewport);
        let cmds = canvas_bars.into_scene().commands;
        assert_eq!(cmds.len(), 2);
        assert!(cmds.iter().all(|op| matches!(op, Op::Path(_))));
    }

    #[test]
    fn camera_motion_dolly_whip_pan_and_track() {
        let a = CameraPose::at(Vec2::new(400.0, 360.0)).with_zoom(1.0);
        let b = CameraPose::at(Vec2::new(880.0, 360.0))
            .with_zoom(1.5)
            .with_roll(0.1);
        let c = CameraPose::at(Vec2::new(640.0, 200.0)).with_zoom(1.2);

        // Static
        let static_motion = CameraMotion::Static(a);
        let s0 = static_motion.sample(0.5);
        assert_eq!(s0.pose, a);
        assert_eq!(s0.velocity, Vec2::ZERO);

        // Dolly
        let dolly = CameraMotion::Dolly {
            from: a,
            to: b,
            ease_power: 2.0,
        };
        assert_eq!(dolly.sample(0.0).pose, a);
        assert_eq!(dolly.sample(1.0).pose, b);
        let dolly_mid = dolly.sample(0.5);
        assert_vec2_near(dolly_mid.pose.focus, Vec2::new(640.0, 360.0), 1.0e-3);
        assert!(dolly_mid.velocity.x > dolly.sample(0.1).velocity.x);

        // WhipPan peaks sharply in the middle.
        let whip = CameraMotion::WhipPan {
            from: a,
            to: b,
            snap_sharpness: 8.0,
        };
        assert_vec2_near(whip.sample(0.0).pose.focus, a.focus, 1.0e-3);
        assert_vec2_near(whip.sample(1.0).pose.focus, b.focus, 1.0e-3);
        let v_start = whip.sample(0.05).velocity.length();
        let v_mid = whip.sample(0.5).velocity.length();
        let v_end = whip.sample(0.95).velocity.length();
        assert!(
            v_mid > v_start * 10.0 && v_mid > v_end * 10.0,
            "expected sharp mid-shot whip peak: start={v_start}, mid={v_mid}, end={v_end}"
        );

        // Track interpolates endpoints and interior waypoints cleanly.
        let track = CameraMotion::Track {
            keys: vec![(0.0, a), (0.5, b), (1.0, c)],
        };
        assert_eq!(track.sample(0.0).pose, a);
        assert_eq!(track.sample(0.5).pose, b);
        assert_eq!(track.sample(1.0).pose, c);
        assert_vec2_near(
            track.sample(0.25).pose.focus,
            Vec2::new(640.0, 360.0),
            1.0e-3,
        );
        assert_vec2_near(
            track.sample(0.75).pose.focus,
            Vec2::new(760.0, 280.0),
            1.0e-3,
        );
    }

    #[test]
    fn camera_pose_clamps_zoom_above_floor() {
        let pose = CameraPose::default().with_zoom(0.0);
        assert!((pose.zoom - MIN_CAMERA_ZOOM).abs() < 1.0e-6);
        let neg = CameraPose::default().with_zoom(-5.0);
        assert!((neg.zoom - MIN_CAMERA_ZOOM).abs() < 1.0e-6);
        let nan = CameraPose::default().with_zoom(f32::NAN);
        assert!((nan.zoom - 1.0).abs() < 1.0e-6);
    }
}
